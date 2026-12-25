//! `UIFeedbackGenerator` and its impact, selection, and notification kinds.
//!
//! Used by `super::register`. Uses `super::helpers`, `graphics::geometry`, `services::haptics`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: how each kind feels, `register` and the methods.
//!
//! Without a vibrator nothing is felt, as on an iPhone without a Taptic Engine.

use super::helpers::OBJECT_INSTANCE_SIZE;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::haptics::output::{self, Touch};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// How the impact styles feel, in Apple's order: light, medium, heavy, soft, rigid.
const IMPACTS: [Touch; 5] = [
    touch(0.5, 0.6),
    touch(0.7, 0.6),
    touch(1.0, 0.5),
    touch(0.6, 0.2),
    touch(0.8, 0.9),
];
const SELECTION: Touch = touch(0.4, 0.7);
/// The taps of the notification kinds, in Apple's order: success, warning, error.
const SUCCESS: &[(f64, Touch)] = &[(0.0, touch(0.6, 0.6)), (0.12, touch(0.9, 0.6))];
const WARNING: &[(f64, Touch)] = &[(0.0, touch(0.9, 0.6)), (0.18, touch(0.6, 0.6))];
const ERROR: &[(f64, Touch)] = &[
    (0.0, touch(0.7, 0.6)),
    (0.1, touch(0.7, 0.6)),
    (0.2, touch(0.9, 0.6)),
    (0.34, touch(0.5, 0.6)),
];
const STYLE: &str = "impactStyle";
const MEDIUM: u64 = 1;

const fn touch(intensity: f32, sharpness: f32) -> Touch {
    Touch { intensity, sharpness }
}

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
            ("impactOccurred", impact_occurred as usize),
            ("impactOccurredWithIntensity:", impact_with_intensity as usize),
            ("impactOccurredAtLocation:", impact_at as usize),
            (
                "impactOccurredWithIntensity:atLocation:",
                impact_with_intensity_at as usize,
            ),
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
            ("selectionChanged", selection_changed as usize),
            ("selectionChangedAtLocation:", selection_changed_at as usize),
        ],
    );
    let notification = define_class(
        "UINotificationFeedbackGenerator",
        "UIFeedbackGenerator",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        notification,
        &[
            ("notificationOccurred:", notification_of as usize),
            ("notificationOccurred:atLocation:", notification_at as usize),
        ],
    );
}

fn made(class: Class) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn for_view(class: Class, _: Sel, _view: Id) -> Id {
    runtime::send(made(class), "autorelease", &[])
}

extern "C" fn with_style(class: Class, _: Sel, style: isize, _view: Id) -> Id {
    let generator = made(class);
    property_set(generator, STYLE, style as u64);
    runtime::send(generator, "autorelease", &[])
}

extern "C" fn init_with_style(this: Id, _: Sel, style: isize) -> Id {
    property_set(this, STYLE, style as u64);
    this
}

extern "C" fn impact_occurred(this: Id, selector: Sel) {
    impact_with_intensity(this, selector, 1.0);
}

extern "C" fn impact_with_intensity(this: Id, _: Sel, intensity: f64) {
    let style = property_get(this, STYLE).unwrap_or(MEDIUM) as usize;
    let feeling = IMPACTS.get(style).unwrap_or(&IMPACTS[MEDIUM as usize]);
    let part = intensity.clamp(0.0, 1.0) as f32;
    output::taps(&[(0.0, touch(feeling.intensity * part, feeling.sharpness))]);
}

extern "C" fn impact_at(this: Id, selector: Sel, _location: Point) {
    impact_with_intensity(this, selector, 1.0);
}

extern "C" fn impact_with_intensity_at(this: Id, selector: Sel, intensity: f64, _location: Point) {
    impact_with_intensity(this, selector, intensity);
}

extern "C" fn selection_changed(_this: Id, _: Sel) {
    output::taps(&[(0.0, SELECTION)]);
}

extern "C" fn selection_changed_at(this: Id, selector: Sel, _location: Point) {
    selection_changed(this, selector);
}

extern "C" fn notification_of(_this: Id, _: Sel, kind: isize) {
    output::taps(match kind {
        0 => SUCCESS,
        1 => WARNING,
        _ => ERROR,
    });
}

extern "C" fn notification_at(this: Id, selector: Sel, kind: isize, _location: Point) {
    notification_of(this, selector, kind);
}
