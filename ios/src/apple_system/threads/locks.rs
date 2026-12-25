//! Apple pthread mutexes and condition variables, including static-initializer translation.
//!
//! Used by `super::register` and `super::threads_tests`. Uses `super::cancellation::waiting` so
//! condition waits behave as cancellation points and `crate::loader::symbols` for registration.
//!
//! Main parts, in order: Apple initializer and error constants, `register`, super-visible
//! `mutex_lock` and `condition_wait`, and private lock/condition wrappers and fixup helpers.

use super::cancellation::waiting;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const APPLE_MUTEX_INIT: u64 = 0x32AA_ABA7;
const APPLE_RECURSIVE_MUTEX_INIT: u64 = 0x32AA_ABA2;
const APPLE_ERRORCHECK_MUTEX_INIT: u64 = 0x32AA_ABA1;
const APPLE_COND_INIT: u64 = 0x3CB0_B1BB;
const APPLE_MUTEX_ERRORCHECK: i32 = 1;
const APPLE_MUTEX_RECURSIVE: i32 = 2;
const APPLE_EBUSY: i32 = 16;
const APPLE_ETIMEDOUT: i32 = 60;
const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;

/// Registers mutex and condition-variable symbols, translating Apple static markers on first use.
pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_mutex_init", libc::pthread_mutex_init as usize);
    registry.function("pthread_mutexattr_init", libc::pthread_mutexattr_init as usize);
    registry.function("pthread_mutexattr_destroy", libc::pthread_mutexattr_destroy as usize);
    registry.function("pthread_cond_init", libc::pthread_cond_init as usize);
    registry.function("pthread_condattr_init", libc::pthread_condattr_init as usize);
    registry.function("pthread_condattr_destroy", libc::pthread_condattr_destroy as usize);
    registry.function("pthread_mutex_lock", mutex_lock as usize);
    registry.function("pthread_mutex_trylock", mutex_trylock as usize);
    registry.function("pthread_mutex_unlock", mutex_unlock as usize);
    registry.function("pthread_mutex_destroy", mutex_destroy as usize);
    registry.function("pthread_mutexattr_settype", mutex_attributes_set_type as usize);
    registry.function("pthread_cond_wait", condition_wait as usize);
    registry.function("pthread_cond_timedwait", condition_timed_wait as usize);
    registry.function(
        "pthread_cond_timedwait_relative_np",
        condition_timed_wait_relative as usize,
    );
    registry.function("pthread_cond_signal", condition_signal as usize);
    registry.function("pthread_cond_broadcast", condition_broadcast as usize);
    registry.function("pthread_cond_destroy", condition_destroy as usize);
}

pub(super) extern "C" fn mutex_lock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    unsafe {
        fix_mutex(mutex);
        libc::pthread_mutex_lock(mutex)
    }
}

pub(super) extern "C" fn condition_wait(
    condition: *mut libc::pthread_cond_t,
    mutex: *mut libc::pthread_mutex_t,
) -> i32 {
    unsafe {
        fix_condition(condition);
        fix_mutex(mutex);
        waiting(condition as usize, || libc::pthread_cond_wait(condition, mutex))
    }
}

/// Converts Apple's static mutex initializer markers into host mutexes on first use.
///
/// The host mutex is built in a local variable and its first word (where Apple's marker sits) is
/// written last with release ordering, so no concurrent thread sees a half-initialized lock.
unsafe fn fix_mutex(mutex: *mut libc::pthread_mutex_t) {
    let signature = &*(mutex as *const AtomicU64);
    if !is_apple_mutex_marker(signature.load(Ordering::Acquire)) {
        return;
    }
    static FIXING: Mutex<()> = Mutex::new(());
    let _guard = FIXING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let value = signature.load(Ordering::Acquire);
    let kind = match value {
        APPLE_MUTEX_INIT => libc::PTHREAD_MUTEX_NORMAL,
        APPLE_RECURSIVE_MUTEX_INIT => libc::PTHREAD_MUTEX_RECURSIVE,
        APPLE_ERRORCHECK_MUTEX_INIT => libc::PTHREAD_MUTEX_ERRORCHECK,
        _ => return,
    };
    let mut fresh: libc::pthread_mutex_t = std::mem::zeroed();
    let mut attributes: libc::pthread_mutexattr_t = std::mem::zeroed();
    libc::pthread_mutexattr_init(&mut attributes);
    libc::pthread_mutexattr_settype(&mut attributes, kind);
    libc::pthread_mutex_init(&mut fresh, &attributes);
    libc::pthread_mutexattr_destroy(&mut attributes);
    let size = std::mem::size_of::<libc::pthread_mutex_t>();
    let source = &fresh as *const libc::pthread_mutex_t as *const u8;
    std::ptr::copy_nonoverlapping(source.add(8), (mutex as *mut u8).add(8), size - 8);
    signature.store(std::ptr::read_unaligned(source as *const u64), Ordering::Release);
}

fn is_apple_mutex_marker(value: u64) -> bool {
    matches!(
        value,
        APPLE_MUTEX_INIT | APPLE_RECURSIVE_MUTEX_INIT | APPLE_ERRORCHECK_MUTEX_INIT
    )
}

unsafe fn fix_condition(condition: *mut libc::pthread_cond_t) {
    let signature = &*(condition as *const AtomicU64);
    if signature.load(Ordering::Acquire) == APPLE_COND_INIT {
        let _ = signature.compare_exchange(APPLE_COND_INIT, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

extern "C" fn mutex_trylock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    unsafe {
        fix_mutex(mutex);
        let result = libc::pthread_mutex_trylock(mutex);
        if result == libc::EBUSY {
            APPLE_EBUSY
        } else {
            result
        }
    }
}

extern "C" fn mutex_unlock(mutex: *mut libc::pthread_mutex_t) -> i32 {
    unsafe {
        fix_mutex(mutex);
        libc::pthread_mutex_unlock(mutex)
    }
}

extern "C" fn mutex_destroy(mutex: *mut libc::pthread_mutex_t) -> i32 {
    unsafe {
        fix_mutex(mutex);
        libc::pthread_mutex_destroy(mutex)
    }
}

extern "C" fn mutex_attributes_set_type(attributes: *mut libc::pthread_mutexattr_t, apple_kind: i32) -> i32 {
    let kind = match apple_kind {
        APPLE_MUTEX_ERRORCHECK => libc::PTHREAD_MUTEX_ERRORCHECK,
        APPLE_MUTEX_RECURSIVE => libc::PTHREAD_MUTEX_RECURSIVE,
        _ => libc::PTHREAD_MUTEX_NORMAL,
    };
    unsafe { libc::pthread_mutexattr_settype(attributes, kind) }
}

extern "C" fn condition_timed_wait(
    condition: *mut libc::pthread_cond_t,
    mutex: *mut libc::pthread_mutex_t,
    deadline: *const libc::timespec,
) -> i32 {
    unsafe {
        fix_condition(condition);
        fix_mutex(mutex);
        let result = waiting(condition as usize, || {
            libc::pthread_cond_timedwait(condition, mutex, deadline)
        });
        if result == libc::ETIMEDOUT {
            APPLE_ETIMEDOUT
        } else {
            result
        }
    }
}

/// `pthread_cond_timedwait_relative_np`: waits for a relative span measured on the wall clock.
extern "C" fn condition_timed_wait_relative(
    condition: *mut libc::pthread_cond_t,
    mutex: *mut libc::pthread_mutex_t,
    span: *const libc::timespec,
) -> i32 {
    if span.is_null() {
        return libc::EINVAL;
    }
    let mut target = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe {
        libc::clock_gettime(libc::CLOCK_REALTIME, &mut target);
        target.tv_sec += (*span).tv_sec;
        target.tv_nsec += (*span).tv_nsec;
    }
    target.tv_sec += target.tv_nsec / NANOSECONDS_PER_SECOND;
    target.tv_nsec %= NANOSECONDS_PER_SECOND;
    condition_timed_wait(condition, mutex, &target)
}

extern "C" fn condition_signal(condition: *mut libc::pthread_cond_t) -> i32 {
    unsafe {
        fix_condition(condition);
        libc::pthread_cond_signal(condition)
    }
}

pub(super) extern "C" fn condition_broadcast(condition: *mut libc::pthread_cond_t) -> i32 {
    unsafe {
        fix_condition(condition);
        libc::pthread_cond_broadcast(condition)
    }
}

extern "C" fn condition_destroy(condition: *mut libc::pthread_cond_t) -> i32 {
    unsafe {
        fix_condition(condition);
        libc::pthread_cond_destroy(condition)
    }
}
