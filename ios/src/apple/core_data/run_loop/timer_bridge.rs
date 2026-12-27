//! Toll-free bridge between Foundation `NSTimer` and CoreFoundation `CFRunLoopTimer`.
//!
//! Used by `super::{mod, timer, timer_blocks}` and `crate::apple::core_data::core_foundation::{
//! run_loop_control, run_loop_sources}` so `CFRunLoopAddTimer` fires `NSTimer` instances,
//! `-[NSRunLoop addTimer:forMode:]` fires `CFRunLoopTimer` instances, and `CFRunLoopTimer*`
//! inspection/mutation functions accept either kind.
//!
//! Uses `super::{clock, loop_core, timer}`, `crate::apple::services::extras`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `CfTimer` state, creation and cleanup, scheduling/removal/containment,
//! invalidation, and `CFRunLoopTimer*` accessors.

use std::sync::Mutex;

use super::clock::now;
use super::loop_core::loop_of;
use super::timer::{
    release_held, schedule, take_state, timer, timer_runs_in_loop, with_membership, DisplayTiming, FrameRates, Timer,
    TimerState,
};
use super::STATE_OFFSET;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

const FAR_FUTURE_FIRE_DATE: f64 = 1.0e12;

/// CoreFoundation-specific state carried on a bridged `TimerState`.
#[derive(Clone, Copy, Default)]
pub struct CfTimer {
    pub order: isize,
    pub callout: Option<extern "C" fn(Id, usize)>,
    pub block: usize,
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

/// CoreFoundation callback resources taken once for release outside the timer lock.
pub(super) struct CfResources {
    release: Option<extern "C" fn(usize)>,
    info: usize,
    block: usize,
}

/// Creates a CoreFoundation-backed timer (`__CFRunLoopTimer`, a subclass of `NSTimer`).
pub(in crate::apple::core_data) fn create_cf_timer(class: Class, fire_date: f64, interval: f64, cf: CfTimer) -> Id {
    let object = runtime::alloc_instance(class);
    let clamped = interval.max(0.0);
    let state = TimerState {
        fire_at: now() + (fire_date - extras::now_since_2001()),
        interval: clamped,
        repeats: clamped > 0.0,
        target: 0,
        selector: 0,
        user_info: 0,
        valid: true,
        owner: None,
        paused: false,
        pass_argument: false,
        frames: 1,
        rates: FrameRates::default(),
        display_link: false,
        display_timing: DisplayTiming::default(),
        modes: Vec::new(),
        holds: false,
        firing: false,
        tolerance: 0.0,
        cf: Some(cf),
    };
    let boxed = Box::into_raw(Box::new(Timer(Mutex::new(state))));
    unsafe { *((object + STATE_OFFSET) as *mut *mut Timer) = boxed };
    counted::track(object, clean_up_cf_timer);
    object
}

fn clean_up_cf_timer(object: Id) {
    if let Some(owned) = take_state(object) {
        let resources = {
            let mut state = owned.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            take_cf_resources(&mut state.cf)
        };
        drop_cf_resources(resources);
    }
    runtime::object_finished(object);
}

pub(super) fn take_cf_resources(cf: &mut Option<CfTimer>) -> Option<CfResources> {
    let entry = cf.as_mut()?;
    let release = entry.release.take();
    let block = std::mem::take(&mut entry.block);
    if release.is_none() && block == 0 {
        return None;
    }
    Some(CfResources {
        release,
        info: entry.info,
        block,
    })
}

pub(super) fn drop_cf_resources(resources: Option<CfResources>) {
    if let Some(resources) = resources {
        if let Some(release) = resources.release {
            release(resources.info);
        }
        if resources.block != 0 {
            block_release(resources.block as *mut BlockHeader);
        }
    }
}

/// Releases deferred CoreFoundation resources after an invalidated timer's callback finishes.
pub(super) fn release_cf_if_invalid(object: Id) {
    let resources = {
        let mut state = timer(object);
        if state.valid || state.firing {
            None
        } else {
            take_cf_resources(&mut state.cf)
        }
    };
    drop_cf_resources(resources);
}

/// Schedules an `NSTimer` or `CFRunLoopTimer` onto `run_loop_id` in `mode`.
pub(in crate::apple::core_data) fn add_timer(run_loop_id: Id, timer_object: Id, mode: &str) {
    if run_loop_id == 0 || timer_object == 0 {
        return;
    }
    schedule(timer_object, loop_of(run_loop_id), mode);
}

/// Removes an `NSTimer` or `CFRunLoopTimer` from `mode` on `run_loop_id` without invalidating it.
pub(in crate::apple::core_data) fn remove_timer(run_loop_id: Id, timer_object: Id, mode: &str) {
    if run_loop_id == 0 || timer_object == 0 {
        return;
    }
    let from = loop_of(run_loop_id);
    let removed = {
        let mut list = from.timers.lock().unwrap();
        let mut state = timer(timer_object);
        if !state.owner.is_some_and(|owner| std::ptr::eq(owner, from)) {
            return;
        }
        let before = state.modes.len();
        state.modes.retain(|existing| existing != mode);
        if state.modes.is_empty() {
            state.owner = None;
            list.retain(|&item| item != timer_object);
        }
        before - state.modes.len()
    };
    for _ in 0..removed {
        counted::release(timer_object);
    }
}

/// Reports whether `timer_object` is valid and currently scheduled on `run_loop_id` in `mode`.
pub(in crate::apple::core_data) fn contains_timer(run_loop_id: Id, timer_object: Id, mode: &str) -> bool {
    if run_loop_id == 0 || timer_object == 0 {
        return false;
    }
    let target = loop_of(run_loop_id);
    let state = timer(timer_object);
    state.valid
        && state.owner.is_some_and(|owner| std::ptr::eq(owner, target))
        && state.modes.iter().any(|existing| existing == mode)
}

/// Invalidates an `NSTimer` or `CFRunLoopTimer`, removing it from its run loop and modes.
pub(in crate::apple::core_data) fn invalidate_timer(object: Id) {
    if object != 0 {
        invalidate_timer_if(object, |_| true);
    }
}

/// Invalidates the timer if its state is still `wanted` when its locks are held.
pub(super) fn invalidate_timer_if(object: Id, wanted: impl FnOnce(&TimerState) -> bool) {
    counted::retain(object);
    let taken = with_membership(object, |list, state| {
        if !wanted(state) {
            return None;
        }
        state.valid = false;
        if let Some(list) = list {
            list.retain(|&item| item != object);
        }
        let owner = state.owner.take();
        let removed_modes = std::mem::take(&mut state.modes).len();
        let held = std::mem::take(&mut state.holds).then_some((state.target, state.user_info));
        let cf_resources = if state.firing {
            None
        } else {
            take_cf_resources(&mut state.cf)
        };
        Some((owner, removed_modes, held, cf_resources))
    });
    if let Some((owner, removed_modes, held, cf_resources)) = taken {
        if let Some(run_loop) = owner {
            run_loop.notify();
        }
        release_held(held);
        drop_cf_resources(cf_resources);
        for _ in 0..removed_modes {
            counted::release(object);
        }
    }
    counted::release(object);
}

/// Returns whether an `NSTimer` or `CFRunLoopTimer` is still valid.
pub(in crate::apple::core_data) fn is_valid(object: Id) -> bool {
    object != 0 && timer(object).valid
}

/// Returns the repeat interval in seconds (0.0 for non-repeating timers).
pub(in crate::apple::core_data) fn interval(object: Id) -> f64 {
    if object == 0 {
        return 0.0;
    }
    let state = timer(object);
    if state.repeats {
        state.interval
    } else {
        0.0
    }
}

/// Returns whether an `NSTimer` or `CFRunLoopTimer` repeats.
pub(in crate::apple::core_data) fn does_repeat(object: Id) -> bool {
    object != 0 && timer(object).repeats
}

/// Returns the next fire date as `CFAbsoluteTime` (seconds since 2001-01-01), or 0.0 if invalid.
pub(in crate::apple::core_data) fn next_fire_date(object: Id) -> f64 {
    if object == 0 {
        return 0.0;
    }
    let state = timer(object);
    if !state.valid {
        return 0.0;
    }
    extras::now_since_2001() + (state.fire_at - now())
}

/// Updates the next fire date (as `CFAbsoluteTime`) and wakes the timer's run loop if scheduled.
pub(in crate::apple::core_data) fn set_next_fire_date(object: Id, fire_date: f64) {
    if object == 0 {
        return;
    }
    let owner = {
        let mut state = timer(object);
        if !state.valid {
            return;
        }
        state.fire_at = now() + (fire_date - extras::now_since_2001());
        state.owner
    };
    if let Some(run_loop) = owner {
        run_loop.notify();
    }
}

/// Returns the timer's scheduling order (0 for `NSTimer`).
pub(in crate::apple::core_data) fn order(object: Id) -> isize {
    if object == 0 {
        return 0;
    }
    timer(object).cf.map_or(0, |cf| cf.order)
}

/// Returns the timer's tolerance in seconds.
pub(in crate::apple::core_data) fn tolerance(object: Id) -> f64 {
    if object == 0 {
        return 0.0;
    }
    timer(object).tolerance
}

/// Sets the timer's tolerance, clamping positive values to at most half the repeat interval.
pub(in crate::apple::core_data) fn set_tolerance(object: Id, tolerance: f64) {
    if object == 0 {
        return;
    }
    let mut state = timer(object);
    state.tolerance = if state.repeats && state.interval > 0.0 && tolerance > state.interval * 0.5 {
        state.interval * 0.5
    } else {
        tolerance
    };
}

/// Copies the `CfTimer` metadata if `object` was created as a `CFRunLoopTimer`.
pub(in crate::apple::core_data) fn cf_state(object: Id) -> Option<CfTimer> {
    if object == 0 {
        return None;
    }
    timer(object).cf
}

/// Returns the earliest next fire date (`CFAbsoluteTime`) among valid timers in `mode`.
pub(in crate::apple::core_data) fn next_timer_fire_date(run_loop_id: Id, mode: &str) -> f64 {
    if run_loop_id == 0 {
        return FAR_FUTURE_FIRE_DATE;
    }
    let run_loop = loop_of(run_loop_id);
    let list = run_loop.timers.lock().unwrap();
    let earliest = list
        .iter()
        .filter_map(|&item| {
            let state = timer(item);
            (state.valid && timer_runs_in_loop(run_loop, &state.modes, mode)).then_some(state.fire_at)
        })
        .reduce(f64::min);
    match earliest {
        Some(fire_at) => extras::now_since_2001() + (fire_at - now()),
        None => FAR_FUTURE_FIRE_DATE,
    }
}

/// Collects every mode name in which `run_loop_id` currently has a valid timer.
pub(in crate::apple::core_data) fn timer_modes(run_loop_id: Id) -> Vec<String> {
    if run_loop_id == 0 {
        return Vec::new();
    }
    let run_loop = loop_of(run_loop_id);
    let list = run_loop.timers.lock().unwrap();
    let mut modes = Vec::new();
    for &item in list.iter() {
        let state = timer(item);
        if state.valid {
            modes.extend(state.modes.iter().cloned());
        }
    }
    modes
}
