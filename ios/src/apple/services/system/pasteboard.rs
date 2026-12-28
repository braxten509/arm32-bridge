//! In-memory `UIPasteboard` clipboard stand-in for the duration of a game run.
//!
//! Used by `super::register`. Supports the general pasteboard, named pasteboards, unique
//! pasteboards, typed item dictionaries, strings, and change counts.
//!
//! Uses `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::fw::{collections, string}`, and `pasteboard_shared` for named boards other apps see.
//!
//! Main parts, in order: named pasteboard registry, `register`, internal item helpers,
//! and Objective-C `UIPasteboard` class and instance methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::pasteboard_providers::{data_of, expired};
use super::pasteboard_shared;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const URL_TYPE: &str = "public.url";
const IMAGE_TYPES: [&str; 4] = ["public.png", "public.jpeg", "public.tiff", "com.compuserve.gif"];

/// The kinds that stand for a text, a link, a picture or a color, as lists a game can ask with.
const KIND_LISTS: [(&str, &[&str]); 4] = [
    ("UIPasteboardTypeListString", &["public.utf8-plain-text", "public.text"]),
    ("UIPasteboardTypeListURL", &["public.url"]),
    (
        "UIPasteboardTypeListImage",
        &[
            "public.png",
            "public.jpeg",
            "com.compuserve.gif",
            "com.apple.uikit.image",
        ],
    ),
    ("UIPasteboardTypeListColor", &["com.apple.uikit.color"]),
];

static BOARDS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Registers the `UIPasteboard` class, its methods, and the named lists of kinds.
pub(super) fn register(registry: &mut Registry) {
    for (name, kinds) in KIND_LISTS {
        let kinds: Vec<Id> = kinds.iter().map(|kind| string::hand_out(kind)).collect();
        registry.data(name, leak(collections::array_from(&kinds)));
    }
    let pasteboard = define_class("UIPasteboard", "NSObject", 8);
    class_methods(
        pasteboard,
        &[
            ("generalPasteboard", pasteboard_general as usize),
            ("pasteboardWithName:create:", pasteboard_with_name as usize),
            ("pasteboardWithUniqueName", pasteboard_with_unique_name as usize),
            ("removePasteboardWithName:", pasteboard_remove as usize),
        ],
    );
    methods(
        pasteboard,
        &[
            ("name", pasteboard_name as usize),
            ("items", pasteboard_items as usize),
            ("setItems:", pasteboard_set_items as usize),
            ("string", pasteboard_string as usize),
            ("setString:", pasteboard_set_string as usize),
            ("URL", pasteboard_url as usize),
            ("setURL:", pasteboard_set_url as usize),
            ("hasStrings", pasteboard_has_strings as usize),
            ("hasURLs", pasteboard_has_urls as usize),
            ("hasImages", pasteboard_has_images as usize),
            ("hasColors", pasteboard_has_colors as usize),
            ("dataForPasteboardType:", pasteboard_data_for_type as usize),
            ("valueForPasteboardType:", pasteboard_value_for_type as usize),
            ("setData:forPasteboardType:", pasteboard_set_data as usize),
            ("setValue:forPasteboardType:", pasteboard_set_data as usize),
            ("changeCount", pasteboard_change_count as usize),
            ("numberOfItems", pasteboard_number_of_items as usize),
            ("setPersistent:", stubs::ignore_bool as usize),
            ("isPersistent", stubs::return_false as usize),
        ],
    );
}

fn board(class: Class, name: &str, create: bool) -> Id {
    let exists_elsewhere = pasteboard_shared::exists(name);
    let mut boards = BOARDS.lock().unwrap();
    let boards = boards.get_or_insert_with(HashMap::new);
    if let Some(&found) = boards.get(name) {
        return found;
    }
    if !create && !exists_elsewhere {
        return 0;
    }
    let made = runtime::alloc_instance(class);
    property_set(made, "name", string::make(name) as u64);
    boards.insert(name.to_string(), made);
    made
}

fn name_of(this: Id) -> String {
    match property_get(this, "name") {
        Some(name) if name != 0 => string::get(name as Id),
        _ => String::new(),
    }
}

/// Takes over what another app put on this board.
fn refresh(this: Id) {
    if let Some((list, count)) = pasteboard_shared::newer(&name_of(this)) {
        property_set_held(this, "items", list);
        property_set(this, "changeCount", count);
    }
}

/// Items: an array of dictionaries (type -> value), or nothing once they have passed their expiry date.
fn items(this: Id) -> Id {
    refresh(this);
    if expired(this) {
        property_set(this, "expiry", 0);
        set_items(this, 0);
    }
    property_get(this, "items").unwrap_or(0) as Id
}

/// The kinds the items of a list have.
fn kinds_in(list: Id) -> Vec<String> {
    let mut kinds: Vec<String> = collections::array_items(list)
        .into_iter()
        .flat_map(collections::dictionary_pairs)
        .map(|(kind, _)| string::get(kind))
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

fn set_items(this: Id, list: Id) {
    refresh(this);
    let before = kinds_in(property_get(this, "items").unwrap_or(0) as Id);
    property_set_held(this, "items", list);
    let count = property_get(this, "changeCount").unwrap_or(0) + 1;
    property_set(this, "changeCount", count);
    pasteboard_shared::write(&name_of(this), list, count);
    let after = kinds_in(list);
    let named = |from: &[String], without: &[String]| {
        let names: Vec<Id> = from
            .iter()
            .filter(|kind| !without.contains(kind))
            .map(|kind| string::hand_out(kind))
            .collect();
        collections::array_autoreleased(&names)
    };
    let facts = collections::dictionary_from(&[
        (
            string::hand_out("UIPasteboardChangedTypesAddedKey"),
            named(&after, &before),
        ),
        (
            string::hand_out("UIPasteboardChangedTypesRemovedKey"),
            named(&before, &after),
        ),
    ]);
    post("UIPasteboardChangedNotification", this, facts);
    runtime::send(facts, "release", &[]);
}

fn post(name: &str, board: Id, facts: Id) {
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    if center != 0 {
        let parts = [string::hand_out(name), board, facts];
        runtime::send(center, "postNotificationName:object:userInfo:", &parts);
    }
}

fn first_value(this: Id, kind: Option<&str>) -> Id {
    let list = items(this);
    for item in collections::array_items(list) {
        for (key, value) in collections::dictionary_pairs(item) {
            if kind.is_none_or(|expected| string::get(key) == expected) {
                return value;
            }
        }
    }
    0
}

fn single(kind: &str, value: Id) -> Id {
    let entry = collections::dictionary_from(&[(string::hand_out(kind), value)]);
    collections::array_from(&[crate::apple::shared::counted::autorelease(entry)])
}

extern "C" fn pasteboard_general(class: Class, _: Sel) -> Id {
    board(class, "com.apple.UIKit.pboard.general", true)
}

extern "C" fn pasteboard_with_name(class: Class, _: Sel, name: Id, create: u8) -> Id {
    board(class, &string::get(name), create != 0)
}

extern "C" fn pasteboard_with_unique_name(class: Class, _: Sel) -> Id {
    // A UUID, as on an iPhone (36 characters, asked Apple's), so no two apps' names meet.
    let made = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let name = string::get(runtime::send(made, "UUIDString", &[]));
    board(class, &name, true)
}

extern "C" fn pasteboard_remove(_: Class, _: Sel, name: Id) {
    let removed = BOARDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|boards| boards.remove(&string::get(name)));
    pasteboard_shared::remove(&string::get(name));
    if let Some(board) = removed {
        post("UIPasteboardRemovedNotification", board, 0);
    }
}

extern "C" fn pasteboard_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn pasteboard_items(this: Id, _: Sel) -> Id {
    let list = items(this);
    if list == 0 {
        collections::array_from(&[])
    } else {
        list
    }
}

extern "C" fn pasteboard_set_items(this: Id, _: Sel, list: Id) {
    set_items(this, list);
}

extern "C" fn pasteboard_string(this: Id, _: Sel) -> Id {
    let value = first_value(this, Some("public.utf8-plain-text"));
    if value != 0 && string::is_string(value) {
        return value;
    }
    // A link is a text, too.
    match first_value(this, Some(URL_TYPE)) {
        0 => 0,
        url if string::is_string(url) => url,
        url => runtime::send(url, "absoluteString", &[]),
    }
}

extern "C" fn pasteboard_set_string(this: Id, _: Sel, text: Id) {
    set_items(
        this,
        if text == 0 {
            0
        } else {
            single("public.utf8-plain-text", runtime::send(text, "copy", &[]))
        },
    );
}

extern "C" fn pasteboard_url(this: Id, _: Sel) -> Id {
    first_value(this, Some(URL_TYPE))
}

extern "C" fn pasteboard_set_url(this: Id, _: Sel, url: Id) {
    set_items(this, if url == 0 { 0 } else { single(URL_TYPE, url) });
}

extern "C" fn pasteboard_has_strings(this: Id, selector: Sel) -> bool {
    pasteboard_string(this, selector) != 0
}

extern "C" fn pasteboard_has_urls(this: Id, selector: Sel) -> bool {
    pasteboard_url(this, selector) != 0
}

extern "C" fn pasteboard_has_images(this: Id, _: Sel) -> bool {
    IMAGE_TYPES.iter().any(|kind| first_value(this, Some(kind)) != 0)
}

extern "C" fn pasteboard_has_colors(this: Id, _: Sel) -> bool {
    first_value(this, Some("com.apple.uikit.color")) != 0
}

extern "C" fn pasteboard_data_for_type(this: Id, _: Sel, kind: Id) -> Id {
    data_of(first_value(this, Some(&string::get(kind))))
}

/// The value as an object: text kept as data is read back as a string.
extern "C" fn pasteboard_value_for_type(this: Id, _: Sel, kind: Id) -> Id {
    let kind = string::get(kind);
    let value = first_value(this, Some(&kind));
    if value != 0 && data::is_data(value) && kind.ends_with("text") {
        return string::hand_out(&String::from_utf8_lossy(&data::bytes(value)));
    }
    value
}

extern "C" fn pasteboard_set_data(this: Id, _: Sel, value: Id, kind: Id) {
    set_items(
        this,
        if value == 0 {
            0
        } else {
            single(&string::get(kind), value)
        },
    );
}

extern "C" fn pasteboard_change_count(this: Id, _: Sel) -> isize {
    refresh(this);
    property_get(this, "changeCount").unwrap_or(0) as isize
}

extern "C" fn pasteboard_number_of_items(this: Id, _: Sel) -> isize {
    collections::array_items(items(this)).len() as isize
}
