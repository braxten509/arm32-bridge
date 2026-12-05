//! POSIX thread, mutex, condition, and read-write lock attribute getters/setters and thread IDs.
//!
//! Used by `super::handler` to dispatch bionic ARM32 attribute accessors, `pthread_atfork`,
//! `pthread_gettid_np`, and `pthread_getcpuclockid`. Uses `super` thread identity lookup and
//! `crate::engine::runtime`.
//!
//! Layout matches bionic API 21 ARM32: `pthread_attr_t` has six 32-bit fields (`flags`,
//! `stack_base`, `stack_size`, `guard_size`, `sched_policy`, `sched_priority`); `pthread_mutexattr_t`
//! stores type in bits `0..4` and `pshared` in bit `4`; `pthread_condattr_t` stores `pshared` in
//! bit `0` and clock in bit `1`; `pthread_rwlockattr_t` stores `pshared` in bit `0`.
//!
//! Main parts, in order: bionic layout constants and `handler` dispatch.

use super::{thread_tid, Identity, EINVAL, ENOTSUP, ESRCH};
use crate::engine::memory::PAGE;
use crate::engine::runtime::{call_guest, mem, shared, ArgSource, Handler, Ret, Uc};
use crate::handler;

const MINIMUM_STACK_SIZE: u32 = 8192;
const SCOPE_SYSTEM: u32 = 0;
const SCOPE_PROCESS: u32 = 1;
const MUTEX_TYPE_MASK: u32 = 0xF;
const MUTEX_PSHARED_BIT: u32 = 0x10;
const COND_PSHARED_BIT: u32 = 0x1;
const COND_CLOCK_SHIFT: u32 = 1;
const RWLOCK_PSHARED_BIT: u32 = 0x1;
const RWLOCK_DESTROYED_SENTINEL: u32 = u32::MAX;
const CPUCLOCK_PERTHREAD_SCHED: u32 = 6;
const MAX_THREAD_ATEXIT_CALLS: usize = 4096;

/// Registers a `(prepare, parent, child)` fork callback triple for `pthread_atfork` and `__register_atfork`.
pub fn register_atfork(prepare: u32, parent: u32, child: u32) {
    shared().state.threads.atfork_handlers.push((prepare, parent, child));
}

/// Registers a per-thread C++ `thread_local` destructor for `__cxa_thread_atexit_impl`.
pub fn register_thread_atexit(uc: &Uc, destructor: u32, argument: u32) {
    if destructor == 0 {
        return;
    }
    uc.get_data()
        .identity
        .thread_atexit
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push((destructor, argument));
}

/// Runs per-thread `thread_local` destructors in strict LIFO order before thread or process exit.
pub fn run_thread_atexit(uc: &mut Uc, identity: &Identity) {
    for _ in 0..MAX_THREAD_ATEXIT_CALLS {
        let next = identity
            .thread_atexit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop();
        let Some((destructor, argument)) = next else {
            break;
        };
        if destructor != 0 {
            let _ = call_guest(uc, destructor, &[argument]);
        }
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "pthread_attr_getguardsize" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + 12));
            Ret::U32(0)
        }),
        "pthread_attr_setguardsize" => handler!(|uc, args| {
            let (attributes, guard_size) = (args.u32(), args.u32());
            mem().write_u32(attributes + 12, guard_size);
            Ret::U32(0)
        }),
        "pthread_attr_getschedpolicy" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + 16));
            Ret::U32(0)
        }),
        "pthread_attr_setschedpolicy" => handler!(|uc, args| {
            let (attributes, policy) = (args.u32(), args.u32());
            mem().write_u32(attributes + 16, policy);
            Ret::U32(0)
        }),
        "pthread_attr_getschedparam" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes + 20));
            Ret::U32(0)
        }),
        "pthread_attr_setschedparam" => handler!(|uc, args| {
            let (attributes, parameters) = (args.u32(), args.u32());
            let priority = mem().read_u32(parameters);
            mem().write_u32(attributes + 20, priority);
            Ret::U32(0)
        }),
        "pthread_attr_getscope" => handler!(|uc, args| {
            let (_attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, SCOPE_SYSTEM);
            Ret::U32(0)
        }),
        "pthread_attr_setscope" => handler!(|uc, args| {
            let (_attributes, scope) = (args.u32(), args.u32());
            match scope {
                SCOPE_SYSTEM => Ret::U32(0),
                SCOPE_PROCESS => Ret::U32(ENOTSUP),
                _ => Ret::U32(EINVAL),
            }
        }),
        "pthread_attr_setstack" => handler!(|uc, args| {
            let (attributes, stack_base, stack_size) = (args.u32(), args.u32(), args.u32());
            if stack_size < MINIMUM_STACK_SIZE || ((stack_base | stack_size) & (PAGE - 1)) != 0 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(attributes + 4, stack_base);
            mem().write_u32(attributes + 8, stack_size);
            Ret::U32(0)
        }),
        "pthread_mutexattr_gettype" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            let kind = mem().read_u32(attributes) & MUTEX_TYPE_MASK;
            if kind > 2 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(out, kind);
            Ret::U32(0)
        }),
        "pthread_mutexattr_getpshared" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            let shared_flag = u32::from((mem().read_u32(attributes) & MUTEX_PSHARED_BIT) != 0);
            mem().write_u32(out, shared_flag);
            Ret::U32(0)
        }),
        "pthread_mutexattr_setpshared" => handler!(|uc, args| {
            let (attributes, shared_flag) = (args.u32(), args.u32());
            if shared_flag > 1 {
                return Ret::U32(EINVAL);
            }
            let current = mem().read_u32(attributes) & !MUTEX_PSHARED_BIT;
            let updated = if shared_flag == 1 {
                current | MUTEX_PSHARED_BIT
            } else {
                current
            };
            mem().write_u32(attributes, updated);
            Ret::U32(0)
        }),
        "pthread_condattr_getclock" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, (mem().read_u32(attributes) >> COND_CLOCK_SHIFT) & 1);
            Ret::U32(0)
        }),
        "pthread_condattr_getpshared" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes) & COND_PSHARED_BIT);
            Ret::U32(0)
        }),
        "pthread_condattr_setpshared" => handler!(|uc, args| {
            let (attributes, shared_flag) = (args.u32(), args.u32());
            if shared_flag > 1 {
                return Ret::U32(EINVAL);
            }
            let current = mem().read_u32(attributes) & !COND_PSHARED_BIT;
            mem().write_u32(attributes, current | shared_flag);
            Ret::U32(0)
        }),
        "pthread_rwlockattr_init" => handler!(|uc, args| {
            mem().write_u32(args.u32(), 0);
            Ret::U32(0)
        }),
        "pthread_rwlockattr_destroy" => handler!(|uc, args| {
            mem().write_u32(args.u32(), RWLOCK_DESTROYED_SENTINEL);
            Ret::U32(0)
        }),
        "pthread_rwlockattr_getpshared" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().read_u32(attributes) & RWLOCK_PSHARED_BIT);
            Ret::U32(0)
        }),
        "pthread_rwlockattr_setpshared" => handler!(|uc, args| {
            let (attributes, shared_flag) = (args.u32(), args.u32());
            if shared_flag > 1 {
                return Ret::U32(EINVAL);
            }
            let current = mem().read_u32(attributes) & !RWLOCK_PSHARED_BIT;
            mem().write_u32(attributes, current | shared_flag);
            Ret::U32(0)
        }),
        "pthread_atfork" => handler!(|uc, args| {
            let (prepare, parent, child) = (args.u32(), args.u32(), args.u32());
            shared().state.threads.atfork_handlers.push((prepare, parent, child));
            Ret::U32(0)
        }),
        "pthread_gettid_np" => handler!(|uc, args| {
            let handle = args.u32();
            match thread_tid(handle) {
                Some(tid) => Ret::U32(tid as u32),
                None => Ret::U32(u32::MAX),
            }
        }),
        "pthread_getcpuclockid" => handler!(|uc, args| {
            let (handle, clock_out) = (args.u32(), args.u32());
            let Some(tid) = thread_tid(handle) else {
                return Ret::U32(ESRCH);
            };
            // Linux per-thread CPU clock id formula: ((~tid) << 3) | CPUCLOCK_PERTHREAD_SCHED.
            let clock_id = ((!(tid as u32)) << 3) | CPUCLOCK_PERTHREAD_SCHED;
            mem().write_u32(clock_out, clock_id);
            Ret::U32(0)
        }),
        _ => None,
    }
}
