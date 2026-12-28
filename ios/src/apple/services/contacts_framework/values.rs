//! Labeled values and what they hold: phone numbers, addresses, profiles and relations.
//!
//! Used by `super::register`, and by the formatter and vCard parts. Uses
//! `crate::apple::shared::{described, object, properties}` and `super`'s helpers.
//!
//! Main parts, in order: the classes' table, `register`, labeled values, and the words shown for
//! labels and keys.

use super::{autoreleased_text, keep_text, name_it, text_of};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PHONE: &[&str] = &["stringValue"];
const PROFILE: &[&str] = &["urlString", "username", "userIdentifier", "service"];
const MESSAGE: &[&str] = &["username", "service"];
const RELATION: &[&str] = &["name"];

/// The keys of a postal address, in the order they are written.
pub(super) const ADDRESS_KEYS: [&str; 8] = [
    "street",
    "subLocality",
    "city",
    "subAdministrativeArea",
    "state",
    "postalCode",
    "country",
    "ISOCountryCode",
];

const VALUES: &[Described] = &[
    Described {
        name: "CNLabeledValue",
        properties: &[
            ("identifier", Kind::Copied),
            ("label", Kind::Copied),
            ("value", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "CNPhoneNumber",
        properties: &[("stringValue", Kind::Copied)],
        of_object: &[("initWithStringValue:", Answer::Fill(PHONE))],
        ..BARE
    },
    Described {
        name: "CNPostalAddress",
        properties: &[
            ("street", Kind::Text("")),
            ("subLocality", Kind::Text("")),
            ("city", Kind::Text("")),
            ("subAdministrativeArea", Kind::Text("")),
            ("state", Kind::Text("")),
            ("postalCode", Kind::Text("")),
            ("country", Kind::Text("")),
            ("ISOCountryCode", Kind::Text("")),
        ],
        ..BARE
    },
    Described {
        name: "CNMutablePostalAddress",
        parent: "CNPostalAddress",
        ..BARE
    },
    Described {
        name: "CNInstantMessageAddress",
        properties: &[("username", Kind::Text("")), ("service", Kind::Text(""))],
        of_object: &[("initWithUsername:service:", Answer::Fill(MESSAGE))],
        ..BARE
    },
    Described {
        name: "CNSocialProfile",
        properties: &[
            ("urlString", Kind::Text("")),
            ("username", Kind::Text("")),
            ("userIdentifier", Kind::Text("")),
            ("service", Kind::Text("")),
        ],
        of_object: &[(
            "initWithUrlString:username:userIdentifier:service:",
            Answer::Fill(PROFILE),
        )],
        ..BARE
    },
    Described {
        name: "CNContactRelation",
        properties: &[("name", Kind::Text(""))],
        of_class: &[("contactRelationWithName:", Answer::Make(RELATION))],
        of_object: &[("initWithName:", Answer::Fill(RELATION))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(VALUES);
    let number = runtime::class_named("CNPhoneNumber");
    class_methods(number, &[("phoneNumberWithStringValue:", phone_number as usize)]);
    methods(
        number,
        &[
            ("description", phone_description as usize),
            ("isEqual:", phones_equal as usize),
            ("hash", phone_hash as usize),
        ],
    );
    let address = runtime::class_named("CNPostalAddress");
    methods(address, &[("description", address_description as usize)]);
    let labeled = runtime::class_named("CNLabeledValue");
    methods(
        labeled,
        &[
            ("initWithLabel:value:", init_labeled as usize),
            ("labeledValueBySettingLabel:", with_label as usize),
            ("labeledValueBySettingValue:", with_value as usize),
            ("labeledValueBySettingLabel:value:", with_both as usize),
        ],
    );
    class_methods(
        labeled,
        &[
            ("labeledValueWithLabel:value:", labeled_with as usize),
            ("localizedStringForLabel:", label_words as usize),
        ],
    );
    for class in [
        "CNPostalAddress",
        "CNInstantMessageAddress",
        "CNSocialProfile",
        "CNContactRelation",
    ] {
        class_methods(
            runtime::class_named(class),
            &[("localizedStringForKey:", key_words as usize)],
        );
    }
    for class in ["CNInstantMessageAddress", "CNSocialProfile"] {
        class_methods(
            runtime::class_named(class),
            &[("localizedStringForService:", service_words as usize)],
        );
    }
}

/// `+phoneNumberWithStringValue:`: nil of nil.
extern "C" fn phone_number(this: Class, _: Sel, value: Id) -> Id {
    if value == 0 {
        return 0;
    }
    let made = runtime::alloc_instance(this);
    keep_text(made, "stringValue", &string::get(value));
    counted::autorelease(made)
}

extern "C" fn phone_description(this: Id, _: Sel) -> Id {
    let class = string::describe_class_of(this);
    let number = text_of(this, "stringValue");
    string::hand_out(&format!(
        "<{class}: {this:#x}: stringValue={number}, initialCountryCode=(nil)>"
    ))
}

/// Numbers are equal when they are written alike.
extern "C" fn phones_equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("CNPhoneNumber");
    other != 0
        && runtime::send(other, "isKindOfClass:", &[class]) & 0xFF != 0
        && text_of(this, "stringValue") == text_of(other, "stringValue")
}

extern "C" fn phone_hash(this: Id, _: Sel) -> usize {
    let number = runtime::send(this, "stringValue", &[]);
    runtime::send(number, "hash", &[])
}

extern "C" fn address_description(this: Id, _: Sel) -> Id {
    let parts: Vec<String> = ADDRESS_KEYS
        .iter()
        .map(|&key| {
            let shown = if key == "ISOCountryCode" { "countryCode" } else { key };
            format!("{shown}={}", text_of(this, key))
        })
        .collect();
    let class = string::describe_class_of(this);
    string::hand_out(&format!("<{class}: {this:#x}: {}>", parts.join(", ")))
}

/// A new labeled value, owned by the caller.
pub(super) fn labeled(label: Id, value: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("CNLabeledValue"));
    fill(made, label, value);
    made
}

fn fill(object: Id, label: Id, value: Id) {
    name_it(object, "");
    property_set_object(object, "label", label);
    // The value is copied, as Apple's property says.
    let copy = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(object, "value", copy);
    if copy != 0 {
        counted::release(copy);
    }
}

extern "C" fn init_labeled(this: Id, _: Sel, label: Id, value: Id) -> Id {
    fill(this, label, value);
    this
}

extern "C" fn labeled_with(_this: Class, _: Sel, label: Id, value: Id) -> Id {
    counted::autorelease(labeled(label, value))
}

/// A copy with the same identifier and another label or value.
fn changed(this: Id, label: Id, value: Id) -> Id {
    let made = labeled(label, value);
    let identifier = property_get(this, "identifier").unwrap_or(0) as Id;
    property_set_object(made, "identifier", identifier);
    counted::autorelease(made)
}

extern "C" fn with_label(this: Id, _: Sel, label: Id) -> Id {
    changed(this, label, property_get(this, "value").unwrap_or(0) as Id)
}

extern "C" fn with_value(this: Id, _: Sel, value: Id) -> Id {
    changed(this, property_get(this, "label").unwrap_or(0) as Id, value)
}

extern "C" fn with_both(this: Id, _: Sel, label: Id, value: Id) -> Id {
    changed(this, label, value)
}

/// What a label reads as: the system's labels are written `_$!<Home>!$_`, the player's as they are.
pub(super) fn readable_label(label: &str) -> String {
    match label.strip_prefix("_$!<").and_then(|rest| rest.strip_suffix(">!$_")) {
        Some("iCloud") => "iCloud".to_string(),
        Some(inner) => match inner.strip_suffix("FAX") {
            Some(whose) => format!("{} fax", whose.to_lowercase()),
            None => inner.to_lowercase(),
        },
        None => label.to_string(),
    }
}

extern "C" fn label_words(_this: Class, _: Sel, label: Id) -> Id {
    let label = if label == 0 { String::new() } else { string::get(label) };
    autoreleased_text(&readable_label(&label))
}

/// The words for a property's name: `postalCode` reads "Postal Code".
extern "C" fn key_words(_this: Class, _: Sel, key: Id) -> Id {
    let key = if key == 0 { String::new() } else { string::get(key) };
    let words = match key.as_str() {
        "ISOCountryCode" => "Country Code".to_string(),
        "urlString" => "URL".to_string(),
        "userIdentifier" => "User Identifier".to_string(),
        _ => title_words(&key),
    };
    autoreleased_text(&words)
}

fn title_words(key: &str) -> String {
    let mut words = String::new();
    for (place, letter) in key.chars().enumerate() {
        if place == 0 {
            words.extend(letter.to_uppercase());
        } else {
            if letter.is_uppercase() {
                words.push(' ');
            }
            words.push(letter);
        }
    }
    words
}

extern "C" fn service_words(_this: Class, _: Sel, service: Id) -> Id {
    autoreleased_text(&if service == 0 {
        String::new()
    } else {
        string::get(service)
    })
}

/// Sets a text property of a new value object.
pub(super) fn set_part(object: Id, key: &'static str, value: &str) {
    keep_text(object, key, value);
}

/// The text of a postal address's part.
pub(super) fn address_part(address: Id, key: &str) -> String {
    text_of(address, key)
}
