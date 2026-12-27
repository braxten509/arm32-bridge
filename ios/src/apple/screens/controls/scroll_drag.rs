//! Finger-drag recognition, rubber-band overscroll, and touch-cancelling for `UIScrollView`.
//!
//! Used by `screens::touch` (`scroll_touch`, `ScrollVerdict`), sibling `scroll` (`any_dragging`),
//! and scroll-drag tests.
//!
//! Uses `super::{helpers, scroll, scroll_bars, scroll_motion}`, `core_data::run_loop`, `graphics::geometry`,
//! `screens::{touch, views}`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: pan slop and velocity constants, `ScrollDrag` and `ScrollVerdict` types,
//! `scroll_touch` entry point, sibling drag queries, and coordinate/rubber-band helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{get_flag, get_id, send_point, tell};
use super::scroll::{
    clamp_content_offset, content_offset_of, enclosing_scroll_views, movable_axes, AXIS_HORIZONTAL, AXIS_VERTICAL,
};
use super::scroll_bars;
use super::scroll_motion::{
    coast_end, page_target, start_coast, start_slowing, start_turn, stop_all_coasting, will_end_dragging,
};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::touch::{self, Phase};
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id};

/// Distance in points a finger may move before a scroll view takes over dragging.
const SCROLL_SLOP: f64 = 10.0;
/// Minimum release velocity in points/s required to start coasting.
const COAST_MIN_SPEED: f64 = 20.0;
const MIN_VELOCITY_SECONDS: f64 = 1e-4;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const RUBBER_BAND_FACTOR: f64 = 2.0;

static SCROLL_DRAGS: Mutex<Option<HashMap<i32, ScrollDrag>>> = Mutex::new(None);

/// Active drag tracking state for a single finger touching inside a scroll view.
#[derive(Clone)]
pub(super) struct ScrollDrag {
    /// Enclosing scroll views, innermost first, paired with their movable axis bitmasks.
    candidates: Vec<(Id, u8)>,
    /// Scroll view currently dragging, or `0` until movement exceeds `SCROLL_SLOP`.
    view: Id,
    /// Active drag axis (`AXIS_HORIZONTAL` or `AXIS_VERTICAL`).
    axis: u8,
    start: Point,
    last: Point,
    last_time: f64,
    /// Smoothed finger speed in points/s, used to seed coasting or paging flicks.
    pub(super) velocity: Point,
    dragging: bool,
}

/// Decision a scroll view makes for a finger event before content views receive it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollVerdict {
    /// Touch continues normally to the content view.
    Pass,
    /// Scroll view just claimed the touch and the content view's touch should be cancelled.
    CancelNow,
    /// Scroll view already owns the drag so the content view receives nothing.
    Swallowed,
}

/// Processes a finger event before content delivery, claiming pan drags past `SCROLL_SLOP`.
///
/// Steps aside when `taken` indicates a gesture recognizer owns the finger, and checks
/// `canCancelContentTouches` when `content_heard` is true before cancelling content touches.
pub(crate) fn scroll_touch(
    view: Id,
    _touch: Id,
    finger: i32,
    phase: Phase,
    point: Point,
    taken: bool,
    content_heard: bool,
) -> ScrollVerdict {
    if taken {
        remove_drag(finger);
        return ScrollVerdict::Pass;
    }
    let now = run_loop::media_time();
    match phase {
        Phase::Began => {
            // A new finger stops any coasting, matching UIKit.
            stop_all_coasting();
            let candidates = enclosing_scroll_views(view);
            if candidates.is_empty() {
                remove_drag(finger);
                return ScrollVerdict::Pass;
            }
            SCROLL_DRAGS.lock().unwrap().get_or_insert_with(HashMap::new).insert(
                finger,
                ScrollDrag {
                    candidates,
                    view: 0,
                    axis: 0,
                    start: point,
                    last: point,
                    last_time: now,
                    velocity: Point::default(),
                    dragging: false,
                },
            );
            ScrollVerdict::Pass
        }
        Phase::Moved => {
            let Some(drag) = with_drag(finger, |entry| entry.clone()) else {
                return ScrollVerdict::Pass;
            };
            if drag.dragging {
                let mut delta = finger_motion(drag.view, drag.last, point);
                if get_flag(drag.view, "directionalLockEnabled", false) {
                    (delta.x, delta.y) = match drag.axis {
                        AXIS_HORIZONTAL => (delta.x, 0.0),
                        _ => (0.0, delta.y),
                    };
                }
                let velocity = drag_velocity(&drag, delta, now);
                send_point(drag.view, "setContentOffset:", dragged_offset(drag.view, delta));
                with_drag(finger, |entry| {
                    entry.last = point;
                    entry.last_time = now;
                    entry.velocity = velocity;
                });
                return ScrollVerdict::Swallowed;
            }
            with_drag(finger, |entry| {
                entry.last = point;
                entry.last_time = now;
            });
            // The innermost scroll view whose slop is crossed on a movable axis wins.
            let mut past_slop = false;
            let mut chosen = None;
            for &(scroll, axes) in &drag.candidates {
                let moved = finger_motion(scroll, drag.start, point);
                let horizontal = moved.x.abs() > moved.y.abs();
                let (axis, distance) = if horizontal {
                    (AXIS_HORIZONTAL, moved.x.abs())
                } else {
                    (AXIS_VERTICAL, moved.y.abs())
                };
                if distance <= SCROLL_SLOP {
                    continue;
                }
                past_slop = true;
                if axes & axis != 0 {
                    chosen = Some((scroll, axis));
                    break;
                }
            }
            let Some((scroll, axis)) = chosen else {
                if past_slop {
                    remove_drag(finger);
                }
                return ScrollVerdict::Pass;
            };
            if content_heard
                && (!get_flag(scroll, "canCancelContentTouches", true)
                    || runtime::send(scroll, "touchesShouldCancelInContentView:", &[view]) & 0xFF == 0)
            {
                remove_drag(finger);
                return ScrollVerdict::Pass;
            }
            let delta = finger_motion(scroll, drag.last, point);
            property_set(scroll, "dragging", 1);
            property_set(scroll, "tracking", 1);
            tell(get_id(scroll, "delegate"), "scrollViewWillBeginDragging:", &[scroll]);
            super::swipe_actions::close_open(scroll);
            scroll_bars::scrolling_began(scroll);
            send_point(scroll, "setContentOffset:", dragged_offset(scroll, delta));
            with_drag(finger, |entry| {
                entry.view = scroll;
                entry.axis = axis;
                entry.dragging = true;
            });
            ScrollVerdict::CancelNow
        }
        Phase::Ended | Phase::Cancelled => {
            let Some(drag) = remove_drag(finger) else {
                return ScrollVerdict::Pass;
            };
            if !drag.dragging {
                return ScrollVerdict::Pass;
            }
            let scroll = drag.view;
            property_set(scroll, "dragging", 0);
            property_set(scroll, "tracking", 0);
            let paging = get_flag(scroll, "pagingEnabled", false);
            let offset = content_offset_of(scroll);
            let velocity = Point {
                x: -drag.velocity.x,
                y: -drag.velocity.y,
            };
            let is_fast = velocity.x.hypot(velocity.y) >= COAST_MIN_SPEED;
            let velocity = if is_fast { velocity } else { Point::default() };
            let target = if paging {
                page_target(scroll, drag.axis, velocity)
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
            ScrollVerdict::Swallowed
        }
    }
}

/// Reports whether any tracked finger is currently dragging a scroll view.
pub(super) fn any_dragging() -> bool {
    SCROLL_DRAGS
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|table| table.values().any(|drag| drag.dragging))
}

/// Applies `function` to the active drag entry for `finger`, if present.
pub(super) fn with_drag<Result>(finger: i32, function: impl FnOnce(&mut ScrollDrag) -> Result) -> Option<Result> {
    SCROLL_DRAGS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get_mut(&finger)
        .map(function)
}

fn remove_drag(finger: i32) -> Option<ScrollDrag> {
    SCROLL_DRAGS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .remove(&finger)
}

/// Measures finger displacement from `from` to `to` in `scroll`'s superview coordinate space.
fn finger_motion(scroll: Id, from: Point, to: Point) -> Point {
    let parent = view_state(scroll).superview;
    if parent == 0 {
        return Point {
            x: to.x - from.x,
            y: to.y - from.y,
        };
    }
    let (start, end) = (touch::point_in_view(parent, from), touch::point_in_view(parent, to));
    Point {
        x: end.x - start.x,
        y: end.y - start.y,
    }
}

/// Updates smoothed drag velocity in points/s after moving `delta` at timestamp `now`.
fn drag_velocity(drag: &ScrollDrag, delta: Point, now: f64) -> Point {
    let elapsed = (now - drag.last_time).max(0.0);
    if elapsed <= MIN_VELOCITY_SECONDS {
        return drag.velocity;
    }
    let speed = Point {
        x: delta.x / elapsed,
        y: delta.y / elapsed,
    };
    Point {
        x: (drag.velocity.x + speed.x) / 2.0,
        y: (drag.velocity.y + speed.y) / 2.0,
    }
}

/// Computes the next `contentOffset` for finger movement `delta` with UIKit rubber-banding.
fn dragged_offset(view: Id, delta: Point) -> Point {
    let offset = content_offset_of(view);
    let edge_low = clamp_content_offset(
        view,
        Point {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
        },
    );
    let edge_high = clamp_content_offset(
        view,
        Point {
            x: f64::INFINITY,
            y: f64::INFINITY,
        },
    );
    let bounces = get_flag(view, "bounces", true);
    let axes = movable_axes(view);
    let along = |at: f64, by: f64, low: f64, high: f64, rubber: bool| -> f64 {
        if !rubber {
            return (at - by).clamp(low, high);
        }
        // Map past-edge offsets into finger points (2x stretch), apply delta, then map back.
        let finger = if at > high {
            high + RUBBER_BAND_FACTOR * (at - high)
        } else if at < low {
            low - RUBBER_BAND_FACTOR * (low - at)
        } else {
            at
        };
        let moved = finger - by;
        if moved > high {
            high + (moved - high) / RUBBER_BAND_FACTOR
        } else if moved < low {
            low - (low - moved) / RUBBER_BAND_FACTOR
        } else {
            moved
        }
    };
    Point {
        x: along(
            offset.x,
            delta.x,
            edge_low.x,
            edge_high.x,
            bounces && axes & AXIS_HORIZONTAL != 0,
        ),
        y: along(
            offset.y,
            delta.y,
            edge_low.y,
            edge_high.y,
            bounces && axes & AXIS_VERTICAL != 0,
        ),
    }
}
