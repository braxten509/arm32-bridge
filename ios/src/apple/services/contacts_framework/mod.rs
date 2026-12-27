//! Contacts: the value classes, formatting, vCards, and a contact store the player has not opened.
//!
//! Used by `super::register`. Uses `crate::apple::core_data`, `crate::apple::shared` and
//! `screens::controls`. The phone's address book is not opened to iPhone games, so the store answers
//! "denied"; contacts a game makes itself work fully.
//!
//! Main parts, in order: `register` and helpers the parts share.

mod contact;
mod formatting;
mod predicates;
mod screen;
mod store;
mod values;
mod vcard;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers every class of the framework.
pub(crate) fn register(registry: &mut Registry) {
    values::register();
    contact::register();
    formatting::register();
    vcard::register();
    predicates::register();
    store::register(registry);
    screen::register();
}

/// The text a method of an object answers, empty for none.
fn text_of(object: Id, name: &str) -> String {
    match object {
        0 => String::new(),
        object => match runtime::send(object, name, &[]) {
            0 => String::new(),
            text => string::get(text),
        },
    }
}

/// The members of the list a method of an object answers.
fn list_of(object: Id, name: &str) -> Vec<Id> {
    match runtime::send(object, name, &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

/// An autoreleased `NSString`.
fn autoreleased_text(text: &str) -> Id {
    counted::autorelease(string::make(text))
}

/// Keeps a new text as a property of an object.
fn keep_text(object: Id, key: &'static str, value: &str) {
    let text = string::make(value);
    property_set_object(object, key, text);
    counted::release(text);
}

/// Gives an object an identifier of its own, as each new record has.
fn name_it(object: Id) {
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let text = runtime::send(uuid, "UUIDString", &[]);
    property_set_object(object, "identifier", text);
}
