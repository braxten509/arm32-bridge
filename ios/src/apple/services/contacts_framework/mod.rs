//! Contacts: the value classes, formatting, vCards, and the contact store over the phone's contacts.
//!
//! Used by `super::register`. Uses `crate::apple::core_data`,
//! `crate::apple::shared`, `screens::controls` and `services::phone_services`. The phone's address book is
//! opened only when the game asks and the player agrees; without a phone the store answers "denied", and
//! contacts a game makes itself work fully.
//!
//! Main parts, in order: `register` and helpers the parts share.

mod address_book;
mod changes;
mod contact;
mod fetched;
mod formatting;
mod phone;
mod phone_store;
mod picker;
mod predicates;
mod record_values;
mod saving;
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
pub fn register(registry: &mut Registry) {
    values::register();
    contact::register();
    fetched::register();
    formatting::register();
    vcard::register();
    predicates::register();
    store::register(registry);
    screen::register();
    address_book::register(registry);
}

/// Android's pickers for the two picker screens; after the tables that stand in for them without a phone.
pub fn register_pickers() {
    picker::register();
    address_book::register_picker();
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

/// Gives an object an identifier of its own, as each new record has: a UUID, and for Apple's records the
/// kind of record after it.
fn name_it(object: Id, kind: &str) {
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let text = string::get(runtime::send(uuid, "UUIDString", &[]));
    keep_text(object, "identifier", &format!("{text}{kind}"));
}
