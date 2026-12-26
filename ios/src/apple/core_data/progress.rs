//! `UIProgressView` stand-in with animated fill slides and track/progress styling properties.
//!
//! Used by `crate::fw::{register, pictures, storyboard}` to render progress bars and decode
//! storyboard progress attributes. Uses `crate::apple::shared::{object, properties}`,
//! `super::run_loop`, `crate::apple::graphics::pictures`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: default colour and animation constants, public registration and query
//! functions, shared property accessors, and private Objective-C method handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::run_loop;
use crate::apple::shared::object::{changing, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

/// Default track colour when no tint is set (`UIProgressViewStyleDefault`).
pub const TRACK: [f64; 4] = [0.72, 0.72, 0.72, 1.0];

/// Default completed-fill colour when no tint is set (`UIProgressViewStyleDefault`).
pub const DONE: [f64; 4] = [0.0, 122.0 / 255.0, 1.0, 1.0];

/// Duration in seconds of an animated fill change (`setProgress:animated:`).
const SLIDE_SECONDS: f64 = 0.25;
const REDRAW_STEP_SECONDS: f64 = 1.0 / 60.0;
const VIEW_INSTANCE_SIZE: usize = 8;

/// Active animated fill transitions keyed by bar ID: `(from_progress, start_time)`.
static SLIDING: Mutex<Option<HashMap<Id, (f64, f64)>>> = Mutex::new(None);

/// Registers the `UIProgressView` class and its progress and appearance methods.
pub fn register(_registry: &mut Registry) {
    let class = define_class("UIProgressView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithProgressViewStyle:", init_with_style as usize),
            ("progress", get_progress as usize),
            ("setProgress:", set_progress as usize),
            ("setProgress:animated:", set_progress_animated as usize),
            ("progressViewStyle", style as usize),
            ("setProgressViewStyle:", set_style as usize),
            ("progressTintColor", progress_tint as usize),
            ("setProgressTintColor:", set_progress_tint as usize),
            ("trackTintColor", track_tint as usize),
            ("setTrackTintColor:", set_track_tint as usize),
            ("progressImage", progress_image as usize),
            ("setProgressImage:", set_progress_image as usize),
            ("trackImage", track_image as usize),
            ("setTrackImage:", set_track_image as usize),
        ],
    );
}

/// Returns the stored progress value of `bar` in `0.0..=1.0`.
pub fn progress(bar: Id) -> f64 {
    property_get(bar, "progress").map_or(0.0, |bits| f32::from_bits(bits as u32) as f64)
}

/// Returns the fill fraction drawn at `now`, easing from the old value during animated updates.
pub fn shown_progress_at(bar: Id, now: f64) -> f64 {
    let target = progress(bar);
    match SLIDING
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|sliding| sliding.get(&bar).copied())
    {
        Some((from, start)) if now - start < SLIDE_SECONDS => {
            let fraction = ((now - start) / SLIDE_SECONDS).clamp(0.0, 1.0);
            from + (target - from) * (1.0 - (1.0 - fraction).powi(2))
        }
        _ => target,
    }
}

/// Returns the fill fraction `crate::apple::graphics::pictures` should draw now.
pub fn shown_progress(bar: Id) -> f64 {
    shown_progress_at(bar, run_loop::media_time())
}

/// Returns `((track_image, track_tint), (progress_image, progress_tint))` for `bar`.
pub fn parts(bar: Id) -> ((Id, Id), (Id, Id)) {
    (
        (get_id(bar, "trackImage"), get_id(bar, "trackTintColor")),
        (get_id(bar, "progressImage"), get_id(bar, "progressTintColor")),
    )
}

pub extern "C" fn set_progress(this: Id, _: Sel, value: f32) {
    let value = if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) };
    if let Some(sliding) = SLIDING.lock().unwrap().as_mut() {
        sliding.remove(&this);
    }
    property_set(this, "progress", value.to_bits() as u64);
}

define_property!(progress_tint, pub set_progress_tint, "progressTintColor", id, 0);
define_property!(track_tint, pub set_track_tint, "trackTintColor", id, 0);
define_property!(progress_image, pub set_progress_image, "progressImage", id, 0);
define_property!(track_image, pub set_track_image, "trackImage", id, 0);

/// Ends an active slide at `now` unless a newer slide started since and is still running.
pub(crate) fn slide_over(bar: Id, now: f64) {
    if let Some(sliding) = SLIDING.lock().unwrap().as_mut() {
        if sliding
            .get(&bar)
            .is_some_and(|&(_, start)| now - start >= SLIDE_SECONDS)
        {
            sliding.remove(&bar);
        }
    }
}

/// Starts sliding the drawn fill at `now` from its current visual position to `value`.
pub(crate) fn slide_to(bar: Id, value: f32, now: f64) {
    let from = shown_progress_at(bar, now);
    set_progress(bar, 0, value);
    if from != progress(bar) {
        SLIDING
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(bar, (from, now));
        redraw_until(bar, now + SLIDE_SECONDS);
    }
}

/// Schedules periodic redraws until an animated fill change finishes.
fn redraw_until(bar: Id, end: f64) {
    crate::apple::graphics::pictures::draw_soon();
    let now = run_loop::media_time();
    if now < end {
        run_loop::post_after(REDRAW_STEP_SECONDS, Box::new(move || redraw_until(bar, end)));
    } else {
        slide_over(bar, now);
    }
}

fn get_id(bar: Id, key: &'static str) -> Id {
    property_get(bar, key).unwrap_or(0) as Id
}

extern "C" fn get_progress(this: Id, _: Sel) -> f32 {
    progress(this) as f32
}

/// Updates progress immediately and slides the drawn fill when `animated` is true.
extern "C" fn set_progress_animated(this: Id, selector: Sel, value: f32, animated: bool) {
    if animated {
        changing(this, "progress", || slide_to(this, value, run_loop::media_time()));
    } else {
        changing(this, "progress", || set_progress(this, selector, value));
    }
}

extern "C" fn init_with_style(this: Id, _: Sel, style: isize) -> Id {
    let this = runtime::send(this, "init", &[]);
    property_set(this, "progressViewStyle", style as u64);
    this
}

extern "C" fn style(this: Id, _: Sel) -> isize {
    property_get(this, "progressViewStyle").unwrap_or(0) as isize
}

extern "C" fn set_style(this: Id, _: Sel, style: isize) {
    property_set(this, "progressViewStyle", style as u64);
}
