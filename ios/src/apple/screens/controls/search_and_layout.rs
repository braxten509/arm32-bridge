//! `UISearchBar`, `UILocalizedIndexedCollation`, `UITextRange`, `NSLayoutConstraint`, and `UIAcceleration`.
//!
//! Used by `super::register` during UIKit control setup to provide the search, collation, text
//! range, Auto Layout constraint, and acceleration classes referenced by iOS 6 apps.
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: search and priority constants, `register`, generated properties,
//! `UISearchBar` layout/handlers, `UILocalizedIndexedCollation`, `UITextRange`, and
//! `NSLayoutConstraint` handlers.

use std::sync::OnceLock;

use super::helpers::{
    colored, frame_of, get_flag, get_id, new_object, new_view_named, set_frame, super_init_frame, tell, text_of,
    view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SEARCH_BAR_HEIGHT: f64 = 44.0;
const SEARCH_PADDING: f64 = 8.0;
const CANCEL_WIDTH: f64 = 64.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const SEARCH_BACKGROUND_RGBA: [f64; 4] = [0.79, 0.80, 0.82, 1.0];
const DEFAULT_PRIORITY: f32 = 1000.0;

static COLLATION_SINGLETON: OnceLock<Id> = OnceLock::new();

/// Registers `UISearchBar`, `UILocalizedIndexedCollation`, `UITextRange`, `UITextPosition`,
/// `NSLayoutConstraint`, and `UIAcceleration`.
pub(super) fn register() {
    register_search_bar();
    register_collation();
    register_text_range();
    register_layout_constraint();
    register_acceleration();
}

fn register_search_bar() {
    let search = view_class("UISearchBar", "UIView");
    methods(
        search,
        &[
            ("initWithFrame:", search_init as usize),
            ("layoutSubviews", search_layout as usize),
            ("sizeThatFits:", search_size_that_fits as usize),
            ("text", search_text as usize),
            ("setText:", search_set_text as usize),
            ("placeholder", search_placeholder as usize),
            ("setPlaceholder:", search_set_placeholder as usize),
            ("prompt", search_prompt as usize),
            ("setPrompt:", search_set_prompt as usize),
            ("delegate", search_delegate as usize),
            ("setDelegate:", search_set_delegate as usize),
            ("barStyle", search_bar_style as usize),
            ("setBarStyle:", search_set_bar_style as usize),
            ("tintColor", search_tint as usize),
            ("setTintColor:", search_set_tint as usize),
            ("barTintColor", search_bar_tint as usize),
            ("setBarTintColor:", search_set_bar_tint as usize),
            ("isTranslucent", search_translucent as usize),
            ("setTranslucent:", search_set_translucent as usize),
            ("searchBarStyle", search_kind as usize),
            ("setSearchBarStyle:", search_set_kind as usize),
            ("showsCancelButton", search_shows_cancel as usize),
            ("setShowsCancelButton:", search_set_shows_cancel as usize),
            (
                "setShowsCancelButton:animated:",
                search_set_shows_cancel_animated as usize,
            ),
            ("showsBookmarkButton", search_shows_bookmark as usize),
            ("setShowsBookmarkButton:", search_set_shows_bookmark as usize),
            ("showsSearchResultsButton", search_shows_results as usize),
            ("setShowsSearchResultsButton:", search_set_shows_results as usize),
            ("isSearchResultsButtonSelected", search_results_selected as usize),
            ("setSearchResultsButtonSelected:", search_set_results_selected as usize),
            ("showsScopeBar", search_shows_scope as usize),
            ("setShowsScopeBar:", search_set_shows_scope as usize),
            ("scopeButtonTitles", search_scope_titles as usize),
            ("setScopeButtonTitles:", search_set_scope_titles as usize),
            ("selectedScopeButtonIndex", search_scope_index as usize),
            ("setSelectedScopeButtonIndex:", search_set_scope_index as usize),
            ("autocapitalizationType", search_autocapitalization as usize),
            ("setAutocapitalizationType:", search_set_autocapitalization as usize),
            ("autocorrectionType", search_autocorrection as usize),
            ("setAutocorrectionType:", search_set_autocorrection as usize),
            ("spellCheckingType", search_spell as usize),
            ("setSpellCheckingType:", search_set_spell as usize),
            ("keyboardType", search_keyboard as usize),
            ("setKeyboardType:", search_set_keyboard as usize),
            ("backgroundImage", search_background_image as usize),
            ("setBackgroundImage:", search_set_background_image as usize),
            ("scopeBarBackgroundImage", search_scope_background as usize),
            ("setScopeBarBackgroundImage:", search_set_scope_background as usize),
            ("becomeFirstResponder", search_become_first as usize),
            ("resignFirstResponder", search_resign_first as usize),
            ("isFirstResponder", search_is_first as usize),
            ("gamebridgeCancelTapped:", search_cancel_tapped as usize),
        ],
    );
    let _ = search_set_shows_cancel_raw;
}

fn register_collation() {
    let collation = define_class("UILocalizedIndexedCollation", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(collation, &[("currentCollation", collation_current as usize)]);
    methods(
        collation,
        &[
            ("sectionTitles", collation_titles as usize),
            ("sectionIndexTitles", collation_titles as usize),
            (
                "sectionForSectionIndexTitleAtIndex:",
                collation_section_for_index as usize,
            ),
            (
                "sectionForObject:collationStringSelector:",
                collation_section_for_object as usize,
            ),
            (
                "sortedArrayFromArray:collationStringSelector:",
                collation_sorted_array as usize,
            ),
        ],
    );
}

fn register_text_range() {
    let _position = define_class("UITextPosition", "NSObject", OBJECT_INSTANCE_SIZE);
    let range = define_class("UITextRange", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        range,
        &[
            ("isEmpty", text_range_is_empty as usize),
            ("start", text_range_start as usize),
            ("end", text_range_end as usize),
        ],
    );
}

fn register_layout_constraint() {
    let constraint = define_class("NSLayoutConstraint", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        constraint,
        &[
            (
                "constraintWithItem:attribute:relatedBy:toItem:attribute:multiplier:constant:",
                constraint_make as usize,
            ),
            (
                "constraintsWithVisualFormat:options:metrics:views:",
                constraint_visual_format as usize,
            ),
            ("activateConstraints:", constraint_activate_list as usize),
            ("deactivateConstraints:", constraint_deactivate_list as usize),
        ],
    );
    methods(
        constraint,
        &[
            ("priority", constraint_priority as usize),
            ("setPriority:", constraint_set_priority as usize),
            ("shouldBeArchived", constraint_archived as usize),
            ("setShouldBeArchived:", constraint_set_archived as usize),
            ("firstItem", constraint_first_item as usize),
            ("firstAttribute", constraint_first_attribute as usize),
            ("relation", constraint_relation as usize),
            ("secondItem", constraint_second_item as usize),
            ("secondAttribute", constraint_second_attribute as usize),
            ("multiplier", constraint_multiplier as usize),
            ("constant", constraint_constant as usize),
            ("setConstant:", constraint_set_constant as usize),
            ("isActive", constraint_active as usize),
            ("setActive:", constraint_set_active as usize),
        ],
    );
    let _ = (
        constraint_set_first_item_unused,
        constraint_set_first_attribute_unused,
        constraint_set_relation_unused,
        constraint_set_second_item_unused,
        constraint_set_second_attribute_unused,
        constraint_set_multiplier_unused,
    );
}

fn register_acceleration() {
    let acceleration = define_class("UIAcceleration", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        acceleration,
        &[
            ("timestamp", acceleration_timestamp as usize),
            ("x", acceleration_x as usize),
            ("y", acceleration_y as usize),
            ("z", acceleration_z as usize),
        ],
    );
    let _ = (
        acceleration_set_timestamp_unused,
        acceleration_set_x_unused,
        acceleration_set_y_unused,
        acceleration_set_z_unused,
    );
}

define_property!(search_prompt, search_set_prompt, "prompt", copy, 0);
define_property!(search_delegate, search_set_delegate, "delegate", assign, 0);
define_property!(search_bar_style, search_set_bar_style, "barStyle", isize, 0);
define_property!(search_tint, search_set_tint, "tintColor", id, 0);
define_property!(search_bar_tint, search_set_bar_tint, "barTintColor", id, 0);
define_property!(search_translucent, search_set_translucent, "translucent", bool, true);
define_property!(search_kind, search_set_kind, "searchBarStyle", isize, 0);
define_property!(
    search_shows_cancel,
    search_set_shows_cancel_raw,
    "showsCancelButton",
    bool,
    false
);
define_property!(
    search_shows_bookmark,
    search_set_shows_bookmark,
    "showsBookmarkButton",
    bool,
    false
);
define_property!(
    search_shows_results,
    search_set_shows_results,
    "showsSearchResultsButton",
    bool,
    false
);
define_property!(
    search_results_selected,
    search_set_results_selected,
    "searchResultsButtonSelected",
    bool,
    false
);
define_property!(search_shows_scope, search_set_shows_scope, "showsScopeBar", bool, false);
define_property!(
    search_scope_titles,
    search_set_scope_titles,
    "scopeButtonTitles",
    copy,
    0
);
define_property!(
    search_scope_index,
    search_set_scope_index,
    "selectedScopeButtonIndex",
    isize,
    0
);
define_property!(
    search_autocapitalization,
    search_set_autocapitalization,
    "autocapitalizationType",
    isize,
    0
);
define_property!(
    search_autocorrection,
    search_set_autocorrection,
    "autocorrectionType",
    isize,
    0
);
define_property!(search_spell, search_set_spell, "spellCheckingType", isize, 0);
define_property!(search_keyboard, search_set_keyboard, "keyboardType", isize, 0);
define_property!(
    search_background_image,
    search_set_background_image,
    "backgroundImage",
    id,
    0
);
define_property!(
    search_scope_background,
    search_set_scope_background,
    "scopeBarBackgroundImage",
    id,
    0
);
define_property!(
    constraint_archived,
    constraint_set_archived,
    "shouldBeArchived",
    bool,
    false
);
define_property!(
    constraint_first_item,
    constraint_set_first_item_unused,
    "firstItem",
    assign,
    0
);
define_property!(
    constraint_first_attribute,
    constraint_set_first_attribute_unused,
    "firstAttribute",
    isize,
    0
);
define_property!(
    constraint_relation,
    constraint_set_relation_unused,
    "relation",
    isize,
    0
);
define_property!(
    constraint_second_item,
    constraint_set_second_item_unused,
    "secondItem",
    assign,
    0
);
define_property!(
    constraint_second_attribute,
    constraint_set_second_attribute_unused,
    "secondAttribute",
    isize,
    0
);
define_property!(
    constraint_multiplier,
    constraint_set_multiplier_unused,
    "multiplier",
    f64,
    1.0
);
define_property!(constraint_constant, constraint_set_constant, "constant", f64, 0.0);
define_property!(constraint_active, constraint_set_active, "active", bool, false);
define_property!(
    acceleration_timestamp,
    acceleration_set_timestamp_unused,
    "timestamp",
    f64,
    0.0
);
define_property!(acceleration_x, acceleration_set_x_unused, "x", f64, 0.0);
define_property!(acceleration_y, acceleration_set_y_unused, "y", f64, 0.0);
define_property!(acceleration_z, acceleration_set_z_unused, "z", f64, 0.0);

fn ensure_search_field(bar: Id) -> Id {
    let existing = get_id(bar, "searchField");
    if existing != 0 {
        return existing;
    }
    let field = new_view_named("UITextField", Rect::new(SEARCH_PADDING, 7.0, 200.0, 30.0));
    runtime::send(field, "setBorderStyle:", &[3]);
    runtime::send(bar, "addSubview:", &[field]);
    property_set_object(bar, "searchField", field);
    field
}

fn layout_search_bar(bar: Id) {
    let field = ensure_search_field(bar);
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 {
        size.height
    } else {
        SEARCH_BAR_HEIGHT
    };
    let field_height = (height - 14.0).clamp(24.0, 34.0);
    let field_y = (height - field_height) * 0.5;
    let show_cancel = get_flag(bar, "showsCancelButton", false);
    let right_space = if show_cancel {
        CANCEL_WIDTH + SEARCH_PADDING * 2.0
    } else {
        SEARCH_PADDING
    };
    set_frame(
        field,
        Rect::new(
            SEARCH_PADDING,
            field_y,
            (size.width - SEARCH_PADDING - right_space).max(0.0),
            field_height,
        ),
    );
    let cancel = get_id(bar, "cancelButton");
    if show_cancel {
        let button = if cancel != 0 {
            cancel
        } else {
            let created = new_view_named("UIButton", Rect::default());
            runtime::send(created, "setTitle:forState:", &[string::make("Cancel"), 0]);
            runtime::send(
                created,
                "addTarget:action:forControlEvents:",
                &[bar, runtime::sel("gamebridgeCancelTapped:"), TOUCH_UP_INSIDE],
            );
            runtime::send(bar, "addSubview:", &[created]);
            property_set_object(bar, "cancelButton", created);
            created
        };
        property_set(button, "hidden", 0);
        set_frame(
            button,
            Rect::new(
                (size.width - CANCEL_WIDTH - SEARCH_PADDING).max(0.0),
                field_y,
                CANCEL_WIDTH,
                field_height,
            ),
        );
    } else if cancel != 0 {
        property_set(cancel, "hidden", 1);
    }
}

extern "C" fn search_init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    property_set(this, "background", colored(SEARCH_BACKGROUND_RGBA) as u64);
    layout_search_bar(this);
    this
}

extern "C" fn search_layout(this: Id, _: Sel) {
    layout_search_bar(this);
}

extern "C" fn search_size_that_fits(_this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width,
        height: SEARCH_BAR_HEIGHT,
    }
}

extern "C" fn search_text(this: Id, _: Sel) -> Id {
    runtime::send(ensure_search_field(this), "text", &[])
}

extern "C" fn search_set_text(this: Id, _: Sel, value: Id) {
    runtime::send(ensure_search_field(this), "setText:", &[value]);
}

extern "C" fn search_placeholder(this: Id, _: Sel) -> Id {
    runtime::send(ensure_search_field(this), "placeholder", &[])
}

extern "C" fn search_set_placeholder(this: Id, _: Sel, value: Id) {
    runtime::send(ensure_search_field(this), "setPlaceholder:", &[value]);
}

extern "C" fn search_set_shows_cancel(this: Id, _: Sel, show: u8) {
    property_set(this, "showsCancelButton", u64::from(show != 0));
    layout_search_bar(this);
}

extern "C" fn search_set_shows_cancel_animated(this: Id, selector: Sel, show: u8, _animated: u8) {
    search_set_shows_cancel(this, selector, show);
}

extern "C" fn search_become_first(this: Id, _: Sel) -> bool {
    runtime::send(ensure_search_field(this), "becomeFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn search_resign_first(this: Id, _: Sel) -> bool {
    runtime::send(ensure_search_field(this), "resignFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn search_is_first(this: Id, _: Sel) -> bool {
    runtime::send(ensure_search_field(this), "isFirstResponder", &[]) & 0xFF != 0
}

extern "C" fn search_cancel_tapped(this: Id, _: Sel, _sender: Id) {
    tell(get_id(this, "delegate"), "searchBarCancelButtonClicked:", &[this]);
}

extern "C" fn collation_current(_: Class, _: Sel) -> Id {
    *COLLATION_SINGLETON.get_or_init(|| new_object("UILocalizedIndexedCollation"))
}

extern "C" fn collation_titles(_this: Id, _: Sel) -> Id {
    let mut titles: Vec<Id> = (b'A'..=b'Z')
        .map(|letter| string::make(std::str::from_utf8(&[letter]).unwrap()))
        .collect();
    titles.push(string::make("#"));
    collections::array_from(&titles)
}

extern "C" fn collation_section_for_index(_this: Id, _: Sel, index: isize) -> isize {
    index.clamp(0, 26)
}

fn object_collation_key(object: Id, selector: Sel) -> String {
    if object == 0 || selector == 0 {
        return String::new();
    }
    let name = runtime::lock().sel_name(selector);
    if !runtime::responds(object, &name) {
        return String::new();
    }
    text_of(runtime::send(object, &name, &[]))
}

extern "C" fn collation_section_for_object(_this: Id, _: Sel, object: Id, selector: Sel) -> isize {
    let key = object_collation_key(object, selector);
    match key.trim_start().chars().next() {
        Some(character) if character.is_ascii_alphabetic() => (character.to_ascii_uppercase() as u8 - b'A') as isize,
        _ => 26,
    }
}

extern "C" fn collation_sorted_array(_this: Id, _: Sel, array: Id, selector: Sel) -> Id {
    let mut keyed: Vec<(String, Id)> = collections::array_items(array)
        .into_iter()
        .map(|item| (object_collation_key(item, selector).to_lowercase(), item))
        .collect();
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    let sorted: Vec<Id> = keyed.into_iter().map(|(_, item)| item).collect();
    collections::array_from(&sorted)
}

extern "C" fn text_range_start(this: Id, _: Sel) -> Id {
    get_id(this, "start")
}

extern "C" fn text_range_end(this: Id, _: Sel) -> Id {
    get_id(this, "end")
}

extern "C" fn text_range_is_empty(this: Id, _: Sel) -> bool {
    let start = get_id(this, "start");
    let end = get_id(this, "end");
    start == end || property_get(start, "offset") == property_get(end, "offset")
}

extern "C" fn constraint_make(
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
    let item = new_object("NSLayoutConstraint");
    property_set(item, "firstItem", first_item as u64);
    property_set(item, "firstAttribute", first_attribute as u64);
    property_set(item, "relation", relation as u64);
    property_set(item, "secondItem", second_item as u64);
    property_set(item, "secondAttribute", second_attribute as u64);
    property_set(item, "multiplier", multiplier.to_bits());
    property_set(item, "constant", constant.to_bits());
    property_set(item, "priority", (DEFAULT_PRIORITY as f64).to_bits());
    counted::autorelease(item)
}

extern "C" fn constraint_visual_format(_: Class, _: Sel, _format: Id, _options: usize, _metrics: Id, _views: Id) -> Id {
    collections::array_from(&[])
}

extern "C" fn constraint_activate_list(_: Class, _: Sel, list: Id) {
    for item in collections::array_items(list) {
        property_set(item, "active", 1);
    }
}

extern "C" fn constraint_deactivate_list(_: Class, _: Sel, list: Id) {
    for item in collections::array_items(list) {
        property_set(item, "active", 0);
    }
}

extern "C" fn constraint_priority(this: Id, _: Sel) -> f32 {
    property_get(this, "priority")
        .map(|bits| f64::from_bits(bits) as f32)
        .unwrap_or(DEFAULT_PRIORITY)
}

extern "C" fn constraint_set_priority(this: Id, _: Sel, value: f32) {
    property_set(this, "priority", (value as f64).to_bits());
}
