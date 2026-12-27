//! The settings of `UINavigationItem` added since iOS 7, and the bar's own newer ones.
//!
//! Used by `super::register`. Uses `shared::{counted, object, properties}`, `core_data::collections` and
//! `apple_objects::runtime`.
//!
//! Every setter has the bars drawn again; `title` and `large_titles` read what is kept here.
//!
//! Main parts, in order: kinds of settings, the table, `register`, the methods, and the search item.

use crate::apple::screens::controls::helpers::{get_flag, get_id, new_object};
use crate::apple::shared::counted;
use crate::apple::shared::object::{capitalized, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Generates the getter and setter of an object the item or bar holds; texts are copied.
macro_rules! object_setting {
    ($get:ident, $set:ident, $key:literal, $copies:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            keep(this, $key, value, $copies);
        }
    };
}

/// Generates the getter and setter of a whole number or a yes-or-no.
macro_rules! number_setting {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            property_get(this, $key).map_or($usual, |value| value as isize)
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            super::changed();
        }
    };
}

macro_rules! flag_setting {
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

/// Keeps an object a setter was given, copying it where Apple's property copies.
fn keep(this: Id, key: &'static str, value: Id, copies: bool) {
    if copies && value != 0 {
        let own = runtime::send(value, "copy", &[]);
        property_set_object(this, key, own);
        counted::release(own);
    } else {
        property_set_object(this, key, value);
    }
    super::changed();
}

object_setting!(attributed_title, set_attributed_title, "attributedTitle", true);
object_setting!(large_title, set_large_title, "largeTitle", true);
object_setting!(subtitle, set_subtitle, "subtitle", true);
object_setting!(attributed_subtitle, set_attributed_subtitle, "attributedSubtitle", true);
object_setting!(large_subtitle, set_large_subtitle, "largeSubtitle", true);
object_setting!(large_attributed, set_large_attributed, "largeAttributedSubtitle", true);
object_setting!(subtitle_view, set_subtitle_view, "subtitleView", false);
object_setting!(large_view, set_large_view, "largeSubtitleView", false);
object_setting!(back_title, set_back_title, "backButtonTitle", true);
object_setting!(back_action, set_back_action, "backAction", true);
object_setting!(customization, set_customization, "customizationIdentifier", true);
object_setting!(overflow, set_overflow, "additionalOverflowItems", false);
object_setting!(menu_provider, set_menu_provider, "titleMenuProvider", true);
object_setting!(document, set_document, "documentProperties", false);
object_setting!(search_controller, set_search_controller, "searchController", false);
object_setting!(standard, set_standard, "standardAppearance", true);
object_setting!(compact, set_compact, "compactAppearance", true);
object_setting!(edge, set_edge, "scrollEdgeAppearance", true);
object_setting!(compact_edge, set_compact_edge, "compactScrollEdgeAppearance", true);
object_setting!(minimization, set_minimization, "navigationBarMinimization", true);
number_setting!(large_mode, set_large_mode, "largeTitleDisplayMode", 0);
number_setting!(alignment, set_alignment, "titleAlignment", 0);
number_setting!(back_mode, set_back_mode, "backButtonDisplayMode", 0);
number_setting!(item_style, set_item_style, "style", 0);
number_setting!(placement, set_placement, "preferredSearchBarPlacement", 0);
number_setting!(minimize, set_minimize, "navigationBarMinimizeBehavior", 0);
number_setting!(vertical, set_vertical, "verticalBarCompressionBehavior", 0);
flag_setting!(supplements, set_supplements, "leftItemsSupplementBackButton", false);
flag_setting!(hides_search, set_hides_search, "hidesSearchBarWhenScrolling", true);
flag_setting!(
    external,
    set_external,
    "searchBarPlacementAllowsExternalIntegration",
    true
);
flag_setting!(toolbar, set_toolbar, "searchBarPlacementAllowsToolbarIntegration", true);

/// Each setting's name with its getter and setter.
type Settings = &'static [(&'static str, extern "C" fn(Id, Sel) -> Id, extern "C" fn(Id, Sel, Id))];

const OBJECTS: Settings = &[
    ("attributedTitle", attributed_title, set_attributed_title),
    ("largeTitle", large_title, set_large_title),
    ("subtitle", subtitle, set_subtitle),
    ("attributedSubtitle", attributed_subtitle, set_attributed_subtitle),
    ("largeSubtitle", large_subtitle, set_large_subtitle),
    ("largeAttributedSubtitle", large_attributed, set_large_attributed),
    ("subtitleView", subtitle_view, set_subtitle_view),
    ("largeSubtitleView", large_view, set_large_view),
    ("backButtonTitle", back_title, set_back_title),
    ("backAction", back_action, set_back_action),
    ("customizationIdentifier", customization, set_customization),
    ("additionalOverflowItems", overflow, set_overflow),
    ("titleMenuProvider", menu_provider, set_menu_provider),
    ("documentProperties", document, set_document),
    ("searchController", search_controller, set_search_controller),
    ("standardAppearance", standard, set_standard),
    ("compactAppearance", compact, set_compact),
    ("scrollEdgeAppearance", edge, set_edge),
    ("compactScrollEdgeAppearance", compact_edge, set_compact_edge),
    ("navigationBarMinimization", minimization, set_minimization),
];

pub(super) fn register() {
    let item = runtime::class_named("UINavigationItem");
    let mut list: Vec<(String, usize)> = Vec::new();
    for &(name, getter, setter) in OBJECTS {
        list.push((name.to_string(), getter as usize));
        list.push((format!("set{}:", capitalized(name)), setter as usize));
    }
    let list: Vec<(&str, usize)> = list.iter().map(|(name, function)| (name.as_str(), *function)).collect();
    methods(item, &list);
    methods(
        item,
        &[
            ("largeTitleDisplayMode", large_mode as usize),
            ("setLargeTitleDisplayMode:", set_large_mode as usize),
            ("titleAlignment", alignment as usize),
            ("setTitleAlignment:", set_alignment as usize),
            ("backButtonDisplayMode", back_mode as usize),
            ("setBackButtonDisplayMode:", set_back_mode as usize),
            ("style", item_style as usize),
            ("setStyle:", set_item_style as usize),
            ("preferredSearchBarPlacement", placement as usize),
            ("setPreferredSearchBarPlacement:", set_placement as usize),
            ("searchBarPlacement", shown_placement as usize),
            ("navigationBarMinimizeBehavior", minimize as usize),
            ("setNavigationBarMinimizeBehavior:", set_minimize as usize),
            ("verticalBarCompressionBehavior", vertical as usize),
            ("setVerticalBarCompressionBehavior:", set_vertical as usize),
            ("leftItemsSupplementBackButton", supplements as usize),
            ("setLeftItemsSupplementBackButton:", set_supplements as usize),
            ("hidesSearchBarWhenScrolling", hides_search as usize),
            ("setHidesSearchBarWhenScrolling:", set_hides_search as usize),
            ("searchBarPlacementAllowsExternalIntegration", external as usize),
            ("setSearchBarPlacementAllowsExternalIntegration:", set_external as usize),
            ("searchBarPlacementAllowsToolbarIntegration", toolbar as usize),
            ("setSearchBarPlacementAllowsToolbarIntegration:", set_toolbar as usize),
            ("searchBarPlacementBarButtonItem", search_item as usize),
            ("overflowPresentationSource", overflow_source as usize),
            ("gamebridgeSearchTapped:", search_tapped as usize),
        ],
    );
}

/// `UINavigationItemSearchBarPlacement`: where the search bar is now; automatic resolves to stacked on phones.
extern "C" fn shown_placement(this: Id, selector: Sel) -> isize {
    match placement(this, selector) {
        0 if get_id(this, "searchController") != 0 => 2,
        other => other,
    }
}

/// The bar item that opens the search when it lives beside the other items.
extern "C" fn search_item(this: Id, _: Sel) -> Id {
    let known = get_id(this, "searchItem");
    if known != 0 {
        return known;
    }
    let made = new_object("UIBarButtonItem");
    property_set(made, "systemItem", SEARCH);
    property_set(made, "target", this as u64);
    property_set(made, "action", runtime::sel("gamebridgeSearchTapped:") as u64);
    property_set_object(this, "searchItem", made);
    counted::release(made);
    made
}

/// `UIBarButtonSystemItemSearch`.
const SEARCH: u64 = 12;

/// The last item of the right side, where an overflow menu would open from.
extern "C" fn overflow_source(this: Id, _: Sel) -> Id {
    super::groups::right_of(this).first().copied().unwrap_or(0)
}

/// A tap on the search item starts the search.
extern "C" fn search_tapped(this: Id, _: Sel, _sender: Id) {
    let controller = get_id(this, "searchController");
    if controller != 0 {
        runtime::send(controller, "setActive:", &[1]);
        let bar = runtime::send(controller, "searchBar", &[]);
        runtime::send(bar, "becomeFirstResponder", &[]);
    }
}
