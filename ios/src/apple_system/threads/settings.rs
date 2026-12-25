//! What a thread's or lock's settings are (`pthread_*attr_get*`), and calls about importance (QoS).
//!
//! Used by `super::register`. Uses `super::{lifecycle, locks}`, `crate::apple_system::{io, mach}`,
//! `crate::loader::symbols` and the host's thread calls.
//!
//! Main parts, in order: host functions, Apple's numbers, `register`, a thread's settings, a
//! lock's settings, running threads, importance, and unnamed semaphores.

use libc::{c_void, pthread_attr_t, pthread_mutexattr_t, pthread_t};

use super::lifecycle::pthread_getattr_np;
use crate::apple_system::io::apple_errno;
use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

extern "C" {
    fn pthread_attr_getguardsize(attributes: *const pthread_attr_t, out: *mut usize) -> i32;
    fn pthread_attr_getschedpolicy(attributes: *const pthread_attr_t, out: *mut i32) -> i32;
    fn pthread_attr_getdetachstate(attributes: *const pthread_attr_t, out: *mut i32) -> i32;
    fn pthread_attr_setinheritsched(attributes: *mut pthread_attr_t, inherit: i32) -> i32;
    fn pthread_attr_getinheritsched(attributes: *const pthread_attr_t, out: *mut i32) -> i32;
    fn pthread_mutexattr_gettype(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32;
    fn pthread_mutexattr_getpshared(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32;
    fn pthread_mutexattr_getprotocol(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32;
    fn pthread_mutexattr_setprotocol(attributes: *mut pthread_mutexattr_t, protocol: i32) -> i32;
}

const APPLE_JOINABLE: i32 = 1;
const APPLE_DETACHED: i32 = 2;
const APPLE_INHERIT: i32 = 1;
const APPLE_EXPLICIT: i32 = 2;
// Android and Linux number these two the other way round.
const HOST_INHERIT: i32 = libc::PTHREAD_INHERIT_SCHED;
const HOST_EXPLICIT: i32 = libc::PTHREAD_EXPLICIT_SCHED;
const APPLE_OTHER: i32 = 1;
const APPLE_ROUND_ROBIN: i32 = 2;
const APPLE_FIRST_IN: i32 = 4;
const APPLE_SCOPE_SYSTEM: i32 = 1;
const APPLE_SHARED: i32 = 1;
const APPLE_PRIVATE: i32 = 2;
const HOST_SHARED: i32 = 1;
const APPLE_ERROR_CHECKING: i32 = 1;
const APPLE_RECURSIVE: i32 = 2;
const APPLE_NORMAL: i32 = 0;
const APPLE_EINVAL: i32 = 22;
const APPLE_ENOTSUP: i32 = 45;
/// Apple's marks for a set-up `pthread_condattr_t` and `pthread_rwlockattr_t`, which hold only
/// whether the lock is shared between processes.
const PRIVATE_BY_DEFAULT: i32 = APPLE_PRIVATE;
const IMPORTANCE_INTERACTIVE: u32 = 0x21;
const IMPORTANCE_DEFAULT: u32 = 0x15;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "pthread_attr_getdetachstate": detach_state, "pthread_attr_getguardsize": guard_size,
        "pthread_attr_getinheritsched": inheritance, "pthread_attr_setinheritsched": set_inheritance,
        "pthread_attr_getschedpolicy": policy, "pthread_attr_getscope": scope,
        "pthread_attr_getstack": libc::pthread_attr_getstack, "pthread_attr_getstackaddr": stack_address,
        "pthread_attr_setstackaddr": not_supported, "pthread_mutexattr_gettype": lock_type,
        "pthread_mutexattr_getpshared": lock_sharing, "pthread_mutexattr_getprotocol": lock_protocol,
        "pthread_mutexattr_setprotocol": set_lock_protocol, "pthread_mutexattr_getprioceiling": no_ceiling,
        "pthread_mutexattr_setprioceiling": succeed, "pthread_mutexattr_setpolicy_np": succeed,
        "pthread_mutexattr_getpolicy_np": no_ceiling, "pthread_mutex_getprioceiling": no_ceiling,
        "pthread_mutex_setprioceiling": not_supported, "pthread_condattr_getpshared": sharing_kept,
        "pthread_condattr_setpshared": keep_sharing, "pthread_rwlockattr_init": start_sharing,
        "pthread_rwlockattr_destroy": succeed, "pthread_rwlockattr_getpshared": sharing_kept_in_lock,
        "pthread_rwlockattr_setpshared": keep_sharing_in_lock, "pthread_setconcurrency": keep_nothing,
        "pthread_getconcurrency": succeed, "pthread_get_stacksize_np": stack_size, "pthread_is_threaded_np": always,
        "pthread_main_thread_np": main_thread, "pthread_yield_np": give_way, "pthread_create_suspended_np": not_supported,
        "pthread_cond_signal_thread_np": wake_all, "pthread_set_qos_class_self_np": set_own_importance,
        "pthread_get_qos_class_np": importance_of, "pthread_attr_set_qos_class_np": set_own_importance_of_new,
        "pthread_attr_get_qos_class_np": importance_of, "pthread_override_qos_class_start_np": start_override,
        "pthread_override_qos_class_end_np": succeed, "qos_class_main": main_importance,
        "pthread_jit_write_protect_np": succeed, "pthread_jit_write_protect_supported_np": succeed,
        "sem_init": no_unnamed_semaphores, "sem_destroy": no_unnamed_semaphores,
        "sem_getvalue": no_unnamed_semaphores,
    );
}

extern "C" fn succeed() -> i32 {
    0
}

extern "C" fn always() -> i32 {
    1
}

extern "C" fn not_supported() -> i32 {
    APPLE_ENOTSUP
}

/// Asks the host, and hands over its answer in Apple's numbers.
unsafe fn ask<T>(
    settings: *const T,
    out: *mut i32,
    question: unsafe extern "C" fn(*const T, *mut i32) -> i32,
    in_apple_numbers: impl FnOnce(i32) -> i32,
) -> i32 {
    if settings.is_null() || out.is_null() {
        return APPLE_EINVAL;
    }
    let mut host = 0;
    let result = question(settings, &mut host);
    if result == 0 {
        *out = in_apple_numbers(host);
    }
    apple_errno(result)
}

// ----- A new thread's settings -----

unsafe extern "C" fn detach_state(attributes: *const pthread_attr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_attr_getdetachstate, |state| {
        if state == libc::PTHREAD_CREATE_DETACHED {
            APPLE_DETACHED
        } else {
            APPLE_JOINABLE
        }
    })
}

unsafe extern "C" fn guard_size(attributes: *const pthread_attr_t, out: *mut usize) -> i32 {
    apple_errno(pthread_attr_getguardsize(attributes, out))
}

unsafe extern "C" fn inheritance(attributes: *const pthread_attr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_attr_getinheritsched, |inherit| {
        if inherit == HOST_INHERIT {
            APPLE_INHERIT
        } else {
            APPLE_EXPLICIT
        }
    })
}

unsafe extern "C" fn set_inheritance(attributes: *mut pthread_attr_t, inherit: i32) -> i32 {
    let host = match inherit {
        APPLE_INHERIT => HOST_INHERIT,
        APPLE_EXPLICIT => HOST_EXPLICIT,
        _ => return APPLE_EINVAL,
    };
    apple_errno(pthread_attr_setinheritsched(attributes, host))
}

unsafe extern "C" fn policy(attributes: *const pthread_attr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_attr_getschedpolicy, |policy| match policy {
        libc::SCHED_RR => APPLE_ROUND_ROBIN,
        libc::SCHED_FIFO => APPLE_FIRST_IN,
        _ => APPLE_OTHER,
    })
}

unsafe extern "C" fn scope(_attributes: *const pthread_attr_t, out: *mut i32) -> i32 {
    *out = APPLE_SCOPE_SYSTEM;
    0
}

/// `pthread_attr_getstackaddr`: Apple's is the top of the stack.
unsafe extern "C" fn stack_address(attributes: *const pthread_attr_t, out: *mut usize) -> i32 {
    let (mut low, mut size) = (std::ptr::null_mut(), 0);
    let result = libc::pthread_attr_getstack(attributes, &mut low, &mut size);
    if result == 0 {
        *out = if low.is_null() { 0 } else { low as usize + size };
    }
    apple_errno(result)
}

// ----- A new lock's settings -----

unsafe extern "C" fn lock_type(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_mutexattr_gettype, |kind| match kind {
        libc::PTHREAD_MUTEX_RECURSIVE => APPLE_RECURSIVE,
        libc::PTHREAD_MUTEX_ERRORCHECK => APPLE_ERROR_CHECKING,
        _ => APPLE_NORMAL,
    })
}

unsafe extern "C" fn lock_sharing(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_mutexattr_getpshared, |shared| {
        if shared == HOST_SHARED {
            APPLE_SHARED
        } else {
            APPLE_PRIVATE
        }
    })
}

/// The protocols have the same numbers on both.
unsafe extern "C" fn lock_protocol(attributes: *const pthread_mutexattr_t, out: *mut i32) -> i32 {
    ask(attributes, out, pthread_mutexattr_getprotocol, |protocol| protocol)
}

unsafe extern "C" fn set_lock_protocol(attributes: *mut pthread_mutexattr_t, protocol: i32) -> i32 {
    apple_errno(pthread_mutexattr_setprotocol(attributes, protocol))
}

unsafe extern "C" fn no_ceiling(_settings: usize, out: *mut i32) -> i32 {
    *out = 0;
    0
}

fn is_sharing(shared: i32) -> bool {
    shared == APPLE_SHARED || shared == APPLE_PRIVATE
}

/// A waiting condition between processes is out of an app's reach, so only the default is taken.
extern "C" fn keep_sharing(_attributes: usize, shared: i32) -> i32 {
    match shared {
        APPLE_PRIVATE => 0,
        APPLE_SHARED => APPLE_ENOTSUP,
        _ => APPLE_EINVAL,
    }
}

unsafe extern "C" fn sharing_kept(_attributes: usize, out: *mut i32) -> i32 {
    *out = PRIVATE_BY_DEFAULT;
    0
}

/// `pthread_rwlockattr_t`: our locks never read it, so all it holds is this one number.
unsafe extern "C" fn start_sharing(attributes: *mut i32) -> i32 {
    *attributes = PRIVATE_BY_DEFAULT;
    0
}

unsafe extern "C" fn sharing_kept_in_lock(attributes: *const i32, out: *mut i32) -> i32 {
    *out = *attributes;
    0
}

unsafe extern "C" fn keep_sharing_in_lock(attributes: *mut i32, shared: i32) -> i32 {
    if !is_sharing(shared) {
        return APPLE_EINVAL;
    }
    *attributes = shared;
    0
}

// ----- Running threads -----

extern "C" fn keep_nothing(level: i32) -> i32 {
    if level < 0 {
        APPLE_EINVAL
    } else {
        0
    }
}

extern "C" fn stack_size(thread: pthread_t) -> usize {
    unsafe {
        let mut attributes: pthread_attr_t = std::mem::zeroed();
        if pthread_getattr_np(thread, &mut attributes) != 0 {
            return 0;
        }
        let (mut low, mut size) = (std::ptr::null_mut::<c_void>(), 0);
        libc::pthread_attr_getstack(&attributes, &mut low, &mut size);
        libc::pthread_attr_destroy(&mut attributes);
        size
    }
}

/// The game's main thread, which on the phone is not the process's first one.
extern "C" fn main_thread() -> pthread_t {
    match crate::apple::core_data::run_loop::main_thread_id() {
        0 => super::lifecycle::thread_numbered(unsafe { libc::getpid() as u32 }),
        main => main as pthread_t,
    }
}

extern "C" fn give_way() {
    unsafe { libc::sched_yield() };
}

/// `pthread_cond_signal_thread_np`: waking everyone also wakes the one asked for, and waiters
/// check again what they waited for.
extern "C" fn wake_all(condition: *mut libc::pthread_cond_t, _thread: pthread_t) -> i32 {
    super::locks::condition_broadcast(condition)
}

// ----- Importance: the system here shares out the processor by itself -----

fn is_importance(class: u32) -> bool {
    matches!(class, 0x21 | 0x19 | 0x15 | 0x11 | 0x09)
}

extern "C" fn set_own_importance(class: u32, below: i32) -> i32 {
    if is_importance(class) && (-15..=0).contains(&below) {
        0
    } else {
        APPLE_EINVAL
    }
}

extern "C" fn set_own_importance_of_new(_attributes: usize, class: u32, below: i32) -> i32 {
    set_own_importance(class, below)
}

unsafe extern "C" fn importance_of(_thread: usize, class: *mut u32, below: *mut i32) -> i32 {
    if !class.is_null() {
        *class = IMPORTANCE_DEFAULT;
    }
    if !below.is_null() {
        *below = 0;
    }
    0
}

/// The object handed out is only ever given back.
extern "C" fn start_override(_thread: pthread_t, _class: u32, _below: i32) -> usize {
    static OVERRIDE: u64 = 0;
    &raw const OVERRIDE as usize
}

extern "C" fn main_importance() -> u32 {
    IMPORTANCE_INTERACTIVE
}

// ----- Unnamed semaphores: Apple has only the names -----

extern "C" fn no_unnamed_semaphores() -> i32 {
    set_host_errno(libc::ENOSYS);
    -1
}
