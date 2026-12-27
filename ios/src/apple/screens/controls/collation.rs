//! `UILocalizedIndexedCollation` and `UITextRange`.
//!
//! Used by `controls::register`. Uses `super::helpers`, `core_data::{collections, string}`,
//! `shared::{object, properties}` and `apple_objects::runtime`.
//!
//! The collation sorts names into the sections A to Z and "#"; a text range is two positions.
//!
//! Main parts, in order: `register`, the collation, and text ranges.

use std::sync::OnceLock;

use super::helpers::{get_id, new_object, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static COLLATION_SINGLETON: OnceLock<Id> = OnceLock::new();
static COLLATION_TITLES: OnceLock<Id> = OnceLock::new();

/// Registers `UILocalizedIndexedCollation`, `UITextRange`, and `UITextPosition`.
pub(super) fn register() {
    register_collation();
    register_text_range();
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

extern "C" fn collation_current(_: Class, _: Sel) -> Id {
    *COLLATION_SINGLETON.get_or_init(|| new_object("UILocalizedIndexedCollation"))
}

extern "C" fn collation_titles(_this: Id, _: Sel) -> Id {
    *COLLATION_TITLES.get_or_init(|| {
        let mut titles: Vec<Id> = (b'A'..=b'Z')
            .map(|letter| string::hand_out(std::str::from_utf8(&[letter]).unwrap()))
            .collect();
        titles.push(string::hand_out("#"));
        collections::array_from(&titles)
    })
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
    collections::array_autoreleased(&sorted)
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
