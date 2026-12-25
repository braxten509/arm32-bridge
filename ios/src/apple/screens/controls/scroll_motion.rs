//! Animated slides, inertial coasting, bounce-back, and page settling for `UIScrollView`.
//!
//! Used by sibling `scroll` (`start_slide`, `finish_slide`, activity queries), `scroll_drag`
//! (release coasting, target-offset delegate calls, paging), and scroll-motion tests.
//!
//! Uses `super::{helpers, scroll}`, `core_data::run_loop`, `graphics::{geometry, pictures,
//! vsync}`, `screens::views`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: timing and deceleration constants, `Slide`/`Coast` types and maps,
//! sibling activity/slide/coast/paging functions, and internal run-loop step helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{get_id, send_point, tell};
use super::scroll::{clamp_content_offset, content_offset_of, AXIS_HORIZONTAL, AXIS_VERTICAL};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::pictures;
use crate::apple::graphics::vsync;
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Duration in seconds of an animated or bounce-back scroll slide.
const SLIDE_TIME: f64 = 0.3;
/// Speed threshold in points/s below which inertial coasting stops.
const COAST_STOP_SPEED: f64 = 5.0;
/// `UIScrollViewDecelerationRateNormal`: velocity multiplier per millisecond.
pub(super) const COAST_RATE: f64 = 0.998;
/// Fallback frame step in seconds before display refresh cadence is known.
const COAST_STEP: f64 = 1.0 / 60.0;
/// Release velocity threshold in points/s (0.25 pt/ms) that advances a paging scroll view.
const PAGE_FLICK_SPEED: f64 = 250.0;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

static SLIDES: Mutex<Option<HashMap<Id, Slide>>> = Mutex::new(None);
static COASTING: Mutex<Option<HashMap<Id, Coast>>> = Mutex::new(None);

/// Delegate notification sent when a scroll slide completes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SlideEnd {
    /// `-setContentOffset:animated:` calls `scrollViewDidEndScrollingAnimation:`.
    Animation,
    /// Bounce-back or page settle calls `scrollViewDidEndDecelerating:`.
    Deceleration,
}

#[derive(Clone, Copy)]
struct Slide {
    from: Point,
    to: Point,
    start: f64,
    end: SlideEnd,
}

#[derive(Clone, Copy)]
struct Coast {
    /// Content velocity in points/s (opposite the finger velocity).
    velocity: Point,
    last: f64,
}

/// Reports whether any scroll view is currently coasting.
pub(super) fn any_coasting() -> bool {
    COASTING.lock().unwrap().as_ref().is_some_and(|table| !table.is_empty())
}

/// Reports whether any scroll view has an active animated or settling slide.
pub(super) fn any_sliding() -> bool {
    SLIDES.lock().unwrap().as_ref().is_some_and(|table| !table.is_empty())
}

/// Reports whether any scroll view is running a deceleration slide (bounce or page settle).
pub(super) fn any_decelerating_slide() -> bool {
    SLIDES
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|table| table.values().any(|slide| slide.end == SlideEnd::Deceleration))
}

/// Reports whether `view` is currently in the free-coasting table.
#[cfg(test)]
pub(super) fn is_coasting(view: Id) -> bool {
    COASTING
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|table| table.contains_key(&view))
}

/// Begins sliding `view` smoothly from its current offset to `to`.
pub(super) fn start_slide(view: Id, to: Point, end: SlideEnd) {
    finish_slide(view);
    if end == SlideEnd::Deceleration {
        property_set(view, "decelerating", 1);
        tell(get_id(view, "delegate"), "scrollViewWillBeginDecelerating:", &[view]);
    }
    let slide = Slide {
        from: content_offset_of(view),
        to,
        start: run_loop::media_time(),
        end,
    };
    SLIDES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(view, slide);
    run_loop::post_after(frame_delay(), Box::new(move || slide_tick(view)));
}

/// Advances an active slide to `now` with cubic ease-out, returning `false` once finished.
pub(super) fn slide_step(view: Id, now: f64) -> bool {
    let Some(slide) = SLIDES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&view))
        .copied()
    else {
        return false;
    };
    let fraction = ((now - slide.start) / SLIDE_TIME).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - fraction).powi(3);
    let at = Point {
        x: slide.from.x + (slide.to.x - slide.from.x) * eased,
        y: slide.from.y + (slide.to.y - slide.from.y) * eased,
    };
    send_point(view, "setContentOffset:", at);
    if fraction >= 1.0 {
        finish_slide(view);
        return false;
    }
    true
}

/// Completes or cancels a slide on `view` and notifies its delegate.
pub(super) fn finish_slide(view: Id) {
    let Some(slide) = SLIDES.lock().unwrap().as_mut().and_then(|table| table.remove(&view)) else {
        return;
    };
    match slide.end {
        SlideEnd::Animation => drop(tell(
            get_id(view, "delegate"),
            "scrollViewDidEndScrollingAnimation:",
            &[view],
        )),
        SlideEnd::Deceleration => {
            property_set(view, "decelerating", 0);
            tell(get_id(view, "delegate"), "scrollViewDidEndDecelerating:", &[view]);
        }
    }
}

/// Predicts the clamped rest offset for a coast starting at `velocity` (points/s).
pub(super) fn coast_end(view: Id, velocity: Point) -> Point {
    let decay_rate = -MILLISECONDS_PER_SECOND * COAST_RATE.ln();
    let offset = content_offset_of(view);
    clamp_content_offset(
        view,
        Point {
            x: offset.x + velocity.x / decay_rate,
            y: offset.y + velocity.y / decay_rate,
        },
    )
}

/// Invokes `-scrollViewWillEndDragging:withVelocity:targetContentOffset:` and returns the chosen target.
pub(super) fn will_end_dragging(view: Id, velocity: Point, target: Point) -> Point {
    let delegate = get_id(view, "delegate");
    let name = "scrollViewWillEndDragging:withVelocity:targetContentOffset:";
    let mut chosen = target;
    if delegate != 0 && runtime::responds(delegate, name) {
        let selector = runtime::sel(name);
        if let Some(imp) = runtime::imp_for(delegate, selector) {
            let function: extern "C" fn(Id, Sel, Id, Point, *mut Point) = unsafe { std::mem::transmute(imp) };
            function(delegate, selector, view, velocity, &mut chosen);
        }
    }
    chosen
}

/// Begins inertial coasting on `view` at `velocity` (content points/s) on the main loop.
pub(super) fn start_coast(view: Id, velocity: Point) {
    property_set(view, "decelerating", 1);
    tell(get_id(view, "delegate"), "scrollViewWillBeginDecelerating:", &[view]);
    COASTING.lock().unwrap().get_or_insert_with(HashMap::new).insert(
        view,
        Coast {
            velocity,
            last: run_loop::media_time(),
        },
    );
    run_loop::post_after(frame_delay(), Box::new(move || coast_tick(view)));
}

/// Advances an active coast to `now`, returning `false` when speed drops below threshold or hits an edge.
pub(super) fn coast_step(view: Id, now: f64) -> bool {
    let Some(coast) = COASTING
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&view))
        .copied()
    else {
        return false;
    };
    let elapsed = (now - coast.last).max(0.0);
    let keep = COAST_RATE.powf(elapsed * MILLISECONDS_PER_SECOND);
    let velocity = Point {
        x: coast.velocity.x * keep,
        y: coast.velocity.y * keep,
    };
    let offset = content_offset_of(view);
    let next = clamp_content_offset(
        view,
        Point {
            x: offset.x + velocity.x * elapsed,
            y: offset.y + velocity.y * elapsed,
        },
    );
    send_point(view, "setContentOffset:", next);
    if velocity.x.hypot(velocity.y) < COAST_STOP_SPEED || content_offset_of(view) == offset {
        stop_coast(view);
        return false;
    }
    if let Some(entry) = COASTING.lock().unwrap().as_mut().and_then(|table| table.get_mut(&view)) {
        entry.velocity = velocity;
        entry.last = now;
    }
    true
}

/// Stops every active coast and slide when a new touch begins.
pub(super) fn stop_all_coasting() {
    let views: Vec<Id> = COASTING
        .lock()
        .unwrap()
        .as_ref()
        .map(|table| table.keys().copied().collect())
        .unwrap_or_default();
    for view in views {
        stop_coast(view);
    }
    let sliding: Vec<Id> = SLIDES
        .lock()
        .unwrap()
        .as_ref()
        .map(|table| table.keys().copied().collect())
        .unwrap_or_default();
    for view in sliding {
        finish_slide(view);
    }
}

/// Computes the page-aligned target offset after dragging a paging scroll view.
pub(super) fn page_target(view: Id, axis: u8, velocity: Point) -> Point {
    let size = view_state(view).frame.size;
    let offset = content_offset_of(view);
    let flicked = velocity.x.hypot(velocity.y) >= PAGE_FLICK_SPEED;
    let page = |at: f64, speed: f64, length: f64| {
        let pages = at / length;
        let whole = if flicked && speed > 0.0 {
            pages.ceil()
        } else if flicked && speed < 0.0 {
            pages.floor()
        } else {
            pages.round()
        };
        whole * length
    };
    let mut target = offset;
    if axis & AXIS_HORIZONTAL != 0 && size.width > 0.0 {
        target.x = page(offset.x, velocity.x, size.width);
    }
    if axis & AXIS_VERTICAL != 0 && size.height > 0.0 {
        target.y = page(offset.y, velocity.y, size.height);
    }
    clamp_content_offset(view, target)
}

fn slide_tick(view: Id) {
    pictures::draw_soon();
    if slide_step(view, run_loop::media_time()) {
        run_loop::post_after(frame_delay(), Box::new(move || slide_tick(view)));
    }
}

/// Returns the delay until the next display refresh grid tick (or 1/60 s before vsync is known).
pub(super) fn frame_delay() -> f64 {
    let now = run_loop::media_time();
    match vsync::grid() {
        (origin, step) if step > 0.0 => vsync::next_on_grid(origin, step, now) - now,
        _ => COAST_STEP,
    }
}

fn coast_tick(view: Id) {
    pictures::draw_soon();
    if coast_step(view, run_loop::media_time()) {
        run_loop::post_after(frame_delay(), Box::new(move || coast_tick(view)));
    }
}

fn stop_coast(view: Id) {
    let was_coasting = COASTING
        .lock()
        .unwrap()
        .as_mut()
        .map(|table| table.remove(&view).is_some())
        .unwrap_or(false);
    if !was_coasting {
        return;
    }
    property_set(view, "decelerating", 0);
    tell(get_id(view, "delegate"), "scrollViewDidEndDecelerating:", &[view]);
}
