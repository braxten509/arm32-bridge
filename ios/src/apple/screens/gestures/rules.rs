//! Pure state-machine transition rules for tap, pan, swipe, long-press, pinch, and rotation.
//!
//! Used by sibling `dispatch` on every touch phase change and directly exercised by
//! `gestures_tests`. Uses `super::state`, `screens::touch::Phase`, and `graphics::geometry`.
//!
//! Main parts, in order: transition thresholds, `Step` outcome struct, `step` entry point, and
//! per-phase rule helpers (`step_waiting`, `step_began`, `step_moved`, `step_spread`, `step_ended`).

use std::f64::consts::{PI, TAU};

use super::super::touch::Phase;
use super::state::{
    Finger, Kind, Recognizer, Settings, BEGAN, CANCELLED, CHANGED, ENDED, FAILED, PAN_START, POSSIBLE, SWIPE_DISTANCE,
    SWIPE_DOWN, SWIPE_LEFT, SWIPE_RIGHT, SWIPE_TIME, SWIPE_UP, TAP_GAP,
};
use crate::apple::graphics::geometry::{apply, Point};

/// Minimum time delta in seconds before updating instantaneous velocity estimates.
const VELOCITY_TIME_EPSILON: f64 = 1e-4;
/// Minimum angle change in radians before a rotation gesture enters `BEGAN`.
const ROTATION_START_RADIANS: f64 = 0.1;
/// Pause duration before lifting that zeroes out release velocity.
const STILL_LIFT_THRESHOLD: f64 = 0.1;
/// Dominant-axis ratio required for a swipe along its configured direction.
const SWIPE_AXIS_RATIO: f64 = 2.0;

/// Outcome of feeding one finger change to a recognizer.
#[derive(Default, Debug, PartialEq)]
pub(super) struct Step {
    pub(super) recognized: bool,
    pub(super) tell: bool,
    /// Multi-tap waiting between taps: fails unless the next tap arrives before `TAP_GAP`.
    pub(super) tap_gap: bool,
    /// Long press timer delay to check once the finger has been held long enough.
    pub(super) hold_check: Option<f64>,
}

/// Applies one touch event to `recognizer` using pre-fetched `settings`, with no Objective-C sends.
pub(super) fn step(
    recognizer: &mut Recognizer,
    settings: &Settings,
    phase: Phase,
    changes: &[(i32, Point)],
    now: f64,
) -> Step {
    let mut outcome = Step::default();
    if recognizer.waiting.is_some() {
        step_waiting(recognizer, phase, changes, now);
        return outcome;
    }
    if matches!(recognizer.state, FAILED | CANCELLED) {
        if matches!(phase, Phase::Ended | Phase::Cancelled) {
            for (finger, _) in changes {
                recognizer.fingers.remove(finger);
            }
        }
        return outcome;
    }
    if phase == Phase::Moved {
        step_moved(recognizer, settings, changes, now, &mut outcome);
    } else {
        for &(finger, point) in changes {
            match phase {
                Phase::Began => step_began(recognizer, settings, finger, point, now, &mut outcome),
                _ => step_ended(recognizer, settings, finger, phase, point, now, &mut outcome),
            }
        }
    }
    if outcome.recognized {
        recognizer.recognized_at = now;
    }
    outcome
}

/// Tracks active fingers while a recognizer waits for required recognizers to fail.
fn step_waiting(recognizer: &mut Recognizer, phase: Phase, changes: &[(i32, Point)], now: f64) {
    let before = recognizer.centroid();
    for &(finger, point) in changes {
        match phase {
            Phase::Began => drop(recognizer.fingers.insert(
                finger,
                Finger {
                    start: point,
                    now: point,
                },
            )),
            Phase::Moved => {
                if let Some(tracked) = recognizer.fingers.get_mut(&finger) {
                    tracked.now = point;
                }
            }
            Phase::Ended | Phase::Cancelled => drop(recognizer.fingers.remove(&finger)),
        }
    }
    if phase == Phase::Moved {
        let centroid = recognizer.centroid();
        recognizer.last_step = Point {
            x: centroid.x - before.x,
            y: centroid.y - before.y,
        };
    }
    if !recognizer.fingers.is_empty() {
        recognizer.last = (recognizer.centroid(), now);
    }
}

fn step_began(
    recognizer: &mut Recognizer,
    settings: &Settings,
    finger: i32,
    point: Point,
    now: f64,
    outcome: &mut Step,
) {
    if recognizer.fingers.is_empty() {
        recognizer.began_at = now;
        recognizer.most_fingers = 0;
        recognizer.velocity = Point::default();
    }
    let before = recognizer.centroid();
    recognizer.fingers.insert(
        finger,
        Finger {
            start: point,
            now: point,
        },
    );
    recognizer.most_fingers = recognizer.most_fingers.max(recognizer.fingers.len());
    let centroid = recognizer.centroid();
    recognizer.last = (centroid, now);
    if recognizer.active() {
        follow_fingers(recognizer, before);
    } else {
        recognizer.origin = centroid;
    }
    if matches!(recognizer.kind, Kind::Pinch | Kind::Rotation) {
        recognizer.rebase_spread();
    }
    if recognizer.kind == Kind::LongPress
        && recognizer.state == POSSIBLE
        && recognizer.fingers.len() as isize == settings.touches
        && has_tapped_enough(recognizer, settings, now)
    {
        outcome.hold_check = Some(settings.press);
    }
    if recognizer.kind == Kind::Tap && recognizer.fingers.len() as isize > settings.touches {
        recognizer.state = FAILED;
    }
}

/// Whether the taps that a long press wants first have come, one soon after the other.
fn has_tapped_enough(recognizer: &Recognizer, settings: &Settings, now: f64) -> bool {
    settings.taps_before == 0
        || recognizer.taps as isize >= settings.taps_before && now - recognizer.last_tap <= TAP_GAP
}

/// Keeps the translation as it is when another finger comes or one goes, which moves their middle from `before`.
fn follow_fingers(recognizer: &mut Recognizer, before: Point) {
    let centroid = recognizer.centroid();
    recognizer.origin.x += centroid.x - before.x;
    recognizer.origin.y += centroid.y - before.y;
}

fn step_moved(
    recognizer: &mut Recognizer,
    settings: &Settings,
    changes: &[(i32, Point)],
    now: f64,
    outcome: &mut Step,
) {
    let before = recognizer.centroid();
    for (finger, point) in changes {
        if let Some(tracked) = recognizer.fingers.get_mut(finger) {
            tracked.now = *point;
        }
    }
    let centroid = recognizer.centroid();
    recognizer.last_step = Point {
        x: centroid.x - before.x,
        y: centroid.y - before.y,
    };
    let elapsed = now - recognizer.last.1;
    if elapsed > VELOCITY_TIME_EPSILON {
        let speed = Point {
            x: (centroid.x - recognizer.last.0.x) / elapsed,
            y: (centroid.y - recognizer.last.0.y) / elapsed,
        };
        recognizer.velocity = Point {
            x: (recognizer.velocity.x + speed.x) / 2.0,
            y: (recognizer.velocity.y + speed.y) / 2.0,
        };
        recognizer.last = (centroid, now);
    }
    match recognizer.kind {
        Kind::Tap | Kind::LongPress => {
            if recognizer.farthest_move() > settings.movement {
                if recognizer.active() {
                    recognizer.state = CHANGED;
                    outcome.tell = true;
                } else {
                    recognizer.state = FAILED;
                }
            } else if recognizer.active() {
                recognizer.state = CHANGED;
                outcome.tell = true;
            }
        }
        Kind::Pan => {
            let finger_count = recognizer.fingers.len() as isize;
            if recognizer.active() {
                recognizer.state = CHANGED;
                outcome.tell = true;
            } else if finger_count >= settings.min_touches
                && finger_count <= settings.max_touches
                && (centroid.x - recognizer.origin.x).hypot(centroid.y - recognizer.origin.y) >= PAN_START
            {
                recognizer.state = BEGAN;
                outcome.recognized = true;
                outcome.tell = true;
            }
        }
        Kind::Swipe => {
            let (delta_x, delta_y) = apply(
                settings.view_from_window,
                centroid.x - recognizer.origin.x,
                centroid.y - recognizer.origin.y,
            );
            let along = match settings.direction {
                mask if mask & SWIPE_RIGHT != 0
                    && delta_x >= SWIPE_DISTANCE
                    && delta_x.abs() > SWIPE_AXIS_RATIO * delta_y.abs() =>
                {
                    true
                }
                mask if mask & SWIPE_LEFT != 0
                    && -delta_x >= SWIPE_DISTANCE
                    && delta_x.abs() > SWIPE_AXIS_RATIO * delta_y.abs() =>
                {
                    true
                }
                mask if mask & SWIPE_UP != 0
                    && -delta_y >= SWIPE_DISTANCE
                    && delta_y.abs() > SWIPE_AXIS_RATIO * delta_x.abs() =>
                {
                    true
                }
                mask if mask & SWIPE_DOWN != 0
                    && delta_y >= SWIPE_DISTANCE
                    && delta_y.abs() > SWIPE_AXIS_RATIO * delta_x.abs() =>
                {
                    true
                }
                _ => false,
            };
            if now - recognizer.began_at > SWIPE_TIME {
                recognizer.state = FAILED;
            } else if along && recognizer.most_fingers as isize == settings.touches {
                recognizer.state = ENDED;
                outcome.recognized = true;
                outcome.tell = true;
            }
        }
        Kind::Pinch | Kind::Rotation => step_spread(recognizer, elapsed, outcome),
        Kind::Plain => {}
    }
}

fn step_spread(recognizer: &mut Recognizer, elapsed: f64, outcome: &mut Step) {
    let (Some((start_distance, start_angle)), Some((distance, angle))) = (recognizer.start_spread, recognizer.spread())
    else {
        return;
    };
    let old = (recognizer.scale, recognizer.rotation);
    if recognizer.kind == Kind::Pinch && start_distance > 0.0 {
        recognizer.scale = recognizer.spread_base * distance / start_distance;
    }
    let mut turn = angle - start_angle;
    while turn > PI {
        turn -= TAU;
    }
    while turn < -PI {
        turn += TAU;
    }
    if recognizer.kind == Kind::Rotation {
        recognizer.rotation = recognizer.spread_base + turn;
    }
    if elapsed > VELOCITY_TIME_EPSILON {
        recognizer.velocity.x = if recognizer.kind == Kind::Pinch {
            (recognizer.scale - old.0) / elapsed
        } else {
            (recognizer.rotation - old.1) / elapsed
        };
    }
    if recognizer.active() {
        recognizer.state = CHANGED;
        outcome.tell = true;
    } else if (recognizer.kind == Kind::Pinch && (distance - start_distance).abs() >= PAN_START)
        || (recognizer.kind == Kind::Rotation && turn.abs() >= ROTATION_START_RADIANS)
    {
        recognizer.state = BEGAN;
        outcome.recognized = true;
        outcome.tell = true;
    }
}

fn step_ended(
    recognizer: &mut Recognizer,
    settings: &Settings,
    finger: i32,
    phase: Phase,
    point: Point,
    now: f64,
    outcome: &mut Step,
) {
    if let Some(tracked) = recognizer.fingers.get_mut(&finger) {
        tracked.now = point;
    }
    let all_up = recognizer.fingers.len() <= 1;
    // Zero velocity when fingers paused before lifting.
    let still = now - recognizer.last.1 > STILL_LIFT_THRESHOLD;
    recognizer.last = (recognizer.centroid(), now);
    if still && (all_up || matches!(recognizer.kind, Kind::Pinch | Kind::Rotation)) {
        recognizer.velocity = Point::default();
    }
    if phase == Phase::Cancelled {
        if recognizer.active() {
            recognizer.state = CANCELLED;
            outcome.tell = true;
        } else {
            recognizer.state = FAILED;
        }
    } else if recognizer.active() {
        if all_up || matches!(recognizer.kind, Kind::Pinch | Kind::Rotation) {
            recognizer.state = ENDED;
            outcome.tell = true;
        }
    } else if recognizer.kind == Kind::Tap && all_up && recognizer.state == POSSIBLE {
        recognizer.taps = if now - recognizer.last_tap <= TAP_GAP {
            recognizer.taps + 1
        } else {
            1
        };
        recognizer.last_tap = now;
        if recognizer.most_fingers as isize != settings.touches {
            recognizer.state = FAILED;
        } else if recognizer.taps as isize >= settings.taps {
            recognizer.taps = 0;
            recognizer.state = ENDED;
            outcome.recognized = true;
            outcome.tell = true;
        } else {
            outcome.tap_gap = true;
        }
    } else if recognizer.kind == Kind::LongPress
        && all_up
        && recognizer.state == POSSIBLE
        && (recognizer.taps as isize) < settings.taps_before
    {
        // One of the taps before the press: another finger may follow.
        let follows = now - recognizer.last_tap <= TAP_GAP;
        recognizer.taps = if follows { recognizer.taps + 1 } else { 1 };
        recognizer.last_tap = now;
        outcome.tap_gap = true;
    } else if all_up && recognizer.state == POSSIBLE && recognizer.kind != Kind::Tap {
        recognizer.state = FAILED;
    }
    let before = recognizer.centroid();
    recognizer.fingers.remove(&finger);
    if !recognizer.fingers.is_empty() {
        follow_fingers(recognizer, before);
        recognizer.last = (recognizer.centroid(), now);
    }
}
