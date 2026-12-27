//! Moves of several fingers at once, told as one message to each view, as iPhones do.
//!
//! Used by `super::delivery`. Uses `super::{delivery, geometry, objects, samples}`, `screens::{gestures, views}`,
//! `services::extras` and `core_data::run_loop`.
//!
//! Main parts, in order: a batch coming in, the touches it changes, and telling recognizers and views.

use super::super::gestures::{self, MovedTouch, Verdict};
use super::super::views::window_turn;
use super::delivery::{deliver_after_verdict, mark_touch, send_to_view, HELD, TOUCHES};
use super::geometry::screen_to_window_with;
use super::objects::{make_event, point_of, set_point, Phase, STATIONARY};
use super::samples::{history_for, with_history, History, Move, Sample};
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::Id;

/// A finger that moved, as its touch was just before.
struct Moving {
    finger: i32,
    view: Id,
    object: Id,
    point: Point,
    taken: bool,
    began_sent: bool,
    delaying: bool,
    ignored: bool,
    sequence: u64,
}

/// Moves in places of the screen.
pub(super) fn deliver_moves(mut moves: Vec<Move>) {
    let turn = window_turn();
    for moved in &mut moves {
        moved.sample.point = screen_to_window_with(turn, moved.sample.point);
        for earlier in &mut moved.history {
            earlier.point = screen_to_window_with(turn, earlier.point);
        }
    }
    tell_of_moves(moves);
}

/// Gives the touches their new places. Fingers that rest report so, also where the phone tells of them again.
fn changed_touches(moves: Vec<Move>) -> Option<(Vec<Moving>, Id, Vec<History>)> {
    let guard = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let touches = guard.as_ref()?;
    let mut changes = Vec::new();
    for moved in moves {
        let Some(touch) = touches.get(&moved.finger) else {
            continue;
        };
        let before = point_of(touch.object, "x", "y");
        let rests = |sample: &Sample| sample.point == before;
        if rests(&moved.sample) && moved.history.iter().all(rests) {
            continue;
        }
        changes.push((moved, touch, before));
    }
    let stamp = changes.iter().map(|(moved, ..)| moved.sample.stamp).reduce(f64::max)?;
    for touch in touches.values() {
        property_set(touch.object, "phase", STATIONARY);
    }
    for (moved, touch, before) in &changes {
        set_point(touch.object, "previousX", *before);
        set_point(touch.object, "x", moved.sample.point);
        property_set(touch.object, "phase", Phase::Moved as u64);
        property_set(touch.object, "timestamp", moved.sample.stamp.to_bits());
    }
    let mut active: Vec<(u64, Id)> = touches.values().map(|touch| (touch.sequence, touch.object)).collect();
    active.sort_unstable_by_key(|&(sequence, _)| sequence);
    let active: Vec<Id> = active.into_iter().map(|(_, object)| object).collect();
    let event = make_event(&active, stamp);
    let (mut moving, mut histories) = (Vec::new(), Vec::new());
    for (moved, touch, _) in changes {
        histories.extend(history_for(touch.object, event, moved.history));
        moving.push(Moving {
            finger: moved.finger,
            view: touch.view,
            object: touch.object,
            point: moved.sample.point,
            taken: touch.taken,
            began_sent: touch.began_sent,
            delaying: touch.delayed.is_some(),
            ignored: touch.ignored,
            sequence: touch.sequence,
        });
    }
    Some((moving, event, histories))
}

/// Moves in places of the window.
pub(super) fn tell_of_moves(moves: Vec<Move>) {
    let Some((moving, event, histories)) = changed_touches(moves) else {
        return;
    };
    with_history(histories, || {
        let seen: Vec<MovedTouch> = moving
            .iter()
            .map(|moved| MovedTouch {
                object: moved.object,
                finger: moved.finger,
                point: moved.point,
            })
            .collect();
        let verdicts = gestures::touches_moved_in(&seen, event);
        // Fingers whose views hear of them now, by view.
        let mut heard: Vec<(Id, i32, Vec<Id>)> = Vec::new();
        for (moved, verdict) in moving.iter().zip(verdicts) {
            // A view takes one finger only, but its recognizers see all of them.
            if moved.ignored || moved.taken || is_taken(moved.finger) {
                continue;
            }
            if verdict == Verdict::Pass && !moved.delaying {
                match heard.iter_mut().find(|(view, ..)| *view == moved.view) {
                    Some((_, _, objects)) => objects.push(moved.object),
                    None => heard.push((moved.view, moved.finger, vec![moved.object])),
                }
            } else {
                hold_or_cancel(moved, verdict, event);
            }
        }
        for (view, finger, objects) in heard {
            send_to_view(
                view,
                finger,
                "touchesMoved:withEvent:",
                extras::set_from(&objects),
                event,
            );
        }
    });
}

fn is_taken(finger: i32) -> bool {
    let touches = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let touch = touches.as_ref().and_then(|touches| touches.get(&finger));
    touch.is_none_or(|touch| touch.taken)
}

fn hold_or_cancel(moved: &Moving, verdict: Verdict, event: Id) {
    let finger = moved.finger;
    if moved.delaying && verdict == Verdict::Took {
        mark_touch(finger, |touch| (touch.delayed, touch.taken) = (None, true));
        if let Some(holds) = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            holds.remove(&finger);
        }
        return;
    }
    deliver_after_verdict(
        moved.view,
        finger,
        moved.object,
        Phase::Moved,
        extras::set_from(&[moved.object]),
        event,
        moved.began_sent,
        moved.delaying,
        moved.sequence,
        Vec::new(),
        verdict,
    );
}
