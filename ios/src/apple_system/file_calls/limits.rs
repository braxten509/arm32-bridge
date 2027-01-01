//! What a file system allows and holds (`pathconf`, `statvfs`).
//!
//! Also Apple's file system calls that an iPhone app is not allowed or that no Android folder can answer.
//!
//! Used by `super::register`. Uses `crate::apple::services::paths`, `crate::apple_system::
//! set_host_errno`, `crate::loader::symbols` and the host's `libc`.
//!
//! Main parts, in order: Apple's `struct statvfs`, `register`, limits, space, and the refusals.

use libc::c_char;

use crate::apple::services::paths::host_path_c;
use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

/// Apple's `_PC_...` numbers (1..=27) and what an iPhone's APFS file system answers for them.
const LIMITS: [(i32, i64); 27] = [
    // _PC_LINK_MAX
    (1, 32_767),
    // _PC_MAX_CANON, _PC_MAX_INPUT
    (2, 1024),
    (3, 1024),
    // _PC_NAME_MAX, _PC_PATH_MAX, _PC_PIPE_BUF
    (4, 255),
    (5, 1024),
    (6, 512),
    // _PC_CHOWN_RESTRICTED, _PC_NO_TRUNC, _PC_VDISABLE, _PC_NAME_CHARS_MAX
    (7, 200_112),
    (8, 200_112),
    (9, 255),
    (10, 255),
    // _PC_CASE_SENSITIVE, _PC_CASE_PRESERVING
    (11, 1),
    (12, 1),
    // _PC_EXTENDED_SECURITY_NP, _PC_AUTH_OPAQUE_NP, _PC_2_SYMLINKS
    (13, 1),
    (14, 0),
    (15, 1),
    // _PC_ALLOC_SIZE_MIN, _PC_ASYNC_IO, _PC_FILESIZEBITS, _PC_PRIO_IO
    (16, 4096),
    (17, -1),
    (18, 64),
    (19, -1),
    // _PC_REC_INCR_XFER_SIZE, _PC_REC_MAX_XFER_SIZE, _PC_REC_MIN_XFER_SIZE, _PC_REC_XFER_ALIGN
    (20, 4096),
    (21, 16_777_216),
    (22, 4096),
    (23, 4096),
    // _PC_SYMLINK_MAX, _PC_SYNC_IO, _PC_XATTR_SIZE_BITS, _PC_MIN_HOLE_SIZE
    (24, 1024),
    (25, -1),
    (26, 32),
    (27, 4096),
];
/// Apple's `f_flag` bits, the same numbers as the host's.
const READ_ONLY: u64 = 1;
const NO_OTHER_USER: u64 = 2;

/// Apple's `struct statvfs`, whose counts of blocks are only 32 bits wide.
#[repr(C)]
struct AppleSpace {
    block_size: u64,
    fragment_size: u64,
    blocks: u32,
    free_blocks: u32,
    available_blocks: u32,
    files: u32,
    free_files: u32,
    available_files: u32,
    identifier: u64,
    flags: u64,
    longest_name: u64,
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "pathconf": limit_at, "fpathconf": limit_of_open, "statvfs": space_at, "fstatvfs": space_of_open,
        "getattrlist": not_supported, "fgetattrlist": not_supported, "setattrlist": not_supported,
        "fsetattrlist": not_supported, "getattrlistat": not_supported, "getattrlistbulk": not_supported,
        "getdirentries": not_supported, "getdirentriesattr": not_supported, "searchfs": not_supported,
        "exchangedata": not_supported, "getfsstat": not_allowed, "getmntinfo": no_list, "shm_open": not_allowed,
        "shm_unlink": not_allowed, "ptrace": trace,
    );
}

/// The errors apps are documented to handle by using the ordinary calls instead.
extern "C" fn not_supported() -> i32 {
    set_host_errno(libc::ENOTSUP);
    -1
}

extern "C" fn not_allowed() -> i32 {
    set_host_errno(libc::EPERM);
    -1
}

/// `getmntinfo` answers how many file systems there are: none are told.
extern "C" fn no_list() -> i32 {
    set_host_errno(libc::EPERM);
    0
}

/// `ptrace`: an app may ask that no debugger attaches (31), which is so already.
extern "C" fn trace(request: i32) -> i32 {
    const DENY_ATTACH: i32 = 31;
    if request == DENY_ATTACH {
        return 0;
    }
    not_allowed()
}

// ----- Limits -----

fn limit(name: i32) -> i64 {
    match LIMITS.iter().find(|(known, _)| *known == name) {
        Some((_, value)) => *value,
        None => {
            set_host_errno(libc::EINVAL);
            -1
        }
    }
}

unsafe extern "C" fn limit_at(path: *const c_char, name: i32) -> i64 {
    if libc::access(host_path_c(path).as_ptr(), libc::F_OK) != 0 {
        return -1;
    }
    limit(name)
}

extern "C" fn limit_of_open(descriptor: i32, name: i32) -> i64 {
    if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } < 0 {
        return -1;
    }
    limit(name)
}

// ----- Space -----

/// A count that does not fit in 32 bits is told as the most that does.
fn narrow(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn apple_space(host: &libc::statvfs) -> AppleSpace {
    AppleSpace {
        block_size: host.f_bsize as u64,
        fragment_size: host.f_frsize as u64,
        blocks: narrow(host.f_blocks as u64),
        free_blocks: narrow(host.f_bfree as u64),
        available_blocks: narrow(host.f_bavail as u64),
        files: narrow(host.f_files as u64),
        free_files: narrow(host.f_ffree as u64),
        available_files: narrow(host.f_favail as u64),
        identifier: host.f_fsid as u64,
        flags: host.f_flag as u64 & (READ_ONLY | NO_OTHER_USER),
        longest_name: host.f_namemax as u64,
    }
}

unsafe extern "C" fn space_at(path: *const c_char, out: *mut AppleSpace) -> i32 {
    let mut host: libc::statvfs = std::mem::zeroed();
    let result = libc::statvfs(host_path_c(path).as_ptr(), &mut host);
    if result == 0 {
        out.write(apple_space(&host));
    }
    result
}

unsafe extern "C" fn space_of_open(descriptor: i32, out: *mut AppleSpace) -> i32 {
    let mut host: libc::statvfs = std::mem::zeroed();
    let result = libc::fstatvfs(descriptor, &mut host);
    if result == 0 {
        out.write(apple_space(&host));
    }
    result
}
