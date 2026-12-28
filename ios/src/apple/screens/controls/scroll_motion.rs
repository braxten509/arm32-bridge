//! Animated slides, inertial coasting, bounce-back, and page settling for `UIScrollView`.
//!
//! Used by sibling `scroll` (`start_slide`, `finish_slide`, activity queries), `scroll_drag`
//! (release coasting, target-offset delegate calls, paging), and scroll-motion tests.
//!
//! Uses `super::{helpers, scroll, scroll_bars, scroll_physics}`, `core_data::run_loop`, `graphics::{animation, geometry,
//! pictures, vsync}`, `screens::views`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: timing and deceleration constants, `Slide`/`Coast` types and maps,
//! sibling activity/slide/coast/paging functions, and internal run-loop step helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{class_is, get_flag, get_float, get_id, send_point, tell};
use super::scroll::{clamp_content_offset, content_offset_of, movable_axes, AXIS_HORIZONTAL, AXIS_VERTICAL};
use super::scroll_bars;
use super::scroll_drag::ends_of;
use super::scroll_physics::Glide;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::Curve;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::pictures;
use crate::apple::graphics::vsync;
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Duration in seconds of an animated or bounce-back scroll slide.
const SLIDE_TIME: f64 = 0.3;
/// How a scroll that a game asked for speeds up and slows down.
const ANIMATION_CURVE: Curve = Curve([0.42, 0.0, 0.58, 1.0]);
/// `UIScrollViewDecelerationRateNormal`: velocity multiplier per millisecond.
pub(super) const COAST_RATE: f64 = 0.998;
/// Fallback frame step in seconds before display refresh cadence is known.
const COAST_STEP: f64 = 1.0 / 60.0;
/// Release velocity threshold in points/s (0.25 pt/ms) that advances a paging scroll view.
const PAGE_FLICK_SPEED: f64 = 250.0;

static SLIDES: Mutex<Option<HashMap<Id, Slide>>> = Mutex::new(None);
static COASTING: Mutex<Option<HashMap<Id, Coast>>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Slide {
    from: Point,
    to: Point,
    start: f64,
}

/// The movement of a scroll view a finger has let go of.
#[derive(Clone, Copy)]
struct Coast {
    across: Glide,
    down: Glide,
    start: f64,
    /// Where it was put last, and how far its content reached then.
    place: Point,
    ends: (Point, Point),
}

impl Coast {
    fn at(&self, time: f64) -> (Point, Point) {
        let ((x, speed_x), (y, speed_y)) = (self.across.at(time), self.down.at(time));
        (Point { x, y }, Point { x: speed_x, y: speed_y })
    }

    fn rest(&self) -> Point {
        Point {
            x: self.across.rest(),
            y: self.down.rest(),
        }
    }
}

/// How a movement with `velocity` from where `view` is now goes on.
fn coast_from(view: Id, velocity: Point) -> Coast {
    let (place, ends) = (content_offset_of(view), ends_of(view));
    let rate = get_float(view, "decelerationRate", COAST_RATE);
    let axes = if get_flag(view, "bounces", true) {
        movable_axes(view)
    } else {
        0
    };
    Coast {
        across: Glide::new(
            place.x,
            velocity.x,
            (ends.0.x, ends.1.x),
            rate,
            axes & AXIS_HORIZONTAL != 0,
        ),
        down: Glide::new(
            place.y,
            velocity.y,
            (ends.0.y, ends.1.y),
            rate,
            axes & AXIS_VERTICAL != 0,
        ),
        start: run_loop::media_time(),
        place,
        ends,
    }
}

/// Forgets the movement of a scroll view that ends.
pub(super) fn forget(view: Id) {
    COASTING.lock().unwrap().as_mut().and_then(|table| table.remove(&view));
    SLIDES.lock().unwrap().as_mut().and_then(|table| table.remove(&view));
    if class_is(view, "UITableView") {
        crate::apple::screens::tables::clear_scroll_target(view);
    }
}

/// Reports whether `view` has an active animated scroll slide.
pub(super) fn is_sliding(view: Id) -> bool {
    SLIDES
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|table| table.contains_key(&view))
}

/// Reports whether `view` is currently coasting after a drag.
pub(super) fn is_coasting(view: Id) -> bool {
    COASTING
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|table| table.contains_key(&view))
}

/// Stops any active slide or inertial coasting on `view`.
pub(super) fn stop_motion(view: Id) {
    finish_slide(view);
    stop_coast(view);
}

/// Reports whether any scroll view is currently coasting.
pub(super) fn any_coasting() -> bool {
    COASTING.lock().unwrap().as_ref().is_some_and(|table| !table.is_empty())
}

/// Reports whether any scroll view has an active animated or settling slide.
pub(super) fn any_sliding() -> bool {
    SLIDES.lock().unwrap().as_ref().is_some_and(|table| !table.is_empty())
}

/// Begins sliding `view` smoothly from its current offset to `to`.
pub(super) fn start_slide(view: Id, to: Point) {
    if class_is(view, "UITableView") {
        crate::apple::screens::tables::clear_scroll_target(view);
    }
    finish_slide(view);
    stop_coast(view);
    let slide = Slide {
        from: content_offset_of(view),
        to,
        start: run_loop::media_time(),
    };
    SLIDES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(view, slide);
    run_loop::post_after(frame_delay(), Box::new(move || slide_tick(view)));
}

/// Updates the destination of an active slide on `view` without restarting its timing.
pub(in crate::apple::screens) fn update_slide_target(view: Id, to: Point) {
    if let Some(slide) = SLIDES.lock().unwrap().as_mut().and_then(|table| table.get_mut(&view)) {
        slide.to = to;
    }
}

/// Advances an active slide to `now` along its curve, returning `false` once finished.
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
    let eased = ANIMATION_CURVE.at(fraction);
    let at = Point {
        x: slide.from.x + (slide.to.x - slide.from.x) * eased,
        y: slide.from.y + (slide.to.y - slide.from.y) * eased,
    };
    send_point(view, "setContentOffset:", at);
    if class_is(view, "UITableView") {
        crate::apple::screens::tables::adjust_scroll_target(view, fraction >= 1.0);
    }
    if fraction >= 1.0 {
        finish_slide(view);
        return false;
    }
    true
}

/// Completes or cancels a slide on `view` and notifies its delegate.
pub(super) fn finish_slide(view: Id) {
    let slide = SLIDES.lock().unwrap().as_mut().and_then(|table| table.remove(&view));
    if slide.is_some() {
        tell(get_id(view, "delegate"), "scrollViewDidEndScrollingAnimation:", &[view]);
    }
}

/// Predicts the rest offset for a coast starting at `velocity` (points/s).
pub(super) fn coast_end(view: Id, velocity: Point) -> Point {
    coast_from(view, velocity).rest()
}

/// Invokes `-scrollViewWillEndDragging:withVelocity:targetContentOffset:` and returns the chosen target.
pub(super) fn will_end_dragging(view: Id, velocity: Point, target: Point) -> Point {
    let delegate = get_id(view, "delegate");
    let name = "scrollViewWillEndDragging:withVelocity:targetContentOffset:";
    // A collection view's layout chooses first, as those do that stop at whole cells.
    let mut chosen = super::collections::target_after_dragging(view, target, velocity);
    if delegate != 0 && runtime::responds(delegate, name) {
        let selector = runtime::sel(name);
        if let Some(imp) = runtime::imp_to_tell(delegate, selector) {
            let function: extern "C" fn(Id, Sel, Id, Point, *mut Point) = unsafe { std::mem::transmute(imp) };
            function(delegate, selector, view, velocity, &mut chosen);
        }
    }
    chosen
}

/// Begins inertial coasting on `view` at `velocity` (content points/s) on the main loop.
///
/// Past an end of its content it springs back.
pub(super) fn start_coast(view: Id, velocity: Point) {
    begin(view, coast_from(view, velocity));
}

/// Pulls `view` to the page that starts at `to`, from its present speed on.
pub(super) fn start_turn(view: Id, velocity: Point, to: Point) {
    let coast = coast_from(view, velocity);
    begin(
        view,
        Coast {
            across: Glide::to(coast.place.x, velocity.x, to.x),
            down: Glide::to(coast.place.y, velocity.y, to.y),
            ..coast
        },
    );
}

/// Slows `view` down so that it stops at `to`, which its delegate chose.
pub(super) fn start_slowing(view: Id, to: Point) {
    let coast = coast_from(view, Point::default());
    let rate = get_float(view, "decelerationRate", COAST_RATE);
    begin(
        view,
        Coast {
            across: Glide::slowing_to(coast.place.x, to.x, rate),
            down: Glide::slowing_to(coast.place.y, to.y, rate),
            ..coast
        },
    );
}

fn begin(view: Id, coast: Coast) {
    property_set(view, "decelerating", 1);
    tell(get_id(view, "delegate"), "scrollViewWillBeginDecelerating:", &[view]);
    COASTING
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(view, coast);
    run_loop::post_after(frame_delay(), Box::new(move || coast_tick(view)));
}

/// Advances an active coast to `now`, returning `false` once it rests.
pub(super) fn coast_step(view: Id, now: f64) -> bool {
    let coast_of = |table: &Option<HashMap<Id, Coast>>| table.as_ref().and_then(|table| table.get(&view)).copied();
    let Some(mut coast) = coast_of(&COASTING.lock().unwrap()) else {
        return false;
    };
    if content_offset_of(view) != coast.place || ends_of(view) != coast.ends {
        // Someone moved it, or its content grew: on from here with the speed it has.
        let (_, velocity) = coast.at(now - coast.start);
        coast = Coast {
            start: now,
            ..coast_from(view, velocity)
        };
    }
    let time = (now - coast.start).max(0.0);
    let is_over = coast.across.is_over(time) && coast.down.is_over(time);
    let next = if is_over { coast.rest() } else { coast.at(time).0 };
    send_point(view, "setContentOffset:", next);
    if is_over {
        stop_coast(view);
        return false;
    }
    coast.place = content_offset_of(view);
    // (Its delegate can have stopped it just now.)
    if let Some(entry) = COASTING.lock().unwrap().as_mut().and_then(|table| table.get_mut(&view)) {
        *entry = coast;
        return true;
    }
    false
}

/// Stops every active coast and slide.
#[cfg(feature = "own_tests")]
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
pub(crate) fn frame_delay() -> f64 {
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

pub(super) fn stop_coast(view: Id) {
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
    scroll_bars::scrolling_ended(view);
    tell(get_id(view, "delegate"), "scrollViewDidEndDecelerating:", &[view]);
}
