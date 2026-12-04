//! `NSObject` UIAccessibility informal protocol properties and `UIAccessibilityTrait*` constants.
//!
//! Used by `super::register` during UIKit control setup so views and controls can store and
//! read accessibility metadata and resolve Apple's exported trait bitmask symbols.
//!
//! Uses `shared::{object, properties}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: `UIAccessibilityTraits` table, `register`, and shared property accessors.

use crate::apple::shared::object::methods;
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime;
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

/// Registers `NSObject` accessibility methods and exports `UIAccessibilityTrait*` symbols.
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
        ],
    );
    for (name, value) in ACCESSIBILITY_TRAITS {
        registry.data(name, leak(value));
    }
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
