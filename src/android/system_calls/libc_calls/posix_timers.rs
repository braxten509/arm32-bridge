//! Guest POSIX interval timers (`timer_create`, `timer_settime`, `timer_gettime`, `timer_delete`).
//!
//! Used by `super::handler` for both public `timer_*` calls and raw `__timer_*` Linux syscalls.
//! Uses `super::{failed, last_errno}`, `crate::android::system_calls::{signals, threads}`,
//! `crate::engine::memory`, and `crate::engine::runtime`.
//!
//! Deadlines are tracked against each timer's actual Linux clock (including per-thread CPU clocks
//! and `CLOCK_REALTIME`) on one lazily spawned background thread. Expirations deliver guest
//! `SI_TIMER` signals or detached guest threads without sending real signals to the host process.
//!
//! Main parts, in order: constants, timer table types, `handler` dispatch, clock/sigevent helpers,
//! and the background `timer_service_loop`.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::interval_timers::{
    collect_due_interval_timers, default_interval_timers, first_deadline, interval_clock_now, next_interval_wait,
    time_left, IntervalTimer,
};
use super::{failed, last_errno};
use crate::android::system_calls::signals::{self, SignalMetadata};
use crate::android::system_calls::threads;
use crate::engine::memory::{layout, PAGE};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

const TIMER_ABSTIME: i32 = 1;
const SIGEV_SIGNAL: i32 = 0;
const SIGEV_NONE: i32 = 1;
const SIGEV_THREAD: i32 = 2;
const SIGEV_THREAD_ID: i32 = 4;
const SIGALRM: u32 = 14;
const SI_TIMER: i32 = -2;
const CPUCLOCK_PERTHREAD_SCHED: u32 = 6;
const MINIMUM_CUSTOM_STACK: u32 = 8192;
const DYNAMIC_CLOCK_POLL_CAP: Duration = Duration::from_millis(200);

struct TimerEntry {
    clock: i32,
    arm_clock: i32,
    notify: i32,
    signal: u32,
    value: u32,
    callback: u32,
    custom_stack: Option<(u32, u32)>,
    target_handle: Option<u32>,
    interval: Duration,
    next_expiry: Option<Duration>,
    overruns: i32,
    callback_running: bool,
    callback_pending: u32,
}

struct TimerTable {
    next_id: u32,
    entries: HashMap<u32, TimerEntry>,
    interval_timers: [IntervalTimer; 3],
}

enum TimerDelivery {
    ProcessSignal {
        signal: u32,
        metadata: SignalMetadata,
    },
    ThreadSignal {
        target_handle: u32,
        signal: u32,
        metadata: SignalMetadata,
    },
    Thread {
        id: u32,
        callback: u32,
        value: u32,
        custom_stack: Option<(u32, u32)>,
    },
}

/// Records the overrun count of the most recently delivered signal for timer `id`.
pub(in crate::android::system_calls) fn record_timer_delivery(id: u32, overruns: i32) {
    let mut table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(entry) = table.entries.get_mut(&id) {
        entry.overruns = overruns;
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "timer_create" | "__timer_create" => handler!(|uc, args| {
            let (clock, event_address, timer_out) = (args.i32(), args.u32(), args.u32());
            let raw = uc.get_data().current_call == "__timer_create";
            create_timer(uc, clock, event_address, timer_out, raw)
        }),
        "timer_delete" | "__timer_delete" => handler!(|uc, args| {
            let id = args.u32();
            let (table, ready) = timers();
            let removed = table
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .entries
                .remove(&id)
                .is_some();
            if !removed {
                return failed(uc, libc::EINVAL);
            }
            ready.notify_one();
            Ret::U32(0)
        }),
        "timer_settime" | "__timer_settime" => handler!(|uc, args| {
            let (id, flags, new_value, old_value) = (args.u32(), args.i32(), args.u32(), args.u32());
            set_timer_time(uc, id, flags, new_value, old_value)
        }),
        "timer_gettime" | "__timer_gettime" => handler!(|uc, args| {
            let (id, out) = (args.u32(), args.u32());
            get_timer_time(uc, id, out)
        }),
        "timer_getoverrun" | "__timer_getoverrun" => handler!(|uc, args| {
            let id = args.u32();
            let table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
            match table.entries.get(&id) {
                Some(entry) => Ret::U32(entry.overruns as u32),
                None => failed(uc, libc::EINVAL),
            }
        }),
        _ => None,
    }
}

/// Queries `(interval, remaining, expirations)` for `ITIMER_REAL` (0), `_VIRTUAL` (1), or `_PROF` (2).
pub(super) fn query_interval_timer(which: usize) -> (Duration, Duration, u64) {
    let table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
    let timer = &table.interval_timers[which];
    let now = interval_clock_now(timer.clock).unwrap_or(Duration::ZERO);
    let remaining = time_left(timer, now);
    (timer.interval, remaining, timer.expirations)
}

/// Told after the timer thread has counted the interval timers that were due.
#[cfg(test)]
static INTERVALS_COUNTED: Condvar = Condvar::new();

/// Waits until interval timer `which` has fired more than `seen` times.
///
/// False only in a hung run.
#[cfg(test)]
pub(super) fn wait_for_interval_expiry(which: usize, seen: u64) -> bool {
    let table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
    let (_table, limit) = INTERVALS_COUNTED
        .wait_timeout_while(table, Duration::from_secs(20), |table| {
            table.interval_timers[which].expirations <= seen
        })
        .unwrap_or_else(|poison| poison.into_inner());
    !limit.timed_out()
}

/// Updates an interval timer and returns its previous `(interval, remaining)` pair.
pub(super) fn arm_interval_timer(which: usize, next: Option<(Duration, Duration)>) -> (Duration, Duration) {
    let (table_lock, ready) = timers();
    let mut table = table_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let timer = &mut table.interval_timers[which];
    let now = interval_clock_now(timer.clock).unwrap_or(Duration::ZERO);
    let previous = (timer.interval, time_left(timer, now));
    if let Some((interval, initial)) = next {
        if initial.is_zero() {
            timer.interval = if which == 0 { Duration::ZERO } else { interval };
            timer.next_expiry = None;
            ready.notify_one();
        } else {
            timer.interval = interval;
            timer.next_expiry = Some(first_deadline(timer.clock, now, initial));
            ensure_timer_service();
            ready.notify_one();
        }
    }
    previous
}

fn timers() -> &'static (Mutex<TimerTable>, Condvar) {
    static TIMERS: OnceLock<(Mutex<TimerTable>, Condvar)> = OnceLock::new();
    TIMERS.get_or_init(|| {
        (
            Mutex::new(TimerTable {
                next_id: 1,
                entries: HashMap::new(),
                interval_timers: default_interval_timers(),
            }),
            Condvar::new(),
        )
    })
}

fn resolve_timer_clock(uc: &Uc, clock: i32) -> Result<i32, i32> {
    if clock >= 0 {
        match clock {
            libc::CLOCK_REALTIME
            | libc::CLOCK_MONOTONIC
            | libc::CLOCK_PROCESS_CPUTIME_ID
            | libc::CLOCK_THREAD_CPUTIME_ID
            | libc::CLOCK_BOOTTIME
            | libc::CLOCK_REALTIME_ALARM
            | libc::CLOCK_BOOTTIME_ALARM => {}
            libc::CLOCK_MONOTONIC_RAW | libc::CLOCK_REALTIME_COARSE | libc::CLOCK_MONOTONIC_COARSE => {
                return Err(libc::EOPNOTSUPP);
            }
            _ => return Err(libc::EINVAL),
        }
    }
    let effective = if clock == libc::CLOCK_THREAD_CPUTIME_ID {
        let tid = uc.get_data().identity.host_tid.load(Ordering::Acquire);
        let thread_tid = if tid != 0 { tid } else { unsafe { libc::gettid() } };
        ((!(thread_tid as u32)) << 3 | CPUCLOCK_PERTHREAD_SCHED) as i32
    } else {
        clock
    };
    let mut probe = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { libc::clock_gettime(effective, &mut probe) } != 0 {
        return Err(last_errno());
    }
    Ok(effective)
}

pub(super) fn clock_now(clock: i32) -> Option<Duration> {
    let mut current = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { libc::clock_gettime(clock, &mut current) } != 0 {
        return None;
    }
    Some(Duration::new(
        current.tv_sec.max(0) as u64,
        current.tv_nsec.clamp(0, 999_999_999) as u32,
    ))
}

fn create_timer(uc: &Uc, clock: i32, event_address: u32, timer_out: u32, raw: bool) -> Ret {
    let effective_clock = match resolve_timer_clock(uc, clock) {
        Ok(resolved) => resolved,
        Err(error) => return failed(uc, error),
    };
    if timer_out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let (notify, signal, value, callback, custom_stack, target_handle) = if event_address == 0 {
        (SIGEV_SIGNAL, SIGALRM, 0, 0, None, None)
    } else {
        let memory = mem();
        let value = memory.read_u32(event_address);
        let signal = memory.read_u32(event_address + 4);
        let notify = memory.read_u32(event_address + 8) as i32;
        match notify {
            SIGEV_NONE => (SIGEV_NONE, 0, value, 0, None, None),
            SIGEV_SIGNAL => {
                if signal == 0 || signal > 64 {
                    return failed(uc, libc::EINVAL);
                }
                (SIGEV_SIGNAL, signal, value, 0, None, None)
            }
            SIGEV_THREAD if !raw => {
                let callback = memory.read_u32(event_address + 12);
                let attributes = memory.read_u32(event_address + 16);
                if callback == 0 {
                    return failed(uc, libc::EINVAL);
                }
                let custom_stack = if attributes != 0 {
                    let base = memory.read_u32(attributes + 4);
                    let size = memory.read_u32(attributes + 8);
                    if base != 0 {
                        if size < MINIMUM_CUSTOM_STACK
                            || ((base | size) & (PAGE - 1)) != 0
                            || !layout().mapped(base, u64::from(base) + u64::from(size))
                        {
                            return failed(uc, libc::EINVAL);
                        }
                        Some((base, size))
                    } else {
                        None
                    }
                } else {
                    None
                };
                (SIGEV_THREAD, 0, value, callback, custom_stack, None)
            }
            SIGEV_THREAD_ID => {
                let tid = memory.read_u32(event_address + 12) as i32;
                let Some(target) = threads::identity_by_tid(tid) else {
                    return failed(uc, libc::EINVAL);
                };
                if signal == 0 || signal > 64 {
                    return failed(uc, libc::EINVAL);
                }
                (SIGEV_THREAD_ID, signal, value, 0, None, Some(target.handle))
            }
            _ => return failed(uc, libc::EINVAL),
        }
    };

    let mut table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    table.entries.insert(
        id,
        TimerEntry {
            clock: effective_clock,
            arm_clock: effective_clock,
            notify,
            signal,
            value: if event_address == 0 { id } else { value },
            callback,
            custom_stack,
            target_handle,
            interval: Duration::ZERO,
            next_expiry: None,
            overruns: 0,
            callback_running: false,
            callback_pending: 0,
        },
    );
    mem().write_u32(timer_out, id);
    Ret::U32(0)
}

fn read_duration32(address: u32) -> Result<Duration, i32> {
    let seconds = mem().read_u32(address) as i32;
    let nanoseconds = mem().read_u32(address + 4) as i32;
    if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(libc::EINVAL);
    }
    Ok(Duration::new(seconds as u64, nanoseconds as u32))
}

fn write_itimerspec32(address: u32, interval: Duration, remaining: Duration) {
    let memory = mem();
    memory.write_u32(address, interval.as_secs().min(i32::MAX as u64) as u32);
    memory.write_u32(address + 4, interval.subsec_nanos());
    memory.write_u32(address + 8, remaining.as_secs().min(i32::MAX as u64) as u32);
    memory.write_u32(address + 12, remaining.subsec_nanos());
}

fn set_timer_time(uc: &Uc, id: u32, flags: i32, new_value: u32, old_value: u32) -> Ret {
    if new_value == 0 {
        return failed(uc, libc::EFAULT);
    }
    let interval = match read_duration32(new_value) {
        Ok(value) => value,
        Err(error) => return failed(uc, error),
    };
    let initial = match read_duration32(new_value + 8) {
        Ok(value) => value,
        Err(error) => return failed(uc, error),
    };
    let (table_lock, ready) = timers();
    let mut table = table_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(entry) = table.entries.get_mut(&id) else {
        return failed(uc, libc::EINVAL);
    };
    let old_now = clock_now(entry.arm_clock).unwrap_or(Duration::ZERO);
    if old_value != 0 {
        let remaining = entry
            .next_expiry
            .map_or(Duration::ZERO, |expiry| expiry.saturating_sub(old_now));
        write_itimerspec32(old_value, entry.interval, remaining);
    }
    entry.overruns = 0;
    if initial.is_zero() {
        entry.interval = Duration::ZERO;
        entry.next_expiry = None;
    } else {
        // Relative CLOCK_REALTIME timers measure elapsed time unaffected by wall-clock jumps.
        let use_absolute = (flags & TIMER_ABSTIME) != 0;
        entry.arm_clock = if !use_absolute && entry.clock == libc::CLOCK_REALTIME {
            libc::CLOCK_MONOTONIC
        } else {
            entry.clock
        };
        let now = clock_now(entry.arm_clock).unwrap_or(Duration::ZERO);
        entry.interval = interval;
        entry.next_expiry = Some(if use_absolute {
            initial
        } else {
            now.saturating_add(initial)
        });
        ensure_timer_service();
        ready.notify_one();
    }
    Ret::U32(0)
}

fn get_timer_time(uc: &Uc, id: u32, out: u32) -> Ret {
    if out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(entry) = table.entries.get(&id) else {
        return failed(uc, libc::EINVAL);
    };
    let now = clock_now(entry.arm_clock).unwrap_or(Duration::ZERO);
    let remaining = entry
        .next_expiry
        .map_or(Duration::ZERO, |expiry| expiry.saturating_sub(now));
    write_itimerspec32(out, entry.interval, remaining);
    Ret::U32(0)
}

fn ensure_timer_service() {
    static SERVICE: OnceLock<()> = OnceLock::new();
    SERVICE.get_or_init(|| {
        std::thread::Builder::new()
            .name("arm32-timers".into())
            .spawn(timer_service_loop)
            .expect("start the POSIX timer service");
    });
}

fn timer_service_loop() {
    let (table_lock, ready) = timers();
    loop {
        let due = {
            let mut table = table_lock.lock().unwrap_or_else(|poison| poison.into_inner());
            loop {
                let mut wait_duration: Option<Duration> = None;
                let mut any_due = false;
                for entry in table.entries.values() {
                    let Some(expiry) = entry.next_expiry else { continue };
                    let Some(now) = clock_now(entry.arm_clock) else {
                        continue;
                    };
                    if now >= expiry {
                        any_due = true;
                        break;
                    }
                    let mut remaining = expiry.saturating_sub(now);
                    if !matches!(entry.arm_clock, libc::CLOCK_MONOTONIC | libc::CLOCK_BOOTTIME) {
                        remaining = remaining.min(DYNAMIC_CLOCK_POLL_CAP);
                    }
                    wait_duration = Some(wait_duration.map_or(remaining, |current| current.min(remaining)));
                }
                if !any_due {
                    let (interval_due, interval_wait) = next_interval_wait(&table.interval_timers);
                    if interval_due {
                        any_due = true;
                    } else if let Some(delay) = interval_wait {
                        wait_duration = Some(wait_duration.map_or(delay, |current| current.min(delay)));
                    }
                }
                if any_due {
                    break;
                }
                match wait_duration {
                    None => table = ready.wait(table).unwrap_or_else(|poison| poison.into_inner()),
                    Some(delay) => {
                        table = ready
                            .wait_timeout(table, delay)
                            .unwrap_or_else(|poison| poison.into_inner())
                            .0;
                    }
                }
            }
            let mut deliveries = Vec::new();
            for (&id, entry) in &mut table.entries {
                let Some(expiry) = entry.next_expiry else { continue };
                let Some(now) = clock_now(entry.arm_clock) else {
                    entry.next_expiry = None;
                    continue;
                };
                if now < expiry {
                    continue;
                }
                let missed = if entry.interval.is_zero() {
                    entry.next_expiry = None;
                    0
                } else {
                    let elapsed = now.saturating_sub(expiry);
                    let extra = (elapsed.as_nanos() / entry.interval.as_nanos().max(1)) as i64;
                    entry.next_expiry = Some(if extra >= i64::from(u32::MAX) {
                        now.saturating_add(entry.interval)
                    } else {
                        expiry.saturating_add(entry.interval.saturating_mul((extra + 1) as u32))
                    });
                    extra.min(i32::MAX as i64) as i32
                };
                entry.overruns = missed;
                let metadata = SignalMetadata {
                    code: SI_TIMER,
                    timer_id: id,
                    overruns: missed,
                    value: entry.value,
                };
                match entry.notify {
                    SIGEV_SIGNAL => deliveries.push(TimerDelivery::ProcessSignal {
                        signal: entry.signal,
                        metadata,
                    }),
                    SIGEV_THREAD_ID => {
                        if let Some(target_handle) = entry.target_handle {
                            deliveries.push(TimerDelivery::ThreadSignal {
                                target_handle,
                                signal: entry.signal,
                                metadata,
                            });
                        }
                    }
                    SIGEV_THREAD => {
                        if entry.callback_running {
                            entry.callback_pending = entry.callback_pending.saturating_add(1);
                            entry.overruns = entry.overruns.saturating_add(1);
                        } else {
                            entry.callback_running = true;
                            deliveries.push(TimerDelivery::Thread {
                                id,
                                callback: entry.callback,
                                value: entry.value,
                                custom_stack: entry.custom_stack,
                            });
                        }
                    }
                    _ => {}
                }
            }
            for (signal, metadata) in collect_due_interval_timers(&mut table.interval_timers) {
                deliveries.push(TimerDelivery::ProcessSignal { signal, metadata });
            }
            #[cfg(test)]
            INTERVALS_COUNTED.notify_all();
            deliveries
        };
        for delivery in due {
            match delivery {
                TimerDelivery::ProcessSignal { signal, metadata } => {
                    let _ = signals::send_to_process(signal, Some(metadata));
                }
                TimerDelivery::ThreadSignal {
                    target_handle,
                    signal,
                    metadata,
                } => {
                    let _ = signals::send_with_metadata(target_handle, signal, Some(metadata));
                }
                TimerDelivery::Thread {
                    id,
                    callback,
                    value,
                    custom_stack,
                } => spawn_timer_callback(id, callback, value, custom_stack),
            }
        }
    }
}

fn spawn_timer_callback(id: u32, callback: u32, value: u32, custom_stack: Option<(u32, u32)>) {
    let cleanup = Box::new(move || on_timer_callback_finished(id));
    if threads::spawn_detached_with_cleanup(callback, value, custom_stack, Some(cleanup)).is_err() {
        let mut table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(entry) = table.entries.get_mut(&id) {
            entry.callback_running = false;
            entry.callback_pending = 0;
        }
    }
}

fn on_timer_callback_finished(id: u32) {
    let next = {
        let mut table = timers().0.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(entry) = table.entries.get_mut(&id) else {
            return;
        };
        if entry.callback_pending > 0 {
            entry.callback_pending -= 1;
            Some((entry.callback, entry.value, entry.custom_stack))
        } else {
            entry.callback_running = false;
            None
        }
    };
    if let Some((callback, value, custom_stack)) = next {
        spawn_timer_callback(id, callback, value, custom_stack);
    }
}
