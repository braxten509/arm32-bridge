//! What a finger's `UITouch` and its `UIEvent` say beyond where it is: kind, size, force and pen angle.
//!
//! Used by `super::register`. Uses `shared::{object, described}`, `core_data::collections`,
//! `graphics::geometry`, `services::extras` and `apple_objects::runtime`.
//!
//! Every touch is a finger on a screen that doesn't feel force, as on an iPhone 11 or later.
//!
//! Main parts, in order: `register`, `UITouch`'s methods, and `UIEvent`'s.

use std::f64::consts::FRAC_PI_2;

use super::list;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Nothing, Real, Whole};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// About half a fingertip's width, in points.
const FINGER_RADIUS: f64 = 20.0;

const DETAILS: &[Described] = &[
    Described {
        name: "UITouch",
        of_object: &[
            // UITouchTypeDirect.
            ("type", Whole(0)),
            ("majorRadius", Real(FINGER_RADIUS)),
            ("majorRadiusTolerance", Real(FINGER_RADIUS / 4.0)),
            ("force", Real(0.0)),
            ("maximumPossibleForce", Real(0.0)),
            ("altitudeAngle", Real(FRAC_PI_2)),
            ("rollAngle", Real(0.0)),
            ("estimationUpdateIndex", Nothing),
            ("estimatedProperties", Whole(0)),
            ("estimatedPropertiesExpectingUpdates", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIEvent",
        of_object: &[("modifierFlags", Whole(0)), ("buttonMask", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    extend(DETAILS);
    methods(
        runtime::class_named("UITouch"),
        &[
            ("azimuthAngleInView:", azimuth_angle as usize),
            ("azimuthUnitVectorInView:", azimuth_direction as usize),
            ("preciseLocationInView:", precise_location as usize),
            ("precisePreviousLocationInView:", precise_previous_location as usize),
            ("gestureRecognizers", recognizers as usize),
        ],
    );
    methods(
        runtime::class_named("UIEvent"),
        &[
            ("coalescedTouchesForTouch:", coalesced as usize),
            ("predictedTouchesForTouch:", predicted as usize),
            ("touchesForGestureRecognizer:", touches_for_recognizer as usize),
        ],
    );
}

extern "C" fn azimuth_angle(_: Id, _: Sel, _view: Id) -> f64 {
    0.0
}

extern "C" fn azimuth_direction(_: Id, _: Sel, _view: Id) -> Point {
    Point { x: 1.0, y: 0.0 }
}

fn place(touch: Id, message: &str, view: Id) -> Point {
    let selector = runtime::sel(message);
    let Some(found) = runtime::imp_for(touch, selector) else {
        return Point::default();
    };
    let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
    ask(touch, selector, view)
}

extern "C" fn precise_location(this: Id, _: Sel, view: Id) -> Point {
    place(this, "locationInView:", view)
}

extern "C" fn precise_previous_location(this: Id, _: Sel, view: Id) -> Point {
    place(this, "previousLocationInView:", view)
}

/// The recognizers of the touch's view and of the views around it.
extern "C" fn recognizers(this: Id, _: Sel) -> Id {
    let mut found = Vec::new();
    let mut view = runtime::send(this, "view", &[]);
    while view != 0 {
        let list = runtime::send(view, "gestureRecognizers", &[]);
        if list != 0 {
            found.extend(collections::array_items(list));
        }
        view = runtime::send(view, "superview", &[]);
    }
    list(&found)
}

/// Every movement is delivered as it comes, so none are gathered.
extern "C" fn coalesced(_: Id, _: Sel, touch: Id) -> Id {
    list(&[touch])
}

extern "C" fn predicted(_: Id, _: Sel, _touch: Id) -> Id {
    list(&[])
}

extern "C" fn touches_for_recognizer(this: Id, _: Sel, recognizer: Id) -> Id {
    let all = runtime::send(this, "allTouches", &[]);
    if all == 0 {
        return counted::autorelease(extras::set_from(&[]));
    }
    let theirs: Vec<Id> = collections::array_items(runtime::send(all, "allObjects", &[]))
        .into_iter()
        .filter(|&touch| collections::array_items(recognizers(touch, 0)).contains(&recognizer))
        .collect();
    counted::autorelease(extras::set_from(&theirs))
}
