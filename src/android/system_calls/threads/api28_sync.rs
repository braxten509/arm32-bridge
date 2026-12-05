//! Android API 24–28 pthread barriers, spinlocks, monotonic timed waits, and attribute helpers.
//!
//! Used by `super::handler` to dispatch `pthread_barrier*`, `pthread_spin*`,
//! `pthread_attr_*inheritsched`, `pthread_mutexattr_*protocol`, `pthread_rwlockattr_*kind_np`,
//! `pthread_getname_np`, `pthread_setname_np`, `pthread_setschedprio`, and `*_monotonic_np` waits.
//! Uses `super::sync` and `crate::engine::runtime`.
//!
//! Barriers use a guest-lock-safe generation counter table keyed by the guest `pthread_barrier_t`
//! address; spinlocks store their state in the first 32-bit word of `pthread_spinlock_t` and
//! park on `runtime::wait_until` under contention to avoid livelock with cooperative threads.
//!
//! Main parts, in order: ABI constants, barrier/name state tables, `handler` dispatch, and
//! barrier/spinlock/deadline helpers.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use super::sync::{
    checked_monotonic_instant, lock_with_deadline, monotonic_deadline, rwlock_lock_with_deadline, semaphore_wait,
    LockDeadline,
};
use super::{thread_tid, EBUSY, EINVAL, ENOTSUP, ERANGE, ESRCH};
use crate::engine::runtime::{mem, wait_until, wake_on, ArgSource, Handler, Ret};
use crate::handler;

const BARRIER_SERIAL_THREAD: u32 = (-1i32) as u32;
const BARRIER_WAIT_KEY_BASE: u64 = 7 << 32;
const SPIN_WAIT_KEY_BASE: u64 = 8 << 32;
const ATTR_INHERITSCHED_BIT: u32 = 0x20;
const MUTEX_PROTOCOL_SHIFT: u32 = 5;
const MUTEX_PROTOCOL_MASK: u32 = 0x3 << MUTEX_PROTOCOL_SHIFT;
const RWLOCK_KIND_SHIFT: u32 = 1;
const RWLOCK_KIND_MASK: u32 = 0x3 << RWLOCK_KIND_SHIFT;
const MAX_THREAD_NAME_BYTES: usize = 16;

struct BarrierState {
    threshold: u32,
    waiting: u32,
    generation: u64,
}

static BARRIERS: Mutex<Option<HashMap<u32, BarrierState>>> = Mutex::new(None);
static THREAD_NAMES: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// Dispatches API 24–28 pthread barriers, spinlocks, attribute accessors, names, and monotonic waits.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- pthread barriers ----
        "pthread_barrierattr_init" => handler!(|uc, args| {
            let attributes = args.u32();
            if attributes == 0 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(attributes, 0);
            Ret::U32(0)
        }),
        "pthread_barrierattr_destroy" => handler!(|uc, args| {
            let attributes = args.u32();
            if attributes == 0 {
                return Ret::U32(EINVAL);
            }
            Ret::U32(0)
        }),
        "pthread_barrierattr_getpshared" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            if attributes == 0 || out == 0 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(out, mem().read_u32(attributes) & 1);
            Ret::U32(0)
        }),
        "pthread_barrierattr_setpshared" => handler!(|uc, args| {
            let (attributes, shared_flag) = (args.u32(), args.u32());
            if attributes == 0 || shared_flag > 1 {
                return Ret::U32(EINVAL);
            }
            mem().write_u32(attributes, shared_flag);
            Ret::U32(0)
        }),
        "pthread_barrier_init" => handler!(|uc, args| {
            let (barrier, _attributes, count) = (args.u32(), args.u32(), args.u32());
            if barrier == 0 || count == 0 {
                return Ret::U32(EINVAL);
            }
            BARRIERS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    barrier,
                    BarrierState {
                        threshold: count,
                        waiting: 0,
                        generation: 0,
                    },
                );
            mem().write_u32(barrier, count);
            Ret::U32(0)
        }),
        "pthread_barrier_destroy" => handler!(|uc, args| {
            let barrier = args.u32();
            if barrier == 0 {
                return Ret::U32(EINVAL);
            }
            let mut guard = BARRIERS.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(map) = guard.as_mut() {
                if let Some(state) = map.get(&barrier) {
                    if state.waiting > 0 {
                        return Ret::U32(EBUSY);
                    }
                }
                map.remove(&barrier);
            }
            Ret::U32(0)
        }),
        "pthread_barrier_wait" => handler!(|uc, args| {
            let barrier = args.u32();
            if barrier == 0 {
                return Ret::U32(EINVAL);
            }
            let generation_before = {
                let mut guard = BARRIERS.lock().unwrap_or_else(|poison| poison.into_inner());
                let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&barrier)) else {
                    return Ret::U32(EINVAL);
                };
                state.waiting += 1;
                if state.waiting >= state.threshold {
                    state.waiting = 0;
                    state.generation = state.generation.wrapping_add(1);
                    drop(guard);
                    wake_on(BARRIER_WAIT_KEY_BASE | u64::from(barrier));
                    return Ret::U32(BARRIER_SERIAL_THREAD);
                }
                state.generation
            };
            wait_until(BARRIER_WAIT_KEY_BASE | u64::from(barrier), None, || {
                BARRIERS
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .as_ref()
                    .and_then(|map| map.get(&barrier))
                    .is_some_and(|state| state.generation == generation_before)
            });
            Ret::U32(0)
        }),

        // ---- pthread spinlocks ----
        "pthread_spin_init" => handler!(|uc, args| {
            let (lock, shared_flag) = (args.u32(), args.u32());
            if lock == 0 || shared_flag > 1 {
                return Ret::U32(EINVAL);
            }
            mem().atomic_u32(lock).store(0, Ordering::Release);
            Ret::U32(0)
        }),
        "pthread_spin_destroy" => handler!(|uc, args| {
            let lock = args.u32();
            if lock == 0 {
                return Ret::U32(EINVAL);
            }
            if mem().atomic_u32(lock).load(Ordering::Acquire) != 0 {
                return Ret::U32(EBUSY);
            }
            Ret::U32(0)
        }),
        "pthread_spin_trylock" => handler!(|uc, args| {
            let lock = args.u32();
            if lock == 0 {
                return Ret::U32(EINVAL);
            }
            let acquired = mem()
                .atomic_u32(lock)
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok();
            Ret::U32(if acquired { 0 } else { EBUSY })
        }),
        "pthread_spin_lock" => handler!(|uc, args| {
            let lock = args.u32();
            if lock == 0 {
                return Ret::U32(EINVAL);
            }
            let word = mem().atomic_u32(lock);
            while word
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                wait_until(SPIN_WAIT_KEY_BASE | u64::from(lock), None, || {
                    word.load(Ordering::Acquire) != 0
                });
            }
            Ret::U32(0)
        }),
        "pthread_spin_unlock" => handler!(|uc, args| {
            let lock = args.u32();
            if lock == 0 {
                return Ret::U32(EINVAL);
            }
            mem().atomic_u32(lock).store(0, Ordering::Release);
            wake_on(SPIN_WAIT_KEY_BASE | u64::from(lock));
            Ret::U32(0)
        }),

        // ---- attributes, names, priority ----
        "pthread_attr_getinheritsched" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            if attributes == 0 || out == 0 {
                return Ret::U32(EINVAL);
            }
            let flags = mem().read_u32(attributes);
            mem().write_u32(out, u32::from((flags & ATTR_INHERITSCHED_BIT) != 0));
            Ret::U32(0)
        }),
        "pthread_attr_setinheritsched" => handler!(|uc, args| {
            let (attributes, inherit) = (args.u32(), args.u32());
            if attributes == 0 || inherit > 1 {
                return Ret::U32(EINVAL);
            }
            let current = mem().read_u32(attributes) & !ATTR_INHERITSCHED_BIT;
            let bit = if inherit == 1 { ATTR_INHERITSCHED_BIT } else { 0 };
            mem().write_u32(attributes, current | bit);
            Ret::U32(0)
        }),
        "pthread_mutexattr_getprotocol" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            if attributes == 0 || out == 0 {
                return Ret::U32(EINVAL);
            }
            let value = (mem().read_u32(attributes) & MUTEX_PROTOCOL_MASK) >> MUTEX_PROTOCOL_SHIFT;
            mem().write_u32(out, value);
            Ret::U32(0)
        }),
        "pthread_mutexattr_setprotocol" => handler!(|uc, args| {
            let (attributes, protocol) = (args.u32(), args.u32());
            if attributes == 0 || protocol > 2 {
                return Ret::U32(EINVAL);
            }
            if protocol == 2 {
                return Ret::U32(ENOTSUP);
            }
            let current = mem().read_u32(attributes) & !MUTEX_PROTOCOL_MASK;
            mem().write_u32(attributes, current | (protocol << MUTEX_PROTOCOL_SHIFT));
            Ret::U32(0)
        }),
        "pthread_rwlockattr_getkind_np" => handler!(|uc, args| {
            let (attributes, out) = (args.u32(), args.u32());
            if attributes == 0 || out == 0 {
                return Ret::U32(EINVAL);
            }
            let value = (mem().read_u32(attributes) & RWLOCK_KIND_MASK) >> RWLOCK_KIND_SHIFT;
            mem().write_u32(out, value);
            Ret::U32(0)
        }),
        "pthread_rwlockattr_setkind_np" => handler!(|uc, args| {
            let (attributes, kind) = (args.u32(), args.u32());
            if attributes == 0 || kind > 1 {
                return Ret::U32(EINVAL);
            }
            let current = mem().read_u32(attributes) & !RWLOCK_KIND_MASK;
            mem().write_u32(attributes, current | (kind << RWLOCK_KIND_SHIFT));
            Ret::U32(0)
        }),
        "pthread_setname_np" => handler!(|uc, args| {
            let (handle, name_address) = (args.u32(), args.u32());
            if name_address == 0 {
                return Ret::U32(EINVAL);
            }
            if thread_tid(handle).is_none() {
                return Ret::U32(ESRCH);
            }
            let name = mem().string(name_address);
            if name.len() >= MAX_THREAD_NAME_BYTES {
                return Ret::U32(ERANGE);
            }
            THREAD_NAMES
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(handle, name);
            Ret::U32(0)
        }),
        "pthread_getname_np" => handler!(|uc, args| {
            let (handle, buffer, length) = (args.u32(), args.u32(), args.u32());
            if buffer == 0 {
                return Ret::U32(EINVAL);
            }
            if thread_tid(handle).is_none() {
                return Ret::U32(ESRCH);
            }
            let name = THREAD_NAMES
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_ref()
                .and_then(|map| map.get(&handle).cloned())
                .unwrap_or_else(|| String::from("arm32-bridge"));
            if name.len() + 1 > length as usize {
                return Ret::U32(ERANGE);
            }
            let memory = mem();
            memory.write_bytes(buffer, name.as_bytes());
            memory.write_u8(buffer + name.len() as u32, 0);
            Ret::U32(0)
        }),
        "pthread_setschedprio" => handler!(|uc, args| {
            let (handle, _priority) = (args.u32(), args.i32());
            if thread_tid(handle).is_none() {
                return Ret::U32(ESRCH);
            }
            Ret::U32(0)
        }),

        // ---- monotonic timed waits ----
        "pthread_mutex_timedlock_monotonic_np" => handler!(|uc, args| {
            let (mutex, deadline) = (args.u32(), args.u32());
            if lock_with_deadline(uc, mutex, 1, true, None) == 0 {
                return Ret::U32(0);
            }
            let until = match checked_monotonic_instant(deadline) {
                Ok(until) => until,
                Err(error) => return Ret::U32(error),
            };
            Ret::U32(lock_with_deadline(
                uc,
                mutex,
                1,
                false,
                Some(LockDeadline::Monotonic(until)),
            ))
        }),
        "pthread_rwlock_timedrdlock_monotonic_np" => handler!(|uc, args| {
            let (lock_address, deadline) = (args.u32(), args.u32());
            if rwlock_lock_with_deadline(uc, lock_address, false, true, None) == 0 {
                return Ret::U32(0);
            }
            if let Err(error) = checked_monotonic_instant(deadline) {
                return Ret::U32(error);
            }
            Ret::U32(rwlock_lock_with_deadline(
                uc,
                lock_address,
                false,
                false,
                Some(monotonic_deadline(deadline)),
            ))
        }),
        "pthread_rwlock_timedwrlock_monotonic_np" => handler!(|uc, args| {
            let (lock_address, deadline) = (args.u32(), args.u32());
            if rwlock_lock_with_deadline(uc, lock_address, true, true, None) == 0 {
                return Ret::U32(0);
            }
            if let Err(error) = checked_monotonic_instant(deadline) {
                return Ret::U32(error);
            }
            Ret::U32(rwlock_lock_with_deadline(
                uc,
                lock_address,
                true,
                false,
                Some(monotonic_deadline(deadline)),
            ))
        }),
        "sem_timedwait_monotonic_np" => handler!(|uc, args| {
            let (semaphore, deadline) = (args.u32(), args.u32());
            if let Err(error) = checked_monotonic_instant(deadline) {
                mem().write_u32(uc.get_data().errno_slot, error);
                return Ret::U32(u32::MAX);
            }
            semaphore_wait(uc, semaphore, Some(Some(monotonic_deadline(deadline))))
        }),
        _ => None,
    }
}
