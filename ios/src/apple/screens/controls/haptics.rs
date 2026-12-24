//! `UIFeedbackGenerator` and its impact, selection, and notification kinds.
//!
//! Used by `super::register`. Uses `super::helpers`, `graphics::geometry`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.
//!
//! Nothing is felt: the generators behave as on an iPhone without a Taptic Engine, taking every
//! call and doing nothing.

use super::helpers::OBJECT_INSTANCE_SIZE;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers the feedback generator classes.
pub(super) fn register() {
    let base = define_class("UIFeedbackGenerator", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(base, &[("feedbackGeneratorForView:", for_view as usize)]);
    methods(base, &[("prepare", stubs::return_nothing as usize)]);
    let impact = define_class("UIImpactFeedbackGenerator", "UIFeedbackGenerator", OBJECT_INSTANCE_SIZE);
    class_methods(impact, &[("feedbackGeneratorWithStyle:forView:", with_style as usize)]);
    methods(
        impact,
        &[
            ("initWithStyle:", init_with_style as usize),
            ("impactOccurred", stubs::return_nothing as usize),
            ("impactOccurredWithIntensity:", impact_with_intensity as usize),
            ("impactOccurredAtLocation:", impact_at as usize),
        ],
    );
    let selection = define_class(
        "UISelectionFeedbackGenerator",
        "UIFeedbackGenerator",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        selection,
        &[
            ("selectionChanged", stubs::return_nothing as usize),
            ("selectionChangedAtLocation:", impact_at as usize),
        ],
    );
    let notification = define_class(
        "UINotificationFeedbackGenerator",
        "UIFeedbackGenerator",
        OBJECT_INSTANCE_SIZE,
    );
    methods(notification, &[("notificationOccurred:", notification_of as usize)]);
}

fn made(class: Class) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn for_view(class: Class, _: Sel, _view: Id) -> Id {
    runtime::send(made(class), "autorelease", &[])
}

extern "C" fn with_style(class: Class, _: Sel, _style: isize, _view: Id) -> Id {
    runtime::send(made(class), "autorelease", &[])
}

extern "C" fn init_with_style(this: Id, _: Sel, _style: isize) -> Id {
    this
}

extern "C" fn impact_with_intensity(_this: Id, _: Sel, _intensity: f64) {}

extern "C" fn impact_at(_this: Id, _: Sel, _location: Point) {}

extern "C" fn notification_of(_this: Id, _: Sel, _kind: isize) {}
