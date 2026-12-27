//! Active touch tracking, gesture/scroll-view holds, move coalescing, and responder delivery.
//!
//! Used by `loader::android` (`deliver`), `screens::gestures` (`release`, `take_from_views`),
//! `screens::controls`, sibling `test_taps`, and companion test suites.
//!
//! Uses `super::{geometry, hit_test, objects, test_taps}`, `screens::{controls, gestures, views}`,
//! `core_data::{run_loop, string}`, `graphics::geometry`, `services::extras`, `shared::{counted,
//! properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: delay/logging constants and global finger tables, `Touch`/`Held` records,
//! public and crate-internal delivery entry points, and private replay/delay/coalescing helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::super::controls;
use super::super::gestures::{self, Verdict};
use super::super::views::{self, ignoring_touches, key_window, modal_transition_running, view_state, window_turn};
use super::geometry::screen_to_window_with;
use super::hit_test::{hit_test, hit_test_with};
use super::moves::{deliver_moves, tell_of_moves};
use super::objects::{
    make_event, now, point_of, record_last_tap, selector_for, set_point, tap_count, Message, Phase, Snapshot,
    STATIONARY,
};
use super::samples::{close_batch, join_batch, with_history, Move, Sample};
use super::test_taps::taps_armed;
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{apply, Point};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// How long a scroll view delays new content touches (`_touchDelayForScrollDetection`).
const CONTENT_DELAY: f64 = 0.15;
const MAX_SCROLL_ANCESTORS: usize = 256;
const LOGGED_INITIAL_TOUCHES: usize = 12;

static NEXT_SEQ: AtomicU64 = AtomicU64::new(1);
pub(super) static TOUCHES: Mutex<Option<HashMap<i32, Touch>>> = Mutex::new(None);
pub(super) static HELD: Mutex<Option<HashMap<i32, Held>>> = Mutex::new(None);

pub(super) struct Touch {
    pub(super) object: Id,
    pub(super) view: Id,
    /// A gesture recognizer claimed this touch, so the view received cancel and hears no more.
    pub(super) taken: bool,
    /// The view received `touchesBegan:withEvent:` and therefore needs cancel if claimed later.
    pub(super) began_sent: bool,
    /// Messages held back by an enclosing scroll view's `delaysContentTouches`, in order.
    pub(super) delayed: Option<Vec<Message>>,
    /// Second finger on a single-touch view (`multipleTouchEnabled` off): only its recognizers hear of it.
    pub(super) ignored: bool,
    /// Monotonic touch sequence number so reused finger numbers do not fire stale timers.
    pub(super) sequence: u64,
}

/// Touch messages held back from a view by delaying gesture recognizers, per finger.
pub(super) struct Held {
    view: Id,
    object: Id,
    began_sent: bool,
    items: Vec<Message>,
}

/// Reports whether at least one finger is currently down on the screen.
pub fn fingers_down() -> bool {
    TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|touches| !touches.is_empty())
}

/// Queues Android's current sample and any history already attached to that event. `is_last` is false while more
/// fingers of the same change follow.
pub fn deliver(finger: i32, phase: Phase, sample: Sample, history: Vec<Sample>, is_last: bool) {
    let work: Box<dyn FnOnce() + Send> = if phase == Phase::Moved {
        let moved = Move {
            finger,
            sample,
            history,
        };
        let Some(batch) = join_batch(moved, is_last) else {
            return;
        };
        Box::new(move || deliver_moves(batch.take()))
    } else {
        close_batch();
        Box::new(move || deliver_samples(finger, phase, sample, history))
    };
    run_loop::post(run_loop::Work::Native(work));
}

/// The view that has heard of a finger and still hears of it.
pub(crate) fn heard_by(finger: i32) -> Option<Id> {
    let touches = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let touch = touches.as_ref()?.get(&finger)?;
    (touch.began_sent && !touch.taken && touch.delayed.is_none()).then_some(touch.view)
}

/// Returns the active touch sequence number for `finger` so tests can trigger timers directly.
#[cfg(test)]
pub(crate) fn touch_seq(finger: i32) -> u64 {
    TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|touches| touches.get(&finger))
        .map_or(0, |touch| touch.sequence)
}

/// Releases or cancels messages held back from a view once delaying gesture recognizers decide.
///
/// Without `cancel`, queued messages replay in order (or append to a still-running scroll-view
/// delay). With `cancel`, the touch is marked taken and the view receives `touchesCancelled` only
/// if it already received `touchesBegan`.
pub(crate) fn release(finger: i32, cancel: bool) {
    let Some(held) = HELD.lock().unwrap().as_mut().and_then(|holds| holds.remove(&finger)) else {
        return;
    };
    if cancel {
        mark_touch(finger, |touch| {
            touch.taken = true;
            touch.delayed = None;
        });
        if held.began_sent {
            property_set(held.object, "phase", Phase::Cancelled as u64);
            let event = held
                .items
                .last()
                .map_or_else(|| make_event(&[held.object], now()), |item| item.event);
            send_to_view(
                held.view,
                finger,
                "touchesCancelled:withEvent:",
                extras::set_from(&[held.object]),
                event,
            );
        }
        return;
    }
    // If the scroll view's 0.15 s delay is still running, wait for it before replaying.
    let mut items = Some(held.items);
    mark_touch(finger, |touch| {
        if let Some(delayed) = touch.delayed.as_mut() {
            delayed.extend(items.take().unwrap_or_default());
        }
    });
    for message in items.unwrap_or_default() {
        if message.selector == "touchesBegan:withEvent:" {
            mark_touch(finger, |touch| touch.began_sent = true);
        }
        replay(held.view, finger, held.object, message);
    }
}

/// Cancels all fingers this gesture claimed, in the order they first touched the screen.
pub(crate) fn take_from_views(fingers: impl IntoIterator<Item = i32>, event: Id) {
    let mut fingers: Vec<i32> = fingers.into_iter().collect();
    {
        let touches = TOUCHES.lock().unwrap();
        fingers.sort_by_key(|finger| {
            touches
                .as_ref()
                .and_then(|active| active.get(finger))
                .map_or(u64::MAX, |touch| touch.sequence)
        });
    }
    for finger in fingers {
        take_from_view(finger, event);
    }
}

fn take_from_view(finger: i32, event: Id) {
    let held = HELD.lock().unwrap().as_mut().and_then(|holds| holds.remove(&finger));
    let touch = TOUCHES
        .lock()
        .unwrap()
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
        property_set(object, "phase", Phase::Cancelled as u64);
        let event = if event == 0 {
            make_event(&[object], now())
        } else {
            event
        };
        send_to_view(
            view,
            finger,
            "touchesCancelled:withEvent:",
            extras::set_from(&[object]),
            event,
        );
    }
}

/// Delivers a synthetic finger change through the same path as Android.
#[cfg(test)]
pub(crate) fn deliver_in(window: Id, finger: i32, phase: Phase, point: Point) {
    deliver_samples_in(
        window,
        finger,
        phase,
        Sample {
            point,
            stamp: run_loop::media_time(),
        },
        Vec::new(),
    );
}

fn deliver_samples_in(window: Id, finger: i32, phase: Phase, sample: Sample, history: Vec<Sample>) {
    // A new finger stops every scroll that coasts, so another test's must not run meanwhile.
    #[cfg(test)]
    let _turn = run_loop::main_turn();
    if window == 0 {
        return;
    }
    if phase == Phase::Moved {
        let moved = Move {
            finger,
            sample,
            history,
        };
        return tell_of_moves(vec![moved]);
    }
    with_history(Vec::new(), || deliver_finger(window, finger, phase, sample, history));
}

fn deliver_finger(window: Id, finger: i32, phase: Phase, sample: Sample, history: Vec<Sample>) {
    let Sample { point, stamp } = sample;
    let began = match phase {
        Phase::Began if ignoring_touches() || modal_transition_running(window) => return,
        Phase::Began => {
            let object = runtime::alloc_instance(runtime::class_named("UITouch"));
            set_point(object, "x", point);
            property_set(object, "phase", Phase::Began as u64);
            property_set(object, "timestamp", stamp.to_bits());
            let mut held: Vec<Id> = TOUCHES
                .lock()
                .unwrap()
                .as_ref()
                .map(|touches| touches.values().map(|touch| touch.object).collect())
                .unwrap_or_default();
            held.push(object);
            let hit = hit_test_with(window, point, make_event(&held, stamp));
            let single_touch = hit != 0 && runtime::send(hit, "isMultipleTouchEnabled", &[]) & 0xFF == 0;
            Some((object, hit, single_touch))
        }
        _ => None,
    };
    let mut guard = TOUCHES.lock().unwrap();
    let touches = guard.get_or_insert_with(HashMap::new);
    let touch = match (phase, touches.get(&finger), began) {
        (Phase::Began, _, Some((object, view, single_touch))) => {
            // A single-touch view hears only its first finger; extra touches get a nil view.
            let ignored = single_touch && touches.values().any(|other| other.view == view && !other.ignored);
            property_set(object, "view", if ignored { 0 } else { view as u64 });
            property_set(object, "window", window as u64);
            property_set(object, "tapCount", tap_count(stamp, point) as u64);
            set_point(object, "previousX", point);
            let sequence = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
            // Retain the hit view while the touch lives, matching UITouch ownership.
            counted::retain(view);
            touches.insert(
                finger,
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
            touches.get(&finger).unwrap()
        }
        (_, Some(existing), _) => existing,
        _ => return,
    };
    let ignored = touch.ignored;
    let (object, view, taken, began_sent, sequence) =
        (touch.object, touch.view, touch.taken, touch.began_sent, touch.sequence);
    let delaying = touch.delayed.is_some();
    if phase != Phase::Began {
        let previous = point_of(object, "x", "y");
        set_point(object, "previousX", previous);
    }
    set_point(object, "x", point);
    property_set(object, "phase", phase as u64);
    property_set(object, "timestamp", stamp.to_bits());
    // Unchanged fingers in the event report `UITouchPhaseStationary`, as on iPhone.
    for other in touches.values().filter(|other| other.object != object) {
        property_set(other.object, "phase", STATIONARY);
    }
    let mut active: Vec<(u64, Id)> = touches.values().map(|touch| (touch.sequence, touch.object)).collect();
    active.sort_unstable_by_key(|&(sequence, _)| sequence);
    let active: Vec<Id> = active.into_iter().map(|(_, object)| object).collect();
    let mut held_back = Vec::new();
    let over = matches!(phase, Phase::Ended | Phase::Cancelled);
    if over {
        held_back = touches
            .remove(&finger)
            .and_then(|finished| finished.delayed)
            .unwrap_or_default();
    }
    if phase == Phase::Ended {
        let count = property_get(object, "tapCount").unwrap_or(1) as usize;
        record_last_tap(stamp, point, count);
    }
    drop(guard);
    if over {
        counted::autorelease(view);
    }

    let event = make_event(&active, stamp);
    let history = Vec::from_iter(super::samples::history_for(object, event, history));
    if ignored {
        // The view takes one finger only, but its recognizers see all of them.
        with_history(history, || {
            gestures::touch_changed_in(view, object, event, finger, phase, point)
        });
        return;
    }
    with_history(history, || {
        let changed = extras::set_from(&[object]);
        // A finger that catches content on its way stops it, and does nothing else.
        let catches = phase == Phase::Began && controls::finger_came(view);
        let verdict = gestures::touch_changed_in(view, object, event, finger, phase, point);
        if catches {
            mark_touch(finger, |touch| touch.taken = true);
        }
        let taken_during_dispatch = TOUCHES
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|touches| touches.get(&finger))
            .is_some_and(|touch| touch.taken);
        if taken || taken_during_dispatch {
            return;
        }
        let took = verdict == Verdict::Took;
        if delaying && (took || phase == Phase::Cancelled) {
            mark_touch(finger, |active_touch| {
                active_touch.delayed = None;
                active_touch.taken |= verdict == Verdict::Took;
            });
            if let Some(holds) = HELD.lock().unwrap().as_mut() {
                holds.remove(&finger);
            }
            return;
        }
        deliver_after_verdict(
            view, finger, object, phase, changed, event, began_sent, delaying, sequence, held_back, verdict,
        );
    });
}

/// Finishes a scroll view's 0.15 s `delaysContentTouches` wait for touch `sequence`.
///
/// Replays buffered messages to the content view in order if the scroll view approves and no
/// gesture recognizer is still holding the finger. Stale timers from reused finger IDs are ignored.
pub(crate) fn content_delay_passed(finger: i32, sequence: u64) {
    let touch = TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|touches| touches.get(&finger))
        .filter(|active_touch| active_touch.sequence == sequence && active_touch.delayed.is_some())
        .map(|active_touch| (active_touch.view, active_touch.object));
    let Some((view, object)) = touch else { return };
    let items = take_delayed(finger);
    if let Some(held) = HELD.lock().unwrap().as_mut().and_then(|holds| holds.get_mut(&finger)) {
        held.items.splice(0..0, items);
        return;
    }
    let Some(first) = items.first() else { return };
    if !content_may_begin(view, first.changed, first.event) {
        mark_touch(finger, |active_touch| active_touch.taken = true);
        return;
    }
    mark_touch(finger, |active_touch| active_touch.began_sent = true);
    for message in items {
        replay(view, finger, object, message);
    }
}

/// Our own window above the game's if one of its views lies under the finger, else the key window.
fn window_under(point: Point) -> Id {
    let ours = views::overlay();
    if ours != 0 && hit_test(ours, point) != ours {
        ours
    } else {
        key_window()
    }
}

/// Delivers a scripted touch in screen points to the key window on the main thread.
pub(super) fn deliver_now(finger: i32, phase: Phase, point: Point) {
    deliver_samples(finger, phase, Sample { point, stamp: now() }, Vec::new());
}

fn deliver_samples(finger: i32, phase: Phase, mut sample: Sample, mut history: Vec<Sample>) {
    let turn = window_turn();
    sample.point = screen_to_window_with(turn, sample.point);
    for earlier in &mut history {
        earlier.point = screen_to_window_with(turn, earlier.point);
    }
    deliver_samples_in(window_under(sample.point), finger, phase, sample, history);
}

#[cfg(test)]
pub(super) fn active_touch_object(finger: i32) -> Option<Id> {
    TOUCHES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|touches| touches.get(&finger))
        .map(|touch| touch.object)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn deliver_after_verdict(
    view: Id,
    finger: i32,
    object: Id,
    phase: Phase,
    changed: Id,
    event: Id,
    began_sent: bool,
    delaying: bool,
    sequence: u64,
    held_back: Vec<Message>,
    verdict: Verdict,
) {
    match verdict {
        Verdict::Took => {
            mark_touch(finger, |active_touch| active_touch.taken = true);
            if began_sent {
                property_set(object, "phase", Phase::Cancelled as u64);
                send_to_view(view, finger, "touchesCancelled:withEvent:", changed, event);
            }
        }
        Verdict::Hold => {
            let mut items = held_back;
            if delaying {
                mark_touch(finger, |active_touch| {
                    items.extend(active_touch.delayed.as_mut().map(std::mem::take).unwrap_or_default())
                });
            } else if phase == Phase::Began && delays_content(view) {
                mark_touch(finger, |active_touch| active_touch.delayed = Some(Vec::new()));
                run_loop::post_after(CONTENT_DELAY, Box::new(move || content_delay_passed(finger, sequence)));
            }
            items.push(Message::now(object, phase, changed, event));
            let mut held = HELD.lock().unwrap();
            let entry = held.get_or_insert_with(HashMap::new).entry(finger).or_insert(Held {
                view,
                object,
                began_sent,
                items: Vec::new(),
            });
            entry.items.extend(items);
        }
        Verdict::Pass if delaying => {
            if phase == Phase::Ended {
                if content_may_begin(view, changed, event) {
                    for message in held_back {
                        replay(view, finger, object, message);
                    }
                    send_to_view(view, finger, selector_for(phase), changed, event);
                }
            } else {
                mark_touch(finger, |active_touch| {
                    active_touch
                        .delayed
                        .get_or_insert_with(Vec::new)
                        .push(Message::now(object, phase, changed, event))
                });
            }
        }
        Verdict::Pass => {
            if phase == Phase::Began {
                if delays_content(view) {
                    mark_touch(finger, |active_touch| {
                        active_touch.delayed = Some(vec![Message::now(object, phase, changed, event)])
                    });
                    run_loop::post_after(CONTENT_DELAY, Box::new(move || content_delay_passed(finger, sequence)));
                    return;
                }
                if !content_may_begin(view, changed, event) {
                    mark_touch(finger, |active_touch| active_touch.taken = true);
                    return;
                }
                mark_touch(finger, |active_touch| active_touch.began_sent = true);
            }
            send_to_view(view, finger, selector_for(phase), changed, event);
        }
    }
}

pub(super) fn mark_touch(finger: i32, update: impl FnOnce(&mut Touch)) {
    if let Some(touch) = TOUCHES
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|touches| touches.get_mut(&finger))
    {
        update(touch);
    }
}

/// Replays a buffered message with its original touch/event snapshot restored during dispatch.
fn replay(view: Id, finger: i32, object: Id, message: Message) {
    let current = Snapshot::take(object, message.event);
    message.state.put_back(object, message.event);
    with_history(message.history, || {
        send_to_view(view, finger, message.selector, message.changed, message.event)
    });
    current.put_back(object, message.event);
}

/// Reports whether `view` or an enclosing scrollable `UIScrollView` has `delaysContentTouches`.
fn delays_content(view: Id) -> bool {
    let class = runtime::class_named("UIScrollView");
    let mut current = view;
    for _ in 0..MAX_SCROLL_ANCESTORS {
        if current == 0 || class == 0 {
            return false;
        }
        if runtime::send(current, "isKindOfClass:", &[class as Id]) & 0xFF != 0
            && runtime::send(current, "isScrollEnabled", &[]) & 0xFF != 0
            && runtime::send(current, "delaysContentTouches", &[]) & 0xFF != 0
        {
            return true;
        }
        current = view_state(current).superview;
    }
    false
}

/// Queries the innermost enclosing `UIScrollView` via `-touchesShouldBegin:withEvent:inContentView:`.
fn content_may_begin(view: Id, touches: Id, event: Id) -> bool {
    let class = runtime::class_named("UIScrollView");
    let mut current = view_state(view).superview;
    for _ in 0..MAX_SCROLL_ANCESTORS {
        if current == 0 || class == 0 {
            return true;
        }
        if runtime::send(current, "isKindOfClass:", &[class as Id]) & 0xFF != 0 {
            return runtime::send(
                current,
                "touchesShouldBegin:withEvent:inContentView:",
                &[touches, event, view],
            ) & 0xFF
                != 0;
        }
        current = view_state(current).superview;
    }
    true
}

fn take_delayed(finger: i32) -> Vec<Message> {
    TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|touches| touches.get_mut(&finger))
        .and_then(|active_touch| active_touch.delayed.take())
        .unwrap_or_default()
}

/// Walks the responder chain from `view` to send `selector`, logging the first few or test taps.
pub(super) fn send_to_view(view: Id, finger: i32, selector: &'static str, changed: Id, event: Id) {
    let first_touch = runtime::send(changed, "anyObject", &[]);
    let point = if first_touch == 0 {
        Point::default()
    } else {
        point_of(first_touch, "x", "y")
    };
    let mut handler = view;
    while handler != 0 && !runtime::responds(handler, selector) {
        handler = view_state(handler).superview;
    }
    static SHOWN: AtomicUsize = AtomicUsize::new(0);
    if SHOWN.fetch_add(1, Ordering::Relaxed) < LOGGED_INITIAL_TOUCHES || taps_armed() {
        let (x, y) = match window_turn() {
            Some(turn) => apply(turn, point.x, point.y),
            None => (point.x, point.y),
        };
        crate::log!(
            "touch {finger} {selector} at {:.0},{:.0}: view {}, handled by {}",
            x,
            y,
            string::describe_class_of(view),
            if handler == 0 {
                "nobody".to_string()
            } else {
                string::describe_class_of(handler)
            }
        );
    }
    if handler != 0 {
        runtime::send(handler, selector, &[changed, event]);
    }
}
