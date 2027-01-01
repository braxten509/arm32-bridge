//! `UITouch` and `UIEvent` Objective-C classes, snapshots, tap counting, and monotonic timestamps.
//!
//! Used by `super::register`, sibling `delivery` and `delivery_tests`, and `screens::{controls,
//! gestures, pickers, tables}`. Uses `super::geometry`, `screens::views::key_window`,
//! `core_data::collections`, `graphics::geometry`, `services::extras`, `shared::{object,
//! properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: phase/tap constants and event statics, `Phase`/`Snapshot`/`Message`
//! types, public `location_in`, module-internal event/snapshot helpers, and Objective-C handlers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::super::views::key_window;
use super::geometry::point_in_view;
use super::samples::{current_history, History};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UITouchPhaseStationary`.
pub(super) const STATIONARY: u64 = 2;
/// `UIEventTypeTouches`.
const UI_EVENT_TYPE_TOUCHES: isize = 0;
/// `UIEventTypeMotion`.
const UI_EVENT_TYPE_MOTION: isize = 1;
/// `UIEventSubtypeNone`.
const UI_EVENT_SUBTYPE_NONE: isize = 0;
/// Maximum interval in seconds between consecutive taps of a multi-tap.
const TAP_GAP: f64 = 0.35;
/// Maximum distance in points between consecutive taps of a multi-tap.
const TAP_DISTANCE: f64 = 25.0;
const OBJECT_INSTANCE_SIZE: usize = 8;

/// Singleton touches `UIEvent`, updated on each touch change just as UIKit keeps one event.
static EVENT: OnceLock<usize> = OnceLock::new();
/// Singleton motion `UIEvent` used for UIKit shake callbacks (`motionBegan:withEvent:`, etc.).
static MOTION_EVENT: OnceLock<usize> = OnceLock::new();
/// Last lifted finger: `(timestamp, window_point, tap_count)` for computing `tapCount`.
static LAST_TAP: Mutex<Option<(f64, Point, usize)>> = Mutex::new(None);
/// Monotonic order for held messages so released multi-finger streams replay chronologically.
static NEXT_MESSAGE_ORDER: AtomicU64 = AtomicU64::new(1);
/// Monotonic identifier for held multi-finger move batches.
static NEXT_BATCH_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Began = 0,
    Moved = 1,
    Ended = 3,
    Cancelled = 4,
}

#[derive(Clone, Copy)]
struct TouchState {
    object: Id,
    phase: u64,
    location: Point,
    previous: Point,
    stamp: u64,
}

/// Touch and event property state captured at one moment so delayed messages replay accurately.
pub(super) struct Snapshot {
    touches: Vec<TouchState>,
    /// Retained event touches set and timestamp.
    all: Id,
    event_stamp: u64,
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        counted::release(self.all);
    }
}

impl Snapshot {
    pub(super) fn take(objects: &[Id], event: Id) -> Snapshot {
        let all = property_get(event, "touches").unwrap_or(0) as Id;
        counted::retain(all);
        let mut seen = if all != 0 {
            collections::array_items(runtime::send(all, "allObjects", &[]))
        } else {
            Vec::new()
        };
        for &object in objects {
            if object != 0 && !seen.contains(&object) {
                seen.push(object);
            }
        }
        let touches = seen
            .into_iter()
            .filter(|&object| object != 0)
            .map(|object| TouchState {
                object,
                phase: property_get(object, "phase").unwrap_or(0),
                location: point_of(object, "x", "y"),
                previous: point_of(object, "previousX", "previousY"),
                stamp: property_get(object, "timestamp").unwrap_or(0),
            })
            .collect();
        Snapshot {
            touches,
            all,
            event_stamp: property_get(event, "timestamp").unwrap_or(0),
        }
    }

    pub(super) fn touch_objects(&self) -> Vec<Id> {
        self.touches.iter().map(|entry| entry.object).collect()
    }

    fn set_phase(&mut self, object: Id, phase: u64) {
        if let Some(entry) = self.touches.iter_mut().find(|entry| entry.object == object) {
            entry.phase = phase;
        }
    }

    pub(super) fn put_back(&self, event: Id) {
        for entry in &self.touches {
            property_set(entry.object, "phase", entry.phase);
            set_point(entry.object, "x", entry.location);
            set_point(entry.object, "previousX", entry.previous);
            property_set(entry.object, "timestamp", entry.stamp);
        }
        property_set_object(event, "touches", self.all);
        property_set(event, "timestamp", self.event_stamp);
    }
}

/// Saves and restores a `UIEvent`'s touches set and timestamp around nested cancellation.
pub(crate) struct EventGuard {
    event: Id,
    touches: Id,
    stamp: u64,
}

impl Drop for EventGuard {
    fn drop(&mut self) {
        property_set_object(self.event, "touches", self.touches);
        counted::release(self.touches);
        property_set(self.event, "timestamp", self.stamp);
    }
}

/// Preserves `event`'s touch set and timestamp until the returned guard drops.
pub(crate) fn preserve_event(event: Id) -> Option<EventGuard> {
    if event == 0 {
        return None;
    }
    let touches = property_get(event, "touches").unwrap_or(0) as Id;
    counted::retain(touches);
    let stamp = property_get(event, "timestamp").unwrap_or(0);
    Some(EventGuard { event, touches, stamp })
}

/// Runs `work` with a temporary singleton event, restoring the previous event state afterward.
pub(super) fn with_temp_event<T>(touches: &[Id], stamp: f64, work: impl FnOnce(Id) -> T) -> T {
    let saved = EVENT.get().copied().and_then(|event| preserve_event(event as Id));
    let event = make_event(touches, stamp);
    let answer = work(event);
    drop(saved);
    answer
}

pub(super) fn next_batch_id() -> u64 {
    NEXT_BATCH_ID.fetch_add(1, Ordering::Relaxed)
}

/// Delayed touch delivery message paired with the touch/event snapshot from when it happened.
pub(super) struct Message {
    pub(super) order: u64,
    pub(super) batch: Option<u64>,
    pub(super) object: Id,
    pub(super) selector: &'static str,
    pub(super) event: Id,
    pub(super) state: Arc<Snapshot>,
    pub(super) history: Arc<[History]>,
}

impl Message {
    /// Captures a message for `object`'s current touch state and `phase`.
    pub(super) fn now(object: Id, phase: Phase, event: Id) -> Message {
        let mut state = Snapshot::take(&[object], event);
        state.set_phase(object, phase as u64);
        Message {
            order: NEXT_MESSAGE_ORDER.fetch_add(1, Ordering::Relaxed),
            batch: None,
            object,
            selector: selector_for(phase),
            event,
            state: Arc::new(state),
            history: current_history().into(),
        }
    }

    /// Captures a message belonging to a shared multi-finger move batch.
    pub(super) fn in_batch(
        batch: u64,
        object: Id,
        event: Id,
        state: Arc<Snapshot>,
        history: Arc<[History]>,
    ) -> Message {
        Self::in_phase_batch(batch, Phase::Moved, object, event, state, history)
    }

    /// Captures a message belonging to a shared multi-finger batch of any phase.
    pub(super) fn in_phase_batch(
        batch: u64,
        phase: Phase,
        object: Id,
        event: Id,
        state: Arc<Snapshot>,
        history: Arc<[History]>,
    ) -> Message {
        Message {
            order: NEXT_MESSAGE_ORDER.fetch_add(1, Ordering::Relaxed),
            batch: Some(batch),
            object,
            selector: selector_for(phase),
            event,
            state,
            history,
        }
    }
}

/// Returns a `UITouch`'s current location expressed in `view`'s coordinate space (`-locationInView:`).
pub fn location_in(touch: Id, view: Id) -> Point {
    touch_location_in_view(touch, 0, view)
}

/// Returns the shared motion `UIEvent` populated with `timestamp` and `subtype`.
pub(crate) fn make_motion_event(timestamp: f64, subtype: isize) -> Id {
    let event = *MOTION_EVENT.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIEvent")) as usize) as Id;
    property_set(event, "type", UI_EVENT_TYPE_MOTION as u64);
    property_set(event, "subtype", subtype as u64);
    property_set(event, "timestamp", timestamp.to_bits());
    event
}

/// Registers the `UITouch` and `UIEvent` classes and their Objective-C methods.
pub(super) fn register_classes() {
    let touch_class = define_class("UITouch", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        touch_class,
        &[
            ("locationInView:", touch_location_in_view as usize),
            ("previousLocationInView:", touch_previous_location_in_view as usize),
            ("phase", touch_phase as usize),
            ("tapCount", touch_tap_count as usize),
            ("timestamp", touch_timestamp as usize),
            ("view", touch_view as usize),
            ("window", touch_window as usize),
        ],
    );
    let event_class = define_class("UIEvent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        event_class,
        &[
            ("allTouches", event_all_touches as usize),
            ("touchesForView:", event_touches_for_view as usize),
            ("touchesForWindow:", event_all_touches as usize),
            ("timestamp", event_timestamp as usize),
            ("type", event_type as usize),
            ("subtype", event_subtype as usize),
        ],
    );
}

pub(super) fn selector_for(phase: Phase) -> &'static str {
    match phase {
        Phase::Began => "touchesBegan:withEvent:",
        Phase::Moved => "touchesMoved:withEvent:",
        Phase::Ended => "touchesEnded:withEvent:",
        Phase::Cancelled => "touchesCancelled:withEvent:",
    }
}

pub(super) fn make_event(touches: &[Id], stamp: f64) -> Id {
    let event = *EVENT.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIEvent")) as usize) as Id;
    let set = extras::counted_set_from(touches);
    property_set_object(event, "touches", set);
    counted::release(set);
    property_set(event, "timestamp", stamp.to_bits());
    event
}

#[cfg(feature = "own_tests")]
pub(super) fn current_event() -> Id {
    *EVENT.get().unwrap() as Id
}

pub(super) fn now() -> f64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

pub(super) fn set_point(object: Id, key: &'static str, point: Point) {
    property_set(object, key, point.x.to_bits());
    let second: &'static str = match key {
        "x" => "y",
        _ => "previousY",
    };
    property_set(object, second, point.y.to_bits());
}

pub(super) fn point_of(object: Id, x_key: &'static str, y_key: &'static str) -> Point {
    Point {
        x: f64::from_bits(property_get(object, x_key).unwrap_or(0)),
        y: f64::from_bits(property_get(object, y_key).unwrap_or(0)),
    }
}

/// Computes `tapCount` for a new finger down based on the previous lift's time and position.
pub(super) fn tap_count(timestamp: f64, location: Point) -> usize {
    match *LAST_TAP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        Some((when, place, count))
            if timestamp >= when
                && timestamp - when <= TAP_GAP
                && (location.x - place.x).hypot(location.y - place.y) <= TAP_DISTANCE =>
        {
            count + 1
        }
        _ => 1,
    }
}

pub(super) fn record_last_tap(timestamp: f64, location: Point, count: usize) {
    *LAST_TAP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((timestamp, location, count));
}

extern "C" fn touch_location_in_view(this: Id, _: Sel, view: Id) -> Point {
    let location = point_of(this, "x", "y");
    if view == 0 {
        return location;
    }
    point_in_view(view, location)
}

extern "C" fn touch_previous_location_in_view(this: Id, _: Sel, view: Id) -> Point {
    let location = point_of(this, "previousX", "previousY");
    if view == 0 {
        return location;
    }
    point_in_view(view, location)
}

extern "C" fn touch_phase(this: Id, _: Sel) -> isize {
    property_get(this, "phase").unwrap_or(0) as isize
}

extern "C" fn touch_tap_count(this: Id, _: Sel) -> usize {
    property_get(this, "tapCount").unwrap_or(1) as usize
}

extern "C" fn touch_timestamp(this: Id, _: Sel) -> f64 {
    f64::from_bits(property_get(this, "timestamp").unwrap_or(0))
}

extern "C" fn touch_view(this: Id, _: Sel) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn touch_window(this: Id, _: Sel) -> Id {
    property_get(this, "window").map_or_else(key_window, |window| window as Id)
}

extern "C" fn event_all_touches(this: Id, _: Sel) -> Id {
    property_get(this, "touches").unwrap_or(0) as Id
}

extern "C" fn event_touches_for_view(this: Id, _: Sel, view: Id) -> Id {
    let all = event_all_touches(this, 0);
    let list: Vec<Id> = collections::array_items(runtime::send(all, "allObjects", &[]))
        .into_iter()
        .filter(|&item| property_get(item, "view").unwrap_or(0) as Id == view)
        .collect();
    counted::autorelease(extras::counted_set_from(&list))
}

extern "C" fn event_timestamp(this: Id, _: Sel) -> f64 {
    f64::from_bits(property_get(this, "timestamp").unwrap_or(0))
}

extern "C" fn event_type(this: Id, _: Sel) -> isize {
    property_get(this, "type")
        .map(|value| value as isize)
        .unwrap_or(UI_EVENT_TYPE_TOUCHES)
}

extern "C" fn event_subtype(this: Id, _: Sel) -> isize {
    property_get(this, "subtype")
        .map(|value| value as isize)
        .unwrap_or(UI_EVENT_SUBTYPE_NONE)
}
