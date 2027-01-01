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
use super::holds::{hold_message, replay_group, HELD};
use super::moves::{deliver_moves, tell_of_moves};
use super::objects::{
    make_event, now, point_of, record_last_tap, selector_for, set_point, tap_count, Message, Phase, STATIONARY,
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
/// When a finger last came down or left, for what only the player's own touch may do.
static LAST_TOUCH: Mutex<Option<std::time::Instant>> = Mutex::new(None);
pub(super) static TOUCHES: Mutex<Option<HashMap<i32, Touch>>> = Mutex::new(None);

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

/// Reports whether at least one finger is currently down on the screen.
pub fn fingers_down() -> bool {
    TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|touches| !touches.is_empty())
}

/// Cancels every touch still active on screen (for example when window focus is lost).
#[cfg(target_os = "android")]
pub fn cancel_all() {
    close_batch();
    let active: Vec<(i32, Id, Point)> = {
        let touches = TOUCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        touches
            .as_ref()
            .map(|map| {
                map.iter()
                    .map(|(&finger, touch)| {
                        let window = property_get(touch.object, "window").unwrap_or(0) as Id;
                        let point = point_of(touch.object, "x", "y");
                        (finger, if window != 0 { window } else { key_window() }, point)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let stamp = now();
    for (finger, window, point) in active {
        deliver_samples_in(window, finger, Phase::Cancelled, Sample { point, stamp }, Vec::new());
    }
}

/// How long ago a finger came down or left; `None` before the first one.
pub fn seconds_since_touch() -> Option<f64> {
    let last = LAST_TOUCH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    last.map(|last| last.elapsed().as_secs_f64())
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
        *LAST_TOUCH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(std::time::Instant::now());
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
#[cfg(feature = "own_tests")]
pub(crate) fn touch_seq(finger: i32) -> u64 {
    TOUCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|touches| touches.get(&finger))
        .map_or(0, |touch| touch.sequence)
}

/// Delivers a synthetic finger change through the same path as Android.
#[cfg(feature = "own_tests")]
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
    #[cfg(feature = "own_tests")]
    let _turn = crate::own_tests::running().then(run_loop::main_turn);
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
        Phase::Began if ignoring_touches() || modal_transition_running(window) => {
            let reason = if ignoring_touches() {
                "the app ignores touches now"
            } else {
                "a screen is coming or going"
            };
            crate::log!("a touch is left out: {reason}");
            return;
        }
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
        let place = point_of(other.object, "x", "y");
        set_point(other.object, "previousX", place);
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
        if over {
            controls::finger_left();
        }
        return;
    }
    with_history(history, || {
        let changed = extras::counted_set_from(&[object]);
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
            counted::release(changed);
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
            counted::release(changed);
            return;
        }
        deliver_after_verdict(
            view, finger, object, phase, changed, event, began_sent, delaying, sequence, held_back, verdict,
        );
        counted::release(changed);
    });
    if over {
        controls::finger_left();
    }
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
    let first_set = extras::counted_set_from(&[object]);
    let allowed = content_may_begin(view, first_set, first.event);
    counted::release(first_set);
    if !allowed {
        mark_touch(finger, |active_touch| active_touch.taken = true);
        return;
    }
    mark_touch(finger, |active_touch| active_touch.began_sent = true);
    for message in items {
        replay_group(
            view,
            finger,
            &[message.object],
            message.selector,
            message.event,
            &message.state,
            &message.history,
        );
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
    deliver_from(finger, phase, point, now());
}

/// Delivers a scripted touch that happened at `stamp`, however long the main thread was busy since.
pub(super) fn deliver_from(finger: i32, phase: Phase, point: Point, stamp: f64) {
    deliver_samples(finger, phase, Sample { point, stamp }, Vec::new());
}

fn deliver_samples(finger: i32, phase: Phase, mut sample: Sample, mut history: Vec<Sample>) {
    let turn = window_turn();
    sample.point = screen_to_window_with(turn, sample.point);
    for earlier in &mut history {
        earlier.point = screen_to_window_with(turn, earlier.point);
    }
    deliver_samples_in(window_under(sample.point), finger, phase, sample, history);
}

#[cfg(feature = "own_tests")]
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
            if !delaying && phase == Phase::Began && delays_content(view) {
                mark_touch(finger, |active_touch| active_touch.delayed = Some(Vec::new()));
                run_loop::post_after(CONTENT_DELAY, Box::new(move || content_delay_passed(finger, sequence)));
            }
            hold_message(
                view,
                finger,
                object,
                began_sent,
                delaying,
                held_back,
                Message::now(object, phase, event),
            );
        }
        Verdict::Pass if delaying => {
            if phase == Phase::Ended {
                if content_may_begin(view, changed, event) {
                    for message in held_back {
                        replay_group(
                            view,
                            finger,
                            &[message.object],
                            message.selector,
                            message.event,
                            &message.state,
                            &message.history,
                        );
                    }
                    send_to_view(view, finger, selector_for(phase), changed, event);
                }
            } else {
                mark_touch(finger, |active_touch| {
                    active_touch
                        .delayed
                        .get_or_insert_with(Vec::new)
                        .push(Message::now(object, phase, event))
                });
            }
        }
        Verdict::Pass => {
            if phase == Phase::Began {
                if delays_content(view) {
                    mark_touch(finger, |active_touch| {
                        active_touch.delayed = Some(vec![Message::now(object, phase, event)])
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
