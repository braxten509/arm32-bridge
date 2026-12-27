//! Holding the thin bar of a scroll view and moving through the content with it.
//!
//! Used by `super::scroll_gestures`. Uses `super::{helpers, scroll, scroll_bars}`, `screens::{gestures, touch}`,
//! `services::haptics` and `shared::properties`.
//!
//! Main parts, in order: whether a finger is on a bar, and following it.

use super::helpers::{get_float, send_point, set_float};
use super::scroll::{clamp_content_offset, content_offset_of};
use super::scroll_bars::{bar_at, content_per_point, hold, Bar};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::gestures::{self, Motion};
use crate::apple::screens::touch;
use crate::apple::services::haptics::output::{self, Touch};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;

/// How long a finger rests on a bar before it has it.
pub(super) const HOLD_SECONDS: f64 = 0.12;
/// Kept by a scroll view: where the finger was last, and which bar it holds.
const LAST: &str = "barFinger";
const HELD: &str = "heldBar";
const TAP: Touch = Touch {
    intensity: 0.7,
    sharpness: 0.6,
};

/// Whether a finger that comes at `point` of the window is on a bar that is seen.
pub(super) fn takes(scroll: Id, point: Point) -> bool {
    bar_at(scroll, touch::point_in_view(scroll, point)).is_some()
}

/// Where a finger is along a bar, in what is seen of the scroll view.
fn along(scroll: Id, bar: &Bar, now: Point) -> f64 {
    let (at, offset) = (touch::point_in_view(scroll, now), content_offset_of(scroll));
    if bar.is_upright {
        at.y - offset.y
    } else {
        at.x - offset.x
    }
}

fn held_bar(scroll: Id) -> Option<&'static Bar> {
    // SAFETY: only the address of one of the two bars, which are constants that last, is ever kept there.
    property_get(scroll, HELD).and_then(|bar| unsafe { (bar as *const Bar).as_ref() })
}

/// Follows the recognizer for bars: a finger that has one, moves it, and lets go.
pub(super) fn moved(scroll: Id, motion: &Motion) {
    match motion.state {
        gestures::BEGAN => {
            let Some(bar) = bar_at(scroll, touch::point_in_view(scroll, motion.start)) else {
                return;
            };
            property_set(scroll, HELD, std::ptr::from_ref(bar) as u64);
            set_float(scroll, LAST, along(scroll, bar, motion.now));
            hold(scroll, bar, true);
            output::taps(&[(0.0, TAP)]);
        }
        gestures::CHANGED => {
            let Some(bar) = held_bar(scroll) else {
                return;
            };
            let now = along(scroll, bar, motion.now);
            let way = (now - get_float(scroll, LAST, now)) * content_per_point(scroll, bar);
            set_float(scroll, LAST, now);
            let mut offset = content_offset_of(scroll);
            if bar.is_upright {
                offset.y += way;
            } else {
                offset.x += way;
            }
            send_point(scroll, "setContentOffset:", clamp_content_offset(scroll, offset));
        }
        gestures::ENDED | gestures::CANCELLED | gestures::FAILED => {
            if let Some(bar) = held_bar(scroll) {
                property_set(scroll, HELD, 0);
                hold(scroll, bar, false);
            }
        }
        _ => {}
    }
}
