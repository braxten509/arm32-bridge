//! Touch-to-recognizer dispatch, failure dependencies, long-press timers, and view touch holds.
//!
//! Used by `screens::touch` (via `touch_changed_in`, `held`, `tap_gap_passed`) and sibling
//! `methods` (`fire`, `turn_on_or_off`). Uses `super::{methods, rules, state}`, `screens::{touch,
//! views}`, `core_data::run_loop`, `graphics::geometry`, `services::extras`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: loop-bound constants, `Verdict`, public and crate-internal entry points,
//! shared dispatch helpers (`fire`, `turn_on_or_off`), and private recognition/resolution logic.

use std::collections::HashMap;

use super::super::controls::{self, bounds_of};
use super::super::touch::{self, Phase};
use super::super::views::{view_state, window_of};
use super::agreements::{gives_way, must_wait_for, simultaneous};
use super::methods::{recognizers_of, remove_hysteresis};
use super::rules::{step, Step};
use super::state::{
    allowed_movement_of, cancels_touches_in_view, delays_touches_began, delays_touches_ended, delegate_of, holding,
    is_enabled, kind_of, on_main, set_enabled_flag, setting, settings_of, with, Kind, BEGAN, CANCELLED, ENDED, FAILED,
    FINGERS, HOLDS, POSSIBLE, RECOGNIZERS, TAP_GAP,
};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const MAX_VIEW_ANCESTORS: usize = 256;
/// How near to the edge, in points, a swipe from the edge must start.
const EDGE_WIDTH: f64 = 20.0;
const MAX_RESOLVE_PASSES: usize = 16;

/// A finger that moved, with its touch object and position.
pub(crate) struct MovedTouch {
    pub(crate) object: Id,
    pub(crate) finger: i32,
    pub(crate) point: Point,
}

/// A finger that began, ended, or was cancelled inside a single event.
pub(crate) struct ChangedTouch {
    pub(crate) view: Id,
    pub(crate) object: Id,
    pub(crate) finger: i32,
    pub(crate) point: Point,
}

/// What `screens::touch` does with a view's touch once recognizers inspect a change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// Deliver the touch to the view.
    Pass,
    /// A recognizer claimed the touch (`cancelsTouchesInView`); cancel the view's touch.
    Took,
    /// Hold the touch back until delaying recognizers decide, then release via `touch::release`.
    Hold,
}

/// Feeds a finger change without a `UIEvent` to recognizers attached along `view`'s hierarchy.
pub fn touch_changed(view: Id, active_touch: Id, finger: i32, phase: Phase, point: Point) -> Verdict {
    touch_changed_in(view, active_touch, 0, finger, phase, point)
}

/// Feeds a finger change and its `UIEvent` to recognizers before the hit view receives it.
pub fn touch_changed_in(view: Id, active_touch: Id, event: Id, finger: i32, phase: Phase, point: Point) -> Verdict {
    if phase == Phase::Moved {
        let moved = MovedTouch {
            object: active_touch,
            finger,
            point,
        };
        return touches_moved_in(&[moved], event)[0];
    }
    let changed = ChangedTouch {
        view,
        object: active_touch,
        finger,
        point,
    };
    touches_changed_in(&[changed], event, phase)[0]
}

/// Feeds several fingers of one non-move event to their recognizers together.
pub(crate) fn touches_changed_in(changed: &[ChangedTouch], event: Id, phase: Phase) -> Vec<Verdict> {
    on_main(|| decide_changes(changed, event, phase))
}

/// Feeds the moves of several fingers at once to their recognizers, and answers for each of them.
pub(crate) fn touches_moved_in(moved: &[MovedTouch], event: Id) -> Vec<Verdict> {
    let items: Vec<ChangedTouch> = moved
        .iter()
        .map(|touch| ChangedTouch {
            view: 0,
            object: touch.object,
            finger: touch.finger,
            point: touch.point,
        })
        .collect();
    on_main(|| decide_changes(&items, event, Phase::Moved))
}

/// Fails a multi-tap recognizer whose inter-tap window expired and unblocks dependent waiters.
pub(crate) fn tap_gap_passed(recognizer: Id) {
    on_main(|| {
        with(recognizer, |record| {
            if record.taps > 0 && record.fingers.is_empty() && record.waiting.is_none() {
                record.taps = 0;
            }
        });
        resolve();
    })
}

/// Whether a touch starts where a recognizer wants it: at the screen's edge, or on a scroll view's bar; others
/// don't mind.
fn starts_in_place(recognizer: Id, view: Id, point: Point) -> bool {
    let scroll = with(recognizer, |record| record.scroll).unwrap_or(0);
    if scroll != 0 {
        return controls::scroll_gesture_takes(scroll, recognizer, point);
    }
    let is_edge_pan = {
        let state = lock();
        let wanted = state.by_name.get("UIScreenEdgePanGestureRecognizer");
        wanted.is_some_and(|&wanted| state.is_subclass(state.class_of(recognizer), wanted))
    };
    if !is_edge_pan {
        return true;
    }
    let screen = bounds_of(window_of(view)).size;
    let edges = setting(recognizer, "edges", 0);
    let distances = [point.y, point.x, screen.height - point.y, screen.width - point.x];
    let mut near = distances.iter().enumerate();
    near.any(|(edge, distance)| edges & (1 << edge) != 0 && *distance <= EDGE_WIDTH)
}

/// Completes a long-press timer check if the finger is still down within `allowableMovement`.
pub(crate) fn held(recognizer: Id, finger: i32) {
    on_main(|| hold_check(recognizer, finger))
}

/// Sends each registered `(target, action)` pair on `recognizer`, after moving the scroll view it belongs to.
pub(super) fn fire(recognizer: Id) {
    let scroll = with(recognizer, |record| record.scroll).unwrap_or(0);
    if scroll != 0 {
        controls::scroll_gesture_told(scroll, recognizer);
    }
    let targets = with(recognizer, |record| record.targets.clone()).unwrap_or_default();
    for (target, action) in targets {
        let name = lock().sel_name(action);
        let args: &[usize] = if name.contains(':') { &[recognizer] } else { &[] };
        runtime::send(target, &name, args);
    }
}

/// Toggles `enabled`; disabling detaches active fingers and cancels any active gesture.
pub(super) fn turn_on_or_off(this: Id, selector: Sel, value: u8) {
    set_enabled_flag(this, selector, value);
    if value == 0 {
        if let Some(fingers) = FINGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            for list in fingers.values_mut() {
                list.retain(|&candidate| candidate != this);
            }
        }
        let was_active = with(this, |record| {
            let active = record.active();
            record.requires_now.clear();
            record.state = if active { CANCELLED } else { POSSIBLE };
            record.fingers.clear();
            (record.taps, record.waiting) = (0, None);
            active
        });
        if was_active == Some(true) {
            fire(this);
            with(this, |record| record.state = POSSIBLE);
        }
    }
}

fn decide_changes(changed: &[ChangedTouch], event: Id, phase: Phase) -> Vec<Verdict> {
    let now = changed.iter().map(|touch| time_of(touch.object)).fold(0.0, f64::max);
    if phase == Phase::Began {
        for touch in changed {
            let list: Vec<Id> = recognizers_for(touch.view)
                .into_iter()
                .filter(|&candidate| {
                    starts_in_place(candidate, touch.view, touch.point) && may_receive(candidate, touch.object)
                })
                .collect();
            if list.is_empty() {
                continue;
            }
            for &recognizer in &list {
                with(recognizer, |record| {
                    if !record.touch_views.contains(&touch.view) {
                        record.touch_views.push(touch.view);
                    }
                });
            }
            FINGERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(touch.finger, list);
        }
    }
    let lists: Vec<Vec<Id>> = changed.iter().map(|touch| followers_of(touch.finger)).collect();
    let mut all: Vec<Id> = Vec::new();
    for &recognizer in lists.iter().flatten() {
        if !all.contains(&recognizer) {
            all.push(recognizer);
        }
    }
    let followed = |recognizer: Id| {
        changed
            .iter()
            .zip(&lists)
            .filter(move |(_, list)| list.contains(&recognizer))
    };
    let mut sets: Vec<(Vec<Id>, Id)> = Vec::new();
    for &recognizer in &all {
        let touches: Vec<Id> = followed(recognizer).map(|(touch, _)| touch.object).collect();
        if touches.is_empty() || touches.contains(&0) {
            continue;
        }
        let set = match sets.iter().find(|(members, _)| *members == touches) {
            Some(&(_, existing)) => existing,
            None => {
                let made = extras::counted_set_from(&touches);
                sets.push((touches, made));
                made
            }
        };
        tell_recognizer_set(recognizer, set, event, phase);
    }
    for (_, set) in sets {
        counted::release(set);
    }
    let mut taken = Vec::new();
    for &recognizer in &all {
        let changes: Vec<(i32, Point)> = followed(recognizer)
            .map(|(touch, _)| (touch.finger, touch.point))
            .collect();
        let settings = settings_of(recognizer);
        let Some(outcome) = with(recognizer, |record| step(record, &settings, phase, &changes, now)) else {
            continue;
        };
        let list: Vec<Id> = followed(recognizer)
            .flat_map(|(_, list)| list.iter().copied())
            .collect();
        if let Some(fingers) = act_on(recognizer, outcome, &list, changes[0].0) {
            if phase == Phase::Moved {
                touch::take_from_views(fingers.iter().copied(), event);
            } else {
                let outside = fingers
                    .iter()
                    .copied()
                    .filter(|other| !changed.iter().any(|item| item.finger == *other));
                touch::take_from_views(outside, event);
            }
            taken.extend(fingers);
        }
    }
    if matches!(phase, Phase::Ended | Phase::Cancelled) {
        if let Some(fingers) = FINGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            for touch in changed {
                fingers.remove(&touch.finger);
            }
        }
        for &recognizer in &all {
            settle(recognizer);
        }
    }
    {
        let _keep = touch::preserve_event(event);
        resolve();
    }
    changed
        .iter()
        .zip(lists)
        .map(|(touch, list)| match taken.contains(&touch.finger) {
            true => Verdict::Took,
            false => pass_or_hold(touch.finger, list, phase, now),
        })
        .collect()
}

/// Whether a view hears of its finger now, or once its recognizers have decided.
fn pass_or_hold(finger: i32, list: Vec<Id>, phase: Phase, now: f64) -> Verdict {
    let delays = |candidate: Id| {
        if matches!(phase, Phase::Began | Phase::Moved) {
            delays_touches_began(candidate)
        } else {
            delays_touches_ended(candidate)
        }
    };
    if holding(finger)
        || list
            .iter()
            .any(|&candidate| delays(candidate) && with(candidate, |record| record.undecided()).unwrap_or(false))
    {
        HOLDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(finger)
            .or_insert((list, now));
        Verdict::Hold
    } else {
        Verdict::Pass
    }
}

fn time_of(active_touch: Id) -> f64 {
    property_get(active_touch, "timestamp")
        .map(f64::from_bits)
        .unwrap_or_else(run_loop::media_time)
}

/// The recognizers that have followed a finger since it came.
fn followers_of(finger: i32) -> Vec<Id> {
    let all = FINGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    all.as_ref()
        .and_then(|fingers| fingers.get(&finger))
        .cloned()
        .unwrap_or_default()
}

/// What follows from a recognizer's step: it may have to wait or fail after all, and its actions run. Answers the
/// fingers it takes from their views. `list` has all recognizers of its fingers.
fn act_on(recognizer: Id, mut outcome: Step, list: &[Id], finger: i32) -> Option<Vec<i32>> {
    if outcome.recognized && !may_begin(recognizer) {
        with(recognizer, |record| {
            (record.state, record.recognized_at) = (FAILED, f64::NEG_INFINITY)
        });
        outcome = Step::default();
    }
    if outcome.recognized && kind_of(recognizer) == Kind::Pan {
        remove_hysteresis(recognizer);
    }
    if outcome.recognized {
        let rivals: Vec<Id> = list.iter().copied().filter(|&other| other != recognizer).collect();
        let first = must_wait_for(recognizer, &rivals);
        with(recognizer, |record| record.requires_now = first);
    }
    if outcome.recognized && with(recognizer, |record| record.waits()).unwrap_or(false) {
        // Defer recognition until required recognizers fail (checked in `resolve`).
        with(recognizer, |record| {
            record.waiting = Some(record.state);
            (record.state, record.wait_since, record.recognized_at) = (POSSIBLE, record.began_at, f64::NEG_INFINITY);
        });
        (outcome.recognized, outcome.tell) = (false, false);
    }
    let claims = if outcome.recognized {
        let fingers = claimed_fingers(recognizer, finger);
        take_touch(recognizer, &fingers).then_some(fingers)
    } else {
        None
    };
    if outcome.tell {
        fire(recognizer);
    }
    if outcome.tap_gap {
        let stamp = with(recognizer, |record| record.last_tap).unwrap_or(0.0);
        run_loop::post_after(
            TAP_GAP,
            Box::new(move || {
                if with(recognizer, |record| record.last_tap == stamp) == Some(true) {
                    tap_gap_passed(recognizer);
                }
            }),
        );
    }
    if let Some(seconds) = outcome.hold_check {
        run_loop::post_after(seconds, Box::new(move || held(recognizer, finger)));
    }
    claims
}

/// Forwards touch callbacks (`touchesBegan:withEvent:` etc.) to a recognizer using a shared touch set.
fn tell_recognizer_set(recognizer: Id, set: Id, event: Id, phase: Phase) {
    let name = match phase {
        Phase::Began => "touchesBegan:withEvent:",
        Phase::Moved => "touchesMoved:withEvent:",
        Phase::Ended => "touchesEnded:withEvent:",
        Phase::Cancelled => "touchesCancelled:withEvent:",
    };
    runtime::send(recognizer, name, &[set, event]);
}

/// Collects enabled recognizers on `view` and each of its superviews, deepest first.
///
/// Scroll views make their own when the first finger comes.
fn recognizers_for(view: Id) -> Vec<Id> {
    let mut list = Vec::new();
    let mut current = view;
    for _ in 0..MAX_VIEW_ANCESTORS {
        if current == 0 {
            break;
        }
        controls::make_scroll_gestures(current);
        list.extend(
            recognizers_of(current)
                .into_iter()
                .filter(|&candidate| is_enabled(candidate)),
        );
        current = view_state(current).superview;
    }
    list
}

/// Asks touched views and then the delegate whether `recognizer` is permitted to begin.
fn may_begin(recognizer: Id) -> bool {
    let scroll = with(recognizer, |record| record.scroll).unwrap_or(0);
    if scroll != 0 && !controls::scroll_gesture_may_begin(scroll, recognizer) {
        return false;
    }
    let views = with(recognizer, |record| record.touch_views.clone()).unwrap_or_default();
    for view in views {
        if runtime::responds(view, "gestureRecognizerShouldBegin:")
            && runtime::send(view, "gestureRecognizerShouldBegin:", &[recognizer]) & 0xFF == 0
        {
            return false;
        }
    }
    let delegate = delegate_of(recognizer);
    if delegate == 0 || !runtime::responds(delegate, "gestureRecognizerShouldBegin:") {
        return true;
    }
    runtime::send(delegate, "gestureRecognizerShouldBegin:", &[recognizer]) & 0xFF != 0
}

fn may_receive(recognizer: Id, active_touch: Id) -> bool {
    let delegate = delegate_of(recognizer);
    if delegate == 0 || active_touch == 0 || !runtime::responds(delegate, "gestureRecognizer:shouldReceiveTouch:") {
        return true;
    }
    runtime::send(
        delegate,
        "gestureRecognizer:shouldReceiveTouch:",
        &[recognizer, active_touch],
    ) & 0xFF
        != 0
}

/// The triggering finger may have lifted as the recognizer changed state.
fn claimed_fingers(recognizer: Id, trigger: i32) -> Vec<i32> {
    let mut fingers = with(recognizer, |record| record.fingers.keys().copied().collect::<Vec<_>>()).unwrap_or_default();
    if !fingers.contains(&trigger) {
        fingers.push(trigger);
    }
    fingers
}

/// Fails competing recognizers on `fingers` and reports whether `recognizer` cancels view touches.
fn take_touch(recognizer: Id, fingers: &[i32]) -> bool {
    let competing: Vec<Id> = {
        let all = FINGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fingers
            .iter()
            .filter_map(|finger| all.as_ref().and_then(|map| map.get(finger)).cloned())
            .flatten()
            .collect()
    };
    for other in competing {
        if other != recognizer && gives_way(other, recognizer) && !simultaneous(recognizer, other) {
            with(other, |record| {
                if record.state == POSSIBLE {
                    (record.state, record.waiting) = (FAILED, None);
                }
            });
            settle(other);
        }
    }
    cancels_touches_in_view(recognizer)
}

/// Resets a finished, failed, or cancelled recognizer back to `POSSIBLE` once all fingers lift.
fn settle(recognizer: Id) {
    let done = with(recognizer, |record| {
        record.fingers.is_empty() && record.waiting.is_none() && matches!(record.state, ENDED | FAILED | CANCELLED)
    })
    .unwrap_or(false);
    if done {
        with(recognizer, |record| {
            (record.state, record.taps) = (POSSIBLE, 0);
            record.touch_views.clear();
            record.requires_now.clear();
            // Start each new pinch at scale 1 and each new rotation at 0, matching UIKit.
            (record.start_spread, record.spread_base, record.scale, record.rotation) = (None, 1.0, 1.0, 0.0);
        });
        if runtime::responds(recognizer, "reset") {
            runtime::send(recognizer, "reset", &[]);
        }
    }
}

/// Resolves deferred failure-requirement waiters and then releases or cancels held view touches.
fn resolve() {
    for _ in 0..MAX_RESOLVE_PASSES {
        let waiters: Vec<Id> = RECOGNIZERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|all| {
                all.iter()
                    .filter(|(_, record)| record.waiting.is_some())
                    .map(|(&identifier, _)| identifier)
                    .collect()
            })
            .unwrap_or_default();
        let mut changed = false;
        for waiter in waiters {
            // Re-check that the waiter is still pending: an earlier action may have disabled it.
            let Some((others, since)) = with(waiter, |record| {
                let first = [record.requires.as_slice(), record.requires_now.as_slice()].concat();
                record.waiting.map(|_| (first, record.wait_since))
            })
            .flatten() else {
                continue;
            };
            let beaten = others
                .iter()
                .any(|&other| with(other, |record| record.recognized_at >= since).unwrap_or(false));
            let deciding = others
                .iter()
                .any(|&other| is_enabled(other) && with(other, |record| record.undecided()).unwrap_or(false));
            if beaten {
                if with(waiter, |record| record.waiting.take().map(|_| record.state = FAILED))
                    .flatten()
                    .is_some()
                {
                    settle(waiter);
                    changed = true;
                }
            } else if !deciding {
                let now = run_loop::media_time();
                let Some((state, fingers)) = with(waiter, |record| {
                    let target_state = record.waiting.take()?;
                    (record.state, record.recognized_at) = (target_state, now);
                    Some((target_state, record.fingers.keys().copied().collect::<Vec<i32>>()))
                })
                .flatten() else {
                    continue;
                };
                if take_touch(waiter, &fingers) {
                    touch::take_from_views(fingers.iter().copied(), 0);
                }
                fire(waiter);
                if fingers.is_empty() {
                    // Fingers lifted while waiting: continuous recognizers also end now.
                    if state == BEGAN {
                        with(waiter, |record| record.state = ENDED);
                        fire(waiter);
                    }
                    settle(waiter);
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    release_holds();
}

/// Releases or cancels held touches whose delaying recognizers have finished deciding.
fn release_holds() {
    let holds: Vec<(i32, (Vec<Id>, f64))> = HOLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|table| table.iter().map(|(&finger, value)| (finger, value.clone())).collect())
        .unwrap_or_default();
    let mut cancelled = Vec::new();
    let mut released = Vec::new();
    for (finger, (list, since)) in holds {
        let taken = list.iter().any(|&candidate| {
            with(candidate, |record| record.recognized_at >= since).unwrap_or(false)
                && cancels_touches_in_view(candidate)
        });
        let deciding = list.iter().any(|&candidate| {
            (delays_touches_began(candidate) || delays_touches_ended(candidate))
                && with(candidate, |record| record.undecided()).unwrap_or(false)
        });
        if taken {
            cancelled.push(finger);
        } else if !deciding {
            released.push(finger);
        }
    }
    if cancelled.is_empty() && released.is_empty() {
        return;
    }
    if let Some(table) = HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        for &finger in cancelled.iter().chain(&released) {
            table.remove(&finger);
        }
    }
    if !cancelled.is_empty() {
        touch::release_many(&cancelled, true);
    }
    if !released.is_empty() {
        touch::release_many(&released, false);
    }
}

fn hold_check(recognizer: Id, finger: i32) {
    let movement = allowed_movement_of(recognizer);
    let now = run_loop::media_time();
    let ready = with(recognizer, |record| {
        record.state == POSSIBLE
            && record.waiting.is_none()
            && record.fingers.contains_key(&finger)
            && record.farthest_move() <= movement
    })
    .unwrap_or(false);
    if !ready {
        return;
    }
    if !may_begin(recognizer) {
        with(recognizer, |record| record.state = FAILED);
        return;
    }
    let list = FINGERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|fingers| fingers.get(&finger))
        .cloned()
        .unwrap_or_default();
    let rivals: Vec<Id> = list.into_iter().filter(|&other| other != recognizer).collect();
    let first = must_wait_for(recognizer, &rivals);
    let waits = with(recognizer, |record| {
        record.requires_now = first;
        if !record.waits() {
            (record.state, record.recognized_at) = (BEGAN, now);
            false
        } else {
            (record.waiting, record.wait_since) = (Some(BEGAN), record.began_at);
            true
        }
    })
    .unwrap_or(false);
    if !waits {
        let fingers = claimed_fingers(recognizer, finger);
        if take_touch(recognizer, &fingers) {
            touch::take_from_views(fingers, 0);
        }
        fire(recognizer);
    }
    resolve();
}
