//! Classic POSIX interval timers (`setitimer`, `getitimer`, and `alarm`) backed by `posix_timers`.
//!
//! Used by `super::process_time` (`setitimer`, `alarm`) and `super::time_calendar` (`getitimer`).
//! Uses `super::posix_timers::{arm_interval_timer, query_interval_timer}`, `super::failed`,
//! `crate::engine::memory::layout`, and `crate::engine::runtime::{mem, Ret, Uc}`.
//!
//! Translates ARM32 16-byte `struct itimerval` (two 8-byte `struct timeval` pairs) and shares the
//! `ITIMER_REAL` slot cleanly between `setitimer(ITIMER_REAL)` and `alarm()` per POSIX.
//!
//! Main parts, in order: `set_interval_timer`, `get_interval_timer`, `set_alarm`, `timeval`
//! conversion helpers, and unit tests.

use std::time::Duration;

use super::failed;
use super::posix_timers::{arm_interval_timer, clock_now, query_interval_timer};
use crate::android::system_calls::signals::{SignalMetadata, SI_KERNEL};
use crate::engine::memory::layout;
use crate::engine::runtime::{mem, Ret, Uc};

const ITIMER_REAL: usize = 0;
const GUEST_ITIMERVAL_BYTES: u64 = 16;
const SIGALRM: u32 = 14;
const SIGVTALRM: u32 = 26;
const SIGPROF: u32 = 27;
const CPU_TIMER_POLL_CAP: Duration = Duration::from_millis(10);
pub(super) const MIN_INTERVAL_PERIOD: Duration = Duration::from_micros(50);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IntervalClock {
    Monotonic,
    UserCpu,
    ProcessCpu,
}

pub(super) struct IntervalTimer {
    pub(super) clock: IntervalClock,
    pub(super) signal: u32,
    pub(super) interval: Duration,
    pub(super) next_expiry: Option<Duration>,
    pub(super) expirations: u64,
}

pub(super) fn default_interval_timers() -> [IntervalTimer; 3] {
    [
        IntervalTimer {
            clock: IntervalClock::Monotonic,
            signal: SIGALRM,
            interval: Duration::ZERO,
            next_expiry: None,
            expirations: 0,
        },
        IntervalTimer {
            clock: IntervalClock::UserCpu,
            signal: SIGVTALRM,
            interval: Duration::ZERO,
            next_expiry: None,
            expirations: 0,
        },
        IntervalTimer {
            clock: IntervalClock::ProcessCpu,
            signal: SIGPROF,
            interval: Duration::ZERO,
            next_expiry: None,
            expirations: 0,
        },
    ]
}

pub(super) fn interval_clock_now(clock: IntervalClock) -> Option<Duration> {
    match clock {
        IntervalClock::Monotonic => clock_now(libc::CLOCK_MONOTONIC),
        IntervalClock::UserCpu | IntervalClock::ProcessCpu => {
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
                return None;
            }
            let user = Duration::new(
                usage.ru_utime.tv_sec.max(0) as u64,
                (usage.ru_utime.tv_usec.clamp(0, 999_999) as u32) * 1000,
            );
            if clock == IntervalClock::UserCpu {
                Some(user)
            } else {
                let system = Duration::new(
                    usage.ru_stime.tv_sec.max(0) as u64,
                    (usage.ru_stime.tv_usec.clamp(0, 999_999) as u32) * 1000,
                );
                Some(user.saturating_add(system))
            }
        }
    }
}

pub(super) fn active_remaining(expiry: Option<Duration>, now: Duration) -> Duration {
    match expiry {
        None => Duration::ZERO,
        Some(deadline) => deadline.saturating_sub(now).max(Duration::from_micros(1)),
    }
}

pub(super) fn next_interval_wait(timers: &[IntervalTimer; 3]) -> (bool, Option<Duration>) {
    let mut wait: Option<Duration> = None;
    for timer in timers {
        let Some(expiry) = timer.next_expiry else { continue };
        let Some(now) = interval_clock_now(timer.clock) else {
            continue;
        };
        if now >= expiry {
            return (true, None);
        }
        let mut remaining = expiry.saturating_sub(now);
        if timer.clock != IntervalClock::Monotonic {
            remaining = remaining.min(CPU_TIMER_POLL_CAP);
        }
        wait = Some(wait.map_or(remaining, |current| current.min(remaining)));
    }
    (false, wait)
}

pub(super) fn collect_due_interval_timers(timers: &mut [IntervalTimer; 3]) -> Vec<(u32, SignalMetadata)> {
    let mut due = Vec::new();
    for timer in timers {
        let Some(expiry) = timer.next_expiry else { continue };
        let Some(now) = interval_clock_now(timer.clock) else {
            timer.next_expiry = None;
            continue;
        };
        if now < expiry {
            continue;
        }
        if timer.interval.is_zero() {
            timer.next_expiry = None;
        } else {
            let elapsed = now.saturating_sub(expiry);
            let extra = (elapsed.as_nanos() / timer.interval.as_nanos().max(1)) as i64;
            timer.next_expiry = Some(if extra >= i64::from(u32::MAX) {
                now.saturating_add(timer.interval)
            } else {
                expiry.saturating_add(timer.interval.saturating_mul((extra + 1) as u32))
            });
        }
        timer.expirations = timer.expirations.wrapping_add(1);
        due.push((
            timer.signal,
            SignalMetadata {
                code: SI_KERNEL,
                timer_id: 0,
                overruns: 0,
                value: 0,
            },
        ));
    }
    due
}

/// Implements `setitimer(which, new_value, old_value)` for `ITIMER_REAL`, `_VIRTUAL`, and `_PROF`.
pub(super) fn set_interval_timer(uc: &Uc, which: u32, new_value: u32, old_value: u32) -> Ret {
    if which > 2 {
        return failed(uc, libc::EINVAL);
    }
    let next = if new_value == 0 {
        Some((Duration::ZERO, Duration::ZERO))
    } else {
        if !layout().mapped(new_value, u64::from(new_value) + GUEST_ITIMERVAL_BYTES) {
            return failed(uc, libc::EFAULT);
        }
        let interval = match read_timeval32(new_value) {
            Ok(value) => value,
            Err(error) => return failed(uc, error),
        };
        let initial = match read_timeval32(new_value + 8) {
            Ok(value) => value,
            Err(error) => return failed(uc, error),
        };
        Some((interval, initial))
    };
    let (old_interval, old_remaining) = arm_interval_timer(which as usize, next);
    if old_value != 0 {
        if !layout().mapped_writable(old_value, u64::from(old_value) + GUEST_ITIMERVAL_BYTES) {
            return failed(uc, libc::EFAULT);
        }
        write_itimerval32(old_value, old_interval, old_remaining);
    }
    Ret::U32(0)
}

/// Implements `getitimer(which, curr_value)` returning the live interval and remaining time.
pub(super) fn get_interval_timer(uc: &Uc, which: u32, out: u32) -> Ret {
    if which > 2 {
        return failed(uc, libc::EINVAL);
    }
    if out == 0 || !layout().mapped_writable(out, u64::from(out) + GUEST_ITIMERVAL_BYTES) {
        return failed(uc, libc::EFAULT);
    }
    let (interval, remaining, _) = query_interval_timer(which as usize);
    write_itimerval32(out, interval, remaining);
    Ret::U32(0)
}

/// Implements `alarm(seconds)` sharing `ITIMER_REAL` and returning rounded remaining seconds.
pub(super) fn set_alarm(seconds: u32) -> u32 {
    let initial = Duration::from_secs(u64::from(seconds));
    let (_, previous_remaining) = arm_interval_timer(ITIMER_REAL, Some((Duration::ZERO, initial)));
    round_alarm_seconds(previous_remaining)
}

fn round_alarm_seconds(remaining: Duration) -> u32 {
    if remaining.is_zero() {
        return 0;
    }
    let rounded = remaining
        .as_secs()
        .saturating_add(u64::from(remaining.subsec_nanos() >= 500_000_000))
        .max(1);
    rounded.min(u64::from(u32::MAX)) as u32
}

fn read_timeval32(address: u32) -> Result<Duration, i32> {
    let memory = mem();
    let seconds = memory.read_u32(address) as i32;
    let microseconds = memory.read_u32(address + 4) as i32;
    if seconds < 0 || !(0..1_000_000).contains(&microseconds) {
        return Err(libc::EINVAL);
    }
    Ok(Duration::new(seconds as u64, (microseconds as u32) * 1000))
}

fn write_itimerval32(address: u32, interval: Duration, remaining: Duration) {
    let memory = mem();
    memory.write_u32(address, interval.as_secs().min(i32::MAX as u64) as u32);
    memory.write_u32(address + 4, interval.subsec_micros());
    memory.write_u32(address + 8, remaining.as_secs().min(i32::MAX as u64) as u32);
    memory.write_u32(address + 12, remaining.subsec_micros());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_timer_counts_down_fires_and_shares_alarm_slot() {
        let _ = arm_interval_timer(ITIMER_REAL, Some((Duration::ZERO, Duration::ZERO)));
        let (_, _, before_fires) = query_interval_timer(ITIMER_REAL);

        let _ = arm_interval_timer(
            ITIMER_REAL,
            Some((Duration::from_millis(20), Duration::from_millis(25))),
        );
        let (interval, remaining_start, _) = query_interval_timer(ITIMER_REAL);
        assert_eq!(interval, Duration::from_millis(20));
        assert!(remaining_start > Duration::ZERO && remaining_start <= Duration::from_millis(25));

        std::thread::sleep(Duration::from_millis(75));
        let (_, _, after_fires) = query_interval_timer(ITIMER_REAL);
        assert!(after_fires > before_fires, "expected ITIMER_REAL to fire");

        let previous_seconds = set_alarm(3);
        assert!(previous_seconds <= 1);
        let remaining_seconds = set_alarm(0);
        assert!((2..=3).contains(&remaining_seconds));

        let (cleared_interval, cleared_remaining, _) = query_interval_timer(ITIMER_REAL);
        assert_eq!(cleared_interval, Duration::ZERO);
        assert_eq!(cleared_remaining, Duration::ZERO);
        assert_eq!(round_alarm_seconds(Duration::from_millis(1)), 1);
        assert_eq!(round_alarm_seconds(Duration::from_millis(1600)), 2);
    }
}
