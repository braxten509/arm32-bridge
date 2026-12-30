//! Dragging a `UIScrollView` with a finger: which way, how far, and what happens when it lets go.
//!
//! Used by `super::scroll_gestures` when the scroll view's own recognizer begins and goes on, by `scroll`
//! (`any_dragging`), by `screens::touch` (`finger_came`) and by `screens::views` (`forget_scrolling`).
//!
//! Uses `super::{helpers, scroll, scroll_bars, scroll_motion, scroll_zoom}`, `graphics::geometry`,
//! `screens::{gestures, touch, views}`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: speeds, whether a drag may begin, a finger that comes, dragging, letting go, and
//! how far content follows past its ends.

use std::collections::HashSet;
use std::sync::Mutex;

use super::helpers::{class_is, frame_of, get_flag, get_id, send_point, tell};
use super::keyboard_dismissal;
use super::scroll::{clamp_content_offset, content_offset_of, movable_axes, AXIS_HORIZONTAL, AXIS_VERTICAL};
use super::scroll_gestures::has_finger;
use super::scroll_motion::{
    self, coast_end, finish_slide, page_target, start_coast, start_slowing, start_turn, stop_coast, will_end_dragging,
};
use super::{refresh_control, scroll_bars, scroll_zoom};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::gestures::{self, Motion};
use crate::apple::screens::touch;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// Minimum release velocity in points/s required to start coasting.
const COAST_MIN_SPEED: f64 = 20.0;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
/// How much of a finger's way content follows right behind its end; less and less the farther it is pulled.
const RUBBER_BAND: f64 = 0.55;
const MOST_ANCESTORS: usize = 256;
/// Kept by a scroll view: the axis of its drag.
const AXIS: &str = "dragAxis";

/// The scroll views that a finger drags now.
static DRAGGED: Mutex<Option<HashSet<Id>>> = Mutex::new(None);
/// The scroll views that a finger that is still down stopped on their way, held until it is gone.
static CAUGHT: Mutex<Vec<Id>> = Mutex::new(Vec::new());

fn with_dragged<Answer>(work: impl FnOnce(&mut HashSet<Id>) -> Answer) -> Answer {
    let mut table = DRAGGED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.get_or_insert_with(HashSet::new))
}

/// Reports whether any finger is currently dragging a scroll view.
pub(super) fn any_dragging() -> bool {
    with_dragged(|dragged| !dragged.is_empty())
}

fn is_dragged(scroll: Id) -> bool {
    with_dragged(|dragged| dragged.contains(&scroll))
}

/// Lets go of what is kept about a scroll view that ends.
pub(crate) fn forget_scrolling(view: Id) {
    with_dragged(|dragged| dragged.remove(&view));
    scroll_motion::forget(view);
    scroll_zoom::forget(view);
}

/// The scroll views around a view, itself included, from the inside out.
fn scroll_views_around(view: Id) -> Vec<Id> {
    let mut list = Vec::new();
    let mut current = view;
    for _ in 0..MOST_ANCESTORS {
        if current == 0 {
            break;
        }
        if class_is(current, "UIScrollView") {
            list.push(current);
        }
        current = view_state(current).superview;
    }
    list
}

/// Stops the scroll views around `view` that coast when a finger comes; true if it caught one.
///
/// What lies under such a finger hears nothing of it. Scroll views elsewhere go on.
pub(crate) fn finger_came(view: Id) -> bool {
    if !scroll_motion::any_coasting() && !scroll_motion::any_sliding() {
        return false;
    }
    let mut has_caught = false;
    for scroll in scroll_views_around(view) {
        if !get_flag(scroll, "scrollEnabled", true) {
            continue;
        }
        if get_flag(scroll, "decelerating", false) {
            let mut caught = CAUGHT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if !caught.contains(&scroll) {
                caught.push(counted::retain(scroll));
            }
            drop(caught);
            has_caught = true;
            stop_coast(scroll);
        }
        finish_slide(scroll);
    }
    has_caught
}

/// Lets scroll views that a finger caught on their way come to rest once it is gone without a drag.
///
/// Caught past an end they spring back, and caught between two pages they go on to the nearest.
pub(crate) fn finger_left() {
    let caught = std::mem::take(&mut *CAUGHT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    for scroll in caught {
        if has_finger(scroll) {
            CAUGHT
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(scroll);
            continue;
        }
        if !get_flag(scroll, "decelerating", false) {
            come_to_rest(scroll);
        }
        counted::release(scroll);
    }
}

fn come_to_rest(scroll: Id) {
    let offset = content_offset_of(scroll);
    if get_flag(scroll, "pagingEnabled", false) {
        let page = page_target(scroll, drag_axis(scroll), Point::default());
        if page != offset {
            start_turn(scroll, Point::default(), page);
        }
    } else if clamp_content_offset(scroll, offset) != offset {
        start_coast(scroll, Point::default());
    }
}

// ----- Whether a drag may begin -----

/// A way in window points, measured along the scroll view's own content.
///
/// Games lay a table on its side to get a row that scrolls sideways, so its own turn counts too.
fn way_in_content(scroll: Id, way: Point) -> Point {
    let (start, end) = (
        touch::point_in_view(scroll, Point::default()),
        touch::point_in_view(scroll, way),
    );
    Point {
        x: end.x - start.x,
        y: end.y - start.y,
    }
}

fn axis_of(way: Point) -> u8 {
    if way.x.abs() > way.y.abs() {
        AXIS_HORIZONTAL
    } else {
        AXIS_VERTICAL
    }
}

/// How far a scroll view can still go along an axis for a finger that goes this way.
fn is_at_end(scroll: Id, axis: u8, way: Point) -> bool {
    let offset = content_offset_of(scroll);
    let far = |distance: f64| -distance.signum() * f64::INFINITY;
    let most = clamp_content_offset(
        scroll,
        Point {
            x: far(way.x),
            y: far(way.y),
        },
    );
    if axis == AXIS_HORIZONTAL {
        most.x == offset.x
    } else {
        most.y == offset.y
    }
}

/// Whether the fingers went along a way the content can scroll.
///
/// At its end a scroll view leaves the finger to one around it that goes on the same way.
pub(super) fn may_begin(scroll: Id, motion: &Motion) -> bool {
    let finger = Point {
        x: motion.now.x - motion.start.x,
        y: motion.now.y - motion.start.y,
    };
    let way = way_in_content(scroll, finger);
    let axis = axis_of(way);
    if movable_axes(scroll) & axis == 0 {
        return false;
    }
    let goes_on_outside = || {
        scroll_views_around(view_state(scroll).superview).iter().any(|&outer| {
            let way = way_in_content(outer, finger);
            let axis = axis_of(way);
            get_flag(outer, "scrollEnabled", true) && movable_axes(outer) & axis != 0 && !is_at_end(outer, axis, way)
        })
    };
    property_set(scroll, AXIS, u64::from(axis));
    !(is_at_end(scroll, axis, way) && goes_on_outside())
}

/// Whether the views that already heard of these fingers let the scroll view have them.
pub(super) fn content_lets_go(scroll: Id, fingers: &[i32]) -> bool {
    fingers
        .iter()
        .filter_map(|&finger| touch::heard_by(finger))
        .all(|view| {
            view == scroll
                || get_flag(scroll, "canCancelContentTouches", true)
                    && runtime::send(scroll, "touchesShouldCancelInContentView:", &[view]) & 0xFF != 0
        })
}

// ----- Dragging -----

/// Follows the scroll view's own recognizer: a drag that begins, goes on or ends.
pub(super) fn dragged(scroll: Id, motion: &Motion) {
    match motion.state {
        gestures::BEGAN => {
            with_dragged(|dragged| dragged.insert(scroll));
            property_set(scroll, "dragging", 1);
            tell(get_id(scroll, "delegate"), "scrollViewWillBeginDragging:", &[scroll]);
            super::swipe_actions::close_open(scroll);
            keyboard_dismissal::drag_began(scroll);
            scroll_bars::scrolling_began(scroll);
            follow(scroll, motion, false);
        }
        gestures::CHANGED if is_dragged(scroll) => follow(scroll, motion, true),
        gestures::ENDED => let_go(scroll, motion.velocity),
        gestures::CANCELLED => let_go(scroll, Point::default()),
        _ => {}
    }
}

fn follow(scroll: Id, motion: &Motion, keeps_lock: bool) {
    // Two fingers that zoom place the content themselves.
    if scroll_zoom::is_pinched(scroll) {
        return;
    }
    let mut way = way_in_content(scroll, motion.step);
    if keeps_lock && get_flag(scroll, "directionalLockEnabled", false) {
        (way.x, way.y) = match drag_axis(scroll) {
            AXIS_HORIZONTAL => (way.x, 0.0),
            _ => (0.0, way.y),
        };
    }
    send_point(scroll, "setContentOffset:", dragged_offset(scroll, way));
    keyboard_dismissal::finger_moved(scroll, motion.now);
}

fn drag_axis(scroll: Id) -> u8 {
    property_get(scroll, AXIS).unwrap_or(0) as u8
}

fn let_go(scroll: Id, velocity: Point) {
    if !with_dragged(|dragged| dragged.remove(&scroll)) {
        return;
    }
    property_set(scroll, "dragging", 0);
    refresh_control::finger_let_go(scroll);
    let paging = get_flag(scroll, "pagingEnabled", false);
    let offset = content_offset_of(scroll);
    let speed = way_in_content(scroll, velocity);
    let is_fast = speed.x.hypot(speed.y) >= COAST_MIN_SPEED;
    let velocity = if is_fast {
        Point {
            x: -speed.x,
            y: -speed.y,
        }
    } else {
        Point::default()
    };
    let target = if paging {
        page_target(scroll, drag_axis(scroll), velocity)
    } else {
        coast_end(scroll, velocity)
    };
    let chosen = if paging {
        target
    } else {
        let in_milliseconds = Point {
            x: velocity.x / MILLISECONDS_PER_SECOND,
            y: velocity.y / MILLISECONDS_PER_SECOND,
        };
        will_end_dragging(scroll, in_milliseconds, target)
    };
    let goes_on = chosen != offset;
    tell(
        get_id(scroll, "delegate"),
        "scrollViewDidEndDragging:willDecelerate:",
        &[scroll, usize::from(goes_on)],
    );
    if !goes_on {
        scroll_bars::scrolling_ended(scroll);
    } else if paging {
        start_turn(scroll, velocity, target);
    } else if chosen != target {
        start_slowing(scroll, clamp_content_offset(scroll, chosen));
    } else {
        start_coast(scroll, velocity);
    }
}

// ----- How far content follows past its ends -----

/// The least and the greatest offset at which a scroll view rests.
pub(super) fn ends_of(view: Id) -> (Point, Point) {
    let at = |far: f64| clamp_content_offset(view, Point { x: far, y: far });
    (at(f64::NEG_INFINITY), at(f64::INFINITY))
}

/// Computes the next `contentOffset` for finger movement `delta` with UIKit rubber-banding.
fn dragged_offset(view: Id, delta: Point) -> Point {
    let (offset, room) = (content_offset_of(view), frame_of(view).size);
    let (first, last) = ends_of(view);
    let axes = movable_axes(view);
    let along = |at: f64, by: f64, ends: (f64, f64), room: f64, axis: u8| -> f64 {
        let (low, high) = ends;
        if axes & axis == 0 || !get_flag(view, "bounces", true) {
            return (at - by).clamp(low, high);
        }
        let finger = if at > high {
            high + finger_pull(at - high, room)
        } else if at < low {
            low - finger_pull(low - at, room)
        } else {
            at
        };
        stretched(finger - by, ends, room)
    };
    Point {
        x: along(offset.x, delta.x, (first.x, last.x), room.width, AXIS_HORIZONTAL),
        y: along(offset.y, delta.y, (first.y, last.y), room.height, AXIS_VERTICAL),
    }
}

/// How far content is seen past its end when a finger pulls it `pulled` past there, in a view `room` long.
fn eased_pull(pulled: f64, room: f64) -> f64 {
    let room = room.max(1.0);
    room * (1.0 - 1.0 / (pulled * RUBBER_BAND / room + 1.0))
}

/// The other way round: how far a finger has pulled content that is seen `past` its end.
fn finger_pull(past: f64, room: f64) -> f64 {
    let room = room.max(1.0);
    let left = (room - past).max(1.0);
    past * room / (left * RUBBER_BAND)
}

/// Where content is that a finger pulls to `wanted`: past an end it follows less and less.
pub(super) fn stretched(wanted: f64, (low, high): (f64, f64), room: f64) -> f64 {
    if wanted > high {
        high + eased_pull(wanted - high, room)
    } else if wanted < low {
        low - eased_pull(low - wanted, room)
    } else {
        wanted
    }
}
