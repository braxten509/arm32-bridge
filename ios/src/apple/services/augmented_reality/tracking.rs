//! Where the camera looks, from the phone's turning.
//!
//! Used by `session` for each picture. Uses `system`'s motion sensors and `super::vectors`.
//!
//! ARKit's world has y up. With `gravity` alignment it starts with the camera looking along -z; with
//! `gravityAndHeading` x is east and -z true to the compass; with `camera` it turns with the camera. The
//! camera stays at the world's zero, as the phone's moving through a room is not followed.
//!
//! Main parts, in order: `Zero`, `pose`, and the steps from the sensor's axes to ARKit's.

use super::configurations::GRAVITY;
use super::vectors::{self, Matrix};
use crate::apple::services::system;

/// `ARWorldAlignmentCamera`.
const WITH_CAMERA: isize = 2;
/// Below this much of the view lying level, the way ahead is read from the phone's top instead.
const LEVEL_ENOUGH: f32 = 0.3;

/// Where the world's zero lies.
#[derive(Clone, Copy)]
pub(super) struct Zero {
    /// How far the sensor's level axes are turned so that the first view looks along -z.
    pub turn: Option<f32>,
    /// What the game moved the world's zero by, applied to everything seen.
    pub moved: Matrix,
}

impl Default for Zero {
    fn default() -> Self {
        Zero {
            turn: None,
            moved: vectors::IDENTITY,
        }
    }
}

/// From the camera's axes (a phone on its side: x towards its bottom, y to its right) to the phone's.
fn camera_on_phone() -> Matrix {
    let mut turn = vectors::IDENTITY;
    turn[0] = [0.0, -1.0, 0.0, 0.0];
    turn[1] = [1.0, 0.0, 0.0, 0.0];
    turn
}

/// From the sensor's east, north and up to ARKit's x east, y up and -z north.
fn upright() -> Matrix {
    let mut turn = vectors::IDENTITY;
    turn[1] = [0.0, 0.0, -1.0, 0.0];
    turn[2] = [0.0, 1.0, 0.0, 0.0];
    turn
}

/// The turn around up that brings what the first view looked at to the sensor's north.
fn turn_to_north(phone: &Matrix) -> f32 {
    // The camera looks out of the phone's back.
    let ahead = [-phone[2][0], -phone[2][1], -phone[2][2]];
    let level = [ahead[0], ahead[1]];
    let level = if level[0].hypot(level[1]) >= LEVEL_ENOUGH {
        level
    } else {
        // Looking down the phone's top is ahead, looking up its bottom.
        let way = if ahead[2] < 0.0 { 1.0 } else { -1.0 };
        [way * phone[1][0], way * phone[1][1]]
    };
    level[0].atan2(level[1])
}

fn about_up(angle: f32) -> Matrix {
    let (sine, cosine) = angle.sin_cos();
    let mut turn = vectors::IDENTITY;
    turn[0] = [cosine, sine, 0.0, 0.0];
    turn[1] = [-sine, cosine, 0.0, 0.0];
    turn
}

/// The camera's place in the world at `time`, once the sensors have told it.
pub(super) fn pose(zero: &mut Zero, alignment: isize, time: f64) -> Option<Matrix> {
    if alignment == WITH_CAMERA {
        return Some(zero.moved);
    }
    let heading = alignment != GRAVITY;
    let phone = vectors::from_quaternion(system::attitude_near(heading, time)?);
    let level = if heading {
        phone
    } else {
        let turn = *zero.turn.get_or_insert_with(|| turn_to_north(&phone));
        vectors::multiply(&about_up(turn), &phone)
    };
    let world = vectors::multiply(&upright(), &vectors::multiply(&level, &camera_on_phone()));
    Some(vectors::multiply(&zero.moved, &world))
}
