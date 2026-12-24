//! `NSObject` UIAccessibility properties, `UIAccessibilityTrait*` constants, and C functions.
//!
//! Used by `super::register` (and `super::bars` for `UIBarItem`) during UIKit control setup so
//! views and controls can store and read accessibility metadata and resolve Apple's exported trait
//! bitmask symbols.
//!
//! No assistive feature (VoiceOver, Zoom and the rest) runs here, so the C functions report each
//! one off, and no hearing device is paired. The two switches an iPhone ships with turned on
//! (video autoplay and shake to undo) report on, as on an untouched device.
//!
//! Uses `shared::{object, properties, stubs}`, `graphics::geometry`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! Main parts, in order: `UIAccessibilityTraits` table, `register`, `add_identifier`, shared property
//! accessors, frame and activation point, and the C functions.

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs::{return_false, return_nil, return_nothing, return_true};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `UIAccessibilityTraits` bitmask values from `UIAccessibilityConstants.h`.
const ACCESSIBILITY_TRAITS: [(&str, u64); 17] = [
    ("UIAccessibilityTraitNone", 0),
    ("UIAccessibilityTraitButton", 1),
    ("UIAccessibilityTraitLink", 1 << 1),
    ("UIAccessibilityTraitImage", 1 << 2),
    ("UIAccessibilityTraitSelected", 1 << 3),
    ("UIAccessibilityTraitPlaysSound", 1 << 4),
    ("UIAccessibilityTraitKeyboardKey", 1 << 5),
    ("UIAccessibilityTraitStaticText", 1 << 6),
    ("UIAccessibilityTraitSummaryElement", 1 << 7),
    ("UIAccessibilityTraitNotEnabled", 1 << 8),
    ("UIAccessibilityTraitUpdatesFrequently", 1 << 9),
    ("UIAccessibilityTraitSearchField", 1 << 10),
    ("UIAccessibilityTraitStartsMediaSession", 1 << 11),
    ("UIAccessibilityTraitAdjustable", 1 << 12),
    ("UIAccessibilityTraitAllowsDirectInteraction", 1 << 13),
    ("UIAccessibilityTraitCausesPageTurn", 1 << 14),
    ("UIAccessibilityTraitHeader", 1 << 16),
];

/// `NSNotFound`: the index answer for an element that is not there.
const NOT_FOUND: isize = isize::MAX;
/// Where an element's accessibility frame and activation point are kept (each number by itself).
const FRAME_KEYS: [&str; 4] = [
    "accessibilityFrameX",
    "accessibilityFrameY",
    "accessibilityFrameWidth",
    "accessibilityFrameHeight",
];
const POINT_KEYS: [&str; 2] = ["accessibilityActivationPointX", "accessibilityActivationPointY"];

/// Registers `NSObject` accessibility methods and exports `UIAccessibilityTrait*` symbols.
///
/// These are Apple's iOS 6.1 `NSObject` accessibility categories. The properties keep what the game
/// sets; focus, actions and containers answer as an object that adds nothing of its own does.
pub(super) fn register(registry: &mut Registry) {
    let object = runtime::class_named("NSObject");
    methods(
        object,
        &[
            ("isAccessibilityElement", access_element as usize),
            ("setIsAccessibilityElement:", access_set_element as usize),
            ("accessibilityTraits", access_traits as usize),
            ("setAccessibilityTraits:", access_set_traits as usize),
            ("accessibilityLabel", access_label as usize),
            ("setAccessibilityLabel:", access_set_label as usize),
            ("accessibilityHint", access_hint as usize),
            ("setAccessibilityHint:", access_set_hint as usize),
            ("accessibilityValue", access_value as usize),
            ("setAccessibilityValue:", access_set_value as usize),
            ("accessibilityLanguage", access_language as usize),
            ("setAccessibilityLanguage:", access_set_language as usize),
            ("accessibilityElementsHidden", access_elements_hidden as usize),
            ("setAccessibilityElementsHidden:", access_set_elements_hidden as usize),
            ("accessibilityViewIsModal", access_view_is_modal as usize),
            ("setAccessibilityViewIsModal:", access_set_view_is_modal as usize),
            ("shouldGroupAccessibilityChildren", access_groups_children as usize),
            (
                "setShouldGroupAccessibilityChildren:",
                access_set_groups_children as usize,
            ),
            ("accessibilityFrame", access_frame as usize),
            ("setAccessibilityFrame:", access_set_frame as usize),
            ("accessibilityActivationPoint", access_activation_point as usize),
            ("setAccessibilityActivationPoint:", access_set_activation_point as usize),
            ("accessibilityElementIsFocused", return_false as usize),
            ("accessibilityElementDidBecomeFocused", return_nothing as usize),
            ("accessibilityElementDidLoseFocus", return_nothing as usize),
            ("accessibilityIncrement", return_nothing as usize),
            ("accessibilityDecrement", return_nothing as usize),
            ("accessibilityScroll:", return_false as usize),
            ("accessibilityPerformEscape", return_false as usize),
            ("accessibilityPerformMagicTap", return_false as usize),
            ("accessibilityElementCount", no_elements as usize),
            ("accessibilityElementAtIndex:", return_nil as usize),
            ("indexOfAccessibilityElement:", element_not_found as usize),
        ],
    );
    for name in ["UIView", "UIImage"] {
        add_identifier(runtime::class_named(name));
    }
    for (name, value) in ACCESSIBILITY_TRAITS {
        registry.data(name, leak(value));
    }
    for name in [
        "UIAccessibilityIsClosedCaptioningEnabled",
        "UIAccessibilityIsGuidedAccessEnabled",
        "UIAccessibilityIsInvertColorsEnabled",
        "UIAccessibilityIsMonoAudioEnabled",
        "UIAccessibilityIsVoiceOverRunning",
        "UIAccessibilityButtonShapesEnabled",
        "UIAccessibilityDarkerSystemColorsEnabled",
        "UIAccessibilityIsAssistiveTouchRunning",
        "UIAccessibilityIsBoldTextEnabled",
        "UIAccessibilityIsGrayscaleEnabled",
        "UIAccessibilityIsOnOffSwitchLabelsEnabled",
        "UIAccessibilityIsReduceMotionEnabled",
        "UIAccessibilityIsReduceTransparencyEnabled",
        "UIAccessibilityIsSpeakScreenEnabled",
        "UIAccessibilityIsSpeakSelectionEnabled",
        "UIAccessibilityIsSwitchControlRunning",
        "UIAccessibilityPrefersCrossFadeTransitions",
        "UIAccessibilityShouldDifferentiateWithoutColor",
    ] {
        registry.function(name, feature_off as usize);
    }
    for name in [
        "UIAccessibilityIsShakeToUndoEnabled",
        "UIAccessibilityIsVideoAutoplayEnabled",
    ] {
        registry.function(name, return_true as usize);
    }
    registry.function("UIAccessibilityHearingDevicePairedEar", no_paired_ear as usize);
    registry.function("UIAccessibilityPostNotification", post_notification as usize);
    registry.function("UIAccessibilityZoomFocusChanged", zoom_focus_changed as usize);
    registry.function(
        "UIAccessibilityRegisterGestureConflictWithZoom",
        warn_zoom_of_gestures as usize,
    );
}

define_property!(
    access_element,
    access_set_element,
    "isAccessibilityElement",
    bool,
    false
);
define_property!(access_traits, access_set_traits, "accessibilityTraits", isize, 0);
define_property!(access_label, access_set_label, "accessibilityLabel", id, 0);
define_property!(access_hint, access_set_hint, "accessibilityHint", id, 0);
define_property!(access_value, access_set_value, "accessibilityValue", id, 0);
define_property!(access_language, access_set_language, "accessibilityLanguage", copy, 0);
define_property!(
    access_elements_hidden,
    access_set_elements_hidden,
    "accessibilityElementsHidden",
    bool,
    false
);
define_property!(
    access_view_is_modal,
    access_set_view_is_modal,
    "accessibilityViewIsModal",
    bool,
    false
);
define_property!(
    access_groups_children,
    access_set_groups_children,
    "shouldGroupAccessibilityChildren",
    bool,
    false
);
define_property!(
    access_identifier,
    access_set_identifier,
    "accessibilityIdentifier",
    copy,
    0
);

/// Gives `class` Apple's `UIAccessibilityIdentification` property (`accessibilityIdentifier`), which
/// `UIView`, `UIImage` and `UIBarItem` have.
pub(super) fn add_identifier(class: Class) {
    methods(
        class,
        &[
            ("accessibilityIdentifier", access_identifier as usize),
            ("setAccessibilityIdentifier:", access_set_identifier as usize),
        ],
    );
}

/// `-accessibilityFrame`: the frame the game set. Otherwise a view answers with its bounds in window
/// coordinates (the screen's, for a full-screen window), as Apple's `UIView` does; other objects
/// answer with a zero rectangle.
extern "C" fn access_frame(this: Id, _: Sel) -> Rect {
    if let [Some(x), Some(y), Some(width), Some(height)] = FRAME_KEYS.map(|key| stored_number(this, key)) {
        return Rect {
            origin: Point { x, y },
            size: Size { width, height },
        };
    }
    if !runtime::is_kind_of(this, runtime::class_named("UIView")) {
        return Rect::default();
    }
    let bounds = rect_answer(this, "bounds");
    let selector = runtime::sel("convertRect:toView:");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let convert: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(implementation) };
            convert(this, selector, bounds, 0)
        }
        None => bounds,
    }
}

/// Sends `name` (which takes nothing) to `object` and returns its `CGRect` answer, so a game's own
/// version of the method is used.
fn rect_answer(object: Id, name: &str) -> Rect {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let answer: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            answer(object, selector)
        }
        None => Rect::default(),
    }
}

extern "C" fn access_set_frame(this: Id, _: Sel, frame: Rect) {
    let numbers = [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height];
    for (key, number) in FRAME_KEYS.into_iter().zip(numbers) {
        property_set(this, key, number.to_bits());
    }
}

/// `-accessibilityActivationPoint`: the point the game set, or (as Apple's default) the middle of
/// the object's accessibility frame.
extern "C" fn access_activation_point(this: Id, _: Sel) -> Point {
    match POINT_KEYS.map(|key| stored_number(this, key)) {
        [Some(x), Some(y)] => Point { x, y },
        _ => {
            let frame = rect_answer(this, "accessibilityFrame");
            Point {
                x: frame.origin.x + frame.size.width / 2.0,
                y: frame.origin.y + frame.size.height / 2.0,
            }
        }
    }
}

extern "C" fn access_set_activation_point(this: Id, _: Sel, point: Point) {
    property_set(this, POINT_KEYS[0], point.x.to_bits());
    property_set(this, POINT_KEYS[1], point.y.to_bits());
}

fn stored_number(this: Id, key: &'static str) -> Option<f64> {
    property_get(this, key).map(f64::from_bits)
}

/// `-accessibilityElementCount`: an object holds no accessibility elements of its own.
extern "C" fn no_elements(_this: Id, _: Sel) -> isize {
    0
}

/// `-indexOfAccessibilityElement:`: never one of this object's elements.
extern "C" fn element_not_found(_this: Id, _: Sel, _element: Id) -> isize {
    NOT_FOUND
}

/// `UIAccessibilityIsVoiceOverRunning` and the other `UIAccessibilityIs…` switches: all off.
extern "C" fn feature_off() -> bool {
    false
}

/// `UIAccessibilityHearingDevicePairedEar()`: `UIAccessibilityHearingDeviceEarNone`.
extern "C" fn no_paired_ear() -> usize {
    0
}

/// `UIAccessibilityPostNotification(notification, argument)`: no assistive feature listens.
extern "C" fn post_notification(_notification: u32, _argument: Id) {}

/// `UIAccessibilityZoomFocusChanged(type, frame, view)`: there is no Zoom feature to follow it.
extern "C" fn zoom_focus_changed(_kind: isize, _frame: Rect, _view: Id) {}

/// `UIAccessibilityRegisterGestureConflictWithZoom()`: there is no Zoom feature to warn.
extern "C" fn warn_zoom_of_gestures() {}
