//! `NSLayoutConstraint`: one rule between two sides, sizes or center lines.
//!
//! Used by `super::register`, and by `super::{anchors, formats, holding, gathering}` to make and
//! read rules. Uses `super::{formats, holding}`, `super::super::helpers`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the numbers Apple gives to sides (`NSLayoutAttribute`), `register`,
//! `make_rule` with the checks Apple makes, `Told` (a rule read back), and the methods.

use super::super::helpers::{get_float, get_id, new_object, OBJECT_INSTANCE_SIZE};
use super::{formats, holding};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const NONE: isize = 0;
pub(super) const LEFT: isize = 1;
pub(super) const RIGHT: isize = 2;
pub(super) const TOP: isize = 3;
pub(super) const BOTTOM: isize = 4;
pub(super) const LEADING: isize = 5;
pub(super) const TRAILING: isize = 6;
pub(super) const WIDTH: isize = 7;
pub(super) const HEIGHT: isize = 8;
pub(super) const CENTER_X: isize = 9;
pub(super) const CENTER_Y: isize = 10;
pub(super) const LAST_BASELINE: isize = 11;
pub(super) const FIRST_BASELINE: isize = 12;
pub(super) const LEFT_MARGIN: isize = 13;
pub(super) const RIGHT_MARGIN: isize = 14;
pub(super) const TOP_MARGIN: isize = 15;
pub(super) const BOTTOM_MARGIN: isize = 16;
pub(super) const LEADING_MARGIN: isize = 17;
pub(super) const TRAILING_MARGIN: isize = 18;
pub(super) const CENTER_X_IN_MARGINS: isize = 19;
pub(super) const CENTER_Y_IN_MARGINS: isize = 20;

/// The strength of a rule that must hold (`UILayoutPriorityRequired`).
pub(super) const MUST: f64 = 1000.0;
const PRIORITY: &str = "priority";
const CONSTANT: &str = "constant";

/// Defines `NSLayoutConstraint`.
pub(super) fn register() {
    let class = define_class("NSLayoutConstraint", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            (
                "constraintWithItem:attribute:relatedBy:toItem:attribute:multiplier:constant:",
                make as usize,
            ),
            (
                "constraintsWithVisualFormat:options:metrics:views:",
                formats::from_format as usize,
            ),
            ("activateConstraints:", activate_list as usize),
            ("deactivateConstraints:", deactivate_list as usize),
        ],
    );
    methods(
        class,
        &[
            ("priority", priority as usize),
            ("setPriority:", set_priority as usize),
            ("firstItem", first_item as usize),
            ("firstAttribute", first_attribute as usize),
            ("relation", relation as usize),
            ("secondItem", second_item as usize),
            ("secondAttribute", second_attribute as usize),
            ("firstAnchor", first_anchor as usize),
            ("secondAnchor", second_anchor as usize),
            ("multiplier", multiplier as usize),
            ("constant", constant as usize),
            ("setConstant:", set_constant as usize),
            ("isActive", is_active as usize),
            ("setActive:", set_active as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("identifier", Setting::Copied),
            ("shouldBeArchived", Setting::Flag(false)),
        ],
    );
}

fn is_size(attribute: isize) -> bool {
    matches!(attribute, WIDTH | HEIGHT)
}

/// What Apple says about a pair of sides that makes no rule, if it is one.
fn complaint(first: isize, second_item: Id, second: isize, multiplier: f64) -> Option<&'static str> {
    let with_language = |side| matches!(side, LEADING | TRAILING | LEADING_MARGIN | TRAILING_MARGIN);
    let without = |side| matches!(side, LEFT | RIGHT | LEFT_MARGIN | RIGHT_MARGIN);
    if first == NONE {
        return Some("Constraint must contain a first layout item and attribute");
    }
    if !is_size(first) && (second_item == 0 || second == NONE || multiplier == 0.0) {
        return Some(
            "A multiplier of 0 or a nil second item together with a location for the first attribute creates an \
             illegal constraint of a location equal to a constant. Location attributes must be specified in pairs.",
        );
    }
    if second_item != 0 && second != NONE && is_size(first) != is_size(second) {
        return Some("Invalid pairing of layout attributes.");
    }
    if (with_language(first) && without(second)) || (without(first) && with_language(second)) {
        return Some(
            "A constraint cannot be made between a leading/trailing attribute and a right/left attribute. Use \
             leading/trailing for both or neither.",
        );
    }
    None
}

/// Both ends of a rule and how they relate, as `NSLayoutConstraint` takes them.
#[derive(Clone, Copy)]
pub(super) struct Ends {
    pub(super) first: (Id, isize),
    /// Less than zero for "at most", zero for "equal", more for "at least".
    pub(super) relation: isize,
    pub(super) second: (Id, isize),
}

/// Makes a rule: first relation (second times `multiplier` plus `constant`).
pub(super) fn make_rule(ends: Ends, multiplier: f64, constant: f64) -> Id {
    if ends.first.0 == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "NSLayoutConstraint: Constraint must contain a first layout item".into(),
        );
        return 0;
    }
    if let Some(complaint) = complaint(ends.first.1, ends.second.0, ends.second.1, multiplier) {
        let item = string::get(runtime::send(ends.first.0, "description", &[]));
        collections::raise_named(
            "NSInvalidArgumentException",
            format!("NSLayoutConstraint for {item}: {complaint}"),
        );
        return 0;
    }
    let rule = new_object("NSLayoutConstraint");
    fill_in(rule, ends, multiplier, constant);
    counted::autorelease(rule)
}

/// Says how strong a rule is that no view holds yet.
pub(super) fn set_strength(rule: Id, strength: f64) {
    property_set(rule, PRIORITY, strength.to_bits());
}

/// Gives an empty rule its parts.
pub(super) fn fill_in(rule: Id, ends: Ends, multiplier: f64, constant: f64) {
    property_set(rule, "firstItem", ends.first.0 as u64);
    property_set(rule, "firstAttribute", ends.first.1 as u64);
    property_set(rule, "relation", ends.relation as u64);
    property_set(rule, "secondItem", ends.second.0 as u64);
    property_set(rule, "secondAttribute", ends.second.1 as u64);
    property_set(rule, "multiplier", multiplier.to_bits());
    property_set(rule, CONSTANT, constant.to_bits());
}

/// A rule as `super::gathering` reads it.
pub(super) struct Told {
    pub(super) ends: Ends,
    pub(super) multiplier: f64,
    pub(super) constant: f64,
    pub(super) strength: f64,
}

pub(super) fn read(rule: Id) -> Told {
    Told {
        ends: Ends {
            first: (get_id(rule, "firstItem"), number(rule, "firstAttribute")),
            relation: number(rule, "relation"),
            second: (get_id(rule, "secondItem"), number(rule, "secondAttribute")),
        },
        multiplier: get_float(rule, "multiplier", 1.0),
        constant: get_float(rule, CONSTANT, 0.0),
        strength: get_float(rule, PRIORITY, MUST),
    }
}

/// The views or guides a rule is about; the second may be 0.
pub(super) fn items(rule: Id) -> (Id, Id) {
    (get_id(rule, "firstItem"), get_id(rule, "secondItem"))
}

/// Takes `item` out of a rule that outlives it.
pub(super) fn forget_item(rule: Id, item: Id) {
    for key in ["firstItem", "secondItem"] {
        if get_id(rule, key) == item {
            property_set(rule, key, 0);
        }
    }
}

fn number(rule: Id, key: &'static str) -> isize {
    property_get(rule, key).unwrap_or(0) as isize
}

extern "C" fn make(
    _: Class,
    _: Sel,
    first_item: Id,
    first_attribute: isize,
    relation: isize,
    second_item: Id,
    second_attribute: isize,
    multiplier: f64,
    constant: f64,
) -> Id {
    let ends = Ends {
        first: (first_item, first_attribute),
        relation,
        second: (second_item, second_attribute),
    };
    make_rule(ends, multiplier, constant)
}

extern "C" fn activate_list(_: Class, _: Sel, list: Id) {
    for rule in collections::array_items(list) {
        holding::activate(rule);
    }
}

extern "C" fn deactivate_list(_: Class, _: Sel, list: Id) {
    for rule in collections::array_items(list) {
        holding::deactivate(rule);
    }
}

extern "C" fn priority(this: Id, _: Sel) -> f32 {
    get_float(this, PRIORITY, MUST) as f32
}

extern "C" fn set_priority(this: Id, _: Sel, value: f32) {
    property_set(this, PRIORITY, f64::from(value).to_bits());
    holding::rule_changed(this);
}

extern "C" fn first_item(this: Id, _: Sel) -> Id {
    get_id(this, "firstItem")
}

extern "C" fn first_attribute(this: Id, _: Sel) -> isize {
    number(this, "firstAttribute")
}

extern "C" fn relation(this: Id, _: Sel) -> isize {
    number(this, "relation")
}

extern "C" fn second_item(this: Id, _: Sel) -> Id {
    get_id(this, "secondItem")
}

extern "C" fn second_attribute(this: Id, _: Sel) -> isize {
    number(this, "secondAttribute")
}

extern "C" fn first_anchor(this: Id, _: Sel) -> Id {
    super::anchors::anchor_for(get_id(this, "firstItem"), number(this, "firstAttribute"))
}

extern "C" fn second_anchor(this: Id, _: Sel) -> Id {
    super::anchors::anchor_for(get_id(this, "secondItem"), number(this, "secondAttribute"))
}

extern "C" fn multiplier(this: Id, _: Sel) -> f64 {
    get_float(this, "multiplier", 1.0)
}

extern "C" fn constant(this: Id, _: Sel) -> f64 {
    get_float(this, CONSTANT, 0.0)
}

extern "C" fn set_constant(this: Id, _: Sel, value: f64) {
    if get_float(this, CONSTANT, 0.0) != value {
        property_set(this, CONSTANT, value.to_bits());
        holding::rule_changed(this);
    }
}

extern "C" fn is_active(this: Id, _: Sel) -> bool {
    holding::holder(this) != 0
}

extern "C" fn set_active(this: Id, _: Sel, active: u8) {
    if active != 0 {
        holding::activate(this);
    } else {
        holding::deactivate(this);
    }
}
