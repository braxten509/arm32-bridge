//! Holding memory in place and advice about its use: the `mlock` and `madvise` families.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and the system's memory calls.
//!
//! Some advice means something else on Linux: its `MADV_DONTNEED` empties memory, while Apple's
//! keeps what is there.
//!
//! Main parts, in order: Apple's advice numbers, `register`, the entry points, and helpers.

use crate::apple_system::host_errno;
use crate::loader::symbols::Registry;

const APPLE_MADV_NORMAL: i32 = 0;
const APPLE_MADV_WILLNEED: i32 = 3;
const APPLE_MADV_DONTNEED: i32 = 4;
const APPLE_MADV_FREE: i32 = 5;
const APPLE_MADV_ZERO_WIRED_PAGES: i32 = 6;
const APPLE_MADV_FREE_REUSABLE: i32 = 7;
const APPLE_MADV_FREE_REUSE: i32 = 8;
const APPLE_MADV_PAGEOUT: i32 = 10;

pub(super) fn register(registry: &mut Registry) {
    registry.function("mlock", lock as usize);
    registry.function("munlock", libc::munlock as usize);
    registry.function("mlockall", lock_everything as usize);
    registry.function("madvise", advise as usize);
    registry.function("posix_madvise", advise as usize);
}

/// Linux says "no memory" for its lock limit too; Apple says "try again".
extern "C" fn lock(address: usize, length: usize) -> i32 {
    if unsafe { libc::mlock(address as *const _, length) } == 0 {
        return 0;
    }
    let error = unsafe { *host_errno() };
    let page = page_bytes();
    let start = address & !(page - 1);
    let over_limit =
        error == libc::EPERM || (error == libc::ENOMEM && is_mapped(start, address.saturating_add(length) - start));
    unsafe { *host_errno() = if over_limit { libc::EAGAIN } else { error } };
    -1
}

/// Apple's kernel does not have it.
extern "C" fn lock_everything(_flags: i32) -> i32 {
    unsafe { *host_errno() = libc::ENOSYS };
    -1
}

/// `madvise` and `posix_madvise` (which on Apple also answers -1 and sets errno).
extern "C" fn advise(address: usize, length: usize, advice: i32) -> i32 {
    if !(APPLE_MADV_NORMAL..=APPLE_MADV_PAGEOUT).contains(&advice) {
        return refused(libc::EINVAL);
    }
    if length == 0 {
        return 0;
    }
    let page = page_bytes();
    let Some(end) = address.checked_add(length) else {
        return refused(libc::EINVAL);
    };
    let start = address & !(page - 1);
    if !is_mapped(start, end - start) {
        return refused(libc::ENOMEM);
    }
    match advice {
        // Hints with the same numbers and meaning.
        APPLE_MADV_NORMAL..=APPLE_MADV_WILLNEED => unsafe {
            libc::madvise(start as *mut _, end - start, advice);
        },
        APPLE_MADV_FREE | APPLE_MADV_FREE_REUSABLE => {
            // Only whole pages inside the range: the rest of a partial page is still wanted.
            let inner_start = address.next_multiple_of(page);
            let inner_end = end & !(page - 1);
            if inner_start < inner_end {
                unsafe { libc::madvise(inner_start as *mut _, inner_end - inner_start, libc::MADV_FREE) };
            }
        }
        APPLE_MADV_DONTNEED | APPLE_MADV_ZERO_WIRED_PAGES | APPLE_MADV_FREE_REUSE..=APPLE_MADV_PAGEOUT => {}
        _ => {}
    }
    // A hint the system could not take (memory backed by a file) is no error to the game.
    unsafe { *host_errno() = 0 };
    0
}

fn is_mapped(start: usize, length: usize) -> bool {
    unsafe {
        let error = *host_errno();
        let mapped = libc::msync(start as *mut _, length, libc::MS_ASYNC) == 0;
        *host_errno() = error;
        mapped
    }
}

fn page_bytes() -> usize {
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize
}

fn refused(host_error: i32) -> i32 {
    unsafe { *host_errno() = host_error };
    -1
}
