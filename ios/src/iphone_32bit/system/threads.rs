//! Darwin 32-bit `pthread` mutexes, condition variables, rwlocks, `pthread_once`, and attributes.
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::darwin_abi_tests` and
//! `crate::iphone_32bit::runtime_libraries_tests`. Uses `arm32_bridge::{android::system_calls,
//! engine::runtime}` and `super::scheduling`.
//!
//! Darwin pthread structures begin with a 4-byte signature word (which is all static initializers
//! set). Bionic's handlers run on the payload starting at `+4`, since Darwin's objects are larger
//! than bionic's (`mutex` 44 vs 4, `cond` 28 vs 4, `attr` 40 vs 24, `rwlock` 200 vs 40, `once` 8 vs 4).
//!
//! Main parts, in order: Darwin signature and limit constants, public `mutex_word`, `register`,
//! and the `inner` offset helper.

use std::sync::atomic::Ordering;

use arm32_bridge::android::system_calls;
use arm32_bridge::engine::runtime::{mem, ArgSource, Handler, Ret};
use arm32_bridge::handler;

use super::super::function;
use super::scheduling::{
    set_thread_scheduling, ATTR_POLICY, ATTR_PRIORITY, ATTR_SCHED_SET, DEFAULT_PRIORITY, SCHED_OTHER,
};
use super::{bionic, error_code, forward};

const MUTEX_SIGNATURE: u32 = 0x4D55_5458; // _PTHREAD_MUTEX_SIG
const MUTEX_CONVERTING: u32 = 0x4D55_5400;
const ERRORCHECK_MUTEX_INIT: u32 = 0x32AA_ABA1; // _PTHREAD_ERRORCHECK_MUTEX_SIG_init
const RECURSIVE_MUTEX_INIT: u32 = 0x32AA_ABA2; // _PTHREAD_RECURSIVE_MUTEX_SIG_init
const COND_SIGNATURE: u32 = 0x434F_4E44; // _PTHREAD_COND_SIG
const ATTR_SIGNATURE: u32 = 0x5448_5244; // _PTHREAD_ATTR_SIG
const MUTEXATTR_SIGNATURE: u32 = 0x4D54_5841; // _PTHREAD_MUTEX_ATTR_SIG

/// Bionic mutex types indexed by Darwin kind (`NORMAL` 0, `ERRORCHECK` 1, `RECURSIVE` 2).
const BIONIC_KIND: [u32; 3] = [0, 2, 1];
const BIONIC_KIND_SHIFT: u32 = 14;
const DARWIN_EINVAL: u32 = 22;
const PTHREAD_STACK_MIN: u32 = 16384;
const STACK_PAGE_SIZE: u32 = 4096;

/// Returns the bionic mutex word inside Darwin `mutex`, lazily initializing static initializers once.
pub fn mutex_word(mutex: u32) -> u32 {
    let signature = mem().atomic_u32(mutex);
    loop {
        let current = signature.load(Ordering::Acquire);
        if current == MUTEX_SIGNATURE {
            return mutex + 4;
        }
        if current == MUTEX_CONVERTING {
            std::hint::spin_loop();
            continue;
        }
        let kind = match current {
            ERRORCHECK_MUTEX_INIT => BIONIC_KIND[1],
            RECURSIVE_MUTEX_INIT => BIONIC_KIND[2],
            _ => 0,
        };
        if signature
            .compare_exchange(current, MUTEX_CONVERTING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            mem().write_u32(mutex + 4, kind << BIONIC_KIND_SHIFT);
            signature.store(MUTEX_SIGNATURE, Ordering::Release);
            return mutex + 4;
        }
    }
}

/// Registers Darwin `pthread` mutex, condition, attribute, `create`, `once`, and rwlock calls.
pub(super) fn register() {
    function(
        "pthread_mutex_init",
        handler!(|uc, args| {
            let (mutex, attributes) = (args.u32(), args.u32());
            let kind = if attributes == 0 {
                0
            } else {
                mem().read_u32(attributes + 4)
            };
            mem().write_u32(mutex + 4, kind << BIONIC_KIND_SHIFT);
            mem().atomic_u32(mutex).store(MUTEX_SIGNATURE, Ordering::Release);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function("pthread_mutex_destroy", handler!(|uc, args| Ret::U32(0)).unwrap());
    function(
        "pthread_mutex_lock",
        handler!(|uc, args| {
            let word = mutex_word(args.u32());
            error_code(forward(uc, bionic!("pthread_mutex_lock"), [word, 0, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_mutex_trylock",
        handler!(|uc, args| {
            let word = mutex_word(args.u32());
            error_code(forward(uc, bionic!("pthread_mutex_trylock"), [word, 0, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_mutex_unlock",
        handler!(|uc, args| {
            let word = mutex_word(args.u32());
            error_code(forward(uc, bionic!("pthread_mutex_unlock"), [word, 0, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_mutexattr_init",
        handler!(|uc, args| {
            let attributes = args.u32();
            mem().write_u32(attributes, MUTEXATTR_SIGNATURE);
            mem().write_u32(attributes + 4, 0);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function("pthread_mutexattr_destroy", handler!(|uc, args| Ret::U32(0)).unwrap());
    function(
        "pthread_mutexattr_settype",
        handler!(|uc, args| {
            let (attributes, kind) = (args.u32(), args.u32());
            match BIONIC_KIND.get(kind as usize) {
                Some(&bionic) => {
                    mem().write_u32(attributes + 4, bionic);
                    Ret::U32(0)
                }
                None => Ret::U32(DARWIN_EINVAL),
            }
        })
        .unwrap(),
    );
    function(
        "pthread_cond_init",
        handler!(|uc, args| {
            let condition = args.u32();
            mem().write_u32(condition, COND_SIGNATURE);
            error_code(forward(uc, bionic!("pthread_cond_init"), [condition + 4, 0, 0, 0]))
        })
        .unwrap(),
    );
    function("pthread_cond_destroy", handler!(|uc, args| Ret::U32(0)).unwrap());
    function(
        "pthread_cond_signal",
        handler!(|uc, args| {
            let condition = args.u32();
            error_code(forward(uc, bionic!("pthread_cond_signal"), [condition + 4, 0, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_cond_broadcast",
        handler!(|uc, args| {
            let condition = args.u32();
            error_code(forward(uc, bionic!("pthread_cond_broadcast"), [condition + 4, 0, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_cond_wait",
        handler!(|uc, args| {
            let (condition, mutex) = (args.u32(), args.u32());
            let word = mutex_word(mutex);
            error_code(forward(uc, bionic!("pthread_cond_wait"), [condition + 4, word, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_cond_timedwait",
        handler!(|uc, args| {
            let (condition, mutex, deadline) = (args.u32(), args.u32(), args.u32());
            let word = mutex_word(mutex);
            error_code(forward(
                uc,
                bionic!("pthread_cond_timedwait"),
                [condition + 4, word, deadline, 0],
            ))
        })
        .unwrap(),
    );
    function(
        "pthread_cond_timedwait_relative_np",
        handler!(|uc, args| {
            let (condition, mutex, relative) = (args.u32(), args.u32(), args.u32());
            let word = mutex_word(mutex);
            error_code(forward(
                uc,
                bionic!("pthread_cond_timedwait_relative_np"),
                [condition + 4, word, relative, 0],
            ))
        })
        .unwrap(),
    );
    function(
        "pthread_attr_init",
        handler!(|uc, args| {
            let attributes = args.u32();
            mem().write_u32(attributes, ATTR_SIGNATURE);
            mem().write_u32(attributes + ATTR_POLICY, SCHED_OTHER);
            mem().write_u32(attributes + ATTR_PRIORITY, DEFAULT_PRIORITY);
            mem().write_u32(attributes + ATTR_SCHED_SET, 0);
            forward(uc, bionic!("pthread_attr_init"), [attributes + 4, 0, 0, 0])
        })
        .unwrap(),
    );
    function("pthread_attr_destroy", handler!(|uc, args| Ret::U32(0)).unwrap());
    // Darwin: JOINABLE 1, DETACHED 2; bionic: 0 and 1.
    function(
        "pthread_attr_setdetachstate",
        handler!(|uc, args| {
            let (attributes, state) = (args.u32(), args.u32());
            if !(1..=2).contains(&state) {
                return Ret::U32(DARWIN_EINVAL);
            }
            error_code(forward(
                uc,
                bionic!("pthread_attr_setdetachstate"),
                [attributes + 4, state - 1, 0, 0],
            ))
        })
        .unwrap(),
    );
    function(
        "pthread_attr_getdetachstate",
        handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            let result = forward(uc, bionic!("pthread_attr_getdetachstate"), [attributes + 4, out, 0, 0]);
            mem().write_u32(out, mem().read_u32(out) + 1);
            result
        })
        .unwrap(),
    );
    // Apple requires whole pages of at least PTHREAD_STACK_MIN (16 KiB), else EINVAL.
    function(
        "pthread_attr_setstacksize",
        handler!(|uc, args| {
            let (attributes, size) = (args.u32(), args.u32());
            if size < PTHREAD_STACK_MIN || size % STACK_PAGE_SIZE != 0 {
                return Ret::U32(DARWIN_EINVAL);
            }
            error_code(forward(
                uc,
                bionic!("pthread_attr_setstacksize"),
                [attributes + 4, size, 0, 0],
            ))
        })
        .unwrap(),
    );
    function(
        "pthread_attr_getstacksize",
        handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            forward(uc, bionic!("pthread_attr_getstacksize"), [attributes + 4, out, 0, 0])
        })
        .unwrap(),
    );
    function(
        "pthread_create",
        handler!(|uc, args| {
            let (thread, attributes, routine, argument) = (args.u32(), args.u32(), args.u32(), args.u32());
            let result = error_code(forward(
                uc,
                bionic!("pthread_create"),
                [thread, inner(attributes), routine, argument],
            ));
            if matches!(result, Ret::U32(0)) {
                // Settings configured on attributes become the new thread's initial scheduling.
                let given = attributes != 0 && mem().read_u32(attributes + ATTR_SCHED_SET) != 0;
                let settings = given.then(|| {
                    (
                        mem().read_u32(attributes + ATTR_POLICY),
                        mem().read_u32(attributes + ATTR_PRIORITY),
                    )
                });
                set_thread_scheduling(mem().read_u32(thread), settings);
            }
            result
        })
        .unwrap(),
    );
    function(
        "pthread_once",
        handler!(|uc, args| {
            let (once, routine) = (args.u32(), args.u32());
            forward(uc, bionic!("pthread_once"), [once + 4, routine, 0, 0])
        })
        .unwrap(),
    );
    for name in [
        "pthread_rwlock_rdlock",
        "pthread_rwlock_wrlock",
        "pthread_rwlock_tryrdlock",
        "pthread_rwlock_trywrlock",
        "pthread_rwlock_unlock",
        "pthread_rwlock_destroy",
    ] {
        let handler: Handler = |uc, args| {
            let lock = args.u32();
            let bionic = system_calls::handler_for(uc.get_data().current_call).expect("rwlock handler");
            error_code(forward(uc, bionic, [lock + 4, 0, 0, 0]))
        };
        function(name, handler);
    }
    function(
        "pthread_rwlock_init",
        handler!(|uc, args| {
            let lock = args.u32();
            error_code(forward(uc, bionic!("pthread_rwlock_init"), [lock + 4, 0, 0, 0]))
        })
        .unwrap(),
    );
}

fn inner(object: u32) -> u32 {
    if object == 0 {
        0
    } else {
        object + 4
    }
}
