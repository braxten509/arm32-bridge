//! Timers that fire when a timebase reaches a time: run loop timers and dispatch timer sources.
//!
//! Used by `super::register` and `crate::apple::media::core_video` (`timebase_changed`). Uses the
//! clocks in `core_video` and the run loop and dispatch C functions by name.
//!
//! Main parts, in order: the timer list, `timebase_changed`, working out when to fire, `register`,
//! run loop timers, and dispatch sources.

use std::sync::{Mutex, MutexGuard};

use super::{release_any, retain_any};
use crate::apple::core_data::string;
use crate::apple::media::core_video::{effective_rate, timebase_time, CmTime};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{self, Registry};

const PARAMETER_MISSING: i32 = -12748;
const NOT_ADDED: i32 = -12749;
/// A run loop date so far off that the timer never fires.
const FAR_OFF: f64 = 1.0e11;

struct Timer {
    timebase: Id,
    timer: Id,
    /// A dispatch timer source rather than a run loop timer.
    source: bool,
    /// The timebase time to fire at; invalid while there is none.
    fire_at: CmTime,
}

static TIMERS: Mutex<Vec<Timer>> = Mutex::new(Vec::new());

fn timers() -> MutexGuard<'static, Vec<Timer>> {
    TIMERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The address of a function another part of the bridge provides to programs.
fn provided(name: &str) -> Option<usize> {
    symbols::lookup(name).map(|(address, _)| address)
}

/// Works out every timer's moment again after some timebase was steered.
pub(crate) fn timebase_changed() {
    let waiting: Vec<(Id, Id, bool, CmTime)> = timers()
        .iter()
        .filter(|timer| timer.fire_at.is_numeric())
        .map(|timer| (timer.timebase, timer.timer, timer.source, timer.fire_at))
        .collect();
    for (timebase, timer, source, fire_at) in waiting {
        set_wait(timer, source, seconds_until(timebase, fire_at));
    }
}

/// The host seconds until the timebase shows `fire_at`; `None` while it will not get there.
fn seconds_until(timebase: Id, fire_at: CmTime) -> Option<f64> {
    let rate = effective_rate(timebase);
    if rate == 0.0 || !fire_at.is_numeric() {
        return None;
    }
    let away = (fire_at.seconds() - timebase_time(timebase).seconds()) / rate;
    Some(away.max(0.0))
}

fn set_wait(timer: Id, source: bool, seconds: Option<f64>) {
    if source {
        let (Some(time), Some(set)) = (provided("dispatch_time"), provided("dispatch_source_set_timer")) else {
            return;
        };
        let time: extern "C" fn(u64, i64) -> u64 = unsafe { std::mem::transmute(time) };
        let set: extern "C" fn(Id, u64, u64, u64) = unsafe { std::mem::transmute(set) };
        let start = seconds.map_or(u64::MAX, |seconds| time(0, (seconds * 1.0e9) as i64));
        set(timer, start, u64::MAX, 0);
    } else {
        let (Some(now), Some(set)) = (
            provided("CFAbsoluteTimeGetCurrent"),
            provided("CFRunLoopTimerSetNextFireDate"),
        ) else {
            return;
        };
        let now: extern "C" fn() -> f64 = unsafe { std::mem::transmute(now) };
        let set: extern "C" fn(Id, f64) = unsafe { std::mem::transmute(set) };
        set(timer, seconds.map_or(FAR_OFF, |seconds| now() + seconds));
    }
}

/// Registers the timer functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMTimebaseAddTimer", add_run_loop_timer as usize),
        ("CMTimebaseRemoveTimer", remove as usize),
        ("CMTimebaseSetTimerNextFireTime", set_fire_time as usize),
        ("CMTimebaseSetTimerToFireImmediately", fire_now as usize),
        ("CMTimebaseAddTimerDispatchSource", add_source as usize),
        ("CMTimebaseRemoveTimerDispatchSource", remove as usize),
        ("CMTimebaseSetTimerDispatchSourceNextFireTime", set_fire_time as usize),
        ("CMTimebaseSetTimerDispatchSourceToFireImmediately", fire_now as usize),
    ] {
        registry.function(name, function);
    }
}

fn add(timebase: Id, timer: Id, source: bool) -> i32 {
    if timebase == 0 || timer == 0 {
        return PARAMETER_MISSING;
    }
    retain_any(timer);
    timers().push(Timer {
        timebase,
        timer,
        source,
        fire_at: CmTime::INVALID,
    });
    set_wait(timer, source, None);
    0
}

extern "C" fn add_run_loop_timer(timebase: Id, timer: Id, run_loop: Id) -> i32 {
    let status = add(timebase, timer, false);
    if status == 0 {
        if let Some(address) = provided("CFRunLoopAddTimer") {
            let add_timer: extern "C" fn(Id, Id, Id) = unsafe { std::mem::transmute(address) };
            add_timer(run_loop, timer, string::make("kCFRunLoopCommonModes"));
        }
    }
    status
}

extern "C" fn add_source(timebase: Id, source: Id) -> i32 {
    add(timebase, source, true)
}

extern "C" fn remove(timebase: Id, timer: Id) -> i32 {
    let found = {
        let mut list = timers();
        let place = list
            .iter()
            .position(|entry| entry.timebase == timebase && entry.timer == timer);
        place.map(|place| list.remove(place))
    };
    match found {
        Some(_) => {
            release_any(timer);
            0
        }
        None => NOT_ADDED,
    }
}

/// Remembers the timer's new moment and says whether it is a dispatch source.
fn remember(timebase: Id, timer: Id, fire_at: CmTime) -> Option<bool> {
    let mut list = timers();
    let entry = list
        .iter_mut()
        .find(|entry| entry.timebase == timebase && entry.timer == timer)?;
    entry.fire_at = fire_at;
    Some(entry.source)
}

extern "C" fn set_fire_time(timebase: Id, timer: Id, fire_at: CmTime, _flags: u32) -> i32 {
    match remember(timebase, timer, fire_at) {
        Some(source) => {
            set_wait(timer, source, seconds_until(timebase, fire_at));
            0
        }
        None => NOT_ADDED,
    }
}

/// Fires once right away; later steering of the timebase does not move it until a new time is set.
extern "C" fn fire_now(timebase: Id, timer: Id) -> i32 {
    match remember(timebase, timer, CmTime::INVALID) {
        Some(source) => {
            set_wait(timer, source, Some(0.0));
            0
        }
        None => NOT_ADDED,
    }
}
