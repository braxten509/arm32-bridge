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

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use arm32_bridge::android::system_calls::{self, threads};
use arm32_bridge::engine::runtime::{call_guest, mem, stop_with_fault, ArgSource, Handler, Ret, Uc};
use arm32_bridge::handler;
use arm32_bridge::iphone_32bit::THREAD_CLEANUP_STACK;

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
const CONDATTR_SIGNATURE: u32 = 0x434E_4441; // _PTHREAD_COND_ATTR_SIG
const ATTR_SIGNATURE: u32 = 0x5448_5244; // _PTHREAD_ATTR_SIG
const MUTEXATTR_SIGNATURE: u32 = 0x4D54_5841; // _PTHREAD_MUTEX_ATTR_SIG

/// Bionic mutex types indexed by Darwin kind (`NORMAL` 0, `ERRORCHECK` 1, `RECURSIVE` 2).
const BIONIC_KIND: [u32; 3] = [0, 2, 1];
const BIONIC_KIND_SHIFT: u32 = 14;
const DARWIN_ESRCH: u32 = 3;
const DARWIN_EINVAL: u32 = 22;
const PTHREAD_CANCEL_ENABLE: u32 = 1;
const PTHREAD_CANCEL_DISABLE: u32 = 0;
const PTHREAD_CANCEL_DEFERRED: u32 = 2;
const PTHREAD_CANCEL_ASYNCHRONOUS: u32 = 0;
const PTHREAD_CANCELED: u32 = 1;
const PTHREAD_STACK_MIN: u32 = 16384;
const STACK_PAGE_SIZE: u32 = 4096;

/// Tracks deferred `pthread_cancel` requests and cancelability states for 32-bit guest threads.
#[derive(Default)]
struct CancelTable {
    pending: HashSet<u32>,
    disabled: HashMap<u32, bool>,
    asynchronous: HashMap<u32, bool>,
}

static CANCEL_TABLE: Mutex<Option<CancelTable>> = Mutex::new(None);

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
            if let Some(exit) = check_pending_cancel(uc) {
                return exit;
            }
            let word = mutex_word(mutex);
            error_code(forward(uc, bionic!("pthread_cond_wait"), [condition + 4, word, 0, 0]))
        })
        .unwrap(),
    );
    function(
        "pthread_cond_timedwait",
        handler!(|uc, args| {
            let (condition, mutex, deadline) = (args.u32(), args.u32(), args.u32());
            if let Some(exit) = check_pending_cancel(uc) {
                return exit;
            }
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
            if let Some(exit) = check_pending_cancel(uc) {
                return exit;
            }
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
    function(
        "pthread_condattr_init",
        handler!(|_uc, args| {
            let attributes = args.u32();
            if attributes == 0 {
                return Ret::U32(DARWIN_EINVAL);
            }
            mem().write_u32(attributes, CONDATTR_SIGNATURE);
            mem().write_u32(attributes + 4, 0);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function("pthread_condattr_destroy", |_uc, _args| Ret::U32(0));
    function(
        "pthread_mach_thread_np",
        handler!(|_uc, args| {
            let thread = args.u32();
            if thread == 0 || thread == threads::current_handle() {
                return Ret::U32(threads::current_handle());
            }
            Ret::U32(thread)
        })
        .unwrap(),
    );
    // Apple's pthread_setname_np takes only the name for the calling thread (Linux takes 2 args).
    function(
        "pthread_setname_np",
        handler!(|_uc, args| {
            let name = args.u32();
            if name == 0 {
                return Ret::U32(DARWIN_EINVAL);
            }
            let text = mem().string(name);
            let mut byte_limit = text.len().min(15);
            while byte_limit > 0 && !text.is_char_boundary(byte_limit) {
                byte_limit -= 1;
            }
            let Ok(cstring) = std::ffi::CString::new(&text[..byte_limit]) else {
                return Ret::U32(DARWIN_EINVAL);
            };
            let result = unsafe { libc::pthread_setname_np(libc::pthread_self(), cstring.as_ptr()) };
            error_code(Ret::U32(result as u32))
        })
        .unwrap(),
    );
    function(
        "pthread_cancel",
        handler!(|_uc, args| {
            let thread = args.u32();
            if !threads::is_live(thread) {
                return Ret::U32(DARWIN_ESRCH);
            }
            with_cancel_table(|table| {
                table.pending.insert(thread);
            });
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_setcancelstate",
        handler!(|_uc, args| {
            let (state, old_state) = (args.u32(), args.u32());
            if state != PTHREAD_CANCEL_ENABLE && state != PTHREAD_CANCEL_DISABLE {
                return Ret::U32(DARWIN_EINVAL);
            }
            let current = threads::current_handle();
            let previous = with_cancel_table(|table| {
                let was_disabled = table
                    .disabled
                    .insert(current, state == PTHREAD_CANCEL_DISABLE)
                    .unwrap_or(false);
                if was_disabled {
                    PTHREAD_CANCEL_DISABLE
                } else {
                    PTHREAD_CANCEL_ENABLE
                }
            });
            if old_state != 0 {
                mem().write_u32(old_state, previous);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_setcanceltype",
        handler!(|_uc, args| {
            let (cancel_type, old_type) = (args.u32(), args.u32());
            if cancel_type != PTHREAD_CANCEL_DEFERRED && cancel_type != PTHREAD_CANCEL_ASYNCHRONOUS {
                return Ret::U32(DARWIN_EINVAL);
            }
            let current = threads::current_handle();
            let previous = with_cancel_table(|table| {
                let was_asynchronous = table
                    .asynchronous
                    .insert(current, cancel_type == PTHREAD_CANCEL_ASYNCHRONOUS)
                    .unwrap_or(false);
                if was_asynchronous {
                    PTHREAD_CANCEL_ASYNCHRONOUS
                } else {
                    PTHREAD_CANCEL_DEFERRED
                }
            });
            if old_type != 0 {
                mem().write_u32(old_type, previous);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "pthread_exit",
        handler!(|uc, args| {
            let value = args.u32();
            exit_thread(uc, value)
        })
        .unwrap(),
    );
    function(
        "pthread_testcancel",
        handler!(|uc, _args| check_pending_cancel(uc).unwrap_or(Ret::Void)).unwrap(),
    );
    function(
        "pthread_main_np",
        handler!(|_uc, _args| Ret::U32(u32::from(crate::apple::core_data::run_loop::is_main_thread()))).unwrap(),
    );
}

fn check_pending_cancel(uc: &mut Uc) -> Option<Ret> {
    let current = threads::current_handle();
    let should_cancel = with_cancel_table(|table| {
        let disabled = table.disabled.get(&current).copied().unwrap_or(false);
        !disabled && table.pending.remove(&current)
    });
    should_cancel.then(|| exit_thread(uc, PTHREAD_CANCELED))
}

/// Ends the calling thread with `value`, after its `pthread_cleanup_push` handlers ran, newest first.
///
/// They run here, on top of the caller's stack, because their records lie on that stack. Each is taken off the
/// list before it runs, as Apple does, so one that ends the thread again isn't run twice.
fn exit_thread(uc: &mut Uc, value: u32) -> Ret {
    let newest = threads::current_handle() + THREAD_CLEANUP_STACK;
    loop {
        let handler = mem().read_u32(newest);
        if handler == 0 {
            return forward(uc, bionic!("pthread_exit"), [value, 0, 0, 0]);
        }
        let [routine, argument, next] = [0, 4, 8].map(|offset| mem().read_u32(handler + offset));
        mem().write_u32(newest, next);
        if let Err(error) = call_guest(uc, routine, &[argument]) {
            stop_with_fault(uc, error);
            return Ret::Void;
        }
    }
}

fn with_cancel_table<R>(work: impl FnOnce(&mut CancelTable) -> R) -> R {
    work(
        CANCEL_TABLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(CancelTable::default),
    )
}

fn inner(object: u32) -> u32 {
    if object == 0 {
        0
    } else {
        object + 4
    }
}
