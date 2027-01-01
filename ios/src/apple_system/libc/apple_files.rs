//! Apple-shaped 152-byte `FILE` (`struct __sFILE`) wrappers over host streams.
//!
//! Used by `super::{format, scanning, standard_io, streams, wide_streams, error_exits}`,
//! `crate::apple_system::{io, extra, file_calls}`, `crate::loader::cxx_newer_fallbacks`, and
//! `crate::apple::core_data::xml_library`. Uses `crate::apple_system::{heap, set_host_errno}`,
//! `crate::apple::services::paths::host_path_c`, and host `libc`.
//!
//! Apple's `FILE` is an open 152-byte structure that C programs copy directly (for example
//! `*stdout = *newfp; *stderr = *newfp;`) and inspect through inlined `getc`/`putc`/`feof`/
//! `ferror`/`fileno` macros.
//!
//! Keeping `_r`, `_w`, and `_lbfsize` at 0 forces inline `getc`/`putc` through `__srget`/`__swbuf`,
//! while `_cookie` holds a shared pointer to the host stream so structure copies share the same
//! stream safely without per-character locks or table lookups.
//!
//! Main parts, in order: Darwin flag constants, `StreamCore` and `AppleFile` layout checks,
//! stream construction/unwrapping/closing, flag synchronization, and core stdio wrappers.

use std::ffi::CStr;
use std::sync::atomic::{AtomicI16, AtomicPtr, Ordering};

use libc::c_char;

use crate::apple::services::paths::host_path_c;
use crate::apple_system::{heap, set_host_errno};

extern "C" {
    fn flockfile(file: *mut libc::FILE);
    fn funlockfile(file: *mut libc::FILE);
    fn clearerr_unlocked(file: *mut libc::FILE);
    fn feof_unlocked(file: *mut libc::FILE) -> i32;
    fn ferror_unlocked(file: *mut libc::FILE) -> i32;
    fn fflush_unlocked(file: *mut libc::FILE) -> i32;
    fn fgetc_unlocked(file: *mut libc::FILE) -> i32;
    fn fgets_unlocked(buffer: *mut c_char, size: i32, file: *mut libc::FILE) -> *mut c_char;
    fn fileno_unlocked(file: *mut libc::FILE) -> i32;
    fn fputc_unlocked(character: i32, file: *mut libc::FILE) -> i32;
    fn fputs_unlocked(text: *const c_char, file: *mut libc::FILE) -> i32;
    fn fread_unlocked(destination: *mut libc::c_void, size: usize, count: usize, file: *mut libc::FILE) -> usize;
    fn fwrite_unlocked(source: *const libc::c_void, size: usize, count: usize, file: *mut libc::FILE) -> usize;
}

/// RAII guard holding POSIX `flockfile` on a host `libc::FILE` (recursive per POSIX).
pub struct HostLock {
    host: *mut libc::FILE,
}

impl HostLock {
    #[inline]
    pub unsafe fn acquire(host: *mut libc::FILE) -> Self {
        flockfile(host);
        Self { host }
    }
}

impl Drop for HostLock {
    #[inline]
    fn drop(&mut self) {
        unsafe { funlockfile(self.host) };
    }
}

/// Apple `<_stdio.h>` `FILE._flags` bits.
pub const APPLE_SLBF: i16 = 0x0001;
pub const APPLE_SNBF: i16 = 0x0002;
pub const APPLE_SRD: i16 = 0x0004;
pub const APPLE_SWR: i16 = 0x0008;
pub const APPLE_SRW: i16 = 0x0010;
pub const APPLE_SEOF: i16 = 0x0020;
pub const APPLE_SERR: i16 = 0x0040;
pub const APPLE_SAPP: i16 = 0x0100;

/// Size in bytes of Darwin arm64 `struct __sFILE`.
const APPLE_FILE_SIZE: usize = 152;
/// Magic tag validating a `StreamCore` pointer stored in `AppleFile.cookie`.
const STREAM_CORE_MAGIC: u64 = 0x4742_5354_5245_414D;

/// Shared handle to a host `libc::FILE`, kept alive so copies closed after the original stay safe.
struct StreamCore {
    magic: u64,
    host: AtomicPtr<libc::FILE>,
    /// Last `APPLE_SEOF | APPLE_SERR` bits mirrored onto `AppleFile.flags`, guarded by `flockfile`.
    mirrored_status: AtomicI16,
}

/// Apple's `struct __sbuf` (16 bytes on arm64).
#[repr(C)]
#[derive(Clone, Copy)]
struct AppleStreamBuffer {
    base: *mut u8,
    size: i32,
}

/// Apple's arm64 `struct __sFILE` (`FILE`, 152 bytes).
#[repr(C)]
pub struct AppleFile {
    current: *mut u8,
    read_space: i32,
    write_space: i32,
    flags: i16,
    file_number: i16,
    buffer: AppleStreamBuffer,
    line_buffer_size: i32,
    cookie: *mut StreamCore,
    close_hook: usize,
    read_hook: usize,
    seek_hook: usize,
    write_hook: usize,
    unget_buffer: AppleStreamBuffer,
    origin: *mut AppleFile,
    unget_space: i32,
    small_unget: [u8; 3],
    single_byte: [u8; 1],
    line_buffer: AppleStreamBuffer,
    block_size: i32,
    position: i64,
}

const _: () = assert!(std::mem::size_of::<AppleFile>() == APPLE_FILE_SIZE);
const _: () = assert!(std::mem::offset_of!(AppleFile, read_space) == 8);
const _: () = assert!(std::mem::offset_of!(AppleFile, write_space) == 12);
const _: () = assert!(std::mem::offset_of!(AppleFile, flags) == 16);
const _: () = assert!(std::mem::offset_of!(AppleFile, file_number) == 18);
const _: () = assert!(std::mem::offset_of!(AppleFile, line_buffer_size) == 40);
const _: () = assert!(std::mem::offset_of!(AppleFile, cookie) == 48);
const _: () = assert!(std::mem::offset_of!(AppleFile, origin) == 104);
const _: () = assert!(std::mem::offset_of!(AppleFile, position) == 144);

/// Allocates a permanent `StreamCore` wrapping `host`.
fn make_core(host: *mut libc::FILE) -> *mut StreamCore {
    Box::into_raw(Box::new(StreamCore {
        magic: STREAM_CORE_MAGIC,
        host: AtomicPtr::new(host),
        mirrored_status: AtomicI16::new(0),
    }))
}

/// Computes Apple `_flags` bits from a C mode string such as `"r"`, `"a+"`, or `"wb"`.
pub unsafe fn flags_from_mode(mode: *const c_char) -> i16 {
    if mode.is_null() {
        return APPLE_SRW;
    }
    let bytes = CStr::from_ptr(mode).to_bytes();
    let plus = bytes.contains(&b'+');
    match bytes.first().copied() {
        Some(b'r') => {
            if plus {
                APPLE_SRW
            } else {
                APPLE_SRD
            }
        }
        Some(b'w') => {
            if plus {
                APPLE_SRW
            } else {
                APPLE_SWR
            }
        }
        Some(b'a') => {
            if plus {
                APPLE_SRW | APPLE_SAPP
            } else {
                APPLE_SWR | APPLE_SAPP
            }
        }
        _ => APPLE_SRW,
    }
}

/// Initializes an `AppleFile` in place with `host`, `flags`, and ownership pointer `origin`.
unsafe fn write_file(target: *mut AppleFile, host: *mut libc::FILE, flags: i16, origin: *mut AppleFile) {
    let descriptor = libc::fileno(host);
    let file_number = if descriptor < 0 {
        -1
    } else {
        descriptor.min(i16::MAX as i32) as i16
    };
    let empty_buffer = AppleStreamBuffer {
        base: std::ptr::null_mut(),
        size: 0,
    };
    target.write(AppleFile {
        current: std::ptr::null_mut(),
        read_space: 0,
        write_space: 0,
        flags,
        file_number,
        buffer: empty_buffer,
        line_buffer_size: 0,
        cookie: make_core(host),
        close_hook: 0,
        read_hook: 0,
        seek_hook: 0,
        write_hook: 0,
        unget_buffer: empty_buffer,
        origin,
        unget_space: 0,
        small_unget: [0; 3],
        single_byte: [0; 1],
        line_buffer: empty_buffer,
        block_size: 0,
        position: 0,
    });
}

/// Wraps a host `libc::FILE` in a guest-heap `AppleFile`; returns null if `host` is null.
pub unsafe fn wrap_host(host: *mut libc::FILE, flags: i16) -> *mut AppleFile {
    if host.is_null() {
        return std::ptr::null_mut();
    }
    let memory = heap::malloc(APPLE_FILE_SIZE) as *mut AppleFile;
    if memory.is_null() {
        libc::fclose(host);
        set_host_errno(libc::ENOMEM);
        return std::ptr::null_mut();
    }
    write_file(memory, host, flags, memory);
    memory
}

/// Wraps a host `libc::FILE` for `stdin`/`stdout`/`stderr` in permanent memory never freed by `fclose`.
pub unsafe fn make_standard(host: *mut libc::FILE, flags: i16) -> *mut AppleFile {
    if host.is_null() {
        return std::ptr::null_mut();
    }
    let memory = Box::into_raw(Box::new(std::mem::MaybeUninit::<AppleFile>::zeroed())) as *mut AppleFile;
    write_file(memory, host, flags, std::ptr::null_mut());
    memory
}

/// Extracts the underlying host `libc::FILE` and its `StreamCore` with no lock or table lookup.
#[inline]
unsafe fn host_and_core(file: *mut AppleFile) -> Option<(*mut libc::FILE, *const StreamCore)> {
    if file.is_null() {
        return None;
    }
    let core = (*file).cookie;
    if core.is_null() || (*core).magic != STREAM_CORE_MAGIC {
        return None;
    }
    let host = (*core).host.load(Ordering::Acquire);
    (!host.is_null()).then_some((host, core))
}

/// Extracts the underlying host `libc::FILE` with no lock or table lookup.
#[inline]
pub unsafe fn host_stream(file: *mut AppleFile) -> Option<*mut libc::FILE> {
    host_and_core(file).map(|(host, _)| host)
}

/// Extracts the underlying host `libc::FILE`, returning null if `file` is null or closed.
#[inline]
pub unsafe fn host_stream_or_null(file: *mut AppleFile) -> *mut libc::FILE {
    host_stream(file).unwrap_or(std::ptr::null_mut())
}

/// Propagates an inlined guest `clearerr_unlocked(p)` macro (which clears `_flags` directly) to `host`.
/// Caller must hold `flockfile(host)` or be in a caller-locked `*_unlocked` call.
#[inline]
unsafe fn reconcile_guest_flags_locked(file: *mut AppleFile, core: *const StreamCore, host: *mut libc::FILE) {
    let mirrored = (*core).mirrored_status.load(Ordering::Relaxed);
    if mirrored == 0 {
        return;
    }
    let guest_status = (*file).flags & (APPLE_SEOF | APPLE_SERR);
    if (mirrored & !guest_status) != 0 {
        clearerr_unlocked(host);
        (*core).mirrored_status.store(0, Ordering::Relaxed);
    }
}

/// Propagates any guest-side `clearerr_unlocked` macro clear to `host` when the caller already holds the stream lock.
#[inline]
pub unsafe fn reconcile_guest_flags_unlocked(file: *mut AppleFile, host: *mut libc::FILE) {
    if !file.is_null() {
        let core = (*file).cookie;
        if !core.is_null() && (*core).magic == STREAM_CORE_MAGIC {
            reconcile_guest_flags_locked(file, core, host);
        }
    }
}

/// Updates `_flags` EOF and error bits from `host` while the caller already holds the stream lock.
#[inline]
unsafe fn sync_end_and_error_core(file: *mut AppleFile, core: *const StreamCore, host: *mut libc::FILE) {
    let mut status = 0i16;
    if feof_unlocked(host) != 0 {
        status |= APPLE_SEOF;
    }
    if ferror_unlocked(host) != 0 {
        status |= APPLE_SERR;
    }
    (*file).flags = ((*file).flags & !(APPLE_SEOF | APPLE_SERR)) | status;
    (*file).read_space = 0;
    (*file).write_space = 0;
    (*core).mirrored_status.store(status, Ordering::Relaxed);
}

/// Updates `_flags` EOF and error bits when the caller already holds `flockfile(host)` (or `*_unlocked`).
#[inline]
pub unsafe fn sync_end_and_error_unlocked(file: *mut AppleFile, host: *mut libc::FILE) {
    if file.is_null() {
        return;
    }
    let core = (*file).cookie;
    if !core.is_null() && (*core).magic == STREAM_CORE_MAGIC {
        sync_end_and_error_core(file, core, host);
    }
}

/// Updates `_flags` EOF and error bits from `host` under `flockfile(host)`.
#[inline]
pub unsafe fn sync_end_and_error(file: *mut AppleFile, host: *mut libc::FILE) {
    if file.is_null() || host.is_null() {
        return;
    }
    let _lock = HostLock::acquire(host);
    sync_end_and_error_unlocked(file, host);
}

#[inline]
unsafe fn update_status_bit_locked(file: *mut AppleFile, core: *const StreamCore, bit: i16, set: bool) {
    let mut mirrored = (*core).mirrored_status.load(Ordering::Relaxed);
    if set {
        (*file).flags |= bit;
        mirrored |= bit;
    } else {
        (*file).flags &= !bit;
        mirrored &= !bit;
    }
    (*core).mirrored_status.store(mirrored, Ordering::Relaxed);
}

#[inline]
unsafe fn clear_flags_core(file: *mut AppleFile, core: *const StreamCore, clear_error: bool) {
    let mask = if clear_error {
        APPLE_SEOF | APPLE_SERR
    } else {
        APPLE_SEOF
    };
    (*file).flags &= !mask;
    (*file).read_space = 0;
    (*file).write_space = 0;
    let remaining = (*core).mirrored_status.load(Ordering::Relaxed) & !mask;
    (*core).mirrored_status.store(remaining, Ordering::Relaxed);
}

/// Clears the EOF flag (and optionally the error flag) after a seek, rewind, or `ungetc`.
#[inline]
pub unsafe fn clear_flags(file: *mut AppleFile, clear_error: bool) {
    if let Some((host, core)) = host_and_core(file) {
        let _lock = HostLock::acquire(host);
        clear_flags_core(file, core, clear_error);
    } else if !file.is_null() {
        let mask = if clear_error {
            APPLE_SEOF | APPLE_SERR
        } else {
            APPLE_SEOF
        };
        (*file).flags &= !mask;
        (*file).read_space = 0;
        (*file).write_space = 0;
    }
}

/// Updates buffering mode bits in `_flags` while keeping `_r`, `_w`, and `_lbfsize` at 0.
pub unsafe fn note_buffering(file: *mut AppleFile, mode: i32) {
    if let Some((host, _)) = host_and_core(file) {
        let _lock = HostLock::acquire(host);
        note_buffering_locked(file, mode);
    } else if !file.is_null() {
        note_buffering_locked(file, mode);
    }
}

#[inline]
unsafe fn note_buffering_locked(file: *mut AppleFile, mode: i32) {
    (*file).flags &= !(APPLE_SNBF | APPLE_SLBF);
    match mode {
        libc::_IONBF => (*file).flags |= APPLE_SNBF,
        libc::_IOLBF => (*file).flags |= APPLE_SLBF,
        _ => {}
    }
    (*file).read_space = 0;
    (*file).write_space = 0;
    (*file).line_buffer_size = 0;
}

/// Closes an `AppleFile` safely: closes the underlying host stream once and frees only original heap objects.
pub unsafe fn close_stream(file: *mut AppleFile) -> i32 {
    if file.is_null() {
        set_host_errno(libc::EFAULT);
        return libc::EOF;
    }
    let core = (*file).cookie;
    let host = if !core.is_null() && (*core).magic == STREAM_CORE_MAGIC {
        (*core).host.swap(std::ptr::null_mut(), Ordering::AcqRel)
    } else {
        std::ptr::null_mut()
    };
    let should_free = (*file).origin == file;
    (*file).flags = 0;
    (*file).file_number = -1;
    (*file).read_space = 0;
    (*file).write_space = 0;
    (*file).cookie = std::ptr::null_mut();
    (*file).origin = std::ptr::null_mut();
    if should_free {
        heap::free(file.cast());
    }
    if host.is_null() {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    }
    libc::fclose(host)
}

/// Reopens `file` onto `path` (or changes its mode when `path` is null), preserving its `AppleFile` address.
pub unsafe fn reopen(path: *const c_char, mode: *const c_char, file: *mut AppleFile) -> *mut AppleFile {
    if file.is_null() || mode.is_null() {
        set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    let core = (*file).cookie;
    let old_host = if !core.is_null() && (*core).magic == STREAM_CORE_MAGIC {
        (*core).host.swap(std::ptr::null_mut(), Ordering::AcqRel)
    } else {
        std::ptr::null_mut()
    };
    let mapped = (!path.is_null()).then(|| host_path_c(path));
    let path_pointer = mapped.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
    let new_host = if !old_host.is_null() {
        libc::freopen(path_pointer, mode, old_host)
    } else if !path_pointer.is_null() {
        libc::fopen(path_pointer, mode)
    } else {
        set_host_errno(libc::EBADF);
        return std::ptr::null_mut();
    };
    if new_host.is_null() {
        (*file).flags = 0;
        (*file).file_number = -1;
        (*file).read_space = 0;
        (*file).write_space = 0;
        return std::ptr::null_mut();
    }
    if *mode as u8 == b'a' {
        libc::fseeko(new_host, 0, libc::SEEK_END);
    }
    if !core.is_null() && (*core).magic == STREAM_CORE_MAGIC {
        (*core).mirrored_status.store(0, Ordering::Relaxed);
        (*core).host.store(new_host, Ordering::Release);
    } else {
        (*file).cookie = make_core(new_host);
    }
    let descriptor = libc::fileno(new_host);
    (*file).file_number = if descriptor < 0 {
        -1
    } else {
        descriptor.min(i16::MAX as i32) as i16
    };
    (*file).flags = flags_from_mode(mode);
    (*file).read_space = 0;
    (*file).write_space = 0;
    (*file).line_buffer_size = 0;
    file
}

// ----- Core stdio entry points -----

pub unsafe extern "C" fn ios_fflush(file: *mut AppleFile) -> i32 {
    if file.is_null() {
        return libc::fflush(std::ptr::null_mut());
    }
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let result = fflush_unlocked(host);
    if result != 0 {
        sync_end_and_error_core(file, core, host);
    }
    result
}

pub unsafe extern "C" fn ios_fread(
    destination: *mut libc::c_void,
    size: usize,
    count: usize,
    file: *mut AppleFile,
) -> usize {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return 0;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let read = fread_unlocked(destination, size, count, host);
    if read < count {
        sync_end_and_error_core(file, core, host);
    }
    read
}

pub unsafe extern "C" fn ios_fwrite(
    source: *const libc::c_void,
    size: usize,
    count: usize,
    file: *mut AppleFile,
) -> usize {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return 0;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let written = fwrite_unlocked(source, size, count, host);
    if written < count {
        sync_end_and_error_core(file, core, host);
    }
    written
}

pub unsafe extern "C" fn ios_fgets(buffer: *mut c_char, size: i32, file: *mut AppleFile) -> *mut c_char {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return std::ptr::null_mut();
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let result = fgets_unlocked(buffer, size, host);
    if result.is_null() {
        sync_end_and_error_core(file, core, host);
    }
    result
}

pub unsafe extern "C" fn ios_fputs(text: *const c_char, file: *mut AppleFile) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let result = fputs_unlocked(text, host);
    if result == libc::EOF {
        sync_end_and_error_core(file, core, host);
    }
    result
}

pub unsafe extern "C" fn ios_fseek(file: *mut AppleFile, offset: libc::c_long, whence: i32) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return -1;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let result = libc::fseek(host, offset, whence);
    if result == 0 {
        clear_flags_core(file, core, false);
    }
    result
}

pub unsafe extern "C" fn ios_ftell(file: *mut AppleFile) -> libc::c_long {
    let Some((host, _)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return -1;
    };
    libc::ftell(host)
}

pub unsafe extern "C" fn ios_fgetc(file: *mut AppleFile) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    (*file).read_space = 0;
    let byte = fgetc_unlocked(host);
    if byte == libc::EOF {
        sync_end_and_error_core(file, core, host);
    }
    byte
}

pub unsafe extern "C" fn ios_fputc(character: i32, file: *mut AppleFile) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    (*file).write_space = 0;
    let written = fputc_unlocked(character, host);
    if written == libc::EOF {
        sync_end_and_error_core(file, core, host);
    }
    written
}

pub unsafe extern "C" fn ios_clearerr(file: *mut AppleFile) {
    if let Some((host, core)) = host_and_core(file) {
        let _lock = HostLock::acquire(host);
        clearerr_unlocked(host);
        clear_flags_core(file, core, true);
    } else if !file.is_null() {
        (*file).flags &= !(APPLE_SEOF | APPLE_SERR);
        (*file).read_space = 0;
        (*file).write_space = 0;
    }
}

pub unsafe extern "C" fn ios_feof(file: *mut AppleFile) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        return if !file.is_null() && (*file).flags & APPLE_SEOF != 0 {
            1
        } else {
            0
        };
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let ended = feof_unlocked(host);
    update_status_bit_locked(file, core, APPLE_SEOF, ended != 0);
    ended
}

pub unsafe extern "C" fn ios_ferror(file: *mut AppleFile) -> i32 {
    let Some((host, core)) = host_and_core(file) else {
        return if !file.is_null() && (*file).flags & APPLE_SERR != 0 {
            1
        } else {
            0
        };
    };
    let _lock = HostLock::acquire(host);
    reconcile_guest_flags_locked(file, core, host);
    let failed = ferror_unlocked(host);
    update_status_bit_locked(file, core, APPLE_SERR, failed != 0);
    failed
}

pub unsafe extern "C" fn ios_fileno(file: *mut AppleFile) -> i32 {
    let Some((host, _)) = host_and_core(file) else {
        set_host_errno(libc::EBADF);
        return -1;
    };
    let _lock = HostLock::acquire(host);
    fileno_unlocked(host)
}

#[cfg(feature = "own_tests")]
#[own_test]
fn apple_file_struct_copy_and_double_close() {
    let host = unsafe { libc::tmpfile() };
    assert!(!host.is_null(), "tmpfile should succeed");
    let original = unsafe { wrap_host(host, APPLE_SRW) };
    assert!(!original.is_null());
    // Mirror ScummVM's `*stdout = *newfp;` copy into a second 152-byte `AppleFile` slot.
    let mut copied: AppleFile = unsafe { std::mem::zeroed() };
    unsafe { std::ptr::copy_nonoverlapping(original, &mut copied, 1) };
    assert_eq!(copied.file_number, unsafe { (*original).file_number });
    assert_eq!(copied.read_space, 0);
    assert_eq!(copied.write_space, 0);
    let payload = b"hello apple file";
    let written = unsafe { ios_fwrite(payload.as_ptr().cast(), 1, payload.len(), &mut copied) };
    assert_eq!(written, payload.len());
    assert_eq!(unsafe { ios_fseek(original, 0, libc::SEEK_SET) }, 0);
    let mut read_back = [0u8; 32];
    let count = unsafe { ios_fread(read_back.as_mut_ptr().cast(), 1, payload.len(), original) };
    assert_eq!(&read_back[..count], payload);
    assert_eq!(unsafe { close_stream(&mut copied) }, 0);
    // Closing the original after its copy closed the shared stream must not double-free or crash.
    assert_eq!(unsafe { close_stream(original) }, libc::EOF);
}
