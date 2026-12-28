//! Monotonic media clock (`CACurrentMediaTime`) and Core Animation lead clock.
//!
//! Used by `super::{loop_core, timer, register}`, `crate::loader::android`, `crate::fw::{animation,
//! gestures, uikit}`, and `crate::apple::core_data::progress`. Uses `super::loop_core::post_after`,
//! `crate::apple::graphics::animation::lead_changed`, `crate::loader::symbols::Registry`, and `libc`.
//!
//! Main parts, in order: clock constants and lead atomics, public `media_time`/`animation_time`/
//! `set_animation_lead`/`lead_with_extra` entry points, `register`, and private clock helpers.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use super::loop_core::post_after;
use crate::loader::symbols::Registry;

const NANOSECONDS_PER_SECOND: f64 = 1e9;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const MAX_LEAD_EXTRA_MS: f64 = 20.0;
const MAX_LEAD_SECONDS: f64 = 0.1;

static LEAD: AtomicU64 = AtomicU64::new(0);
static LAST_ANIMATION_TIME: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Per-thread animation lead override used by unit tests via [`with_animation_lead`].
    static LEAD_HERE: Cell<Option<f64>> = const { Cell::new(None) };
    /// What [`media_time`] gives this thread while a test holds it (`hold_media_time`).
    #[cfg(feature = "own_tests")]
    static HELD_HERE: Cell<Option<f64>> = const { Cell::new(None) };
}

/// Returns monotonic seconds matching `CACurrentMediaTime` (for touches, timers, and GL frames).
pub fn media_time() -> f64 {
    #[cfg(feature = "own_tests")]
    if let Some(held) = HELD_HERE.with(|cell| cell.get()) {
        return held;
    }
    now()
}

/// Returns Core Animation's monotonic layer clock (optionally offset by the presentation lead).
///
/// With `IOS_ANIM_LEAD=1`, this returns `media_time()` plus the measured present lead from
/// [`set_animation_lead`] and never moves backward when the lead shrinks. `CACurrentMediaTime`
/// and [`media_time`] always stay on the real monotonic clock.
pub fn animation_time() -> f64 {
    if let Some(lead) = LEAD_HERE.with(|cell| cell.get()) {
        return media_time() + lead;
    }
    if !lead_on() {
        return media_time();
    }
    // IEEE-754 bit patterns of positive floats preserve numerical order.
    let candidate_bits = (media_time() + f64::from_bits(LEAD.load(Ordering::Relaxed))).to_bits();
    f64::from_bits(
        LAST_ANIMATION_TIME
            .fetch_max(candidate_bits, Ordering::Relaxed)
            .max(candidate_bits),
    )
}

/// Updates the measured phone presentation lead in seconds when `IOS_ANIM_LEAD=1` is enabled.
pub fn set_animation_lead(seconds: f64) {
    if lead_on() && seconds.is_finite() {
        let lead = lead_with_extra(seconds, lead_extra_ms());
        if LEAD.swap(lead.to_bits(), Ordering::Relaxed) != lead.to_bits() {
            crate::log!("animation clock: lead {:.1} ms", lead * MILLISECONDS_PER_SECOND);
            // Re-arm any pending animation wakeups on the main thread for the updated lead.
            post_after(0.0, Box::new(crate::apple::graphics::animation::lead_changed));
        }
    }
}

/// Runs `make` with a thread-local animation clock lead override in unit tests.
#[cfg(feature = "own_tests")]
pub fn with_animation_lead<T>(lead: f64, make: impl FnOnce() -> T) -> T {
    let before = LEAD_HERE.with(|cell| cell.replace(Some(lead)));
    let made = make();
    LEAD_HERE.with(|cell| cell.set(before));
    made
}

/// Stops this thread's media clock an hour ahead until the guard drops.
///
/// A slow computer then can't move an animation on between a test's steps, and no other
/// test's tick, on the real clock, can finish it.
#[cfg(feature = "own_tests")]
pub fn hold_media_time() -> HeldMediaTime {
    const AHEAD_SECONDS: f64 = 3600.0;
    HELD_HERE.with(|cell| cell.set(Some(now() + AHEAD_SECONDS)));
    HeldMediaTime
}

/// Lets this thread's media clock run again when dropped (`hold_media_time`).
///
/// Only unit tests make one.
#[cfg(feature = "own_tests")]
pub struct HeldMediaTime;

#[cfg(feature = "own_tests")]
impl Drop for HeldMediaTime {
    fn drop(&mut self) {
        HELD_HERE.with(|cell| cell.set(None));
    }
}

/// Combines measured `lead` with `extra_ms` margin (`0..=20` ms), capped at `100` ms.
pub(crate) fn lead_with_extra(lead: f64, extra_ms: f64) -> f64 {
    (lead.max(0.0) + extra_ms.clamp(0.0, MAX_LEAD_EXTRA_MS) / MILLISECONDS_PER_SECOND).min(MAX_LEAD_SECONDS)
}

/// Registers `CACurrentMediaTime`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CACurrentMediaTime", current_media_time as usize);
}

pub(super) fn now() -> f64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timestamp) };
    timestamp.tv_sec as f64 + timestamp.tv_nsec as f64 / NANOSECONDS_PER_SECOND
}

fn lead_extra_ms() -> f64 {
    static EXTRA: OnceLock<f64> = OnceLock::new();
    *EXTRA.get_or_init(|| {
        std::env::var("IOS_ANIM_LEAD_EXTRA_MS")
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0.0)
    })
}

fn lead_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("IOS_ANIM_LEAD").is_ok_and(|value| value == "1"))
}

/// `CACurrentMediaTime`: returns monotonic seconds matching display-link timestamps.
extern "C" fn current_media_time() -> f64 {
    now()
}
