//! Multi-finger non-move touch events (`Began`, `Ended`, `Cancelled`) delivered in one `UIEvent`.
//!
//! Used by `super::delivery` when an Android `MotionEvent` (such as `ACTION_CANCEL`) changes
//! multiple fingers at once. Sets every touch's phase before any recognizer or view is notified,
//! builds one shared `UIEvent`, and groups touches going to the same view into one callback.
//!
//! Uses `super::{delivery, geometry, hit_test, holds, objects, samples}`, `screens::{controls,
//! gestures, views}`, `core_data::run_loop`, `services::extras`, `shared::{counted, properties}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `Prepared` record, screen-space and window-space entry points, touch
//! preparation under the `TOUCHES` lock, and per-phase recognizer/view dispatch.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::super::controls;
use super::super::gestures::{self, ChangedTouch, Verdict};
use super::super::views::{ignoring_touches, modal_transition_running, window_turn};
use super::delivery::{
    content_delay_passed, content_may_begin, delays_content, mark_touch, send_to_view, window_under, Touch,
    CONTENT_DELAY, NEXT_SEQ, TOUCHES,
};
use super::geometry::screen_to_window_with;
use super::hit_test::hit_test_with;
use super::holds::{hold_message, replay_group, HELD};
use super::objects::{
    make_event, next_batch_id, point_of, record_last_tap, selector_for, set_point, tap_count, Message, Phase, Snapshot,
    STATIONARY,
};
use super::samples::{current_history, history_for, with_history, Edge, History, Sample};
use crate::apple::core_data::run_loop;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

struct Prepared {
    finger: i32,
    phase: Phase,
    sample: Sample,
    history: Vec<Sample>,
    object: Id,
    view: Id,
    taken: bool,
    began_sent: bool,
    delaying: bool,
    ignored: bool,
    sequence: u64,
    held_back: Vec<Message>,
}

/// Delivers one or more non-move finger changes in screen points inside a single `UIEvent`.
pub(super) fn deliver_edges(mut edges: Vec<Edge>) {
    let turn = window_turn();
    for edge in &mut edges {
        edge.sample.point = screen_to_window_with(turn, edge.sample.point);
        for earlier in &mut edge.history {
            earlier.point = screen_to_window_with(turn, earlier.point);
        }
    }
    deliver_edges_in(None, edges);
}

/// Delivers non-move finger changes in window points inside a single `UIEvent`.
pub(super) fn deliver_edges_in(window_override: Option<Id>, edges: Vec<Edge>) {
    #[cfg(feature = "own_tests")]
    let _turn = crate::own_tests::running().then(run_loop::main_turn);
    if edges.is_empty() {
        return;
    }
    let Some((prepared, active, stamp, views_to_release)) = prepare_edges(window_override, edges) else {
        return;
    };
    for view in views_to_release {
        counted::autorelease(view);
    }
    let event = make_event(&active, stamp);
    let mut histories = Vec::new();
    for entry in &prepared {
        if let Some(history) = history_for(entry.object, event, entry.history.clone()) {
            histories.push(history);
        }
    }
    let over_count = prepared
        .iter()
        .filter(|entry| matches!(entry.phase, Phase::Ended | Phase::Cancelled))
        .count();
    with_history(histories, || {
        dispatch_prepared(prepared, event);
    });
    for _ in 0..over_count {
        controls::finger_left();
    }
}

/// Performs hit-testing for `Began` edges, updates all touch phases atomically, and builds `active`.
fn prepare_edges(window_override: Option<Id>, edges: Vec<Edge>) -> Option<(Vec<Prepared>, Vec<Id>, f64, Vec<Id>)> {
    let mut began_hits: Vec<(Edge, Option<(Id, Id, bool, Id)>)> = Vec::with_capacity(edges.len());
    let mut existing_objects: Vec<Id> = TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|touches| touches.values().map(|touch| touch.object).collect())
        .unwrap_or_default();
    for edge in edges {
        if edge.phase == Phase::Began {
            let window = window_override.unwrap_or_else(|| window_under(edge.sample.point));
            if window == 0 {
                continue;
            }
            if ignoring_touches() || modal_transition_running(window) {
                let reason = if ignoring_touches() {
                    "the app ignores touches now"
                } else {
                    "a screen is coming or going"
                };
                crate::log!("a touch is left out: {reason}");
                continue;
            }
            let object = runtime::alloc_instance(runtime::class_named("UITouch"));
            set_point(object, "x", edge.sample.point);
            property_set(object, "phase", Phase::Began as u64);
            property_set(object, "timestamp", edge.sample.stamp.to_bits());
            existing_objects.push(object);
            let hit = hit_test_with(
                window,
                edge.sample.point,
                make_event(&existing_objects, edge.sample.stamp),
            );
            let single_touch = hit != 0 && runtime::send(hit, "isMultipleTouchEnabled", &[]) & 0xFF == 0;
            began_hits.push((edge, Some((object, hit, single_touch, window))));
        } else {
            began_hits.push((edge, None));
        }
    }
    if began_hits.is_empty() {
        return None;
    }

    let mut guard = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let touches = guard.get_or_insert_with(HashMap::new);
    // Mark all currently down touches as stationary first; changed touches overwrite their phase below.
    for other in touches.values() {
        let place = point_of(other.object, "x", "y");
        set_point(other.object, "previousX", place);
        property_set(other.object, "phase", STATIONARY);
    }

    let mut prepared: Vec<Prepared> = Vec::with_capacity(began_hits.len());
    for (edge, began) in began_hits {
        let Sample { point, stamp } = edge.sample;
        match (edge.phase, began) {
            (Phase::Began, Some((object, view, single_touch, window))) => {
                let ignored = single_touch && touches.values().any(|other| other.view == view && !other.ignored);
                property_set(object, "view", if ignored { 0 } else { view as u64 });
                property_set(object, "window", window as u64);
                property_set(object, "tapCount", tap_count(stamp, point) as u64);
                set_point(object, "previousX", point);
                set_point(object, "x", point);
                property_set(object, "phase", Phase::Began as u64);
                property_set(object, "timestamp", stamp.to_bits());
                let sequence = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
                counted::retain(view);
                touches.insert(
                    edge.finger,
                    Touch {
                        object,
                        view,
                        taken: false,
                        began_sent: false,
                        delayed: None,
                        ignored,
                        sequence,
                    },
                );
                prepared.push(Prepared {
                    finger: edge.finger,
                    phase: Phase::Began,
                    sample: edge.sample,
                    history: edge.history,
                    object,
                    view,
                    taken: false,
                    began_sent: false,
                    delaying: false,
                    ignored,
                    sequence,
                    held_back: Vec::new(),
                });
            }
            (phase, _) => {
                let Some(existing) = touches.get(&edge.finger) else {
                    continue;
                };
                let previous = point_of(existing.object, "x", "y");
                set_point(existing.object, "previousX", previous);
                set_point(existing.object, "x", point);
                property_set(existing.object, "phase", phase as u64);
                property_set(existing.object, "timestamp", stamp.to_bits());
                prepared.push(Prepared {
                    finger: edge.finger,
                    phase,
                    sample: edge.sample,
                    history: edge.history,
                    object: existing.object,
                    view: existing.view,
                    taken: existing.taken,
                    began_sent: existing.began_sent,
                    delaying: existing.delayed.is_some(),
                    ignored: existing.ignored,
                    sequence: existing.sequence,
                    held_back: Vec::new(),
                });
            }
        }
    }
    if prepared.is_empty() {
        return None;
    }

    let mut active_pairs: Vec<(u64, Id)> = touches.values().map(|touch| (touch.sequence, touch.object)).collect();
    active_pairs.sort_unstable_by_key(|&(sequence, _)| sequence);
    let active: Vec<Id> = active_pairs.into_iter().map(|(_, object)| object).collect();
    let stamp = prepared
        .iter()
        .map(|entry| entry.sample.stamp)
        .reduce(f64::max)
        .unwrap_or(0.0);

    let mut views_to_release = Vec::new();
    for entry in &mut prepared {
        if matches!(entry.phase, Phase::Ended | Phase::Cancelled) {
            if let Some(finished) = touches.remove(&entry.finger) {
                entry.held_back = finished.delayed.unwrap_or_default();
                views_to_release.push(finished.view);
            }
            if entry.phase == Phase::Ended {
                let count = property_get(entry.object, "tapCount").unwrap_or(1) as usize;
                record_last_tap(entry.sample.stamp, entry.sample.point, count);
            }
        }
    }
    drop(guard);
    Some((prepared, active, stamp, views_to_release))
}

/// Dispatches prepared touches grouped by phase to gesture recognizers, then grouped by view.
fn dispatch_prepared(prepared: Vec<Prepared>, event: Id) {
    let mut phases: Vec<(Phase, Vec<Prepared>)> = Vec::new();
    for entry in prepared {
        match phases.iter_mut().find(|(phase, _)| *phase == entry.phase) {
            Some((_, list)) => list.push(entry),
            None => phases.push((entry.phase, vec![entry])),
        }
    }
    for (phase, entries) in phases {
        dispatch_phase_group(phase, entries, event);
    }
}

fn dispatch_phase_group(phase: Phase, entries: Vec<Prepared>, event: Id) {
    let mut caught = Vec::with_capacity(entries.len());
    for entry in &entries {
        let catches = !entry.ignored && phase == Phase::Began && controls::finger_came(entry.view);
        caught.push(catches);
    }
    let changed_touches: Vec<ChangedTouch> = entries
        .iter()
        .map(|entry| ChangedTouch {
            view: entry.view,
            object: entry.object,
            finger: entry.finger,
            point: entry.sample.point,
        })
        .collect();
    let verdicts = gestures::touches_changed_in(&changed_touches, event, phase);

    for (entry, &catches) in entries.iter().zip(&caught) {
        if catches {
            mark_touch(entry.finger, |touch| touch.taken = true);
        }
    }

    let mut cancelled_groups: Vec<(Id, i32, Vec<Id>)> = Vec::new();
    let mut pass_groups: Vec<(Id, Vec<(i32, Id)>)> = Vec::new();
    let mut held_entries: Vec<Prepared> = Vec::new();

    for ((entry, verdict), &catches) in entries.into_iter().zip(verdicts).zip(&caught) {
        if entry.ignored || entry.taken || catches || is_taken(entry.finger) {
            continue;
        }
        let took = verdict == Verdict::Took;
        if entry.delaying && (took || phase == Phase::Cancelled) {
            mark_touch(entry.finger, |active_touch| {
                active_touch.delayed = None;
                active_touch.taken |= took;
            });
            if let Some(holds) = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
                holds.remove(&entry.finger);
            }
            continue;
        }
        match verdict {
            Verdict::Took => {
                mark_touch(entry.finger, |active_touch| active_touch.taken = true);
                if entry.began_sent {
                    property_set(entry.object, "phase", Phase::Cancelled as u64);
                    group_object(&mut cancelled_groups, entry.view, entry.finger, entry.object);
                }
            }
            Verdict::Hold => {
                if !entry.delaying && phase == Phase::Began && delays_content(entry.view) {
                    let (finger, sequence) = (entry.finger, entry.sequence);
                    mark_touch(finger, |active_touch| active_touch.delayed = Some(Vec::new()));
                    run_loop::post_after(CONTENT_DELAY, Box::new(move || content_delay_passed(finger, sequence)));
                }
                held_entries.push(entry);
            }
            Verdict::Pass if entry.delaying => {
                if phase == Phase::Ended {
                    let set = extras::counted_set_from(&[entry.object]);
                    let allowed = content_may_begin(entry.view, set, event);
                    counted::release(set);
                    if allowed {
                        for message in entry.held_back {
                            replay_group(
                                entry.view,
                                entry.finger,
                                &[message.object],
                                message.selector,
                                message.event,
                                &message.state,
                                &message.history,
                            );
                        }
                        group_finger(&mut pass_groups, entry.view, entry.finger, entry.object);
                    }
                } else {
                    mark_touch(entry.finger, |active_touch| {
                        active_touch
                            .delayed
                            .get_or_insert_with(Vec::new)
                            .push(Message::now(entry.object, phase, event))
                    });
                }
            }
            Verdict::Pass => {
                if phase == Phase::Began && delays_content(entry.view) {
                    let (finger, sequence) = (entry.finger, entry.sequence);
                    mark_touch(finger, |active_touch| {
                        active_touch.delayed = Some(vec![Message::now(entry.object, phase, event)])
                    });
                    run_loop::post_after(CONTENT_DELAY, Box::new(move || content_delay_passed(finger, sequence)));
                } else {
                    group_finger(&mut pass_groups, entry.view, entry.finger, entry.object);
                }
            }
        }
    }

    for (view, finger, objects) in cancelled_groups {
        let set = extras::counted_set_from(&objects);
        send_to_view(view, finger, "touchesCancelled:withEvent:", set, event);
        counted::release(set);
    }

    if !held_entries.is_empty() {
        let snapshot = Arc::new(Snapshot::take(&[], event));
        let history: Arc<[History]> = current_history().into();
        let batch = (held_entries.len() > 1).then(next_batch_id);
        for entry in held_entries {
            let message = match batch {
                Some(batch_id) => {
                    Message::in_phase_batch(batch_id, phase, entry.object, event, snapshot.clone(), history.clone())
                }
                None => Message::now(entry.object, phase, event),
            };
            hold_message(
                entry.view,
                entry.finger,
                entry.object,
                entry.began_sent,
                entry.delaying,
                entry.held_back,
                message,
            );
        }
    }

    let selector = selector_for(phase);
    for (view, members) in pass_groups {
        let objects: Vec<Id> = members.iter().map(|&(_, object)| object).collect();
        let first_finger = members[0].0;
        let set = extras::counted_set_from(&objects);
        if phase == Phase::Began {
            if !content_may_begin(view, set, event) {
                for &(finger, _) in &members {
                    mark_touch(finger, |active_touch| active_touch.taken = true);
                }
                counted::release(set);
                continue;
            }
            for &(finger, _) in &members {
                mark_touch(finger, |active_touch| active_touch.began_sent = true);
            }
        }
        send_to_view(view, first_finger, selector, set, event);
        counted::release(set);
    }
}

fn group_object(groups: &mut Vec<(Id, i32, Vec<Id>)>, view: Id, finger: i32, object: Id) {
    match groups.iter_mut().find(|(group_view, ..)| *group_view == view) {
        Some((_, _, objects)) => objects.push(object),
        None => groups.push((view, finger, vec![object])),
    }
}

fn group_finger(groups: &mut Vec<(Id, Vec<(i32, Id)>)>, view: Id, finger: i32, object: Id) {
    match groups.iter_mut().find(|(group_view, _)| *group_view == view) {
        Some((_, members)) => members.push((finger, object)),
        None => groups.push((view, vec![(finger, object)])),
    }
}

fn is_taken(finger: i32) -> bool {
    let touches = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    touches
        .as_ref()
        .and_then(|active| active.get(&finger))
        .is_some_and(|touch| touch.taken)
}
