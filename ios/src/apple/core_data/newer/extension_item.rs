//! `NSExtensionItem`: one thing shared with an app extension, or given back by one.
//!
//! Used by `super::foundation_extras::register`; `services::app_extensions` makes the items. Uses
//! `core_data::{collections, string}`, `apple::shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the dictionary everything lives in, and the parts' getters and setters.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

pub(super) fn register() {
    let extension_item = if runtime::class_named("NSExtensionItem") != 0 {
        runtime::class_named("NSExtensionItem")
    } else {
        define_class("NSExtensionItem", "NSObject", INSTANCE_SIZE)
    };
    methods(
        extension_item,
        &[
            ("attributedTitle", ext_item_title as usize),
            ("setAttributedTitle:", ext_item_set_title as usize),
            ("attributedContentText", ext_item_content as usize),
            ("setAttributedContentText:", ext_item_set_content as usize),
            ("attachments", ext_item_attachments as usize),
            ("setAttachments:", ext_item_set_attachments as usize),
            ("userInfo", ext_item_user_info as usize),
            ("setUserInfo:", ext_item_set_user_info as usize),
        ],
    );
}

// What an `NSExtensionItem` holds lives in its `userInfo`, under Apple's keys, as on an iPhone: there it is an
// empty dictionary at first and fills as the parts are set (asked Apple's).
const ITEM_TITLE: &str = "NSExtensionItemAttributedTitleKey";
const ITEM_TEXT: &str = "NSExtensionItemAttributedContentTextKey";
const ITEM_ATTACHMENTS: &str = "NSExtensionItemAttachmentsKey";

/// The item's own dictionary, made at its first change; 0 while it has none and `make` is false.
fn item_facts(this: Id, make: bool) -> Id {
    match property_get(this, "extItemUserInfo") {
        Some(facts) if facts != 0 => facts as Id,
        _ if !make => 0,
        _ => {
            let class = runtime::class_named("NSMutableDictionary");
            let facts = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
            property_set_object(this, "extItemUserInfo", facts);
            counted::release(facts);
            facts
        }
    }
}

fn item_part(this: Id, key: &str) -> Id {
    match item_facts(this, false) {
        0 => 0,
        facts => runtime::send(facts, "objectForKey:", &[string::hand_out(key)]),
    }
}

fn set_item_part(this: Id, key: &str, value: Id) {
    let facts = item_facts(this, value != 0);
    let key = string::hand_out(key);
    if value != 0 {
        // Each part is a copy property.
        let copy = runtime::send(value, "copy", &[]);
        runtime::send(facts, "setObject:forKey:", &[copy, key]);
        counted::release(copy);
    } else if facts != 0 {
        runtime::send(facts, "removeObjectForKey:", &[key]);
    }
}

extern "C" fn ext_item_title(this: Id, _: Sel) -> Id {
    item_part(this, ITEM_TITLE)
}

extern "C" fn ext_item_set_title(this: Id, _: Sel, value: Id) {
    set_item_part(this, ITEM_TITLE, value);
}

extern "C" fn ext_item_content(this: Id, _: Sel) -> Id {
    item_part(this, ITEM_TEXT)
}

extern "C" fn ext_item_set_content(this: Id, _: Sel, value: Id) {
    set_item_part(this, ITEM_TEXT, value);
}

extern "C" fn ext_item_attachments(this: Id, _: Sel) -> Id {
    item_part(this, ITEM_ATTACHMENTS)
}

extern "C" fn ext_item_set_attachments(this: Id, _: Sel, value: Id) {
    set_item_part(this, ITEM_ATTACHMENTS, value);
}

extern "C" fn ext_item_user_info(this: Id, _: Sel) -> Id {
    match item_facts(this, false) {
        0 => counted::autorelease(collections::dictionary_from(&[])),
        facts => counted::autorelease(runtime::send(facts, "copy", &[])),
    }
}

extern "C" fn ext_item_set_user_info(this: Id, _: Sel, value: Id) {
    let facts = match value {
        0 => 0,
        value => runtime::send(value, "mutableCopy", &[]),
    };
    property_set_object(this, "extItemUserInfo", facts);
    if facts != 0 {
        counted::release(facts);
    }
}
