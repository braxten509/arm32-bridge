//! What a scroll view needs to know of the recognizer that moves it: how the fingers went, and how fast.
//!
//! Used by `controls::{scroll_drag, scroll_gestures, scroll_zoom}`. Uses `super::{methods, state}` and
//! `graphics::geometry`.
//!
//! Main parts, in order: `Motion`, reading it, and starting a pinch at the size there is.

use super::methods::set_spread_value;
use super::state::{with, POSSIBLE};
use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::Id;

/// A recognizer's fingers, in window points.
#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    pub(crate) state: isize,
    /// Where the middle of the fingers was at first, and is now.
    pub(crate) start: Point,
    pub(crate) now: Point,
    /// How far it went with the last move.
    pub(crate) step: Point,
    pub(crate) velocity: Point,
    pub(crate) scale: f64,
    pub(crate) fingers: Vec<i32>,
}

pub(crate) fn motion_of(recognizer: Id) -> Motion {
    with(recognizer, |record| Motion {
        state: record.state,
        start: record.origin,
        now: if record.fingers.is_empty() {
            record.last.0
        } else {
            record.centroid()
        },
        step: record.last_step,
        velocity: record.velocity,
        scale: record.scale,
        fingers: record.fingers.keys().copied().collect(),
    })
    .unwrap_or_default()
}

/// Whether fingers are down that a recognizer may still follow, or follows.
pub(crate) fn watches_fingers(recognizer: Id) -> bool {
    with(recognizer, |record| {
        !record.fingers.is_empty() && (record.state == POSSIBLE || record.active())
    })
    .unwrap_or(false)
}

/// Lets a pinch that begins count from the size there is, without the way its fingers went until now.
pub(crate) fn count_from_here(pinch: Id) {
    with(pinch, |record| set_spread_value(record, 1.0));
}

/// Gives the fingers a speed, for tests of what happens once they let go.
#[cfg(feature = "own_tests")]
pub(crate) fn set_speed(recognizer: Id, velocity: Point) {
    with(recognizer, |record| record.velocity = velocity);
}
