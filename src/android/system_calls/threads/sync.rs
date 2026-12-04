//! Guest mutexes, condition variables, read-write locks, semaphores, and Linux syscalls.
//!
//! Used by `super::handler`, `crate::engine::runtime` (`lock_if_free`, `linux_syscall`), and
//! `ios/src/guest32/`. Uses `crate::engine::{log, runtime}`, `crate::translator::invalidate`,
//! and `super::super::gles::guest_pointer`.
//!
//! Guest words are updated atomically because threads can run in parallel; blocking calls sleep
//! in `runtime::wait_until`, which re-checks the guest word under the waiters' lock.
//!
//! Main parts, in order: bionic lock/futex constants, public helpers (`lock_if_free`,
//! `linux_syscall`), `handler` dispatch, and atomic lock/wait implementations.

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::gles;
use super::{fail_with, EAGAIN, EBUSY, EDEADLK, EINTR, EINVAL, EPERM, ETIMEDOUT};
use crate::engine::log;
use crate::engine::runtime::{
    self, mem, shared, wait_until, wake_on, wake_on_count, without_gil, ArgSource, Handler, Ret, Uc, Wait,
};
use crate::handler;
use crate::translator;

const TYPE_MASK: u32 = 0xC000;
const RECURSIVE: u32 = 0x4000;
const COUNT_MASK: u32 = 0x0FFF;
/// Set while a thread may be asleep waiting for the mutex: unlock then wakes one.
const WAITER_BIT: u32 = 0x2000;
const RWLOCK_READERS: u32 = 0xFFFF;

const FUTEX_WAIT: u32 = 0;
const FUTEX_WAKE: u32 = 1;
const FUTEX_WAIT_BITSET: u32 = 9;
const FUTEX_WAKE_BITSET: u32 = 10;
const FUTEX_PRIVATE: u32 = 128;
const FUTEX_CLOCK_REALTIME: u32 = 256;

/// pthread_mutex_lock without waiting: Some(0) when it was taken now (free,
/// or a recursive mutex this thread holds), None when the full lock is needed.
pub fn lock_if_free(uc: &Uc, mutex: u32) -> Option<u32> {
    (lock(uc, mutex, 1, true) == 0).then_some(0)
}

/// A Linux system call by its ARM EABI number, from libc's syscall() or a
/// raw `svc` in game code. Returns the kernel-style result (negative errno).
pub fn linux_syscall(uc: &mut Uc, number: u32, arguments: [u32; 6]) -> i64 {
    let [first, second, third, fourth, _, _] = arguments;
    match number {
        240 => futex(uc, first, second, third, fourth) as i64,
        224 => (unsafe { libc::gettid() }) as i64,
        20 => (unsafe { libc::getpid() }) as i64,
        158 => {
            without_gil(std::thread::yield_now);
            0
        }
        // sched_setaffinity: the guest's threads are the bridge's; leave their CPUs alone.
        241 => 0,
        // clock_gettime(clock, struct timespec *) with 32-bit fields.
        263 => {
            let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            if unsafe { libc::clock_gettime(first as i32, &mut now) } != 0 {
                return -(EINVAL as i64);
            }
            mem().write_u32(second, now.tv_sec as u32);
            mem().write_u32(second + 4, now.tv_nsec as u32);
            0
        }
        // getrandom(buffer, length, flags)
        384 => {
            let host = gles::guest_pointer(first);
            let got = unsafe { libc::getrandom(host, second as usize, third) };
            if got < 0 {
                -(EAGAIN as i64)
            } else {
                got as i64
            }
        }
        // ARM cacheflush(start, end, flags): code was written there (a JIT).
        0x000f_0002 => {
            // Unicorn engines see the change before translated code is dropped
            // (both happen before this thread or any other runs it again).
            runtime::note_code_change(first, second);
            translator::invalidate(uc, first, second);
            0
        }
        _ => {
            log::line(&format!("[bridge] syscall {number} not handled; returning ENOSYS"));
            -38
        }
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "pthread_mutex_init" => handler!(|uc, args| {
            let (mutex, attributes) = (args.u32(), args.u32());
            let kind = if attributes == 0 {
                0
            } else {
                mem().read_u32(attributes) & 3
            };
            mem().write_u32(mutex, kind << 14);
            Ret::U32(0)
        }),
        "pthread_mutex_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_mutex_lock" => handler!(|uc, args| {
            let mutex = args.u32();
            Ret::U32(lock(uc, mutex, 1, false))
        }),
        "pthread_mutex_trylock" => handler!(|uc, args| {
            let mutex = args.u32();
            Ret::U32(lock(uc, mutex, 1, true))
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
            mem().write_u32(attributes, kind);
            Ret::U32(0)
        }),
        "pthread_cond_init" => handler!(|uc, args| {
            let (condition, attributes) = (args.u32(), args.u32());
            mem().write_u32(condition, 0);
            let monotonic = attributes != 0 && mem().read_u32(attributes) == 1;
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
            mem().atomic_u32(condition).fetch_add(1, Ordering::Release);
            wake_on_count(condition as u64, 1);
            Ret::U32(0)
        }),
        "pthread_cond_broadcast" => handler!(|uc, args| {
            let condition = args.u32();
            mem().atomic_u32(condition).fetch_add(1, Ordering::Release);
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
        // Raw system calls through libc's syscall(): -1 and errno on failure.
        "syscall" => handler!(|uc, args| {
            let number = args.u32();
            let arguments = [args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32()];
            let result = linux_syscall(uc, number, arguments);
            if result < 0 {
                fail_with(uc, (-result) as u32)
            } else {
                Ret::U32(result as u32)
            }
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
            mem().write_u32(attributes, clock);
            Ret::U32(0)
        }),
        "pthread_rwlock_init" => handler!(|uc, args| {
            mem().write_u32(args.u32(), 0);
            Ret::U32(0)
        }),
        "pthread_rwlock_destroy" => handler!(|uc, args| Ret::U32(0)),
        "pthread_rwlock_rdlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), false, false))),
        "pthread_rwlock_tryrdlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), false, true))),
        "pthread_rwlock_wrlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), true, false))),
        "pthread_rwlock_trywrlock" => handler!(|uc, args| Ret::U32(rwlock_lock(uc, args.u32(), true, true))),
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

/// Locks a guest mutex, waiting while another thread owns it. `count` is the
/// recursion depth to restore (1 normally). A thread that had to wait takes
/// the mutex with the waiter bit set, since others may still be asleep on it.
fn lock(uc: &Uc, mutex: u32, count: u32, try_only: bool) -> u32 {
    let me = uc.get_data().id;
    let word = mem().atomic_u32(mutex);
    let mut waited = 0;
    loop {
        let value = word.load(Ordering::Relaxed);
        let kind = value & TYPE_MASK;
        let owner = owner_of(value);
        if owner == 0 {
            let taken = kind | (value & WAITER_BIT) | waited | (me << 16) | count;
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
        let marked = value | WAITER_BIT;
        if value != marked
            && word
                .compare_exchange(value, marked, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            continue;
        }
        waited = WAITER_BIT;
        wait_until(mutex as u64, None, || word.load(Ordering::Relaxed) == marked);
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
                .compare_exchange_weak(value, value & TYPE_MASK, Ordering::Release, Ordering::Relaxed)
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
fn instant(deadline: SystemTime) -> Option<std::time::Instant> {
    deadline
        .duration_since(SystemTime::now())
        .ok()
        .map(|left| std::time::Instant::now() + left)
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
    lock(uc, mutex, depth, false);
    result
}

/// Takes one from a semaphore. `wait`: None = don't wait, Some(None) = wait
/// as long as needed, Some(Some(deadline)) = wait until the deadline.
fn semaphore_wait(uc: &Uc, semaphore: u32, wait: Option<Option<SystemTime>>) -> Ret {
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

fn guest_time(pointer: u32) -> SystemTime {
    let seconds = mem().read_u32(pointer) as i32 as i64;
    let nanoseconds = mem().read_u32(pointer + 4) as i32 as i64;
    UNIX_EPOCH + Duration::from_secs(seconds.max(0) as u64) + Duration::from_nanos(nanoseconds.max(0) as u64)
}

/// A CLOCK_MONOTONIC deadline as a wall-clock time.
fn monotonic_deadline(pointer: u32) -> SystemTime {
    let wanted = Duration::new(
        mem().read_u32(pointer) as i32 as u64,
        (mem().read_u32(pointer + 4) as i32).max(0) as u32,
    );
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
    SystemTime::now() + wanted.saturating_sub(now)
}

/// futex(2) on a guest word. Returns the syscall result (negative errno on failure).
fn futex(uc: &Uc, address: u32, operation: u32, value: u32, timeout: u32) -> i32 {
    let _ = uc;
    let command = operation & !(FUTEX_PRIVATE | FUTEX_CLOCK_REALTIME);
    match command {
        FUTEX_WAIT | FUTEX_WAIT_BITSET => {
            let deadline = (timeout != 0).then(|| {
                if command == FUTEX_WAIT {
                    let relative = Duration::new(
                        mem().read_u32(timeout) as i32 as u64,
                        (mem().read_u32(timeout + 4) as i32).max(0) as u32,
                    );
                    std::time::Instant::now() + relative
                } else {
                    let deadline = if operation & FUTEX_CLOCK_REALTIME != 0 {
                        guest_time(timeout)
                    } else {
                        monotonic_deadline(timeout)
                    };
                    instant(deadline).unwrap_or_else(std::time::Instant::now)
                }
            });
            let word = mem().atomic_u32(address);
            match wait_until(address as u64, deadline, || word.load(Ordering::Acquire) == value) {
                Wait::Woken => 0,
                Wait::NotWaiting => -(EAGAIN as i32),
                Wait::TimedOut => -(ETIMEDOUT as i32),
                Wait::Interrupted => -(EINTR as i32),
            }
        }
        // Wakes up to `value` waiters and says how many it woke.
        FUTEX_WAKE | FUTEX_WAKE_BITSET => wake_on_count(address as u64, value) as i32,
        _ => {
            log::line(&format!("[bridge] futex operation {operation} not handled"));
            -38 // ENOSYS
        }
    }
}

/// Takes a guest read-write lock for reading or writing.
fn rwlock_lock(uc: &Uc, lock: u32, write: bool, try_only: bool) -> u32 {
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
        wait_until(lock as u64, None, || word.load(Ordering::Relaxed) == value);
    }
}
