//! `UITouch` and `UIEvent` Objective-C classes, snapshots, tap counting, and monotonic timestamps.
//!
//! Used by `super::register`, sibling `delivery` and `delivery_tests`, and `screens::{controls,
//! gestures, pickers, tables}`. Uses `super::geometry`, `screens::views::key_window`,
//! `core_data::collections`, `graphics::geometry`, `services::extras`, `shared::{object,
//! properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: phase/tap constants and event statics, `Phase`/`Snapshot`/`Message`
//! types, public `location_in`, module-internal event/snapshot helpers, and Objective-C handlers.

use std::sync::{Mutex, OnceLock};

use super::super::views::key_window;
use super::geometry::point_in_view;
use super::samples::{current_history, History};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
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

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Began = 0,
    Moved = 1,
    Ended = 3,
    Cancelled = 4,
}

/// Touch and event property state captured at one moment so delayed messages replay accurately.
#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    phase: u64,
    location: Point,
    previous: Point,
    stamp: u64,
    /// Event touches set and timestamp.
    all: u64,
    event_stamp: u64,
}

impl Snapshot {
    pub(super) fn take(object: Id, event: Id) -> Snapshot {
        Snapshot {
            phase: property_get(object, "phase").unwrap_or(0),
            location: point_of(object, "x", "y"),
            previous: point_of(object, "previousX", "previousY"),
            stamp: property_get(object, "timestamp").unwrap_or(0),
            all: property_get(event, "touches").unwrap_or(0),
            event_stamp: property_get(event, "timestamp").unwrap_or(0),
        }
    }

    pub(super) fn put_back(self, object: Id, event: Id) {
        property_set(object, "phase", self.phase);
        set_point(object, "x", self.location);
        set_point(object, "previousX", self.previous);
        property_set(object, "timestamp", self.stamp);
        property_set(event, "touches", self.all);
        property_set(event, "timestamp", self.event_stamp);
    }
}

/// Delayed touch delivery message paired with the touch/event snapshot from when it happened.
pub(super) struct Message {
    pub(super) selector: &'static str,
    pub(super) changed: Id,
    pub(super) event: Id,
    pub(super) state: Snapshot,
    pub(super) history: Option<History>,
}

impl Message {
    /// Captures a message for `object`'s current touch state and `phase`.
    pub(super) fn now(object: Id, phase: Phase, changed: Id, event: Id) -> Message {
        let mut state = Snapshot::take(object, event);
        state.phase = phase as u64;
        Message {
            selector: selector_for(phase),
            changed,
            event,
            state,
            history: current_history(),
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
    property_set(event, "touches", extras::set_from(touches) as u64);
    property_set(event, "timestamp", stamp.to_bits());
    event
}

#[cfg(test)]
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
    extras::set_from(&list)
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
