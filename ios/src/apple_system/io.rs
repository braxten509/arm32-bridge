//! Apple file, memory-map, and error-number calls.
//!
//! Used by `super::register`, `super::libc`, `super::extra`, `super::net`, `crate::loader::cxx`,
//! `crate::fw`, and `crate::iphone_32bit`. Uses `arm32_bridge::engine::apple_error_numbers`, `super::near`
//! and `super::threads`, `crate::loader::{output, symbols}`, and `crate::apple::services::paths`.
//!
//! Main parts, in order: `STDOUT_CELL`/`CellAddr`, Darwin errno translation, `open`/`openat`/`fcntl`,
//! `stat` and directory readers, path and `mmap` wrappers, and `register`. What the device and the
//! system say about themselves (`sysctl` and friends) is in `super::system_information`.

use super::memory_maps::{ios_mmap, ios_mprotect, ios_munmap};
use crate::loader::output;
use crate::loader::symbols::{leak, Registry};
use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;

pub static STDOUT_CELL: CellAddr = CellAddr::new();
pub static STDIN_CELL: CellAddr = CellAddr::new();
pub static STDERR_CELL: CellAddr = CellAddr::new();

/// A fixed spot holding a pointer, filled at start-up.
pub struct CellAddr(std::sync::atomic::AtomicUsize);

impl Default for CellAddr {
    fn default() -> Self {
        Self::new()
    }
}

impl CellAddr {
    pub const fn new() -> Self {
        CellAddr(std::sync::atomic::AtomicUsize::new(0))
    }
    pub fn as_pointer(&self) -> *const usize {
        self.0.load(std::sync::atomic::Ordering::Relaxed) as *const usize
    }
}

// ----- errno -----

pub fn apple_errno(linux: i32) -> i32 {
    arm32_bridge::engine::apple_error_numbers::darwin_errno(linux)
}

thread_local! {
    static APPLE_ERRNO: Cell<i32> = const { Cell::new(0) };
}

/// Apple's errno cell. A host call that failed since the last look left a
/// non-zero host errno: translate it into the cell and clear the host value,
/// so values the game writes into the cell itself stay until the next error.
pub(crate) extern "C" fn error_location() -> *mut i32 {
    unsafe {
        let host = super::host_errno();
        let value = *host;
        APPLE_ERRNO.with(|cell| {
            if value != 0 {
                cell.set(apple_errno(value));
                *host = 0;
            }
            cell.as_ptr()
        })
    }
}

/// Sets Apple's errno to an Apple number that has no Linux twin (ENOATTR).
pub(crate) fn set_apple_errno(apple: i32) {
    unsafe { *super::host_errno() = 0 };
    APPLE_ERRNO.with(|cell| cell.set(apple));
}

/// The Linux number for an Apple errno (for the system's messages).
pub(crate) fn linux_errno(apple: i32) -> Option<i32> {
    arm32_bridge::engine::apple_error_numbers::linux_errno_from_darwin(apple)
}

// ----- open / fcntl -----

const APPLE_OPEN_NONBLOCK: i32 = 0x4;
const APPLE_OPEN_APPEND: i32 = 0x8;
pub(super) const APPLE_OPEN_WRITE_ONLY: i32 = 0x1;
pub(super) const APPLE_OPEN_CREATE: i32 = 0x200;
pub(super) const APPLE_OPEN_TRUNCATE: i32 = 0x400;
const APPLE_OPEN_EXCLUSIVE: i32 = 0x800;
const APPLE_OPEN_SHARED_LOCK: i32 = 0x10;
const APPLE_OPEN_EXCLUSIVE_LOCK: i32 = 0x20;
const APPLE_OPEN_SYNC: i32 = 0x80;
const APPLE_OPEN_DATA_SYNC: i32 = 0x40_0000;
const APPLE_OPEN_ACCESS_MASK: i32 = 0x3;
/// `FSIOC_SYNC_VOLUME` (`_IOW('h', 25, uint32_t)`): flushes a filesystem volume to disk.
const APPLE_FSIOC_SYNC_VOLUME: u64 = 0x8004_6819;
/// `FSOPT_NOFOLLOW` option bit for `fsctl`.
const APPLE_FSOPT_NOFOLLOW: u32 = 0x1;
/// How long a thread waiting for a locked file rests between tries.
const FILE_LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(5);
/// `AT_FDCWD`: the directory number that means the current directory.
pub(super) const APPLE_CURRENT_DIRECTORY: i32 = -2;

/// Apple's open flags whose only difference on Linux is their number.
const APPLE_OPEN_RENUMBERED: [(i32, i32); 6] = [
    (APPLE_OPEN_SYNC, libc::O_SYNC),
    (0x100, libc::O_NOFOLLOW),
    (0x2_0000, libc::O_NOCTTY),
    (0x10_0000, libc::O_DIRECTORY),
    (APPLE_OPEN_DATA_SYNC, libc::O_DSYNC),
    (0x100_0000, libc::O_CLOEXEC),
];

pub fn open_flags(apple: i32) -> i32 {
    let mut flags = apple & 3;
    if apple & APPLE_OPEN_NONBLOCK != 0 {
        flags |= libc::O_NONBLOCK;
    }
    if apple & APPLE_OPEN_APPEND != 0 {
        flags |= libc::O_APPEND;
    }
    if apple & APPLE_OPEN_CREATE != 0 {
        flags |= libc::O_CREAT;
    }
    if apple & APPLE_OPEN_TRUNCATE != 0 {
        flags |= libc::O_TRUNC;
    }
    if apple & APPLE_OPEN_EXCLUSIVE != 0 {
        flags |= libc::O_EXCL;
    }
    for (apple_flag, host_flag) in APPLE_OPEN_RENUMBERED {
        if apple & apple_flag != 0 {
            flags |= host_flag;
        }
    }
    flags
}

fn apple_status_flags(linux: i32) -> i32 {
    let mut flags = linux & 3;
    if linux & libc::O_NONBLOCK != 0 {
        flags |= APPLE_OPEN_NONBLOCK;
    }
    if linux & libc::O_APPEND != 0 {
        flags |= APPLE_OPEN_APPEND;
    }
    // Linux's O_SYNC holds the O_DSYNC bit too, so it is looked for first.
    if linux & libc::O_SYNC == libc::O_SYNC {
        flags |= APPLE_OPEN_SYNC;
    } else if linux & libc::O_DSYNC != 0 {
        flags |= APPLE_OPEN_DATA_SYNC;
    }
    flags
}

super::libc::variadic!(ios_open, 2, ios_open_impl);
super::libc::variadic!(ios_openat, 3, ios_openat_impl);
super::libc::variadic!(ios_fcntl, 2, ios_fcntl_impl);

#[no_mangle]
pub(crate) unsafe extern "C" fn ios_open_impl(path: *const libc::c_char, flags: i32, va: *const u64) -> i32 {
    open_in_directory(libc::AT_FDCWD, path, flags, va)
}

#[no_mangle]
unsafe extern "C" fn ios_openat_impl(
    directory: i32,
    path: *const libc::c_char,
    flags: i32,
    arguments: *const u64,
) -> i32 {
    open_in_directory(host_directory(directory), path, flags, arguments)
}

/// The host's number for the directory an Apple `...at` call starts from.
pub(in crate::apple_system) fn host_directory(apple: i32) -> i32 {
    if apple == APPLE_CURRENT_DIRECTORY {
        libc::AT_FDCWD
    } else {
        // Linux's own "current directory" number is just a bad descriptor to Apple.
        apple.max(-1)
    }
}

/// `open` and `openat`: a relative `path` starts from `directory` (a host number).
/// `arguments` holds the mode, read only when the file may be created.
pub(super) unsafe fn open_in_directory(
    directory: i32,
    path: *const libc::c_char,
    flags: i32,
    arguments: *const u64,
) -> i32 {
    if path.is_null() {
        *super::host_errno() = libc::EFAULT;
        return -1;
    }
    if flags & APPLE_OPEN_ACCESS_MASK == APPLE_OPEN_ACCESS_MASK {
        *super::host_errno() = libc::EINVAL;
        return -1;
    }
    let mode = if flags & APPLE_OPEN_CREATE != 0 {
        *arguments as u32
    } else {
        0
    };
    let read_only =
        (flags & (APPLE_OPEN_ACCESS_MASK | APPLE_OPEN_CREATE | APPLE_OPEN_TRUNCATE | APPLE_OPEN_APPEND)) == 0;
    let (directory, path) = if read_only {
        host_read_place(directory, path)
    } else {
        host_place(directory, path)
    };
    let locking = flags & (APPLE_OPEN_SHARED_LOCK | APPLE_OPEN_EXCLUSIVE_LOCK) != 0;
    let mut host_flags = open_flags(flags);
    if locking {
        // Emptied only once the lock is ours: another holder may be using the file.
        host_flags &= !libc::O_TRUNC;
    }
    let descriptor = super::threads::blocking(|| libc::openat(directory, path.as_ptr(), host_flags, mode));
    if descriptor < 0 || !locking {
        return descriptor;
    }
    // Apple can lock the file as it opens it; Linux takes a second call.
    let ready =
        lock_opened(descriptor, flags) && (flags & APPLE_OPEN_TRUNCATE == 0 || libc::ftruncate(descriptor, 0) == 0);
    if !ready {
        let error = *super::host_errno();
        libc::close(descriptor);
        super::threads::cancel_point();
        *super::host_errno() = error;
        return -1;
    }
    descriptor
}

/// The host directory number and path for `openat`. A path below a directory number is looked up
/// by its full name, as our replaced files are.
pub(in crate::apple_system) unsafe fn host_place(directory: i32, path: *const libc::c_char) -> (i32, CString) {
    resolve_host_place(directory, path, crate::apple::services::paths::host_path_c)
}

pub(in crate::apple_system) unsafe fn host_read_place(directory: i32, path: *const libc::c_char) -> (i32, CString) {
    resolve_host_place(directory, path, crate::apple::services::paths::host_read_path_c)
}

unsafe fn resolve_host_place(
    directory: i32,
    path: *const libc::c_char,
    map_path: unsafe fn(*const libc::c_char) -> CString,
) -> (i32, CString) {
    let name = CStr::from_ptr(path);
    if directory != libc::AT_FDCWD && !name.to_bytes().starts_with(b"/") {
        if let Ok(folder) = std::fs::read_link(format!("/proc/self/fd/{directory}")) {
            let full = [folder.as_os_str().as_bytes(), b"/", name.to_bytes()].concat();
            let full = CString::new(full).unwrap_or_default();
            let replaced = map_path(full.as_ptr());
            if replaced != full {
                return (libc::AT_FDCWD, replaced);
            }
        }
        return (directory, name.to_owned());
    }
    (directory, map_path(path))
}

/// Locks a just opened file as `flags` ask. False with the host error set when it can't be, or
/// when the thread is cancelled while it waits (the caller closes the file first).
unsafe fn lock_opened(descriptor: i32, flags: i32) -> bool {
    let lock = if flags & APPLE_OPEN_EXCLUSIVE_LOCK != 0 {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    loop {
        if libc::flock(descriptor, lock | libc::LOCK_NB) == 0 {
            return true;
        }
        if *super::host_errno() != libc::EWOULDBLOCK || flags & APPLE_OPEN_NONBLOCK != 0 {
            return false;
        }
        if super::threads::cancel_waiting() {
            *super::host_errno() = libc::EINTR;
            return false;
        }
        std::thread::sleep(FILE_LOCK_RETRY);
    }
}

#[no_mangle]
pub(crate) unsafe extern "C" fn ios_fcntl_impl(descriptor: i32, command: i32, arguments: *const u64) -> i32 {
    let argument = *arguments;
    match command {
        libc::F_GETFD | libc::F_SETFD => libc::fcntl(descriptor, command, argument as i32),
        libc::F_DUPFD => {
            super::kernel_queue::duplicate(descriptor, || libc::fcntl(descriptor, command, argument as i32))
        }
        // Darwin F_DUPFD_CLOEXEC.
        67 => super::kernel_queue::duplicate(descriptor, || {
            libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, argument as i32)
        }),
        libc::F_GETFL => {
            let flags = libc::fcntl(descriptor, libc::F_GETFL);
            if flags < 0 {
                flags
            } else {
                apple_status_flags(flags)
            }
        }
        libc::F_SETFL => libc::fcntl(descriptor, libc::F_SETFL, open_flags(argument as i32 & !3)),
        _ => super::file_control::control(descriptor, command, argument as usize).unwrap_or_else(|| {
            crate::log!("fcntl command {command} not translated, refusing");
            *super::host_errno() = libc::EINVAL;
            -1
        }),
    }
}

// ----- stat -----

/// The size of Apple's `struct stat`.
pub(super) const APPLE_STAT_BYTES: usize = 144;

pub(super) unsafe fn apple_stat(host: &libc::stat, out: *mut u8) {
    std::ptr::write_bytes(out, 0, APPLE_STAT_BYTES);
    *(out as *mut i32) = host.st_dev as i32;
    *(out.add(4) as *mut u16) = host.st_mode as u16;
    *(out.add(6) as *mut u16) = host.st_nlink as u16;
    *(out.add(8) as *mut u64) = host.st_ino;
    *(out.add(16) as *mut u32) = super::user_accounts::apple_user_id(host.st_uid);
    *(out.add(20) as *mut u32) = super::user_accounts::apple_group_id(host.st_gid);
    *(out.add(24) as *mut i32) = host.st_rdev as i32;
    let times = [
        (host.st_atime, host.st_atime_nsec),
        (host.st_mtime, host.st_mtime_nsec),
        (host.st_ctime, host.st_ctime_nsec),
        (host.st_ctime, host.st_ctime_nsec),
    ];
    for (index, (seconds, nanos)) in times.iter().enumerate() {
        *(out.add(32 + index * 16) as *mut i64) = *seconds;
        *(out.add(40 + index * 16) as *mut i64) = *nanos;
    }
    *(out.add(96) as *mut i64) = host.st_size;
    *(out.add(104) as *mut i64) = host.st_blocks;
    *(out.add(112) as *mut i32) = host.st_blksize as i32;
}

pub(crate) extern "C" fn ios_stat(path: *const libc::c_char, out: *mut u8) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_read_path_c(path);
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::stat(path.as_ptr(), &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

pub(crate) extern "C" fn ios_lstat(path: *const libc::c_char, out: *mut u8) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_read_path_c(path);
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::lstat(path.as_ptr(), &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

pub(crate) extern "C" fn ios_fstat(fd: i32, out: *mut u8) -> i32 {
    unsafe {
        let mut host: libc::stat = std::mem::zeroed();
        let result = libc::fstat(fd, &mut host);
        if result == 0 {
            apple_stat(&host, out);
        }
        result
    }
}

// ----- directories (Apple dirent: ino 8, seekoff 8, reclen 2, namlen 2, type 1, name 1024) -----

thread_local! {
    static DIRENT: std::cell::RefCell<Box<[u8; 1048]>> = std::cell::RefCell::new(Box::new([0; 1048]));
}

extern "C" fn ios_opendir(path: *const libc::c_char) -> *mut libc::DIR {
    let path = unsafe { crate::apple::services::paths::host_read_path_c(path) };
    unsafe { libc::opendir(path.as_ptr()) }
}

pub(super) extern "C" fn ios_readdir(directory: *mut libc::DIR) -> *mut u8 {
    unsafe {
        let entry = libc::readdir(directory);
        if entry.is_null() {
            return std::ptr::null_mut();
        }
        let name = CStr::from_ptr((*entry).d_name.as_ptr()).to_bytes();
        DIRENT.with(|cell| {
            let mut buffer = cell.borrow_mut();
            buffer.fill(0);
            let out = buffer.as_mut_ptr();
            *(out as *mut u64) = (*entry).d_ino;
            *(out.add(16) as *mut u16) = 1048;
            *(out.add(18) as *mut u16) = name.len().min(1023) as u16;
            *out.add(20) = (*entry).d_type;
            std::ptr::copy_nonoverlapping(name.as_ptr(), out.add(21), name.len().min(1023));
            out
        })
    }
}

// ----- other path calls go through the app-folder mapping -----

macro_rules! path_call {
    ($name:ident, $host:ident $(, $arg:ident : $ty:ty)*) => {
        pub(crate) extern "C" fn $name(path: *const libc::c_char $(, $arg: $ty)*) -> i32 {
            unsafe {
                let path = crate::apple::services::paths::host_path_c(path);
                libc::$host(path.as_ptr() $(, $arg)*)
            }
        }
    };
}

pub(crate) extern "C" fn ios_access(path: *const libc::c_char, mode: i32) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_read_path_c(path);
        libc::access(path.as_ptr(), mode)
    }
}

path_call!(ios_chdir, chdir);
path_call!(ios_chmod, chmod, mode: libc::mode_t);
path_call!(ios_rmdir, rmdir);
path_call!(ios_unlink, unlink);
path_call!(ios_mkdir, mkdir, mode: libc::mode_t);

extern "C" fn ios_rename(from: *const libc::c_char, to: *const libc::c_char) -> i32 {
    unsafe {
        let from = crate::apple::services::paths::host_path_c(from);
        let to = crate::apple::services::paths::host_path_c(to);
        libc::rename(from.as_ptr(), to.as_ptr())
    }
}

/// Opens a mapped game path as a raw host `libc::FILE` (for `ios/cxxrt/`, which calls host stdio).
pub(crate) extern "C" fn host_fopen(path: *const libc::c_char, mode: *const libc::c_char) -> *mut libc::FILE {
    if path.is_null() || mode.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    unsafe {
        let path = if crate::apple::services::paths::mode_writes(mode) {
            crate::apple::services::paths::host_path_c(path)
        } else {
            crate::apple::services::paths::host_read_path_c(path)
        };
        let stream = libc::fopen(path.as_ptr(), mode);
        // Darwin starts at the end even when the append stream can read.
        if !stream.is_null() && *mode as u8 == b'a' {
            libc::fseeko(stream, 0, libc::SEEK_END);
        }
        stream
    }
}

pub(crate) extern "C" fn ios_fopen(
    path: *const libc::c_char,
    mode: *const libc::c_char,
) -> *mut super::libc::apple_files::AppleFile {
    let stream = host_fopen(path, mode);
    unsafe { super::libc::apple_files::wrap_host(stream, super::libc::apple_files::flags_from_mode(mode)) }
}

extern "C" fn ios_utimes(path: *const libc::c_char, times: *const libc::timeval) -> i32 {
    unsafe {
        let path = crate::apple::services::paths::host_path_c(path);
        libc::utimes(path.as_ptr(), times)
    }
}

extern "C" fn ios_mkstemp(template: *mut libc::c_char) -> i32 {
    unsafe { libc::mkstemp(template) }
}

/// Darwin `fsctl`: validates the path, supports volume sync, and returns `ENOTSUP` for APFS/HFS ioctls.
extern "C" fn ios_fsctl(path: *const libc::c_char, request: u64, _data: *mut libc::c_void, options: u32) -> i32 {
    if path.is_null() {
        unsafe { *super::host_errno() = libc::EFAULT };
        return -1;
    }
    let host_path = unsafe { crate::apple::services::paths::host_path_c(path) };
    let mut info = std::mem::MaybeUninit::<libc::stat>::zeroed();
    let stat_result = unsafe {
        if options & APPLE_FSOPT_NOFOLLOW != 0 {
            libc::lstat(host_path.as_ptr(), info.as_mut_ptr())
        } else {
            libc::stat(host_path.as_ptr(), info.as_mut_ptr())
        }
    };
    if stat_result != 0 {
        return -1;
    }
    if request == APPLE_FSIOC_SYNC_VOLUME {
        let descriptor = unsafe { libc::open(host_path.as_ptr(), libc::O_RDONLY) };
        if descriptor >= 0 {
            let sync_result = unsafe { libc::fsync(descriptor) };
            unsafe { libc::close(descriptor) };
            return if sync_result == 0 { 0 } else { -1 };
        }
        return -1;
    }
    unsafe { *super::host_errno() = libc::ENOTSUP };
    -1
}

/// Darwin `ffsctl`: descriptor variant of `fsctl`.
extern "C" fn ios_ffsctl(descriptor: i32, request: u64, _data: *mut libc::c_void, _options: u32) -> i32 {
    let mut info = std::mem::MaybeUninit::<libc::stat>::zeroed();
    if unsafe { libc::fstat(descriptor, info.as_mut_ptr()) } != 0 {
        return -1;
    }
    if request == APPLE_FSIOC_SYNC_VOLUME {
        return unsafe { libc::fsync(descriptor) };
    }
    unsafe { *super::host_errno() = libc::ENOTSUP };
    -1
}

pub(crate) extern "C" fn ios_close(descriptor: i32) -> i32 {
    super::file_calls::finish_before_close(descriptor);
    gamebridge_offline::socket_http::close_offline_socket(descriptor);
    super::kernel_queue::close(descriptor)
}

pub fn register(registry: &mut Registry) {
    // Duplicate fd 0 per registry (matching stdout/stderr) so repeated `register` calls do not trip
    // Android fdsan and a guest `fclose(stdin)` cannot invalidate a cached stream for later runs.
    let stdin = {
        let duplicate = unsafe { libc::dup(0) };
        if duplicate < 0 {
            0
        } else {
            let file = unsafe { libc::fdopen(duplicate, c"r".as_ptr()) };
            if file.is_null() {
                unsafe { libc::close(duplicate) };
                0
            } else {
                unsafe { super::libc::apple_files::make_standard(file, super::libc::apple_files::APPLE_SRD) as usize }
            }
        }
    };
    let stdout = unsafe {
        super::libc::apple_files::make_standard(
            output::game_file(1),
            super::libc::apple_files::APPLE_SWR | super::libc::apple_files::APPLE_SLBF,
        ) as usize
    };
    let stderr = unsafe {
        super::libc::apple_files::make_standard(
            output::game_file(2),
            super::libc::apple_files::APPLE_SWR | super::libc::apple_files::APPLE_SNBF,
        ) as usize
    };
    let stdout_cell = leak(stdout);
    STDOUT_CELL.0.store(stdout_cell, std::sync::atomic::Ordering::Relaxed);
    let stdin_cell = leak(stdin);
    STDIN_CELL.0.store(stdin_cell, std::sync::atomic::Ordering::Relaxed);
    let stderr_cell = leak(stderr);
    STDERR_CELL.0.store(stderr_cell, std::sync::atomic::Ordering::Relaxed);
    registry.data("__stdinp", stdin_cell);
    registry.data("__stdoutp", stdout_cell);
    registry.data("__stderrp", stderr_cell);
    registry.function("__error", error_location as usize);
    registry.function("open", ios_open as usize);
    registry.function("openat", ios_openat as usize);
    registry.function("fcntl", ios_fcntl as usize);
    registry.function("fsctl", ios_fsctl as usize);
    registry.function("ffsctl", ios_ffsctl as usize);
    registry.function("stat", ios_stat as usize);
    registry.function("lstat", ios_lstat as usize);
    registry.function("fstat", ios_fstat as usize);
    registry.function("opendir", ios_opendir as usize);
    // opendir with options (hide whiteouts, drop doubled names) that change nothing here: the
    // host lists each name once. The extra argument is left unread.
    registry.function("__opendir2", ios_opendir as usize);
    registry.function("readdir", ios_readdir as usize);
    registry.function("closedir", libc::closedir as usize);
    registry.function("access", ios_access as usize);
    registry.function("chdir", ios_chdir as usize);
    registry.function("chmod", ios_chmod as usize);
    registry.function("rmdir", ios_rmdir as usize);
    registry.function("unlink", ios_unlink as usize);
    registry.function("mkdir", ios_mkdir as usize);
    registry.function("rename", ios_rename as usize);
    registry.function("fopen", ios_fopen as usize);
    registry.function("utimes", ios_utimes as usize);
    registry.function("mkstemp", ios_mkstemp as usize);
    registry.function("mmap", ios_mmap as usize);
    registry.function("munmap", ios_munmap as usize);
    registry.function("mprotect", ios_mprotect as usize);
    registry.function("close", ios_close as usize);
    registry.function("lseek", libc::lseek as usize);
    registry.function("fflush", super::libc::apple_files::ios_fflush as usize);
    registry.function("fwrite", super::libc::apple_files::ios_fwrite as usize);
    registry.function("fread", super::libc::apple_files::ios_fread as usize);
    registry.function("fgets", super::libc::apple_files::ios_fgets as usize);
    registry.function("fseek", super::libc::apple_files::ios_fseek as usize);
    registry.function("ftell", super::libc::apple_files::ios_ftell as usize);
    registry.function("fputs", super::libc::apple_files::ios_fputs as usize);
    registry.function("gettimeofday", libc::gettimeofday as usize);
}
