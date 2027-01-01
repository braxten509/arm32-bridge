//! Calls on paths and file descriptors beyond the basic ones: create, check, read and time.
//!
//! Used by `super::register`. Uses `crate::apple_system::{io, threads, libc}`,
//! `crate::apple::services::paths`, `crate::loader::symbols`, the offline socket table, host `libc`.
//!
//! Main parts, in order: Apple's flag numbers, `register`, `creat` and `open_dprotected_np`,
//! `faccessat`, `pread` and its kin, `lockf`, `readv` and `writev`, `utime`, and `dup2`.

use gamebridge_offline::socket_http;

use super::background_transfers::finish_before_close;
use crate::apple::services::paths;
use crate::apple_system::io::{self, APPLE_OPEN_CREATE, APPLE_OPEN_TRUNCATE, APPLE_OPEN_WRITE_ONLY};
use crate::apple_system::set_host_errno;
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;

const APPLE_AT_EACCESS: i32 = 0x10;
const APPLE_AT_SYMLINK_NOFOLLOW: i32 = 0x20;
/// The permission bits a new file can be given.
const PERMISSION_BITS: u32 = 0o7777;
/// Darwin refuses a `readv` or `writev` of no pieces, or of more than this.
const MOST_PIECES: i32 = 1024;

crate::apple_system::libc::variadic!(ios_open_dprotected, 4, ios_open_dprotected_impl);

pub(super) fn register(registry: &mut Registry) {
    registry.function("creat", ios_creat as usize);
    registry.function("open_dprotected_np", ios_open_dprotected as usize);
    registry.function("faccessat", ios_faccessat as usize);
    registry.function("pread", ios_pread as usize);
    registry.function("pwrite", ios_pwrite as usize);
    registry.function("preadv", ios_preadv as usize);
    registry.function("pwritev", ios_pwritev as usize);
    registry.function("lockf", ios_lockf as usize);
    registry.function("fdatasync", ios_fdatasync as usize);
    registry.function("sync", libc::sync as usize);
    registry.function("readv", ios_readv as usize);
    registry.function("writev", ios_writev as usize);
    registry.function("utime", ios_utime as usize);
    registry.function("dup2", ios_dup2 as usize);
}

unsafe extern "C" fn ios_creat(path: *const libc::c_char, mode: u32) -> i32 {
    // Apple's mode_t is 16 bits: the register's upper bits mean nothing.
    let mode = u64::from(mode & PERMISSION_BITS);
    let flags = APPLE_OPEN_WRITE_ONLY | APPLE_OPEN_CREATE | APPLE_OPEN_TRUNCATE;
    io::open_in_directory(libc::AT_FDCWD, path, flags, &mode)
}

/// `open` with a data protection class. There is no file encryption by class here, so the class
/// changes nothing; reading a file's still-encrypted bytes is refused.
#[no_mangle]
unsafe extern "C" fn ios_open_dprotected_impl(
    path: *const libc::c_char,
    flags: i32,
    _protection_class: i32,
    protection_flags: i32,
    arguments: *const u64,
) -> i32 {
    if protection_flags != 0 {
        set_host_errno(libc::EPERM);
        return -1;
    }
    io::open_in_directory(libc::AT_FDCWD, path, flags, arguments)
}

unsafe extern "C" fn ios_faccessat(directory: i32, path: *const libc::c_char, mode: i32, flags: i32) -> i32 {
    if flags & !(APPLE_AT_EACCESS | APPLE_AT_SYMLINK_NOFOLLOW) != 0 {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    if path.is_null() {
        set_host_errno(libc::EFAULT);
        return -1;
    }
    let directory = io::host_directory(directory);
    let path = paths::host_read_path_c(path);
    if flags & APPLE_AT_SYMLINK_NOFOLLOW != 0 {
        let mut status: libc::stat = std::mem::zeroed();
        if libc::fstatat(directory, path.as_ptr(), &mut status, libc::AT_SYMLINK_NOFOLLOW) != 0 {
            return -1;
        }
        // A link of the app's own allows its owner everything.
        if status.st_mode & libc::S_IFMT == libc::S_IFLNK {
            return 0;
        }
    }
    // AT_EACCESS changes nothing: the real and effective user are the same. (Android's own
    // faccessat takes no flags at all.)
    libc::faccessat(directory, path.as_ptr(), mode, 0)
}

pub(crate) extern "C" fn ios_pread(descriptor: i32, buffer: *mut libc::c_void, count: usize, offset: i64) -> isize {
    blocking(|| unsafe { libc::pread(descriptor, buffer, count, offset as libc::off_t) })
}

extern "C" fn ios_pwrite(descriptor: i32, buffer: *const libc::c_void, count: usize, offset: i64) -> isize {
    blocking(|| unsafe { libc::pwrite(descriptor, buffer, count, offset as libc::off_t) })
}

extern "C" fn ios_preadv(descriptor: i32, pieces: *const libc::iovec, count: i32, offset: i64) -> isize {
    if count <= 0 || count > MOST_PIECES {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    blocking(|| unsafe { libc::preadv(descriptor, pieces, count, offset as libc::off_t) })
}

extern "C" fn ios_pwritev(descriptor: i32, pieces: *const libc::iovec, count: i32, offset: i64) -> isize {
    if count <= 0 || count > MOST_PIECES {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    blocking(|| unsafe { libc::pwritev(descriptor, pieces, count, offset as libc::off_t) })
}

/// `lockf`: its four commands have the same numbers on both.
extern "C" fn ios_lockf(descriptor: i32, command: i32, length: i64) -> i32 {
    blocking(|| unsafe { libc::lockf(descriptor, command, length as libc::off_t) })
}

extern "C" fn ios_fdatasync(descriptor: i32) -> i32 {
    blocking(|| unsafe { libc::fdatasync(descriptor) })
}

extern "C" fn ios_readv(descriptor: i32, pieces: *const libc::iovec, count: i32) -> isize {
    if count <= 0 || count > MOST_PIECES {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    blocking(|| unsafe { libc::readv(descriptor, pieces, count) })
}

extern "C" fn ios_writev(descriptor: i32, pieces: *const libc::iovec, count: i32) -> isize {
    if count <= 0 || count > MOST_PIECES {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    blocking(|| unsafe { libc::writev(descriptor, pieces, count) })
}

/// `struct utimbuf` (two 64-bit times) is the same on both; null means now.
unsafe extern "C" fn ios_utime(path: *const libc::c_char, times: *const libc::utimbuf) -> i32 {
    if path.is_null() {
        set_host_errno(libc::EFAULT);
        return -1;
    }
    let path = paths::host_path_c(path);
    libc::utime(path.as_ptr(), times)
}

pub(crate) extern "C" fn ios_dup2(from: i32, to: i32) -> i32 {
    if from != to {
        finish_before_close(to);
    }
    let result = crate::apple_system::kernel_queue::duplicate_to(from, to);
    if result >= 0 {
        // The copy of an offline socket is one too, and whatever `to` was is closed.
        socket_http::duplicate_offline_socket(from, result);
    }
    result
}
