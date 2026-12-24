//! Apple thread and mutex attribute calls whose numbers or size rules differ from the system's.
//!
//! Used by `super::register`. Uses `super::lifecycle` for the system's smallest usable stack,
//! `crate::apple_system::io` for Apple error numbers, and `crate::loader::symbols`.
//!
//! Main parts, in order: system imports, Apple's constants, `register`, and the stack, guard,
//! scope and process-sharing entry points.

use super::lifecycle::{APPLE_PAGE_SIZE, HOST_MIN_STACK_SIZE};
use crate::apple_system::io::apple_errno;
use crate::loader::symbols::Registry;

extern "C" {
    fn pthread_attr_setguardsize(attributes: *mut libc::pthread_attr_t, size: usize) -> i32;
    fn pthread_attr_setstack(attributes: *mut libc::pthread_attr_t, low: *mut libc::c_void, size: usize) -> i32;
    fn pthread_mutexattr_setpshared(attributes: *mut libc::pthread_mutexattr_t, shared: i32) -> i32;
}

const APPLE_EINVAL: i32 = 22;
const APPLE_ENOTSUP: i32 = 45;
const APPLE_SCOPE_SYSTEM: i32 = 1;
const APPLE_SCOPE_PROCESS: i32 = 2;
const APPLE_PROCESS_SHARED: i32 = 1;
const APPLE_PROCESS_PRIVATE: i32 = 2;
const HOST_PROCESS_PRIVATE: i32 = 0;
const HOST_PROCESS_SHARED: i32 = 1;

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_attr_setguardsize", set_guard_size as usize);
    registry.function("pthread_attr_setstack", set_stack as usize);
    registry.function("pthread_attr_setscope", set_scope as usize);
    registry.function("pthread_mutexattr_setpshared", set_process_sharing as usize);
}

/// Whole 16 KiB pages only (0 means no guard).
extern "C" fn set_guard_size(attributes: *mut libc::pthread_attr_t, size: usize) -> i32 {
    if attributes.is_null() || !size.is_multiple_of(APPLE_PAGE_SIZE) {
        return APPLE_EINVAL;
    }
    apple_errno(unsafe { pthread_attr_setguardsize(attributes, size) })
}

/// The game's own memory as the new thread's stack, from its lowest address.
///
/// A stack smaller than the system can run on (our stand-ins need more room than Apple's
/// functions) is replaced by one the system makes, of the smallest usable size.
extern "C" fn set_stack(attributes: *mut libc::pthread_attr_t, low: *mut libc::c_void, size: usize) -> i32 {
    let aligned = (low as usize).is_multiple_of(APPLE_PAGE_SIZE) && size.is_multiple_of(APPLE_PAGE_SIZE);
    if attributes.is_null() || low.is_null() || !aligned || size < APPLE_PAGE_SIZE {
        return APPLE_EINVAL;
    }
    if size >= HOST_MIN_STACK_SIZE {
        return apple_errno(unsafe { pthread_attr_setstack(attributes, low, size) });
    }
    crate::log!("threads: a {size}-byte stack of the game's own is too small here; the thread gets a bigger one");
    apple_errno(unsafe { libc::pthread_attr_setstacksize(attributes, HOST_MIN_STACK_SIZE) })
}

/// iOS has only system-wide scheduling.
extern "C" fn set_scope(_attributes: *mut libc::pthread_attr_t, scope: i32) -> i32 {
    match scope {
        APPLE_SCOPE_SYSTEM => 0,
        APPLE_SCOPE_PROCESS => APPLE_ENOTSUP,
        _ => APPLE_EINVAL,
    }
}

extern "C" fn set_process_sharing(attributes: *mut libc::pthread_mutexattr_t, shared: i32) -> i32 {
    let host = match shared {
        APPLE_PROCESS_SHARED => HOST_PROCESS_SHARED,
        APPLE_PROCESS_PRIVATE => HOST_PROCESS_PRIVATE,
        _ => return APPLE_EINVAL,
    };
    if attributes.is_null() {
        return APPLE_EINVAL;
    }
    apple_errno(unsafe { pthread_mutexattr_setpshared(attributes, host) })
}
