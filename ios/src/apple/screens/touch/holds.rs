//! Gesture-delayed touch holds, batched cancellation, and snapshot-preserving replay.
//!
//! Used by `super::{delivery, mod, moves}`. Uses `super::{delivery, objects, samples}`,
//! `services::extras`, `shared::{counted, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the `HELD` table and `Held` record, public hold/release/cancel helpers,
//! and chronological batch replay.

use std::collections::HashMap;
use std::sync::Mutex;

use super::delivery::{mark_touch, send_to_view, TOUCHES};
use super::objects::{now, with_temp_event, Message, Phase, Snapshot};
use super::samples::{with_history, History};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::Id;

pub(super) static HELD: Mutex<Option<HashMap<i32, Held>>> = Mutex::new(None);

/// Touch messages held back from a view by delaying gesture recognizers, per finger.
pub(super) struct Held {
    pub(super) view: Id,
    pub(super) object: Id,
    pub(super) began_sent: bool,
    pub(super) items: Vec<Message>,
}

/// Buffers a held touch message for `finger`, folding in any scroll-view delayed messages first.
pub(super) fn hold_message(
    view: Id,
    finger: i32,
    object: Id,
    began_sent: bool,
    delaying: bool,
    mut items: Vec<Message>,
    message: Message,
) {
    if delaying {
        mark_touch(finger, |active_touch| {
            items.extend(active_touch.delayed.as_mut().map(std::mem::take).unwrap_or_default())
        });
    }
    items.push(message);
    let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = held.get_or_insert_with(HashMap::new).entry(finger).or_insert(Held {
        view,
        object,
        began_sent,
        items: Vec::new(),
    });
    entry.items.extend(items);
}

/// Releases or cancels held messages for one or more fingers together, keeping move batches intact.
pub(crate) fn release_many(fingers: &[i32], cancel: bool) {
    let mut released_holds = Vec::new();
    {
        let mut guard = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(holds) = guard.as_mut() {
            for &finger in fingers {
                if let Some(held) = holds.remove(&finger) {
                    released_holds.push((finger, held));
                }
            }
        }
    }
    if released_holds.is_empty() {
        return;
    }
    if cancel {
        let mut groups: Vec<(Id, i32, Vec<Id>)> = Vec::new();
        let mut cancelled_objects = Vec::new();
        for (finger, held) in released_holds {
            mark_touch(finger, |touch| {
                touch.taken = true;
                touch.delayed = None;
            });
            if held.began_sent {
                property_set(held.object, "phase", Phase::Cancelled as u64);
                cancelled_objects.push(held.object);
                group_touch(&mut groups, held.view, finger, held.object);
            }
        }
        if !groups.is_empty() {
            with_temp_event(&cancelled_objects, now(), |cancel_event| {
                deliver_cancellations(groups, cancel_event);
            });
        }
        return;
    }
    // If a scroll view's 0.15 s delay is still running for a finger, append its items there.
    let mut pending: Vec<(i32, Id, Message)> = Vec::new();
    for (finger, held) in released_holds {
        let mut items = Some(held.items);
        mark_touch(finger, |touch| {
            if let Some(delayed) = touch.delayed.as_mut() {
                delayed.extend(items.take().unwrap_or_default());
            }
        });
        for message in items.unwrap_or_default() {
            pending.push((finger, held.view, message));
        }
    }
    pending.sort_by_key(|(_, _, message)| message.order);
    replay_pending(pending);
}

/// Cancels all fingers this gesture claimed, marking every touch before sending one callback per view.
pub(crate) fn take_from_views(fingers: impl IntoIterator<Item = i32>, event: Id) {
    let mut fingers: Vec<i32> = fingers.into_iter().collect();
    {
        let touches = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fingers.sort_by_key(|finger| {
            touches
                .as_ref()
                .and_then(|active| active.get(finger))
                .map_or(u64::MAX, |touch| touch.sequence)
        });
    }
    fingers.dedup();
    let held_entries: Vec<(i32, Option<Held>)> = {
        let mut guard = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        fingers
            .into_iter()
            .map(|finger| (finger, guard.as_mut().and_then(|holds| holds.remove(&finger))))
            .collect()
    };
    let mut groups: Vec<(Id, i32, Vec<Id>)> = Vec::new();
    let mut cancelled_objects = Vec::new();
    {
        let mut guard = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (finger, held) in held_entries {
            let touch = guard
                .as_mut()
                .and_then(|touches| touches.get_mut(&finger))
                .filter(|touch| !touch.taken)
                .map(|touch| {
                    touch.taken = true;
                    touch.delayed = None;
                    (touch.object, touch.view, touch.began_sent)
                })
                .or_else(|| held.as_ref().map(|held| (held.object, held.view, held.began_sent)));
            if let Some((object, view, true)) = touch {
                cancelled_objects.push(object);
                group_touch(&mut groups, view, finger, object);
            }
        }
    }
    if groups.is_empty() {
        return;
    }
    for &object in &cancelled_objects {
        property_set(object, "phase", Phase::Cancelled as u64);
    }
    if event == 0 {
        with_temp_event(&cancelled_objects, now(), |cancel_event| {
            deliver_cancellations(groups, cancel_event);
        });
    } else {
        deliver_cancellations(groups, event);
    }
}

/// Replays chronologically ordered messages, reuniting held multi-finger move batches per view.
fn replay_pending(pending: Vec<(i32, Id, Message)>) {
    let mut index = 0;
    while index < pending.len() {
        if let Some(batch) = pending[index].2.batch {
            let start = index;
            while index < pending.len() && pending[index].2.batch == Some(batch) {
                index += 1;
            }
            let first = &pending[start].2;
            let mut groups: Vec<(Id, i32, Vec<Id>)> = Vec::new();
            for (finger, view, message) in &pending[start..index] {
                if first.selector == "touchesBegan:withEvent:" {
                    mark_touch(*finger, |touch| touch.began_sent = true);
                }
                group_touch(&mut groups, *view, *finger, message.object);
            }
            for (view, finger, objects) in groups {
                replay_group(
                    view,
                    finger,
                    &objects,
                    first.selector,
                    first.event,
                    &first.state,
                    &first.history,
                );
            }
        } else {
            let (finger, view, message) = &pending[index];
            if message.selector == "touchesBegan:withEvent:" {
                mark_touch(*finger, |touch| touch.began_sent = true);
            }
            replay_group(
                *view,
                *finger,
                &[message.object],
                message.selector,
                message.event,
                &message.state,
                &message.history,
            );
            index += 1;
        }
    }
}

/// Replays one or more touches from a shared snapshot and coalesced history.
pub(super) fn replay_group(
    view: Id,
    finger: i32,
    objects: &[Id],
    selector: &'static str,
    event: Id,
    state: &Snapshot,
    history: &[History],
) {
    let saved_objects = state.touch_objects();
    let current = Snapshot::take(&saved_objects, event);
    state.put_back(event);
    with_history(history.to_vec(), || {
        let changed = extras::counted_set_from(objects);
        send_to_view(view, finger, selector, changed, event);
        counted::release(changed);
    });
    current.put_back(event);
}

fn group_touch(groups: &mut Vec<(Id, i32, Vec<Id>)>, view: Id, finger: i32, object: Id) {
    match groups.iter_mut().find(|(group_view, ..)| *group_view == view) {
        Some((_, _, objects)) => objects.push(object),
        None => groups.push((view, finger, vec![object])),
    }
}

fn deliver_cancellations(groups: Vec<(Id, i32, Vec<Id>)>, cancel_event: Id) {
    for (view, finger, objects) in groups {
        let set = extras::counted_set_from(&objects);
        send_to_view(view, finger, "touchesCancelled:withEvent:", set, cancel_event);
        counted::release(set);
    }
}
