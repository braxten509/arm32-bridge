//! Sleeping until the value at an address changes: Apple's `os_sync_wait_on_address` family.
//!
//! C++20's `std::atomic::wait`, barriers and latches use the older `__ulock_wait` and
//! `__ulock_wake` for the same, through the C++ library.
//!
//! Used by `super::register`. Uses `crate::apple_system::suspend` for Linux futex waits and wakes.
//!
//! Main parts, in order: `register`, `sleep_while` and `wake`, the older names, the newer ones.
//!
//! Linux compares 4 bytes only. For an 8-byte value those are its lower half, and the sleep ends
//! by itself after a moment in case only the upper half changed: callers look again anyway.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use crate::apple_system::{set_host_errno, suspend};
use crate::loader::symbols::Registry;

const WIDE_WAIT_LIMIT: Duration = Duration::from_millis(20);
/// The older calls' operations, with the wake flag for everyone.
const OPERATION_MASK: u32 = 0xFF;
const WAIT_ON_8_BYTES: [u32; 2] = [5, 6];
const WAKE_ALL: u32 = 0x100;
/// The older calls then answer with a negative error instead of using `errno`.
const NO_ERRNO: u32 = 0x100_0000;

pub(super) fn register(registry: &mut Registry) {
    registry.function("__ulock_wait", older_wait as usize);
    registry.function("__ulock_wake", older_wake as usize);
    registry.function("os_sync_wait_on_address", wait as usize);
    registry.function("os_sync_wait_on_address_with_timeout", wait_for as usize);
    registry.function("os_sync_wait_on_address_with_deadline", wait_until as usize);
    registry.function("os_sync_wake_by_address_any", wake_one as usize);
    registry.function("os_sync_wake_by_address_all", wake_all as usize);
}

/// Sleeps while the value of `size` bytes at `address` is `value`. False with `errno` set when
/// nobody woke it.
fn sleep_while(address: usize, value: u64, size: usize, limit: Option<Duration>) -> bool {
    // SAFETY: the game's own value, which it keeps while threads wait on it.
    let word = unsafe { &*(address as *const AtomicU32) };
    let wide = size == size_of::<u64>();
    // SAFETY: as above, and 8 bytes long.
    if wide && unsafe { &*(address as *const AtomicU64) }.load(Ordering::SeqCst) != value {
        return true;
    }
    let shortened = wide && limit.is_none_or(|limit| limit > WIDE_WAIT_LIMIT);
    let limit = if shortened { Some(WIDE_WAIT_LIMIT) } else { limit };
    let limit = limit.map(|limit| libc::timespec {
        tv_sec: limit.as_secs() as _,
        tv_nsec: limit.subsec_nanos() as _,
    });
    let woken = suspend::wait_while(word, value as u32, limit.as_ref());
    let error = std::io::Error::last_os_error().raw_os_error();
    // A value that differs already is no fault, nor is our own shorter limit.
    woken || error == Some(libc::EAGAIN) || (shortened && error == Some(libc::ETIMEDOUT))
}

fn wake(address: usize, all: bool) -> bool {
    // SAFETY: only the address counts; nothing is read.
    let word = unsafe { &*(address as *const AtomicU32) };
    suspend::wake_some(word, if all { i32::MAX } else { 1 }) > 0
}

// ----- The older names -----

/// Ends the older calls: `error` goes to `errno`, or is the answer itself.
fn older_answer(done: bool, operation: u32, error: i32) -> i32 {
    if done {
        return 0;
    }
    set_host_errno(error);
    if operation & NO_ERRNO != 0 {
        -crate::apple_system::io::apple_errno(error)
    } else {
        -1
    }
}

/// A `limit` of 0 microseconds means none.
extern "C" fn older_wait(operation: u32, address: usize, value: u64, limit: u32) -> i32 {
    let wide = WAIT_ON_8_BYTES.contains(&(operation & OPERATION_MASK));
    let size = if wide { size_of::<u64>() } else { size_of::<u32>() };
    let limit = (limit > 0).then(|| Duration::from_micros(limit.into()));
    let done = sleep_while(address, value, size, limit);
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or_default();
    older_answer(done, operation, error)
}

extern "C" fn older_wake(operation: u32, address: usize, _value: u64) -> i32 {
    let done = wake(address, operation & WAKE_ALL != 0);
    older_answer(done, operation, libc::ENOENT)
}

// ----- The newer names -----

/// How many others wait is only a hint, which none of the callers may rely on.
fn newer_answer(done: bool) -> i32 {
    if done {
        0
    } else {
        -1
    }
}

fn is_wrong(address: usize, size: usize) -> bool {
    let known = size == size_of::<u32>() || size == size_of::<u64>();
    let wrong = !known || address == 0 || !address.is_multiple_of(size);
    if wrong {
        set_host_errno(libc::EINVAL);
    }
    wrong
}

extern "C" fn wait(address: usize, value: u64, size: usize, _flags: u32) -> i32 {
    newer_answer(!is_wrong(address, size) && sleep_while(address, value, size, None))
}

/// The only clock there is counts as `mach_absolute_time`, in nanoseconds here.
extern "C" fn wait_for(address: usize, value: u64, size: usize, _flags: u32, _clock: u32, limit: u64) -> i32 {
    if limit == 0 {
        set_host_errno(libc::EINVAL);
        return newer_answer(false);
    }
    let limit = Some(Duration::from_nanos(limit));
    newer_answer(!is_wrong(address, size) && sleep_while(address, value, size, limit))
}

extern "C" fn wait_until(address: usize, value: u64, size: usize, flags: u32, clock: u32, deadline: u64) -> i32 {
    let left = deadline.saturating_sub(crate::apple_system::mach::now_nanos());
    if left == 0 {
        set_host_errno(if deadline == 0 { libc::EINVAL } else { libc::ETIMEDOUT });
        return newer_answer(false);
    }
    wait_for(address, value, size, flags, clock, left)
}

fn wake_or_say(address: usize, size: usize, all: bool) -> i32 {
    if is_wrong(address, size) {
        return newer_answer(false);
    }
    let woken = wake(address, all);
    if !woken {
        set_host_errno(libc::ENOENT);
    }
    newer_answer(woken)
}

extern "C" fn wake_one(address: usize, size: usize, _flags: u32) -> i32 {
    wake_or_say(address, size, false)
}

extern "C" fn wake_all(address: usize, size: usize, _flags: u32) -> i32 {
    wake_or_say(address, size, true)
}
