//! The settings of `UIBarItem` and `UIBarButtonItem` that change what a bar draws.
//!
//! Used by `super::register`. Uses `controls::helpers`, `shared::{counted, object, properties}` and
//! `apple_objects::runtime`.
//!
//! Each setter has the bars drawn again, as UIKit's do. The pictures and offsets of the older appearance
//! methods are kept per state; bars use those of the usual state.
//!
//! Main parts, in order: `register`, flags and numbers, objects, and the appearance methods.

use crate::apple::screens::controls::helpers::{get_flag, get_id};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Generates the getter and setter of a yes-or-no setting, with its usual value.
macro_rules! flag {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            get_flag(this, $key, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: bool) {
            property_set(this, $key, value.into());
            super::changed();
        }
    };
}

/// Generates the getter and setter of a whole number.
macro_rules! whole {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            property_get(this, $key).unwrap_or(0) as isize
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            super::changed();
        }
    };
}

/// Generates the setter of an object the item holds.
macro_rules! held {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            property_set_object(this, $key, value);
            super::changed();
        }
    };
}

flag!(is_hidden, set_hidden, "hidden", false);
flag!(is_selected, set_selected, "selected", false);
flag!(shares, set_shares, "sharesBackground", true);
flag!(hides_shared, set_hides_shared, "hidesSharedBackground", false);
flag!(
    changes_selection,
    set_changes_selection,
    "changesSelectionAsPrimaryAction",
    false
);
flag!(padding_removed, set_padding_removed, "paddingRemoved", false);
whole!(axis_behavior, set_axis_behavior, "axisBehavior");
whole!(priority, set_priority, "visibilityPriority");
whole!(style, set_style, "style");
held!(badge, set_badge, "badge");
held!(identifier, set_identifier, "identifier");
held!(menu_representation, set_menu_representation, "menuRepresentation");
held!(title, set_title, "title");
held!(image, set_image, "image");
held!(tint, set_tint, "tintColor");

pub(super) fn register() {
    let item = runtime::class_named("UIBarButtonItem");
    methods(
        item,
        &[
            ("isHidden", is_hidden as usize),
            ("setHidden:", set_hidden as usize),
            ("isSelected", is_selected as usize),
            ("setSelected:", set_selected as usize),
            ("sharesBackground", shares as usize),
            ("setSharesBackground:", set_shares as usize),
            ("hidesSharedBackground", hides_shared as usize),
            ("setHidesSharedBackground:", set_hides_shared as usize),
            ("changesSelectionAsPrimaryAction", changes_selection as usize),
            ("setChangesSelectionAsPrimaryAction:", set_changes_selection as usize),
            ("isPaddingRemoved", padding_removed as usize),
            ("setPaddingRemoved:", set_padding_removed as usize),
            ("axisBehavior", axis_behavior as usize),
            ("setAxisBehavior:", set_axis_behavior as usize),
            ("visibilityPriority", priority as usize),
            ("setVisibilityPriority:", set_priority as usize),
            ("style", style as usize),
            ("setStyle:", set_style as usize),
            ("badge", badge as usize),
            ("setBadge:", set_badge as usize),
            ("identifier", identifier as usize),
            ("setIdentifier:", set_identifier as usize),
            ("menuRepresentation", menu_representation as usize),
            ("setMenuRepresentation:", set_menu_representation as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("image", image as usize),
            ("setImage:", set_image as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("setEnabled:", set_enabled as usize),
            (
                "initWithImage:landscapeImagePhone:style:target:action:",
                with_landscape_picture as usize,
            ),
        ],
    );
    register_appearance(item);
}

extern "C" fn set_enabled(this: Id, _: Sel, value: bool) {
    property_set(this, "enabled", value.into());
    super::changed();
}

extern "C" fn with_landscape_picture(
    this: Id,
    _: Sel,
    image: Id,
    landscape: Id,
    style: isize,
    target: Id,
    action: Sel,
) -> Id {
    let this = runtime::send(
        this,
        "initWithImage:style:target:action:",
        &[image, style as usize, target, action],
    );
    property_set_object(this, "landscapeImagePhone", landscape);
    this
}

// ----- The appearance methods -----

/// The names one kind of setting is kept under, by state (usual, highlighted, disabled, other).
const BACKGROUNDS: [&str; 4] = ["background0", "background1", "background2", "background3"];
const BACK_BACKGROUNDS: [&str; 4] = [
    "backBackground0",
    "backBackground1",
    "backBackground2",
    "backBackground3",
];
pub(super) const USUAL_BACKGROUND: &str = BACKGROUNDS[0];
pub(super) const USUAL_BACK_BACKGROUND: &str = BACK_BACKGROUNDS[0];
pub(super) const TITLE_SHIFT: [&str; 2] = ["titleShift.x", "titleShift.y"];
pub(super) const BACK_TITLE_SHIFT: [&str; 2] = ["backTitleShift.x", "backTitleShift.y"];
pub(super) const BACKGROUND_DROP: &str = "backgroundDrop";
pub(super) const BACK_BACKGROUND_DROP: &str = "backBackgroundDrop";

fn place(state: usize) -> usize {
    match state {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 3,
    }
}

fn register_appearance(item: runtime::Class) {
    methods(
        item,
        &[
            ("setBackgroundImage:forState:barMetrics:", set_background as usize),
            ("backgroundImageForState:barMetrics:", background as usize),
            (
                "setBackgroundImage:forState:style:barMetrics:",
                set_styled_background as usize,
            ),
            ("backgroundImageForState:style:barMetrics:", styled_background as usize),
            (
                "setBackButtonBackgroundImage:forState:barMetrics:",
                set_back_background as usize,
            ),
            (
                "backButtonBackgroundImageForState:barMetrics:",
                back_background as usize,
            ),
            ("setTitlePositionAdjustment:forBarMetrics:", set_title_shift as usize),
            ("titlePositionAdjustmentForBarMetrics:", title_shift as usize),
            (
                "setBackButtonTitlePositionAdjustment:forBarMetrics:",
                set_back_title_shift as usize,
            ),
            (
                "backButtonTitlePositionAdjustmentForBarMetrics:",
                back_title_shift as usize,
            ),
            (
                "setBackgroundVerticalPositionAdjustment:forBarMetrics:",
                set_drop as usize,
            ),
            ("backgroundVerticalPositionAdjustmentForBarMetrics:", drop_of as usize),
            (
                "setBackButtonBackgroundVerticalPositionAdjustment:forBarMetrics:",
                set_back_drop as usize,
            ),
            (
                "backButtonBackgroundVerticalPositionAdjustmentForBarMetrics:",
                back_drop_of as usize,
            ),
        ],
    );
}

fn keep_picture(this: Id, keys: &[&'static str; 4], picture: Id, state: usize, metrics: isize) {
    if metrics == 0 {
        property_set_object(this, keys[place(state)], picture);
        super::changed();
    }
}

extern "C" fn set_background(this: Id, _: Sel, picture: Id, state: usize, metrics: isize) {
    keep_picture(this, &BACKGROUNDS, picture, state, metrics);
}

extern "C" fn set_styled_background(this: Id, _: Sel, picture: Id, state: usize, _style: isize, metrics: isize) {
    keep_picture(this, &BACKGROUNDS, picture, state, metrics);
}

extern "C" fn set_back_background(this: Id, _: Sel, picture: Id, state: usize, metrics: isize) {
    keep_picture(this, &BACK_BACKGROUNDS, picture, state, metrics);
}

extern "C" fn background(this: Id, _: Sel, state: usize, _metrics: isize) -> Id {
    get_id(this, BACKGROUNDS[place(state)])
}

extern "C" fn styled_background(this: Id, _: Sel, state: usize, _style: isize, _metrics: isize) -> Id {
    get_id(this, BACKGROUNDS[place(state)])
}

extern "C" fn back_background(this: Id, _: Sel, state: usize, _metrics: isize) -> Id {
    get_id(this, BACK_BACKGROUNDS[place(state)])
}

/// A `UIOffset`: sideways and down.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Offset {
    pub(super) horizontal: f64,
    pub(super) vertical: f64,
}

pub(super) fn offset_of(item: Id, keys: [&'static str; 2]) -> Offset {
    let number = |key| property_get(item, key).map_or(0.0, f64::from_bits);
    Offset {
        horizontal: number(keys[0]),
        vertical: number(keys[1]),
    }
}

fn keep_offset(item: Id, keys: [&'static str; 2], offset: Offset, metrics: isize) {
    if metrics == 0 {
        property_set(item, keys[0], offset.horizontal.to_bits());
        property_set(item, keys[1], offset.vertical.to_bits());
        super::changed();
    }
}

extern "C" fn set_title_shift(this: Id, _: Sel, offset: Offset, metrics: isize) {
    keep_offset(this, TITLE_SHIFT, offset, metrics);
}

extern "C" fn title_shift(this: Id, _: Sel, _metrics: isize) -> Offset {
    offset_of(this, TITLE_SHIFT)
}

extern "C" fn set_back_title_shift(this: Id, _: Sel, offset: Offset, metrics: isize) {
    keep_offset(this, BACK_TITLE_SHIFT, offset, metrics);
}

extern "C" fn back_title_shift(this: Id, _: Sel, _metrics: isize) -> Offset {
    offset_of(this, BACK_TITLE_SHIFT)
}

fn keep_number(item: Id, key: &'static str, value: f64, metrics: isize) {
    if metrics == 0 {
        property_set(item, key, value.to_bits());
        super::changed();
    }
}

pub(super) fn number_of(item: Id, key: &'static str) -> f64 {
    property_get(item, key).map_or(0.0, f64::from_bits)
}

extern "C" fn set_drop(this: Id, _: Sel, value: f64, metrics: isize) {
    keep_number(this, BACKGROUND_DROP, value, metrics);
}

extern "C" fn drop_of(this: Id, _: Sel, _metrics: isize) -> f64 {
    number_of(this, BACKGROUND_DROP)
}

extern "C" fn set_back_drop(this: Id, _: Sel, value: f64, metrics: isize) {
    keep_number(this, BACK_BACKGROUND_DROP, value, metrics);
}

extern "C" fn back_drop_of(this: Id, _: Sel, _metrics: isize) -> f64 {
    number_of(this, BACK_BACKGROUND_DROP)
}
