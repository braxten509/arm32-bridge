//! `CADisplayLink`: a timer paced to the screen's refresh, with its frame-rate settings.
//!
//! Used by `super::timer` (which registers it and fires it) and, for the refresh period, by the
//! graphics modules through `super`. Uses `super::timer` (the shared timer state), `super::clock`,
//! `super::loop_core`, `super::timer_bridge`, `crate::apple::shared::{object, sweeper}`, and
//! `crate::apple::graphics::vsync`.
//!
//! Main parts, in order: frame-rate and refresh-timing types, the screen's refresh period,
//! `register`, the rate arithmetic, and the `CADisplayLink` methods.

use std::sync::OnceLock;

use super::clock::now;
use super::loop_core::{loop_of, Loop};
use super::timer::{free_state, make_timer, schedule, timer, timer_invalidate, TimerState};
use super::timer_bridge::remove_timer;
use super::{mode_name, INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{Class, Id, Sel};

const DEFAULT_REFRESH_HZ: f64 = 60.0;

/// `CAFrameRateRange`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameRates {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

/// The refresh a link's latest callback was for, and the one it is scheduled for.
#[derive(Clone, Copy, Default)]
pub(super) struct DisplayTiming {
    timestamp: f64,
    pub(super) target: f64,
    duration: f64,
}

impl DisplayTiming {
    pub(super) fn on_grid(origin: f64, step: f64, current: f64, interval: f64) -> Self {
        use crate::apple::graphics::vsync::{last_on_grid, next_on_grid};

        Self {
            timestamp: last_on_grid(origin, step, current),
            target: next_on_grid(origin, step, current + (interval - step).max(0.0)),
            duration: step,
        }
    }
}

/// Returns the display refresh period in seconds (`IOS_REFRESH_HZ`, `IOS_SCREEN_HZ`, or 60 Hz).
pub fn refresh_seconds() -> f64 {
    static SECONDS: OnceLock<f64> = OnceLock::new();
    *SECONDS.get_or_init(|| {
        let hertz = refresh_hz(
            std::env::var("IOS_REFRESH_HZ").ok().as_deref(),
            std::env::var("IOS_SCREEN_HZ").ok().as_deref(),
        );
        crate::log!("graphics: display link at {hertz} Hz");
        1.0 / hertz
    })
}

/// Registers `CADisplayLink`.
pub(super) fn register() {
    let link = define_class("CADisplayLink", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_class(link, free_state);
    class_methods(
        link,
        &[("displayLinkWithTarget:selector:", display_link_with_target as usize)],
    );
    methods(
        link,
        &[
            ("addToRunLoop:forMode:", display_link_add_to_run_loop as usize),
            ("removeFromRunLoop:forMode:", display_link_remove as usize),
            ("invalidate", timer_invalidate as usize),
            ("setFrameInterval:", display_link_set_frame_interval as usize),
            ("frameInterval", display_link_frame_interval as usize),
            ("setPreferredFramesPerSecond:", display_link_set_preferred_fps as usize),
            ("preferredFramesPerSecond", display_link_preferred_fps as usize),
            ("setPreferredFrameRateRange:", display_link_set_rates as usize),
            ("preferredFrameRateRange", display_link_rates as usize),
            ("setPaused:", display_link_set_paused as usize),
            ("isPaused", display_link_paused as usize),
            ("timestamp", display_link_timestamp as usize),
            ("targetTimestamp", display_link_target_timestamp as usize),
            ("duration", display_link_duration as usize),
        ],
    );
}

/// Resolves the display link rate from test override, screen refresh rate, or 60 Hz default.
pub(super) fn refresh_hz(test_switch: Option<&str>, screen: Option<&str>) -> f64 {
    let valid = |text: Option<&str>| {
        text.and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|&hertz| hertz >= 1.0)
    };
    valid(test_switch).or(valid(screen)).unwrap_or(DEFAULT_REFRESH_HZ)
}

/// Computes display link interval, unlocking frame rates unless `IOS_FRAME_INTERVAL=1` is set.
pub(super) fn link_interval(refresh: f64, frames: isize, keep_game_choice: bool) -> f64 {
    if keep_game_choice {
        refresh * frames.max(1) as f64
    } else {
        refresh
    }
}

pub(super) extern "C" fn display_link_with_target(class: Class, _: Sel, target: Id, selector: Sel) -> Id {
    let link = make_timer(class, refresh_seconds(), target, selector, 0, true);
    let mut state = timer(link);
    state.display_link = true;
    let (origin, step) = crate::apple::graphics::vsync::grid();
    state.fire_at = crate::apple::graphics::vsync::next_on_grid(origin, step, now());
    drop(state);
    counted::autorelease(link)
}

pub(super) extern "C" fn display_link_add_to_run_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    schedule(this, loop_of(run_loop), &mode_name(mode));
}

/// Removes a display link from `mode` on `run_loop` without invalidating it.
pub(super) extern "C" fn display_link_remove(this: Id, _: Sel, run_loop: Id, mode: Id) {
    remove_timer(run_loop, this, &mode_name(mode));
}

fn keep_frame_interval() -> bool {
    static KEEP: OnceLock<bool> = OnceLock::new();
    *KEEP.get_or_init(|| std::env::var("IOS_FRAME_INTERVAL").is_ok_and(|value| value == "1"))
}

fn wake_owner(owner: Option<&'static Loop>) {
    if let Some(run_loop) = owner {
        run_loop.notify();
    }
}

/// Brings `fire_at` forward onto the vsync grid when a rate change shortens the interval.
fn reschedule_for_rate(state: &mut TimerState) -> Option<&'static Loop> {
    let (origin, step) = crate::apple::graphics::vsync::grid();
    let next = crate::apple::graphics::vsync::next_on_grid(origin, step, now() + (state.interval - step).max(0.0));
    if next < state.fire_at {
        state.fire_at = next;
    }
    (!state.paused && state.valid).then_some(state.owner).flatten()
}

extern "C" fn display_link_set_frame_interval(this: Id, _: Sel, frames: isize) {
    let owner = {
        let mut state = timer(this);
        state.frames = frames.max(1);
        state.interval = link_interval(refresh_seconds(), frames, keep_frame_interval());
        reschedule_for_rate(&mut state)
    };
    wake_owner(owner);
}

extern "C" fn display_link_frame_interval(this: Id, _: Sel) -> isize {
    timer(this).frames
}

extern "C" fn display_link_set_preferred_fps(this: Id, _: Sel, frames_per_second: isize) {
    let owner = {
        let mut state = timer(this);
        state.rates.preferred = frames_per_second as f32;
        if frames_per_second > 0 && keep_frame_interval() {
            state.interval = (1.0 / frames_per_second as f64).max(refresh_seconds());
        }
        reschedule_for_rate(&mut state)
    };
    wake_owner(owner);
}

extern "C" fn display_link_preferred_fps(this: Id, _: Sel) -> isize {
    timer(this).rates.preferred as isize
}

extern "C" fn display_link_set_rates(this: Id, _: Sel, rates: FrameRates) {
    let wanted = if rates.preferred > 0.0 {
        rates.preferred
    } else {
        rates.maximum
    } as isize;
    let owner = {
        let mut state = timer(this);
        state.rates = rates;
        if wanted > 0 && keep_frame_interval() {
            state.interval = (1.0 / wanted as f64).max(refresh_seconds());
        }
        reschedule_for_rate(&mut state)
    };
    wake_owner(owner);
}

extern "C" fn display_link_rates(this: Id, _: Sel) -> FrameRates {
    timer(this).rates
}

extern "C" fn display_link_set_paused(this: Id, _: Sel, paused: u8) {
    let owner = {
        let mut state = timer(this);
        let now_paused = paused != 0;
        let was_paused = std::mem::replace(&mut state.paused, now_paused);
        (was_paused && !now_paused && state.valid)
            .then_some(state.owner)
            .flatten()
    };
    wake_owner(owner);
}

extern "C" fn display_link_paused(this: Id, _: Sel) -> bool {
    timer(this).paused
}

/// Timestamp of the refresh that delivered the latest callback.
extern "C" fn display_link_timestamp(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.timestamp
}

/// The next refresh this link is scheduled to use.
extern "C" fn display_link_target_timestamp(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.target
}

extern "C" fn display_link_duration(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.duration
}
