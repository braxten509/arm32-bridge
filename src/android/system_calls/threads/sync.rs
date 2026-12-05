//! Guest mutexes, condition variables, read-write locks, and semaphores.
//!
//! Used by `super::handler`, `super::linux_calls` (deadline helpers), `crate::engine::runtime`
//! (`lock_if_free`), and `ios/src/guest32/`. Uses `crate::engine::runtime`.
//!
//! Guest words are updated atomically because threads can run in parallel; blocking calls sleep
//! in `runtime::wait_until`, which re-checks the guest word under the waiters' lock.
//!
//! Main parts, in order: bionic lock constants, `lock_if_free`, `handler` dispatch, and
//! atomic lock, wait, and deadline helpers.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{fail_with, EAGAIN, EBUSY, EDEADLK, EINVAL, ENOSYS, EPERM, ETIMEDOUT};
use crate::engine::runtime::{mem, shared, wait_until, wake_on, wake_on_count, ArgSource, Handler, Ret, Uc, Wait};
use crate::handler;

const TYPE_MASK: u32 = 0xC000;
const RECURSIVE: u32 = 0x4000;
/// Process-shared flag matching bionic API 21 `MUTEX_SHARED_MASK` (`0x2000`).
const MUTEX_SHARED_BIT: u32 = 0x2000;
const MUTEX_STATIC_FLAGS: u32 = TYPE_MASK | MUTEX_SHARED_BIT;
const COUNT_MASK: u32 = 0x0FFF;
/// Set while a thread may be asleep waiting for the mutex: unlock then wakes one.
const WAITER_BIT: u32 = 0x1000;
const COND_FLAGS_MASK: u32 = 0x3;
const COND_SEQUENCE_STEP: u32 = 4;
const RWLOCK_READERS: u32 = 0xFFFF;
const RWLOCK_GUEST_BYTES: usize = 40;
const RWLOCK_ATTR_OFFSET: u32 = 24;

/// pthread_mutex_lock without waiting: Some(0) when it was taken now (free,
/// or a recursive mutex this thread holds), None when the full lock is needed.
pub fn lock_if_free(uc: &Uc, mutex: u32) -> Option<u32> {
    (lock(uc, mutex, 1, true, None) == 0).then_some(0)
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "pthread_mutex_init" => handler!(|uc, args| {
            let (mutex, attributes) = (args.u32(), args.u32());
            let (kind, shared_flag) = if attributes == 0 {
                (0, 0)
            } else {
                let raw = mem().read_u32(attributes);
                (raw & 3, if raw & 0x10 != 0 { MUTEX_SHARED_BIT } else { 0 })
            };
            mem().write_u32(mutex, (kind << 14) | shared_flag);
            Ret::U32(0)
        }),
        "pthread_mutex_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_mutex_lock" => handler!(|uc, args| {
            let mutex = args.u32();
            Ret::U32(lock(uc, mutex, 1, false, None))
        }),
        "pthread_mutex_trylock" => handler!(|uc, args| {
            let mutex = args.u32();
            Ret::U32(lock(uc, mutex, 1, true, None))
        }),
        "pthread_mutex_timedlock" => handler!(|uc, args| {
            let (mutex, deadline) = (args.u32(), args.u32());
            if lock(uc, mutex, 1, true, None) == 0 {
                return Ret::U32(0);
            }
            let until = match checked_realtime(deadline) {
                Ok(until) => until,
                Err(error) => return Ret::U32(error),
            };
            Ret::U32(lock(uc, mutex, 1, false, Some(LockDeadline::Realtime(until))))
        }),
        // Old bionic API: relative monotonic milliseconds, returning EBUSY (not ETIMEDOUT) on timeout.
        "pthread_mutex_lock_timeout_np" => handler!(|uc, args| {
            let (mutex, milliseconds) = (args.u32(), args.u32());
            if lock(uc, mutex, 1, true, None) == 0 {
                return Ret::U32(0);
            }
            let until = Instant::now() + Duration::from_millis(u64::from(milliseconds));
            let result = lock(uc, mutex, 1, false, Some(LockDeadline::Monotonic(until)));
            Ret::U32(if result == ETIMEDOUT { EBUSY } else { result })
        }),
        "pthread_mutex_unlock" => handler!(|uc, args| {
            let mutex = args.u32();
            match unlock(uc, mutex, false) {
                Ok(_) => Ret::U32(0),
                Err(error) => Ret::U32(error),
            }
        }),
        "pthread_mutexattr_init" => handler!(|uc, args| {
            mem().write_u32(args.u32(), 0);
            Ret::U32(0)
        }),
        "pthread_mutexattr_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_mutexattr_settype" => handler!(|uc, args| {
            let (attributes, kind) = (args.u32(), args.u32());
            if kind > 2 {
                return Ret::U32(EINVAL);
            }
            let preserved = mem().read_u32(attributes) & !0xF;
            mem().write_u32(attributes, preserved | kind);
            Ret::U32(0)
        }),
        "pthread_cond_init" => handler!(|uc, args| {
            let (condition, attributes) = (args.u32(), args.u32());
            let flags = if attributes == 0 {
                0
            } else {
                mem().read_u32(attributes) & COND_FLAGS_MASK
            };
            mem().write_u32(condition, flags);
            let monotonic = ((flags >> 1) & 1) == 1;
            let conditions = &mut shared().state.threads.monotonic_conditions;
            if monotonic {
                conditions.insert(condition);
            } else {
                conditions.remove(&condition);
            }
            Ret::U32(0)
        }),
        "pthread_cond_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_cond_signal" => handler!(|uc, args| {
            let condition = args.u32();
            mem()
                .atomic_u32(condition)
                .fetch_add(COND_SEQUENCE_STEP, Ordering::Release);
            wake_on_count(condition as u64, 1);
            Ret::U32(0)
        }),
        "pthread_cond_broadcast" => handler!(|uc, args| {
            let condition = args.u32();
            mem()
                .atomic_u32(condition)
                .fetch_add(COND_SEQUENCE_STEP, Ordering::Release);
            wake_on(condition as u64);
            Ret::U32(0)
        }),
        "pthread_cond_wait" => handler!(|uc, args| {
            let (condition, mutex) = (args.u32(), args.u32());
            Ret::U32(condition_wait(uc, condition, mutex, None))
        }),
        "pthread_cond_timedwait" => handler!(|uc, args| {
            let (condition, mutex, deadline) = (args.u32(), args.u32(), args.u32());
            let monotonic = shared().state.threads.monotonic_conditions.contains(&condition);
            let deadline = if monotonic {
                monotonic_deadline(deadline)
            } else {
                guest_time(deadline)
            };
            Ret::U32(condition_wait(uc, condition, mutex, Some(deadline)))
        }),
        // Old bionic: the deadline is on the monotonic clock whatever the condition was made with.
        "pthread_cond_timedwait_monotonic" | "pthread_cond_timedwait_monotonic_np" => handler!(|uc, args| {
            let (condition, mutex, deadline) = (args.u32(), args.u32(), args.u32());
            Ret::U32(condition_wait(uc, condition, mutex, Some(monotonic_deadline(deadline))))
        }),
        // Old bionic: waits at most `relative` (a timespec) from now.
        "pthread_cond_timedwait_relative_np" => handler!(|uc, args| {
            let (condition, mutex, relative) = (args.u32(), args.u32(), args.u32());
            let wait = Duration::new(
                (mem().read_u32(relative) as i32).max(0) as u64,
                (mem().read_u32(relative + 4) as i32).clamp(0, 999_999_999) as u32,
            );
            Ret::U32(condition_wait(uc, condition, mutex, Some(SystemTime::now() + wait)))
        }),
        // Old bionic: waits at most `milliseconds` from now.
        "pthread_cond_timeout_np" => handler!(|uc, args| {
            let (condition, mutex, milliseconds) = (args.u32(), args.u32(), args.u32());
            let wait = Duration::from_millis(u64::from(milliseconds));
            Ret::U32(condition_wait(uc, condition, mutex, Some(SystemTime::now() + wait)))
        }),
        "pthread_condattr_init" => handler!(|uc, args| {
            mem().write_u32(args.u32(), 0);
            Ret::U32(0)
        }),
        "pthread_condattr_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_condattr_setclock" => handler!(|uc, args| {
            let (attributes, clock) = (args.u32(), args.u32());
            if clock > 1 {
                return Ret::U32(EINVAL);
            }
            let preserved = mem().read_u32(attributes) & !2;
            mem().write_u32(attributes, preserved | (clock << 1));
            Ret::U32(0)
        }),
        "pthread_rwlock_init" => handler!(|uc, args| {
            let (lock_address, attributes) = (args.u32(), args.u32());
            let shared_flag = if attributes == 0 {
                0
            } else {
                mem().read_u32(attributes) & 1
            };
            let memory = mem();
            unsafe { std::ptr::write_bytes(memory.host(lock_address), 0, RWLOCK_GUEST_BYTES) };
            memory.write_u32(lock_address + RWLOCK_ATTR_OFFSET, shared_flag);
            Ret::U32(0)
        }),
        "pthread_rwlock_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_rwlock_rdlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), false, false, None))),
        "pthread_rwlock_tryrdlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), false, true, None))),
        "pthread_rwlock_timedrdlock" => handler!(|uc, args| {
            let (lock_address, deadline) = (args.u32(), args.u32());
            if rwlock_lock(uc, lock_address, false, true, None) == 0 {
                return Ret::U32(0);
            }
            let until = match checked_realtime(deadline) {
                Ok(until) => until,
                Err(error) => return Ret::U32(error),
            };
            Ret::U32(rwlock_lock(uc, lock_address, false, false, Some(until)))
        }),
        "pthread_rwlock_wrlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), true, false, None))),
        "pthread_rwlock_trywrlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), true, true, None))),
        "pthread_rwlock_timedwrlock" => handler!(|uc, args| {
            let (lock_address, deadline) = (args.u32(), args.u32());
            if rwlock_lock(uc, lock_address, true, true, None) == 0 {
                return Ret::U32(0);
            }
            let until = match checked_realtime(deadline) {
                Ok(until) => until,
                Err(error) => return Ret::U32(error),
            };
            Ret::U32(rwlock_lock(uc, lock_address, true, false, Some(until)))
        }),
        "pthread_rwlock_unlock" => handler!(|uc, args| {
            let lock = args.u32();
            let word = mem().atomic_u32(lock);
            loop {
                let value = word.load(Ordering::Relaxed);
                let next = if value >> 16 == uc.get_data().id {
                    0
                } else if value & RWLOCK_READERS != 0 && value >> 16 == 0 {
                    value - 1
                } else {
                    return Ret::U32(EPERM);
                };
                if word
                    .compare_exchange_weak(value, next, Ordering::Release, Ordering::Relaxed)
                    .is_ok()
                {
                    break;
                }
            }
            wake_on(lock as u64);
            Ret::U32(0)
        }),
        // Semaphores: the first word of the guest sem_t is the count.
        "sem_init" => handler!(|uc, args| {
            let (semaphore, _shared, value) = (args.u32(), args.u32(), args.u32());
            mem().write_u32(semaphore, value);
            Ret::U32(0)
        }),
        "sem_destroy" => handler!(|uc, args| Ret::U32(0)),
        // Android bionic does not support POSIX named semaphores: sem_open returns SEM_FAILED (0).
        "sem_open" => handler!(|uc, args| {
            mem().write_u32(uc.get_data().errno_slot, ENOSYS);
            Ret::U32(0)
        }),
        "sem_unlink" => handler!(|uc, args| fail_with(uc, ENOSYS)),
        // Named semaphores (sem_open) aren't made here, so there's nothing to close.
        "sem_close" => handler!(|uc, args| Ret::U32(0)),
        "sem_post" => handler!(|uc, args| {
            let semaphore = args.u32();
            mem().atomic_u32(semaphore).fetch_add(1, Ordering::Release);
            wake_on_count(semaphore as u64, 1);
            Ret::U32(0)
        }),
        "sem_getvalue" => handler!(|uc, args| {
            let (semaphore, out) = (args.u32(), args.u32());
            mem().write_u32(out, mem().atomic_u32(semaphore).load(Ordering::Acquire));
            Ret::U32(0)
        }),
        "sem_wait" => handler!(|uc, args| {
            let semaphore = args.u32();
            semaphore_wait(uc, semaphore, Some(None))
        }),
        "sem_trywait" => handler!(|uc, args| {
            let semaphore = args.u32();
            semaphore_wait(uc, semaphore, None)
        }),
        "sem_timedwait" => handler!(|uc, args| {
            let (semaphore, deadline) = (args.u32(), args.u32());
            semaphore_wait(uc, semaphore, Some(Some(guest_time(deadline))))
        }),
        _ => None,
    }
}

fn owner_of(value: u32) -> u32 {
    value >> 16
}

#[derive(Clone, Copy)]
pub(super) enum LockDeadline {
    Realtime(SystemTime),
    Monotonic(Instant),
}

pub(super) fn lock_with_deadline(
    uc: &Uc,
    mutex: u32,
    count: u32,
    try_only: bool,
    deadline: Option<LockDeadline>,
) -> u32 {
    lock(uc, mutex, count, try_only, deadline)
}

pub(super) fn rwlock_lock_with_deadline(
    uc: &Uc,
    lock: u32,
    write: bool,
    try_only: bool,
    deadline: Option<SystemTime>,
) -> u32 {
    rwlock_lock(uc, lock, write, try_only, deadline)
}

pub(super) fn checked_monotonic_instant(pointer: u32) -> Result<Instant, u32> {
    if pointer == 0 {
        return Err(EINVAL);
    }
    let seconds = mem().read_u32(pointer) as i32 as i64;
    let nanoseconds = mem().read_u32(pointer + 4) as i32 as i64;
    if !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(EINVAL);
    }
    if seconds < 0 {
        return Ok(Instant::now());
    }
    let wanted = Duration::new(seconds as u64, nanoseconds as u32);
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let now = Duration::new(now.tv_sec.max(0) as u64, now.tv_nsec.max(0) as u32);
    Ok(Instant::now() + wanted.saturating_sub(now))
}

fn lock_deadline_instant(deadline: LockDeadline) -> Option<Instant> {
    match deadline {
        LockDeadline::Realtime(target) => instant(target),
        LockDeadline::Monotonic(target) => (target > Instant::now()).then_some(target),
    }
}

/// Locks a guest mutex, waiting while another thread owns it. `count` is the
/// recursion depth to restore (1 normally). A thread that had to wait takes
/// the mutex with the waiter bit set, since others may still be asleep on it.
fn lock(uc: &Uc, mutex: u32, count: u32, try_only: bool, deadline: Option<LockDeadline>) -> u32 {
    let me = uc.get_data().id;
    let word = mem().atomic_u32(mutex);
    let mut waited = 0;
    loop {
        let value = word.load(Ordering::Relaxed);
        let static_flags = value & MUTEX_STATIC_FLAGS;
        let kind = value & TYPE_MASK;
        let owner = owner_of(value);
        if owner == 0 {
            let taken = static_flags | (value & WAITER_BIT) | waited | (me << 16) | count;
            if word
                .compare_exchange_weak(value, taken, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return 0;
            }
            continue;
        }
        if owner == me {
            if kind != RECURSIVE {
                return if try_only { EBUSY } else { EDEADLK };
            }
            let deeper = (value & !COUNT_MASK) | ((value & COUNT_MASK) + 1);
            if word
                .compare_exchange_weak(value, deeper, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                return 0;
            }
            continue;
        }
        if try_only {
            return EBUSY;
        }
        let until = match deadline {
            Some(deadline) => match lock_deadline_instant(deadline) {
                Some(until) => Some(until),
                None => {
                    // Forward any wake this timed-out waiter may have consumed so other waiters aren't stranded.
                    if waited != 0 {
                        wake_on_count(mutex as u64, 1);
                    }
                    return ETIMEDOUT;
                }
            },
            None => None,
        };
        let marked = value | WAITER_BIT;
        if value != marked
            && word
                .compare_exchange(value, marked, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            continue;
        }
        waited = WAITER_BIT;
        wait_until(mutex as u64, until, || word.load(Ordering::Relaxed) == marked);
    }
}

/// Unlocks fully when `all` (for condition waits); returns the old depth.
fn unlock(uc: &Uc, mutex: u32, all: bool) -> Result<u32, u32> {
    let me = uc.get_data().id;
    let word = mem().atomic_u32(mutex);
    loop {
        let value = word.load(Ordering::Relaxed);
        if owner_of(value) != me {
            return Err(EPERM);
        }
        let depth = value & COUNT_MASK;
        if all || depth <= 1 {
            if word
                .compare_exchange_weak(value, value & MUTEX_STATIC_FLAGS, Ordering::Release, Ordering::Relaxed)
                .is_ok()
            {
                if value & WAITER_BIT != 0 {
                    wake_on_count(mutex as u64, 1);
                }
                return Ok(depth.max(1));
            }
        } else if word
            .compare_exchange_weak(
                value,
                (value & !COUNT_MASK) | (depth - 1),
                Ordering::Relaxed,
                Ordering::Relaxed,
            )
            .is_ok()
        {
            return Ok(depth);
        }
    }
}

/// A wall-clock deadline as an `Instant` (None once it has passed).
pub(super) fn instant(deadline: SystemTime) -> Option<Instant> {
    deadline
        .duration_since(SystemTime::now())
        .ok()
        .map(|left| Instant::now() + left)
}

/// Waits on a guest condition variable until signalled or `deadline` passes.
/// The counter is read before the mutex is let go, so a signal sent after
/// that is never missed.
fn condition_wait(uc: &Uc, condition: u32, mutex: u32, deadline: Option<SystemTime>) -> u32 {
    let word = mem().atomic_u32(condition);
    let start = word.load(Ordering::Acquire);
    let depth = match unlock(uc, mutex, true) {
        Ok(depth) => depth,
        Err(error) => return error,
    };
    let mut result = 0;
    loop {
        let until = match deadline {
            Some(deadline) => match instant(deadline) {
                Some(until) => Some(until),
                None => {
                    result = ETIMEDOUT;
                    break;
                }
            },
            None => None,
        };
        match wait_until(condition as u64, until, || word.load(Ordering::Acquire) == start) {
            Wait::Woken | Wait::NotWaiting => break,
            // A signal handler ran: waits may end early (the caller re-checks).
            Wait::Interrupted => break,
            Wait::TimedOut => {}
        }
    }
    lock(uc, mutex, depth, false, None);
    result
}

/// Takes one from a semaphore. `wait`: None = don't wait, Some(None) = wait
/// as long as needed, Some(Some(deadline)) = wait until the deadline.
pub(super) fn semaphore_wait(uc: &Uc, semaphore: u32, wait: Option<Option<SystemTime>>) -> Ret {
    let word = mem().atomic_u32(semaphore);
    loop {
        let count = word.load(Ordering::Relaxed);
        if count > 0 {
            if word
                .compare_exchange_weak(count, count - 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Ret::U32(0);
            }
            continue;
        }
        let until = match wait {
            None => return fail_with(uc, EAGAIN),
            Some(None) => None,
            Some(Some(deadline)) => match instant(deadline) {
                Some(until) => Some(until),
                None => return fail_with(uc, ETIMEDOUT),
            },
        };
        wait_until(semaphore as u64, until, || word.load(Ordering::Relaxed) == 0);
    }
}

fn checked_realtime(pointer: u32) -> Result<SystemTime, u32> {
    if pointer == 0 {
        return Err(EINVAL);
    }
    let seconds = mem().read_u32(pointer) as i32 as i64;
    let nanoseconds = mem().read_u32(pointer + 4) as i32 as i64;
    if !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(EINVAL);
    }
    if seconds < 0 {
        return Ok(UNIX_EPOCH);
    }
    Ok(UNIX_EPOCH + Duration::from_secs(seconds as u64) + Duration::from_nanos(nanoseconds as u64))
}

pub(super) fn guest_time(pointer: u32) -> SystemTime {
    let seconds = mem().read_u32(pointer) as i32 as i64;
    let nanoseconds = mem().read_u32(pointer + 4) as i32 as i64;
    UNIX_EPOCH + Duration::from_secs(seconds.max(0) as u64) + Duration::from_nanos(nanoseconds.max(0) as u64)
}

/// A CLOCK_MONOTONIC deadline as a wall-clock time.
pub(super) fn monotonic_deadline(pointer: u32) -> SystemTime {
    let wanted = Duration::new(
        mem().read_u32(pointer) as i32 as u64,
        (mem().read_u32(pointer + 4) as i32).max(0) as u32,
    );
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
    SystemTime::now() + wanted.saturating_sub(now)
}

/// Takes a guest read-write lock for reading or writing.
fn rwlock_lock(uc: &Uc, lock: u32, write: bool, try_only: bool, deadline: Option<SystemTime>) -> u32 {
    let me = uc.get_data().id;
    let word = mem().atomic_u32(lock);
    loop {
        let value = word.load(Ordering::Relaxed);
        let (writer, readers) = (value >> 16, value & RWLOCK_READERS);
        if writer == me {
            return if try_only { EBUSY } else { EDEADLK };
        }
        let taken = if write && value == 0 {
            Some(me << 16)
        } else if !write && writer == 0 && readers < RWLOCK_READERS {
            Some(readers + 1)
        } else {
            None
        };
        if let Some(taken) = taken {
            if word
                .compare_exchange_weak(value, taken, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return 0;
            }
            continue;
        }
        if try_only {
            return EBUSY;
        }
        let until = match deadline {
            Some(deadline) => match instant(deadline) {
                Some(until) => Some(until),
                None => return ETIMEDOUT,
            },
            None => None,
        };
        wait_until(lock as u64, until, || word.load(Ordering::Relaxed) == value);
    }
}
