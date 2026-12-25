//! Classic POSIX interval timers (`setitimer`, `getitimer`, and `alarm`) backed by `posix_timers`.
//!
//! Used by `super::process_time` (`setitimer`, `alarm`) and `super::time_calendar` (`getitimer`).
//! Uses `super::posix_timers::{arm_interval_timer, query_interval_timer}`, `super::failed`,
//! `crate::engine::memory::layout`, and `crate::engine::runtime::{mem, Ret, Uc}`.
//!
//! Translates ARM32 16-byte `struct itimerval` (two 8-byte `struct timeval` pairs) and shares the
//! `ITIMER_REAL` slot cleanly between `setitimer(ITIMER_REAL)` and `alarm()` per POSIX.
//!
//! CPU-time timers (`ITIMER_VIRTUAL`, `ITIMER_PROF`) work the way Linux's do: one kernel tick is
//! added when they are set, and one that is due but not yet fired shows one tick left.
//!
//! Main parts, in order: timer clocks, `time_left` and `first_deadline`, `set_interval_timer`,
//! `get_interval_timer`, `set_alarm`, `timeval` conversion helpers, and unit tests.

use std::sync::OnceLock;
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
/// Repeats shorter than this are spaced out to it so the timer thread never spins; games still
/// read back the repeat time they set.
const MIN_INTERVAL_PERIOD: Duration = Duration::from_micros(50);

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

/// Time left on a timer, as Linux reports it: a timer that is due but has not fired yet shows
/// 1 µs on the wall clock and one kernel tick on the CPU-time clocks.
pub(super) fn time_left(timer: &IntervalTimer, now: Duration) -> Duration {
    match timer.next_expiry {
        None => Duration::ZERO,
        Some(deadline) if timer.clock == IntervalClock::Monotonic => {
            deadline.saturating_sub(now).max(Duration::from_micros(1))
        }
        Some(deadline) if deadline <= now => kernel_tick(),
        Some(deadline) => deadline - now,
    }
}

/// When a timer set at `now` to go off after `initial` first fires. Linux adds one kernel tick
/// to CPU-time timers, so they never fire early and read back a little over what was set.
pub(super) fn first_deadline(clock: IntervalClock, now: Duration, initial: Duration) -> Duration {
    let deadline = now.saturating_add(initial);
    if clock == IntervalClock::Monotonic {
        deadline
    } else {
        deadline.saturating_add(kernel_tick())
    }
}

/// The host kernel's tick length, which Linux reports as the coarse clocks' resolution. Only a
/// real answer is kept; without one this is zero and the kernel is asked again next time.
fn kernel_tick() -> Duration {
    static TICK: OnceLock<Duration> = OnceLock::new();
    if let Some(tick) = TICK.get() {
        return *tick;
    }
    let mut resolution: libc::timespec = unsafe { std::mem::zeroed() };
    let answered = unsafe { libc::clock_getres(libc::CLOCK_MONOTONIC_COARSE, &mut resolution) } == 0;
    if !answered || resolution.tv_sec < 0 || !(0..1_000_000_000).contains(&resolution.tv_nsec) {
        return Duration::ZERO;
    }
    let tick = Duration::new(resolution.tv_sec as u64, resolution.tv_nsec as u32);
    if tick.is_zero() {
        return tick;
    }
    *TICK.get_or_init(|| tick)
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
            let period = timer.interval.max(MIN_INTERVAL_PERIOD);
            let missed = now.saturating_sub(expiry).as_nanos() / period.as_nanos();
            timer.next_expiry = Some(if missed >= u128::from(u32::MAX) {
                now.saturating_add(period)
            } else {
                expiry.saturating_add(period.saturating_mul(missed as u32 + 1))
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
    for (offset, value) in [(0, interval), (8, remaining)] {
        let (seconds, microseconds) = timeval32(value);
        memory.write_u32(address + offset, seconds);
        memory.write_u32(address + offset + 4, microseconds);
    }
}

/// A 32-bit `struct timeval`'s two fields; longer times read as the longest one it holds, so a
/// timer never reads back shorter than it is.
fn timeval32(value: Duration) -> (u32, u32) {
    if value.as_secs() > i32::MAX as u64 {
        (i32::MAX as u32, 999_999)
    } else {
        (value.as_secs() as u32, value.subsec_micros())
    }
}

#[cfg(test)]
mod tests {
    use super::super::posix_timers::wait_for_interval_expiry;
    use super::*;

    #[test]
    fn interval_timer_counts_down_fires_and_shares_alarm_slot() {
        let _ = arm_interval_timer(ITIMER_REAL, Some((Duration::ZERO, Duration::ZERO)));
        let (_, _, before_fires) = query_interval_timer(ITIMER_REAL);

        let long = Duration::from_secs(1_000_000);
        let _ = arm_interval_timer(ITIMER_REAL, Some((Duration::from_millis(20), long)));
        let (interval, remaining_start, _) = query_interval_timer(ITIMER_REAL);
        assert_eq!(interval, Duration::from_millis(20));
        assert!(remaining_start > Duration::ZERO && remaining_start <= long);

        // Due as soon as the timer thread looks.
        let _ = arm_interval_timer(ITIMER_REAL, Some((Duration::from_millis(20), Duration::from_nanos(1))));
        assert!(
            wait_for_interval_expiry(ITIMER_REAL, before_fires),
            "expected ITIMER_REAL to fire"
        );

        let previous_seconds = set_alarm(1_000_000);
        assert!(previous_seconds <= 1);
        let remaining_seconds = set_alarm(0);
        assert!((999_000..=1_000_000).contains(&remaining_seconds));

        let (cleared_interval, cleared_remaining, _) = query_interval_timer(ITIMER_REAL);
        assert_eq!(cleared_interval, Duration::ZERO);
        assert_eq!(cleared_remaining, Duration::ZERO);
        assert_eq!(round_alarm_seconds(Duration::from_millis(1)), 1);
        assert_eq!(round_alarm_seconds(Duration::from_millis(1600)), 2);
    }
}
