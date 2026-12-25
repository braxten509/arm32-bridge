//! Layout anchors: the newer way to write `NSLayoutConstraint` rules.
//!
//! An anchor is one side, size or center line of a view or guide, and only makes rules.
//!
//! Used by `super::register` and `super::rules`. Uses `super::rules` (making a rule),
//! `crate::apple::shared::{object, properties, stubs}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of anchors, `register`, anchors, and rules made from them.

use super::rules::{make_rule, Ends, NONE};
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const ANCHOR: &str = "NSLayoutAnchor";
const X_AXIS: &str = "NSLayoutXAxisAnchor";
const Y_AXIS: &str = "NSLayoutYAxisAnchor";
const DIMENSION: &str = "NSLayoutDimension";
/// The space iOS leaves between neighbours, in points.
const SYSTEM_SPACING: f64 = 8.0;
const ANCHOR_ITEM: &str = "anchorItem";
const ANCHOR_ATTRIBUTE: &str = "anchorAttribute";

/// Each anchor's name, its class, and its `NSLayoutAttribute`.
const ANCHORS: &[(&str, &str, isize)] = &[
    ("leftAnchor", X_AXIS, 1),
    ("rightAnchor", X_AXIS, 2),
    ("topAnchor", Y_AXIS, 3),
    ("bottomAnchor", Y_AXIS, 4),
    ("leadingAnchor", X_AXIS, 5),
    ("trailingAnchor", X_AXIS, 6),
    ("widthAnchor", DIMENSION, 7),
    ("heightAnchor", DIMENSION, 8),
    ("centerXAnchor", X_AXIS, 9),
    ("centerYAnchor", Y_AXIS, 10),
    ("lastBaselineAnchor", Y_AXIS, 11),
    ("firstBaselineAnchor", Y_AXIS, 12),
];

/// Defines the anchor classes and gives views and guides their anchors.
pub(super) fn register() {
    register_anchors();
    let guide = define_class("UILayoutGuide", "NSObject", INSTANCE_SIZE);
    let list: Vec<(&str, usize)> = ANCHORS.iter().map(|&(name, ..)| (name, anchor as usize)).collect();
    for class in [guide, runtime::class_named("UIView")] {
        methods(class, &list);
    }
}

fn register_anchors() {
    let anchor = define_class(ANCHOR, "NSObject", INSTANCE_SIZE);
    methods(
        anchor,
        &[
            ("constraintEqualToAnchor:", to_anchor as usize),
            ("constraintLessThanOrEqualToAnchor:", to_anchor as usize),
            ("constraintGreaterThanOrEqualToAnchor:", to_anchor as usize),
            ("constraintEqualToAnchor:constant:", to_anchor_constant as usize),
            (
                "constraintLessThanOrEqualToAnchor:constant:",
                to_anchor_constant as usize,
            ),
            (
                "constraintGreaterThanOrEqualToAnchor:constant:",
                to_anchor_constant as usize,
            ),
            ("name", stubs::return_nil as usize),
            ("item", item as usize),
            ("description", description as usize),
        ],
    );
    for (class, side) in [(X_AXIS, "After"), (Y_AXIS, "Below")] {
        let class = define_class(class, ANCHOR, INSTANCE_SIZE);
        for relation in ["Equal", "LessThanOrEqual", "GreaterThanOrEqual"] {
            let name = format!("constraint{relation}ToSystemSpacing{side}Anchor:multiplier:");
            methods(class, &[(&name, to_system_spacing as usize)]);
        }
    }
    let dimension = define_class(DIMENSION, ANCHOR, INSTANCE_SIZE);
    for relation in ["Equal", "LessThanOrEqual", "GreaterThanOrEqual"] {
        let start = format!("constraint{relation}To");
        methods(
            dimension,
            &[
                (&format!("{start}Constant:"), to_constant as usize),
                (&format!("{start}Anchor:multiplier:"), to_anchor_multiplier as usize),
                (
                    &format!("{start}Anchor:multiplier:constant:"),
                    to_anchor_multiplier_constant as usize,
                ),
            ],
        );
    }
}

// ----- Anchors -----

/// The anchor of a view or guide that the called method is named after.
extern "C" fn anchor(this: Id, selector: Sel) -> Id {
    let name = lock().sel_name(selector);
    match ANCHORS.iter().find(|(known, ..)| *known == name) {
        Some(known) => make_anchor(this, known),
        None => 0,
    }
}

/// The anchor of `item` for an `NSLayoutAttribute`; 0 where there is none.
pub(super) fn anchor_for(item: Id, attribute: isize) -> Id {
    match ANCHORS.iter().find(|&&(_, _, known)| item != 0 && known == attribute) {
        Some(known) => make_anchor(item, known),
        None => 0,
    }
}

fn make_anchor(this: Id, &(key, class, attribute): &(&'static str, &str, isize)) -> Id {
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let made = runtime::alloc_instance(runtime::class_named(class));
    property_set(this, key, made as u64);
    property_set(made, ANCHOR_ITEM, this as u64);
    property_set(made, ANCHOR_ATTRIBUTE, attribute as u64);
    made
}

/// Leaves the anchors made for `item` without one, as it ends.
pub(super) fn forget_item(item: Id) {
    for (key, ..) in ANCHORS {
        if let Some(anchor) = property_get(item, key) {
            property_set(anchor as Id, ANCHOR_ITEM, 0);
        }
    }
}

extern "C" fn item(this: Id, _: Sel) -> Id {
    property_get(this, ANCHOR_ITEM).unwrap_or(0) as Id
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let class = string::describe_class_of(this);
    let item_class = string::describe_class_of(item(this, 0));
    let known = ANCHORS.iter().find(|&&(_, _, known)| known == attribute(this));
    let side = known.map_or("", |(name, ..)| name.trim_end_matches("Anchor"));
    string::make(&format!(
        "<{class}:{this:#x} \"{item_class}:{:#x}.{side}\">",
        item(this, 0)
    ))
}

fn attribute(anchor: Id) -> isize {
    property_get(anchor, ANCHOR_ATTRIBUTE).unwrap_or(0) as isize
}

// ----- Rules made from anchors -----

/// A rule between two anchors; which is the greater is in the called method's name.
fn rule(this: Id, selector: Sel, other: Id, multiplier: f64, constant: f64) -> Id {
    let name = lock().sel_name(selector);
    let relation = if name.starts_with("constraintLessThan") {
        -1
    } else {
        name.starts_with("constraintGreaterThan") as isize
    };
    let (other_item, other_attribute) = match other {
        0 => (0, NONE),
        _ => (item(other, 0), attribute(other)),
    };
    let ends = Ends {
        first: (item(this, 0), attribute(this)),
        relation,
        second: (other_item, other_attribute),
    };
    make_rule(ends, multiplier, constant)
}

extern "C" fn to_anchor(this: Id, selector: Sel, other: Id) -> Id {
    rule(this, selector, other, 1.0, 0.0)
}

extern "C" fn to_anchor_constant(this: Id, selector: Sel, other: Id, constant: f64) -> Id {
    rule(this, selector, other, 1.0, constant)
}

extern "C" fn to_anchor_multiplier(this: Id, selector: Sel, other: Id, multiplier: f64) -> Id {
    rule(this, selector, other, multiplier, 0.0)
}

extern "C" fn to_anchor_multiplier_constant(this: Id, selector: Sel, other: Id, multiplier: f64, constant: f64) -> Id {
    rule(this, selector, other, multiplier, constant)
}

extern "C" fn to_constant(this: Id, selector: Sel, constant: f64) -> Id {
    rule(this, selector, 0, 1.0, constant)
}

extern "C" fn to_system_spacing(this: Id, selector: Sel, other: Id, multiplier: f64) -> Id {
    rule(this, selector, other, 1.0, SYSTEM_SPACING * multiplier)
}
