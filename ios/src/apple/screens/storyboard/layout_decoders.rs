//! Reads automatic-layout rules, guides and strengths out of screen files (nibs and storyboards).
//!
//! Used by `super::register`, and by `super::view_decoders` for every view. Uses `super::coder`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::controls`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `decode_layout` for a view, and the decoders of
//! `NSLayoutConstraint` and `UILayoutGuide`.
//!
//! The names of the keys were learned from screen files Apple's tool made out of our own.

use super::coder::{bool_for, contains, decode_insets, double_for, integer_for, object_for, own_send, text_for};
use crate::apple::core_data::collections;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::{self, Insets};
use crate::apple::screens::views::{property_set, property_set_object};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The usual space between two views, and between a view and the one around it, for a rule
/// that only says "the usual space".
const BESIDE: f64 = 8.0;
const INSIDE: f64 = 20.0;

/// Attaches the decoders of rules and guides.
pub(super) fn register() {
    let legacy_guide = define_class("_UILayoutGuide", "UILayoutGuide", 8);
    methods(legacy_guide, &[("initWithCoder:", guide_init_with_coder as usize)]);
    let support = define_class("_UILayoutSupportConstraint", "NSLayoutConstraint", 8);
    methods(support, &[("initWithCoder:", rule_init_with_coder as usize)]);
    for (class, decoder) in [
        ("NSLayoutConstraint", rule_init_with_coder as usize),
        ("UILayoutGuide", guide_init_with_coder as usize),
    ] {
        methods(runtime::class_named(class), &[("initWithCoder:", decoder)]);
    }
}

/// Gives a decoded view its margins, guides, strengths and the rules it holds.
pub(super) fn decode_layout(view: Id, coder: Id) {
    if contains(coder, "UIViewLayoutMargins") {
        send_struct::<Insets>(view, "setLayoutMargins:", decode_insets(coder, "UIViewLayoutMargins"));
    }
    for (key, setter) in [
        ("UIViewPreservesSuperviewMargins", "setPreservesSuperviewLayoutMargins:"),
        (
            "UIViewInsetsLayoutMarginsFromSafeArea",
            "setInsetsLayoutMarginsFromSafeArea:",
        ),
        (
            "UIViewLayoutMarginsFollowReadableWidth",
            "setLayoutMarginsFollowReadableWidth:",
        ),
    ] {
        if let Some(value) = bool_for(coder, key) {
            own_send(view, setter, &[usize::from(value)]);
        }
    }
    if bool_for(coder, "UIViewDoesNotTranslateAutoresizingMaskIntoConstraints") == Some(true) {
        controls::place_by_rules(view);
    }
    for (key, hugging) in [
        ("UIViewContentHuggingPriority", true),
        ("UIViewContentCompressionResistancePriority", false),
    ] {
        if let Some([across, down]) = text_for(coder, key).and_then(|text| pair_in(&text)) {
            controls::set_strengths(view, hugging, [across, down]);
        }
    }
    if let Some(guides) = object_for(coder, "UIViewLayoutGuides") {
        for guide in collections::array_items(guides) {
            runtime::send(view, "addLayoutGuide:", &[guide]);
        }
    }
    if let Some(rules) = object_for(coder, "UIViewAutolayoutConstraints") {
        controls::adopt_rules(view, &collections::array_items(rules));
    }
}

/// The two numbers in a text such as `{251, 252}`.
fn pair_in(text: &str) -> Option<[f64; 2]> {
    let inside = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (first, second) = inside.split_once(',')?;
    Some([first.trim().parse().ok()?, second.trim().parse().ok()?])
}

/// `-[NSLayoutConstraint initWithCoder:]`.
///
/// Sides added after iOS 7 (margins) only stand under the newer key.
extern "C" fn rule_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let side = |newer: &str, older: &str| {
        integer_for(coder, newer)
            .or_else(|| integer_for(coder, older))
            .unwrap_or(0)
    };
    let first = object_for(coder, "NSFirstItem").unwrap_or(0);
    let second = object_for(coder, "NSSecondItem").unwrap_or(0);
    property_set(this, "firstItem", first as u64);
    property_set(this, "secondItem", second as u64);
    property_set(
        this,
        "firstAttribute",
        side("NSFirstAttributeV2", "NSFirstAttribute") as u64,
    );
    property_set(
        this,
        "secondAttribute",
        side("NSSecondAttributeV2", "NSSecondAttribute") as u64,
    );
    property_set(this, "relation", integer_for(coder, "NSRelation").unwrap_or(0) as u64);
    let multiplier = double_for(coder, "NSMultiplier").unwrap_or(1.0);
    property_set(this, "multiplier", multiplier.to_bits());
    // The older number was written for systems without margins: it only counts without a newer side.
    let newer_side = contains(coder, "NSFirstAttributeV2") || contains(coder, "NSSecondAttributeV2");
    let constant = match double_for(coder, "NSConstantV2") {
        Some(constant) => constant,
        None if newer_side && !contains(coder, "NSSymbolicConstant") => 0.0,
        None if contains(coder, "NSSymbolicConstant") => usual_space(first, second),
        None => double_for(coder, "NSConstant").unwrap_or(0.0),
    };
    property_set(this, "constant", constant.to_bits());
    if let Some(strength) = double_for(coder, "NSPriority") {
        property_set(this, "priority", strength.to_bits());
    }
    if let Some(archive) = bool_for(coder, "NSShouldBeArchived") {
        own_send(this, "setShouldBeArchived:", &[usize::from(archive)]);
    }
    if let Some(identifier) = object_for(coder, "NSLayoutIdentifier") {
        property_set_object(this, "identifier", identifier);
    }
    this
}

pub(super) fn usual_space(first: Id, second: Id) -> f64 {
    let around = |outer: Id, inner: Id| {
        outer != 0 && inner != 0 && {
            let guide = runtime::class_named("UILayoutGuide");
            !runtime::is_kind_of(inner, guide) && runtime::send(inner, "superview", &[]) == outer
        }
    };
    match around(first, second) || around(second, first) {
        true => INSIDE,
        false => BESIDE,
    }
}

/// `-[UILayoutGuide initWithCoder:]`: its name says which area it stands for.
extern "C" fn guide_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if let Some(name) =
        object_for(coder, "UILayoutGuideIdentifier").or_else(|| object_for(coder, "_UILayoutGuideIdentifier"))
    {
        own_send(this, "setIdentifier:", &[name]);
    }
    if let Some(view) = object_for(coder, "UILayoutGuideOwningView") {
        own_send(this, "setOwningView:", &[view]);
    }
    this
}
