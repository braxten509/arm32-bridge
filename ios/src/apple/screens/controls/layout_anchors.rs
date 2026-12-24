//! Layout anchors and layout guides: the newer way to write `NSLayoutConstraint` rules.
//!
//! An anchor is one side, size or center line of a view or guide, and only makes rules. The rules
//! are kept like the ones made the older way; nothing here moves a view.
//!
//! Used by `super::register`. Uses `super::search_and_layout` (making a rule), `super::helpers`,
//! `crate::apple::shared::{object, properties, stored_settings}`, `crate::apple::graphics::geometry`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of anchors, `register`, anchors, rules made from them, and
//! guides with the safe area, which is the whole view: the phone app hides bars and cutouts.

use super::helpers::Insets;
use super::search_and_layout::constraint_make;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const ANCHOR: &str = "NSLayoutAnchor";
const X_AXIS: &str = "NSLayoutXAxisAnchor";
const Y_AXIS: &str = "NSLayoutYAxisAnchor";
const DIMENSION: &str = "NSLayoutDimension";
/// `NSLayoutAttributeNotAnAttribute`.
const NO_ATTRIBUTE: isize = 0;
/// The space iOS leaves between neighbours, in points.
const SYSTEM_SPACING: f64 = 8.0;
const DEFAULT_MARGIN: f64 = 8.0;
const ANCHOR_ITEM: &str = "anchorItem";
const ANCHOR_ATTRIBUTE: &str = "anchorAttribute";

/// The edge of its view a controller's guide lies along.
const GUIDE_EDGE: &str = "guideEdge";
const TOP_EDGE: u64 = 1;
const BOTTOM_EDGE: u64 = 2;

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

/// Defines the anchor and guide classes and gives views and controllers theirs.
pub(super) fn register() {
    register_anchors();
    let guide = define_class("UILayoutGuide", "NSObject", INSTANCE_SIZE);
    let view = runtime::class_named("UIView");
    for class in [guide, view] {
        let list: Vec<(&str, usize)> = ANCHORS.iter().map(|&(name, ..)| (name, anchor as usize)).collect();
        methods(class, &list);
    }
    stored_settings(guide, &[("identifier", Setting::Copied), ("owningView", Setting::Weak)]);
    methods(
        guide,
        &[
            ("layoutFrame", guide_frame as usize),
            // What `topLayoutGuide` and `bottomLayoutGuide` are asked for: the height of the bars.
            ("length", no_length as usize),
        ],
    );
    methods(
        view,
        &[
            ("safeAreaLayoutGuide", safe_area_guide as usize),
            ("layoutMarginsGuide", margins_guide as usize),
            ("readableContentGuide", margins_guide as usize),
            ("addLayoutGuide:", add_guide as usize),
            ("removeLayoutGuide:", remove_guide as usize),
            ("layoutGuides", guides as usize),
            ("safeAreaInsets", no_insets as usize),
            ("safeAreaInsetsDidChange", stubs::return_nothing as usize),
        ],
    );
    stored_settings(view, &[("insetsLayoutMarginsFromSafeArea", Setting::Flag(true))]);
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("topLayoutGuide", top_guide as usize),
            ("bottomLayoutGuide", bottom_guide as usize),
        ],
    );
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
    let Some(&(key, class, attribute)) = ANCHORS.iter().find(|(known, ..)| *known == name) else {
        return 0;
    };
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let made = runtime::alloc_instance(runtime::class_named(class));
    property_set(this, key, made as u64);
    property_set(made, ANCHOR_ITEM, this as u64);
    property_set(made, ANCHOR_ATTRIBUTE, attribute as u64);
    made
}

extern "C" fn item(this: Id, _: Sel) -> Id {
    property_get(this, ANCHOR_ITEM).unwrap_or(0) as Id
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
        0 => (0, NO_ATTRIBUTE),
        _ => (item(other, 0), attribute(other)),
    };
    constraint_make(
        0,
        0,
        item(this, 0),
        attribute(this),
        relation,
        other_item,
        other_attribute,
        multiplier,
        constant,
    )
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

// ----- Guides and the safe area -----

/// A guide that belongs to `owner` and is made once for each `key`.
fn guide_of(owner: Id, view: Id, key: &'static str, margin: f64) -> Id {
    if let Some(guide) = property_get(owner, key) {
        return guide as Id;
    }
    let guide = runtime::alloc_instance(runtime::class_named("UILayoutGuide"));
    runtime::send(guide, "setOwningView:", &[view]);
    property_set(guide, "guideMargin", margin.to_bits());
    property_set_object(owner, key, guide);
    guide
}

extern "C" fn safe_area_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "safeAreaLayoutGuide", 0.0)
}

extern "C" fn margins_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "layoutMarginsGuide", DEFAULT_MARGIN)
}

/// The edges of a controller's view that bars would cover: there are none, so no height.
extern "C" fn top_guide(this: Id, _: Sel) -> Id {
    bar_guide(this, "topLayoutGuide", TOP_EDGE)
}

extern "C" fn bottom_guide(this: Id, _: Sel) -> Id {
    bar_guide(this, "bottomLayoutGuide", BOTTOM_EDGE)
}

fn bar_guide(controller: Id, key: &'static str, edge: u64) -> Id {
    let guide = guide_of(controller, runtime::send(controller, "view", &[]), key, 0.0);
    property_set(guide, GUIDE_EDGE, edge);
    guide
}

pub(super) fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let bounds: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            bounds(view, selector)
        }
        None => Rect::default(),
    }
}

/// A view's own guides follow its size; one a game adds has no size, as no rules are solved.
extern "C" fn guide_frame(this: Id, _: Sel) -> Rect {
    let view = runtime::send(this, "owningView", &[]);
    let (Some(margin), true) = (property_get(this, "guideMargin"), view != 0) else {
        return Rect::default();
    };
    let margin = f64::from_bits(margin);
    let bounds = bounds_of(view);
    if let Some(edge) = property_get(this, GUIDE_EDGE) {
        let down = if edge == BOTTOM_EDGE { bounds.size.height } else { 0.0 };
        return Rect::new(bounds.origin.x, bounds.origin.y + down, bounds.size.width, 0.0);
    }
    Rect::new(
        bounds.origin.x + margin,
        bounds.origin.y + margin,
        (bounds.size.width - 2.0 * margin).max(0.0),
        (bounds.size.height - 2.0 * margin).max(0.0),
    )
}

extern "C" fn no_length(_this: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn no_insets(_this: Id, _: Sel) -> Insets {
    Insets::default()
}

extern "C" fn guides(this: Id, _: Sel) -> Id {
    match property_get(this, "layoutGuides") {
        Some(list) if list != 0 => list as Id,
        _ => collections::array_from(&[]),
    }
}

fn change_guides(view: Id, change: impl FnOnce(&mut Vec<Id>)) {
    let mut list = collections::array_items(guides(view, 0));
    change(&mut list);
    property_set_object(view, "layoutGuides", collections::array_from(&list));
}

extern "C" fn add_guide(this: Id, _: Sel, guide: Id) {
    if guide != 0 {
        runtime::send(guide, "setOwningView:", &[this]);
        change_guides(this, |list| list.push(guide));
    }
}

extern "C" fn remove_guide(this: Id, _: Sel, guide: Id) {
    change_guides(this, |list| list.retain(|&known| known != guide));
    if guide != 0 {
        runtime::send(guide, "setOwningView:", &[0]);
    }
}
