//! `UIBarButtonItemGroup`, the spacer items, and a navigation item's leading, center and trailing groups.
//!
//! Used by `super::register` and `controls::bar_layout`. Uses `controls::{bars, helpers}`,
//! `core_data::collections`, `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the class, its makers, the spacers, a navigation item's groups, and what a side shows.

use crate::apple::core_data::collections;
use crate::apple::screens::controls::bars::side_items;
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_object, set_float};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "UIBarButtonItemGroup";
const ITEMS: &str = "barButtonItems";
pub(in crate::apple::screens::controls) const LEADING: &str = "leadingItemGroups";
pub(in crate::apple::screens::controls) const CENTER: &str = "centerItemGroups";
pub(in crate::apple::screens::controls) const TRAILING: &str = "trailingItemGroups";
const PINNED: &str = "pinnedTrailingGroup";
/// `UIBarButtonSystemItemFlexibleSpace` and `FixedSpace`.
const FLEXIBLE: u64 = 5;
const FIXED: u64 = 6;

const CLASSES: &[Described] = &[Described {
    name: CLASS,
    properties: &[
        ("representativeItem", Strong),
        ("menuRepresentation", Strong),
        ("hidden", Flag(false)),
        ("alwaysAvailable", Flag(false)),
        ("displayingRepresentativeItem", Flag(false)),
        ("customizationIdentifier", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let group = runtime::class_named(CLASS);
    methods(
        group,
        &[
            ("initWithBarButtonItems:representativeItem:", init_with_items as usize),
            (ITEMS, items as usize),
            ("setBarButtonItems:", set_items as usize),
        ],
    );
    class_methods(
        group,
        &[
            ("fixedGroupWithRepresentativeItem:items:", fixed_group as usize),
            (
                "movableGroupWithCustomizationIdentifier:representativeItem:items:",
                movable_group as usize,
            ),
            (
                "optionalGroupWithCustomizationIdentifier:inDefaultCustomization:representativeItem:items:",
                optional_group as usize,
            ),
        ],
    );
    let item = runtime::class_named("UIBarButtonItem");
    methods(
        item,
        &[
            ("creatingFixedGroup", own_fixed as usize),
            ("creatingMovableGroupWithCustomizationIdentifier:", own_movable as usize),
            (
                "creatingOptionalGroupWithCustomizationIdentifier:inDefaultCustomization:",
                own_optional as usize,
            ),
            ("buttonGroup", button_group as usize),
        ],
    );
    class_methods(
        item,
        &[
            ("flexibleSpaceItem", flexible_space as usize),
            ("fixedSpaceItem", fixed_space as usize),
            ("fixedSpaceItemOfWidth:", fixed_space_of as usize),
        ],
    );
    methods(
        runtime::class_named("UINavigationItem"),
        &[
            (LEADING, leading_groups as usize),
            ("setLeadingItemGroups:", set_leading_groups as usize),
            (CENTER, center_groups as usize),
            ("setCenterItemGroups:", set_center_groups as usize),
            (TRAILING, trailing_groups as usize),
            ("setTrailingItemGroups:", set_trailing_groups as usize),
            (PINNED, pinned_group as usize),
            ("setPinnedTrailingGroup:", set_pinned_group as usize),
        ],
    );
}

// ----- The class -----

extern "C" fn items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&collections::array_items(get_id(this, ITEMS)))
}

extern "C" fn set_items(this: Id, _: Sel, list: Id) {
    let entries = collections::array_items(list);
    for &item in &entries {
        property_set(item, "buttonGroup", this as u64);
    }
    let own = collections::array_from(&entries);
    property_set_object(this, ITEMS, own);
    counted::release(own);
}

extern "C" fn init_with_items(this: Id, selector: Sel, list: Id, representative: Id) -> Id {
    set_items(this, selector, list);
    runtime::send(this, "setRepresentativeItem:", &[representative]);
    this
}

fn group(list: Id, representative: Id, identifier: Id) -> Id {
    let made = runtime::send(runtime::send(runtime::class_named(CLASS), "alloc", &[]), "init", &[]);
    init_with_items(made, 0, list, representative);
    runtime::send(made, "setCustomizationIdentifier:", &[identifier]);
    counted::autorelease(made)
}

extern "C" fn fixed_group(_: Class, _: Sel, representative: Id, list: Id) -> Id {
    group(list, representative, 0)
}

extern "C" fn movable_group(_: Class, _: Sel, identifier: Id, representative: Id, list: Id) -> Id {
    group(list, representative, identifier)
}

extern "C" fn optional_group(_: Class, _: Sel, identifier: Id, _in_default: u8, representative: Id, list: Id) -> Id {
    group(list, representative, identifier)
}

fn of_one(item: Id, identifier: Id) -> Id {
    let list = collections::array_from(&[item]);
    let made = group(list, 0, identifier);
    counted::release(list);
    made
}

extern "C" fn own_fixed(this: Id, _: Sel) -> Id {
    of_one(this, 0)
}

extern "C" fn own_movable(this: Id, _: Sel, identifier: Id) -> Id {
    of_one(this, identifier)
}

extern "C" fn own_optional(this: Id, _: Sel, identifier: Id, _in_default: u8) -> Id {
    of_one(this, identifier)
}

extern "C" fn button_group(this: Id, _: Sel) -> Id {
    get_id(this, "buttonGroup")
}

// ----- Spacers -----

fn space(kind: u64, width: f64) -> Id {
    let item = new_object("UIBarButtonItem");
    property_set(item, "systemItem", kind);
    if width > 0.0 {
        set_float(item, "width", width);
    }
    counted::autorelease(item)
}

extern "C" fn flexible_space(_: Class, _: Sel) -> Id {
    space(FLEXIBLE, 0.0)
}

extern "C" fn fixed_space(_: Class, _: Sel) -> Id {
    space(FIXED, 0.0)
}

extern "C" fn fixed_space_of(_: Class, _: Sel, width: f64) -> Id {
    space(FIXED, width)
}

// ----- A navigation item's groups -----

/// The groups of one side: those given, or the older side's items as one group.
fn groups_of(navigation: Id, key: &'static str, older: Option<(&'static str, &'static str)>) -> Id {
    let own = get_id(navigation, key);
    if own != 0 {
        return own;
    }
    let mut groups = Vec::new();
    if let Some((one, many)) = older {
        let mut items = collections::array_items(side_items(navigation, one, many));
        // The right side's items are listed from the edge inwards.
        if one == "rightBarButtonItem" {
            items.reverse();
        }
        if !items.is_empty() {
            let list = collections::array_from(&items);
            groups.push(group(list, 0, 0));
            counted::release(list);
        }
    }
    collections::array_autoreleased(&groups)
}

extern "C" fn leading_groups(this: Id, _: Sel) -> Id {
    groups_of(this, LEADING, Some(("leftBarButtonItem", "leftBarButtonItems")))
}

extern "C" fn center_groups(this: Id, _: Sel) -> Id {
    groups_of(this, CENTER, None)
}

extern "C" fn trailing_groups(this: Id, _: Sel) -> Id {
    groups_of(this, TRAILING, Some(("rightBarButtonItem", "rightBarButtonItems")))
}

extern "C" fn pinned_group(this: Id, _: Sel) -> Id {
    get_id(this, PINNED)
}

/// Keeps a side's groups, which take the place of the older lists of that side.
fn keep_groups(navigation: Id, key: &'static str, older: &[&'static str], groups: Id) {
    let list = collections::array_items(groups);
    let own = match list.is_empty() {
        true => 0,
        false => collections::array_from(&list),
    };
    for name in older {
        property_set(navigation, name, 0);
    }
    property_set_object(navigation, key, own);
    counted::release(own);
    super::changed();
}

extern "C" fn set_leading_groups(this: Id, _: Sel, groups: Id) {
    keep_groups(this, LEADING, &["leftBarButtonItem", "leftBarButtonItems"], groups);
}

extern "C" fn set_center_groups(this: Id, _: Sel, groups: Id) {
    keep_groups(this, CENTER, &[], groups);
}

extern "C" fn set_trailing_groups(this: Id, _: Sel, groups: Id) {
    keep_groups(this, TRAILING, &["rightBarButtonItem", "rightBarButtonItems"], groups);
}

extern "C" fn set_pinned_group(this: Id, _: Sel, group: Id) {
    property_set_object(this, PINNED, group);
    super::changed();
}

// ----- What a side shows -----

/// The items of groups that are not hidden, group by group.
pub(in crate::apple::screens::controls) fn items_of(groups: Id) -> Vec<Id> {
    collections::array_items(groups)
        .into_iter()
        .filter(|&group| !get_flag(group, "hidden", false))
        .flat_map(|group| collections::array_items(get_id(group, ITEMS)))
        .collect()
}

/// The items at the left from the edge inwards.
pub(in crate::apple::screens::controls) fn left_of(navigation: Id) -> Vec<Id> {
    match get_id(navigation, LEADING) {
        0 => collections::array_items(side_items(navigation, "leftBarButtonItem", "leftBarButtonItems")),
        groups => items_of(groups),
    }
}

/// The items at the right from the edge inwards.
pub(in crate::apple::screens::controls) fn right_of(navigation: Id) -> Vec<Id> {
    let pinned = get_id(navigation, PINNED);
    let mut list = match pinned {
        0 => Vec::new(),
        group => collections::array_items(get_id(group, ITEMS)),
    };
    list.reverse();
    match get_id(navigation, TRAILING) {
        0 => list.extend(collections::array_items(side_items(
            navigation,
            "rightBarButtonItem",
            "rightBarButtonItems",
        ))),
        groups => list.extend(items_of(groups).into_iter().rev()),
    }
    list
}
