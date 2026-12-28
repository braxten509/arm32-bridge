//! `CNContactFormatter`, `CNPostalAddressFormatter` and the player's contact settings.
//!
//! Used by `super::register`, and by the vCard and screen parts. Uses `super`'s helpers,
//! `values` for address parts and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the name of a contact, the lines of an address, and settings.

use super::values::{address_part, ADDRESS_KEYS};
use super::{autoreleased_text, fetched, text_of};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `CNContactFormatterStylePhoneticFullName`.
const PHONETIC: usize = 1;
/// `CNContactSortOrderFamilyName`, the order a new iPhone has.
const FAMILY_NAME_ORDER: usize = 3;

const FORMATTERS: &[Described] = &[
    Described {
        name: "CNContactFormatter",
        parent: "NSFormatter",
        properties: &[("style", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "CNPostalAddressFormatter",
        parent: "NSFormatter",
        properties: &[("style", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "CNContactsUserDefaults",
        of_class: &[("sharedDefaults", Answer::Shared)],
        of_object: &[("sortOrder", Answer::Whole(FAMILY_NAME_ORDER as isize))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(FORMATTERS);
    let names = runtime::class_named("CNContactFormatter");
    class_methods(
        names,
        &[
            ("stringFromContact:style:", class_name as usize),
            (
                "attributedStringFromContact:style:defaultAttributes:",
                class_attributed as usize,
            ),
            ("nameOrderForContact:", name_order as usize),
            ("delimiterForContact:", delimiter as usize),
            ("descriptorForRequiredKeysForStyle:", name_keys as usize),
            ("descriptorForRequiredKeysForDelimiter", keys as usize),
            ("descriptorForRequiredKeysForNameOrder", keys as usize),
        ],
    );
    methods(
        names,
        &[
            ("stringFromContact:", name_of as usize),
            (
                "attributedStringFromContact:defaultAttributes:",
                attributed_name as usize,
            ),
            ("stringForObjectValue:", name_of as usize),
        ],
    );
    let addresses = runtime::class_named("CNPostalAddressFormatter");
    class_methods(
        addresses,
        &[
            ("stringFromPostalAddress:style:", class_address as usize),
            (
                "attributedStringFromPostalAddress:style:withDefaultAttributes:",
                class_attributed_address as usize,
            ),
        ],
    );
    methods(
        addresses,
        &[
            ("stringFromPostalAddress:", address_of as usize),
            ("stringForObjectValue:", address_of as usize),
            (
                "attributedStringFromPostalAddress:withDefaultAttributes:",
                attributed_address as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("CNContactsUserDefaults"),
        &[("countryCode", country as usize)],
    );
}

/// The name shown for a contact: a person's full name, else the nickname or organization.
pub(super) fn full_name(contact: Id, style: usize) -> Option<String> {
    if contact == 0 {
        return None;
    }
    let keys: &[&str] = if style == PHONETIC {
        &["phoneticGivenName", "phoneticMiddleName", "phoneticFamilyName"]
    } else {
        &["namePrefix", "givenName", "middleName", "familyName", "nameSuffix"]
    };
    let organization = runtime::send(contact, "contactType", &[]) == 1;
    let person = keys
        .iter()
        .map(|key| text_of(contact, key))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let fallbacks: &[&str] = if style == PHONETIC {
        &["phoneticOrganizationName"]
    } else {
        &["organizationName", "nickname"]
    };
    let other = fallbacks
        .iter()
        .map(|key| text_of(contact, key))
        .find(|text| !text.is_empty());
    match (organization, other) {
        (true, Some(other)) => Some(other),
        (_, other) if person.is_empty() => other,
        _ => Some(person),
    }
}

fn text_or_nil(text: Option<String>) -> Id {
    text.map_or(0, |text| autoreleased_text(&text))
}

/// An attributed string of a text with the given attributes, autoreleased; nil for no text.
fn attributed(text: Id, attributes: Id) -> Id {
    if text == 0 {
        return 0;
    }
    let made = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    let made = runtime::send(made, "initWithString:attributes:", &[text, attributes]);
    counted::autorelease(made)
}

extern "C" fn class_name(_this: Class, _: Sel, contact: Id, style: usize) -> Id {
    text_or_nil(full_name(contact, style))
}

extern "C" fn class_attributed(this: Class, selector: Sel, contact: Id, style: usize, attributes: Id) -> Id {
    attributed(class_name(this, selector, contact, style), attributes)
}

extern "C" fn name_of(this: Id, _: Sel, contact: Id) -> Id {
    let style = property_get(this, "style").unwrap_or(0) as usize;
    text_or_nil(full_name(contact, style))
}

extern "C" fn attributed_name(this: Id, selector: Sel, contact: Id, attributes: Id) -> Id {
    attributed(name_of(this, selector, contact), attributes)
}

/// Given name first (`CNContactDisplayNameOrderGivenNameFirst`).
extern "C" fn name_order(_this: Class, _: Sel, _contact: Id) -> usize {
    1
}

extern "C" fn delimiter(_this: Class, _: Sel, _contact: Id) -> Id {
    autoreleased_text(" ")
}

extern "C" fn keys(_this: Class, _: Sel) -> Id {
    fetched::descriptor("Formatter", 0)
}

extern "C" fn name_keys(_this: Class, _: Sel, style: usize) -> Id {
    fetched::descriptor("Formatter", style)
}

/// An address as it is written on a letter: street, then city, state and code, then country.
pub(super) fn address_lines(address: Id) -> String {
    let [street, sub_locality, city, _, state, code, country, _] = ADDRESS_KEYS.map(|key| address_part(address, key));
    let region = [state, code]
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let town = [city, region]
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    [street, sub_locality, town, country]
        .iter()
        .filter(|line| !line.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}

extern "C" fn class_address(_this: Class, _: Sel, address: Id, _style: usize) -> Id {
    autoreleased_text(&address_lines(address))
}

extern "C" fn class_attributed_address(this: Class, selector: Sel, address: Id, style: usize, attributes: Id) -> Id {
    attributed(class_address(this, selector, address, style), attributes)
}

extern "C" fn address_of(_this: Id, _: Sel, address: Id) -> Id {
    if address == 0 {
        return 0;
    }
    autoreleased_text(&address_lines(address))
}

extern "C" fn attributed_address(this: Id, selector: Sel, address: Id, attributes: Id) -> Id {
    attributed(address_of(this, selector, address), attributes)
}

extern "C" fn country(_this: Id, _: Sel) -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    let code = runtime::send(locale, "countryCode", &[]);
    let code = if code == 0 {
        "us".to_string()
    } else {
        string::get(code).to_lowercase()
    };
    autoreleased_text(&code)
}
