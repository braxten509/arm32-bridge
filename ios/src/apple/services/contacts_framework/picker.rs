//! `CNContactPickerViewController` through Android's own contact picker, which needs no permission.
//!
//! Used by `super::register`, where there is a phone; without one the screen closes as cancelled. Uses
//! the phone service "contacts" and `super::fetched`. The player picks one contact, or one number or
//! address when the game only asks for those.
//!
//! Main parts, in order: `register`, showing the picker, and telling the delegate.

use super::{fetched, list_of, phone};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What Android is asked to pick.
const CONTACT: &str = "contact";
const PHONE: &str = "phone";
const EMAIL: &str = "email";

pub(super) fn register() {
    if phone::has_phone() {
        let picker = runtime::class_named("CNContactPickerViewController");
        methods(picker, &[("gamebridgeAnswerShown", shown as usize)]);
    }
}

fn wants(delegate: Id, message: &str) -> bool {
    delegate != 0 && runtime::responds(delegate, message)
}

/// Whether the delegate takes contacts, or numbers and addresses of them.
fn kind_of(picker: Id) -> &'static str {
    let delegate = runtime::send(picker, "delegate", &[]);
    if wants(delegate, "contactPicker:didSelectContact:") || wants(delegate, "contactPicker:didSelectContacts:") {
        return CONTACT;
    }
    if !wants(delegate, "contactPicker:didSelectContactProperty:")
        && !wants(delegate, "contactPicker:didSelectContactProperties:")
    {
        return CONTACT;
    }
    let shown = property_get(picker, "displayedPropertyKeys").unwrap_or(0) as Id;
    let only_addresses = shown != 0 && {
        let keys: Vec<String> = collections::array_items(shown).into_iter().map(string::get).collect();
        keys == ["emailAddresses"]
    };
    if only_addresses {
        EMAIL
    } else {
        PHONE
    }
}

extern "C" fn shown(this: Id, _: Sel) {
    let kind = kind_of(this);
    counted::retain(this);
    let sent = phone_services::ask_and_wait_for_news(phone::SERVICE, "pick", &[kind], None, move |news| {
        run_loop::later::later(move || answered(this, kind, news));
    });
    if !sent {
        answered(this, kind, None);
    }
}

fn answered(picker: Id, kind: &str, news: Option<News>) {
    let delegate = runtime::send(picker, "delegate", &[]);
    // The screen goes before the delegate hears, as on an iPhone.
    if runtime::send(picker, "presentingViewController", &[]) != 0 {
        runtime::send(picker, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
    let rows = news
        .filter(|news| news.event == "picked")
        .map(|news| phone::people_in(news.words.first().map_or("", String::as_str)));
    match rows.as_deref().and_then(<[_]>::first) {
        Some(person) => {
            let contact = fetched::contact(person, "CNContact", u64::MAX);
            tell(delegate, picker, contact, kind);
            counted::release(contact);
        }
        None => {
            if wants(delegate, "contactPickerDidCancel:") {
                runtime::send(delegate, "contactPickerDidCancel:", &[picker]);
            }
        }
    }
    counted::release(picker);
}

fn tell(delegate: Id, picker: Id, contact: Id, kind: &str) {
    let property = (kind != CONTACT).then(|| chosen(contact, kind));
    let (one, many, value) = match property {
        None => (
            "contactPicker:didSelectContact:",
            "contactPicker:didSelectContacts:",
            contact,
        ),
        Some(property) => (
            "contactPicker:didSelectContactProperty:",
            "contactPicker:didSelectContactProperties:",
            property,
        ),
    };
    if wants(delegate, one) {
        runtime::send(delegate, one, &[picker, value]);
    } else if wants(delegate, many) {
        let array = collections::array_from(&[value]);
        runtime::send(delegate, many, &[picker, array]);
        counted::release(array);
    }
}

/// The `CNContactProperty` of the number or address the player picked.
fn chosen(contact: Id, kind: &str) -> Id {
    let key = if kind == PHONE {
        "phoneNumbers"
    } else {
        "emailAddresses"
    };
    let property = runtime::alloc_instance(runtime::class_named("CNContactProperty"));
    property_set_object(property, "contact", contact);
    let text = string::make(key);
    property_set_object(property, "key", text);
    counted::release(text);
    if let Some(&labeled) = list_of(contact, key).first() {
        for name in ["value", "identifier", "label"] {
            property_set_object(property, name, runtime::send(labeled, name, &[]));
        }
    }
    counted::autorelease(property)
}
