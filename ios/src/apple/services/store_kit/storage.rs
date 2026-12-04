//! Owned-purchase list loading, dynamic StoreKit object fields, and argument exceptions.
//!
//! Used by `super::{payments, requests, store_kit_tests}` so owned DLC identifiers and
//! selector-keyed StoreKit properties live in one place.
//!
//! Uses `crate::apple_objects::runtime` and `crate::fw::{collections, exception, foundation, string}`.
//!
//! Main parts, in order: static owned list and field tables, owned-purchase parsers,
//! field read/write helpers, dynamic getter/setter methods, and exception helper.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::core_data::exception;
use crate::apple::core_data::foundation;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

static OWNED: Mutex<Option<Vec<String>>> = Mutex::new(None);
static FIELDS: Mutex<Option<HashMap<(Id, String), Id>>> = Mutex::new(None);

/// Parses product identifiers one per line, stripping `#` comments and duplicates.
pub(super) fn parse_owned(text: &str) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for line in text.lines() {
        let identifier = line.split('#').next().unwrap_or("").trim();
        if !identifier.is_empty() && !list.iter().any(|known| known == identifier) {
            list.push(identifier.to_string());
        }
    }
    list
}

/// Returns the game's owned product identifiers, loaded once from `owned-purchases.txt`.
pub(super) fn owned() -> Vec<String> {
    OWNED
        .lock()
        .unwrap()
        .get_or_insert_with(|| {
            let path = format!("{}/owned-purchases.txt", foundation::home());
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let list = parse_owned(&text);
                    crate::log!("store: {} owned purchases in {path}: {}", list.len(), list.join(", "));
                    list
                }
                Err(_) => {
                    crate::log!("store: no {path}, so nothing is owned");
                    Vec::new()
                }
            }
        })
        .clone()
}

#[cfg(test)]
pub(super) fn set_owned(list: Vec<String>) {
    *OWNED.lock().unwrap() = Some(list);
}

pub(super) fn field_set(object: Id, name: &str, value: Id) {
    FIELDS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert((object, name.to_string()), value);
}

pub(super) fn field(object: Id, name: &str) -> Id {
    FIELDS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|fields| fields.get(&(object, name.to_string())).copied())
        .unwrap_or(0)
}

/// Dynamic Objective-C getter returning the value stored under the selector's name.
pub(super) extern "C" fn stored(this: Id, selector: Sel) -> Id {
    let name = lock().sel_name(selector);
    field(this, &name)
}

/// Dynamic Objective-C setter (`setFooBar:`) storing values under `fooBar`, copying strings.
pub(super) extern "C" fn store_value(this: Id, selector: Sel, value: Id) {
    let name = lock().sel_name(selector);
    let name = name.strip_prefix("set").unwrap_or(&name).trim_end_matches(':');
    let mut letters = name.chars();
    let name = letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect::<String>())
        .unwrap_or_default();
    field_set(this, &name, copied(value));
}

pub(super) fn copied(value: Id) -> Id {
    if value != 0 && string::is_string(value) {
        string::make(&string::get(value))
    } else {
        value
    }
}

pub(super) fn object_with(class: &str, values: &[(&str, Id)]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    for &(name, value) in values {
        field_set(object, name, value);
    }
    object
}

pub(super) fn string_list(array: Id) -> Vec<String> {
    collections::array_items(array).into_iter().map(string::get).collect()
}

/// Raises `NSInvalidArgumentException` for rejected StoreKit calls.
pub(super) fn invalid_argument(reason: &str) {
    let exception_object = runtime::send(
        runtime::class_named("NSException"),
        "exceptionWithName:reason:userInfo:",
        &[string::make("NSInvalidArgumentException"), string::make(reason), 0],
    );
    exception::raise(exception_object);
}
