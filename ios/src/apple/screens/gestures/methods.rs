//! Objective-C methods for `UIGestureRecognizer` subclasses and `UIView` attachment.
//!
//! Used by `super::register`, `super::dispatch` (`recognizers_of`, `remove_hysteresis`), and
//! `super::gestures_tests`. Uses `super::{dispatch, state}`, `screens::touch`,
//! `core_data::collections`, `graphics::geometry`, `shared::{object, stubs}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: public `recognizers_of`, class registration (`register`), pan/spread
//! coordinate helpers, recognizer Objective-C methods, and `UIView` attachment methods.

use std::collections::HashMap;

use super::super::touch::view_to_window;
use super::dispatch::{fire, turn_on_or_off};
use super::state::{
    ensure, on_main, register_properties, with, Kind, Recognizer, BEGAN, CANCELLED, CHANGED, ENDED, PAN_START,
    POSSIBLE, RECOGNIZER_INSTANCE_SIZE, VIEWS,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{apply, invert, Point, IDENTITY};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Returns all gesture recognizers attached to `view`, in attachment order.
pub fn recognizers_of(view: Id) -> Vec<Id> {
    VIEWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|views| views.get(&view))
        .cloned()
        .unwrap_or_default()
}

/// Defines `UIGestureRecognizer`, all built-in subclasses, and `UIView` recognizer methods.
pub(super) fn register() {
    let base = define_class("UIGestureRecognizer", "NSObject", RECOGNIZER_INSTANCE_SIZE);
    methods(
        base,
        &[
            ("init", init as usize),
            ("initWithTarget:action:", init_with_target as usize),
            ("addTarget:action:", add_target as usize),
            ("removeTarget:action:", remove_target as usize),
            ("requireGestureRecognizerToFail:", require_to_fail as usize),
            ("state", state as usize),
            ("setState:", set_state as usize),
            ("view", view as usize),
            ("setEnabled:", set_enabled as usize),
            ("numberOfTouches", number_of_touches as usize),
            ("locationInView:", location_in_view as usize),
            ("locationOfTouch:inView:", location_of_touch as usize),
            ("reset", stubs::return_nothing as usize),
            ("touchesBegan:withEvent:", ignore_touch as usize),
            ("touchesMoved:withEvent:", ignore_touch as usize),
            ("touchesEnded:withEvent:", ignore_touch as usize),
            ("touchesCancelled:withEvent:", ignore_touch as usize),
        ],
    );
    let tap = define_class(
        "UITapGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    let pan = define_class(
        "UIPanGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    methods(
        pan,
        &[
            ("translationInView:", translation_in_view as usize),
            ("setTranslation:inView:", set_translation as usize),
            ("velocityInView:", velocity_in_view as usize),
        ],
    );
    let swipe = define_class(
        "UISwipeGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    let press = define_class(
        "UILongPressGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    let pinch = define_class(
        "UIPinchGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    methods(
        pinch,
        &[
            ("scale", scale as usize),
            ("setScale:", set_scale as usize),
            ("velocity", spread_velocity as usize),
        ],
    );
    let rotate = define_class(
        "UIRotationGestureRecognizer",
        "UIGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    methods(
        rotate,
        &[
            ("rotation", rotation as usize),
            ("setRotation:", set_rotation as usize),
            ("velocity", spread_velocity as usize),
        ],
    );
    let _screen_edge = define_class(
        "UIScreenEdgePanGestureRecognizer",
        "UIPanGestureRecognizer",
        RECOGNIZER_INSTANCE_SIZE,
    );
    register_properties(base, tap, pan, swipe, press);

    methods(
        runtime::class_named("UIView"),
        &[
            ("gestureRecognizerShouldBegin:", view_should_begin as usize),
            ("addGestureRecognizer:", view_add as usize),
            ("removeGestureRecognizer:", view_remove as usize),
            ("gestureRecognizers", view_recognizers as usize),
            ("setGestureRecognizers:", view_set_recognizers as usize),
        ],
    );
}

/// Removes the 10-point pan startup hysteresis along each axis so drags begin smoothly.
pub(super) fn remove_hysteresis(recognizer: Id) {
    let target_view = with(recognizer, |record| record.view).unwrap_or(0);
    let moved = translation_in_view(recognizer, 0, target_view);
    let trim = |value: f64| {
        if value > 0.0 {
            (value - PAN_START).max(0.0)
        } else {
            (value + PAN_START).min(0.0)
        }
    };
    set_translation(
        recognizer,
        0,
        Point {
            x: trim(moved.x),
            y: trim(moved.y),
        },
        target_view,
    );
}

/// Updates scale or rotation and rebases spread tracking so future changes count from `value`.
pub(super) fn set_spread_value(record: &mut Recognizer, value: f64) {
    if record.kind == Kind::Rotation {
        record.rotation = value;
    } else {
        record.scale = value;
    }
    record.rebase_spread();
}

/// Converts a window point into `target_view`'s coordinate space (`0` keeps window points).
fn in_view(point: Point, target_view: Id) -> Point {
    if target_view == 0 {
        return point;
    }
    let to_view = invert(view_to_window(target_view)).unwrap_or(IDENTITY);
    let (x, y) = apply(to_view, point.x, point.y);
    Point { x, y }
}

/// Converts a displacement or velocity vector in window points into `target_view`'s space.
fn along_view(vector: Point, target_view: Id) -> Point {
    if target_view == 0 {
        return vector;
    }
    let transform = invert(view_to_window(target_view)).unwrap_or(IDENTITY);
    Point {
        x: transform.a * vector.x + transform.c * vector.y,
        y: transform.b * vector.x + transform.d * vector.y,
    }
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    ensure(this);
    this
}

pub(super) extern "C" fn init_with_target(this: Id, _: Sel, target: Id, action: Sel) -> Id {
    ensure(this);
    if target != 0 && action != 0 {
        with(this, |record| record.targets.push((target, action)));
    }
    this
}

extern "C" fn add_target(this: Id, _: Sel, target: Id, action: Sel) {
    ensure(this);
    with(this, |record| {
        if target != 0 && action != 0 && !record.targets.contains(&(target, action)) {
            record.targets.push((target, action));
        }
    });
}

/// Removes matching targets; `nil` target or `NULL` action acts as a wildcard.
extern "C" fn remove_target(this: Id, _: Sel, target: Id, action: Sel) {
    with(this, |record| {
        record.targets.retain(|&(existing_target, existing_action)| {
            !((target == 0 || existing_target == target) && (action == 0 || existing_action == action))
        })
    });
}

pub(super) extern "C" fn require_to_fail(this: Id, _: Sel, other: Id) {
    ensure(this);
    with(this, |record| record.requires.push(other));
}

pub(super) extern "C" fn state(this: Id, _: Sel) -> isize {
    with(this, |record| record.state).unwrap_or(POSSIBLE)
}

/// Lets game subclasses update state directly and fires targets on active or terminal states.
extern "C" fn set_state(this: Id, _: Sel, value: isize) {
    ensure(this);
    with(this, |record| record.state = value);
    if matches!(value, BEGAN | CHANGED | ENDED | CANCELLED) {
        fire(this);
    }
}

pub(super) extern "C" fn set_enabled(this: Id, selector: Sel, value: u8) {
    on_main(|| turn_on_or_off(this, selector, value))
}

pub(super) extern "C" fn view(this: Id, _: Sel) -> Id {
    with(this, |record| record.view).unwrap_or(0)
}

extern "C" fn number_of_touches(this: Id, _: Sel) -> usize {
    with(this, |record| record.fingers.len()).unwrap_or(0)
}

/// Returns the active fingers' centroid, or their last centroid once lifted.
pub(super) extern "C" fn location_in_view(this: Id, _: Sel, target_view: Id) -> Point {
    let point = with(this, |record| {
        if record.fingers.is_empty() {
            record.last.0
        } else {
            record.centroid()
        }
    })
    .unwrap_or_default();
    in_view(point, target_view)
}

extern "C" fn location_of_touch(this: Id, _: Sel, index: usize, target_view: Id) -> Point {
    let point = with(this, |record| {
        let mut keys: Vec<i32> = record.fingers.keys().copied().collect();
        keys.sort();
        keys.get(index)
            .and_then(|key| record.fingers.get(key))
            .map(|finger| finger.now)
            .unwrap_or(record.last.0)
    })
    .unwrap_or_default();
    in_view(point, target_view)
}

/// Returns pan translation expressed in `target_view`'s coordinate space.
pub(super) extern "C" fn translation_in_view(this: Id, _: Sel, target_view: Id) -> Point {
    let moved = with(this, |record| {
        let now = if record.fingers.is_empty() {
            record.last.0
        } else {
            record.centroid()
        };
        Point {
            x: now.x - record.origin.x,
            y: now.y - record.origin.y,
        }
    })
    .unwrap_or_default();
    along_view(moved, target_view)
}

pub(super) extern "C" fn set_translation(this: Id, _: Sel, translation: Point, target_view: Id) {
    let transform = if target_view == 0 {
        IDENTITY
    } else {
        view_to_window(target_view)
    };
    let moved = Point {
        x: transform.a * translation.x + transform.c * translation.y,
        y: transform.b * translation.x + transform.d * translation.y,
    };
    with(this, |record| {
        let now = if record.fingers.is_empty() {
            record.last.0
        } else {
            record.centroid()
        };
        record.origin = Point {
            x: now.x - moved.x,
            y: now.y - moved.y,
        };
    });
}

extern "C" fn velocity_in_view(this: Id, _: Sel, target_view: Id) -> Point {
    along_view(with(this, |record| record.velocity).unwrap_or_default(), target_view)
}

pub(super) extern "C" fn scale(this: Id, _: Sel) -> f64 {
    with(this, |record| record.scale).unwrap_or(1.0)
}

extern "C" fn set_scale(this: Id, _: Sel, value: f64) {
    with(this, |record| set_spread_value(record, value));
}

extern "C" fn rotation(this: Id, _: Sel) -> f64 {
    with(this, |record| record.rotation).unwrap_or(0.0)
}

extern "C" fn set_rotation(this: Id, _: Sel, value: f64) {
    with(this, |record| set_spread_value(record, value));
}

/// Returns pinch velocity (scale/s) or rotation velocity (radians/s).
extern "C" fn spread_velocity(this: Id, _: Sel) -> f64 {
    with(this, |record| record.velocity.x).unwrap_or(0.0)
}

extern "C" fn ignore_touch(_this: Id, _: Sel, _touches: Id, _event: Id) {}

pub(super) extern "C" fn view_add(this: Id, _: Sel, recognizer: Id) {
    if recognizer == 0 {
        return;
    }
    ensure(recognizer);
    let old = with(recognizer, |record| std::mem::replace(&mut record.view, this)).unwrap_or(0);
    let mut views = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let views = views.get_or_insert_with(HashMap::new);
    if old != 0 {
        if let Some(list) = views.get_mut(&old) {
            list.retain(|&candidate| candidate != recognizer);
        }
    }
    let list = views.entry(this).or_default();
    if !list.contains(&recognizer) {
        list.push(recognizer);
        // The owning view retains its attached recognizers.
        runtime::send(recognizer, "retain", &[]);
    }
}

pub(super) extern "C" fn view_remove(this: Id, _: Sel, recognizer: Id) {
    let removed = {
        let mut views = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = views.get_or_insert_with(HashMap::new).entry(this).or_default();
        let before = list.len();
        list.retain(|&candidate| candidate != recognizer);
        before != list.len()
    };
    if removed {
        with(recognizer, |record| {
            record.view = 0;
            record.fingers.clear();
            record.state = POSSIBLE;
        });
        runtime::send(recognizer, "release", &[]);
    }
}

/// Default `-[UIView gestureRecognizerShouldBegin:]`, returning `YES` unless overridden.
extern "C" fn view_should_begin(_this: Id, _: Sel, _recognizer: Id) -> bool {
    true
}

extern "C" fn view_recognizers(this: Id, _: Sel) -> Id {
    let list = recognizers_of(this);
    if list.is_empty() {
        0
    } else {
        collections::array_from(&list)
    }
}

extern "C" fn view_set_recognizers(this: Id, selector: Sel, list: Id) {
    for old in recognizers_of(this) {
        view_remove(this, selector, old);
    }
    for recognizer in if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    } {
        view_add(this, selector, recognizer);
    }
}
