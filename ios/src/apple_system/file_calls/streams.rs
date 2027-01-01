//! `FILE *` calls: closing, single characters, stream locks, 64-bit positions and temporary files.
//!
//! Used by `super::register`. Every `FILE *` is an Apple-shaped 152-byte `AppleFile` backed by a
//! host stream. Uses `crate::apple::core_data::foundation` (the app's `tmp` folder),
//! `crate::apple_system::libc::apple_files`, `crate::loader::symbols`, and host `libc`.
//!
//! Apple's `putc_unlocked` is inline code that decrements `_w` and calls `__swbuf` when there is
//! no room; `getc_unlocked` decrements `_r` and calls `__srget`. Because `AppleFile` keeps `_r`,
//! `_w`, and `_lbfsize` at 0, inline macros always reach `__srget` and `__swbuf` on both PC and phone.
//!
//! Main parts, in order: host declarations, `register`, `fclose`, locks, 64-bit seeks, `__swbuf`,
//! `__srget`, `__srefill`, and `tmpfile`.

use std::ffi::CString;

use crate::apple::core_data::foundation;
use crate::apple_system::libc::apple_files::{self, AppleFile, APPLE_SRW};
use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

/// Unfinished name of a temporary file; `mkstemp` fills in the X's.
const TEMPORARY_NAME: &str = "tmp.XXXXXX";

extern "C" {
    fn flockfile(file: *mut libc::FILE);
    fn funlockfile(file: *mut libc::FILE);
    fn fgetc_unlocked(file: *mut libc::FILE) -> i32;
    // off_t is 64 bits on every ARM64 system.
    fn fseeko(file: *mut libc::FILE, offset: i64, whence: i32) -> i32;
    fn ftello(file: *mut libc::FILE) -> i64;
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("fclose", ios_fclose as usize);
    registry.function("fgetc", apple_files::ios_fgetc as usize);
    registry.function("flockfile", ios_flockfile as usize);
    registry.function("funlockfile", ios_funlockfile as usize);
    registry.function("fseeko", ios_fseeko as usize);
    registry.function("ftello", ios_ftello as usize);
    registry.function("__swbuf", ios_swbuf as usize);
    registry.function("__srget", ios_srget as usize);
    registry.function("__srefill", ios_srefill as usize);
    registry.function("tmpfile", ios_tmpfile as usize);
}

/// Closes a stream; no stream at all is an error the game may ignore, as Apple has it.
unsafe extern "C" fn ios_fclose(file: *mut AppleFile) -> i32 {
    apple_files::close_stream(file)
}

unsafe extern "C" fn ios_flockfile(file: *mut AppleFile) {
    if let Some(host) = apple_files::host_stream(file) {
        flockfile(host);
    }
}

unsafe extern "C" fn ios_funlockfile(file: *mut AppleFile) {
    if let Some(host) = apple_files::host_stream(file) {
        funlockfile(host);
    }
}

unsafe extern "C" fn ios_fseeko(file: *mut AppleFile, offset: i64, whence: i32) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return -1;
    };
    let _lock = apple_files::HostLock::acquire(host);
    apple_files::reconcile_guest_flags_unlocked(file, host);
    let result = fseeko(host, offset, whence);
    if result == 0 {
        apple_files::clear_flags(file, false);
    }
    result
}

unsafe extern "C" fn ios_ftello(file: *mut AppleFile) -> i64 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return -1;
    };
    ftello(host)
}

/// Writes the character the game's inline `putc` had no room for.
unsafe extern "C" fn ios_swbuf(character: i32, file: *mut AppleFile) -> i32 {
    apple_files::ios_fputc(character, file)
}

/// Fills the buffer the game's inline `getc` found empty, and takes the first character.
unsafe extern "C" fn ios_srget(file: *mut AppleFile) -> i32 {
    apple_files::ios_fgetc(file)
}

/// Refills a BSD stream buffer by reading one byte and pushing it back, reporting 0 or `EOF`.
unsafe extern "C" fn ios_srefill(file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = apple_files::HostLock::acquire(host);
    apple_files::reconcile_guest_flags_unlocked(file, host);
    let byte = fgetc_unlocked(host);
    if byte == libc::EOF {
        apple_files::sync_end_and_error_unlocked(file, host);
        return libc::EOF;
    }
    libc::ungetc(byte, host);
    0
}

/// `tmpfile`: a file in the app's `tmp` folder that has no name from the start, so it goes when
/// closed. (The host's own looks in folders an Android app can't write.)
extern "C" fn ios_tmpfile() -> *mut AppleFile {
    let template = format!("{}/tmp/{TEMPORARY_NAME}", foundation::home());
    let Ok(template) = CString::new(template) else {
        set_host_errno(libc::ENOENT);
        return std::ptr::null_mut();
    };
    let mut template = template.into_bytes_with_nul();
    let descriptor = unsafe { libc::mkstemp(template.as_mut_ptr().cast()) };
    if descriptor < 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        libc::unlink(template.as_ptr().cast());
        let file = libc::fdopen(descriptor, c"w+".as_ptr());
        if file.is_null() {
            libc::close(descriptor);
            return std::ptr::null_mut();
        }
        apple_files::wrap_host(file, APPLE_SRW)
    }
}
