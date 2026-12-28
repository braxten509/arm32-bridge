//! `CNContact` and `CNMutableContact`: one person or company and everything known about them.
//!
//! Used by `super::register`, the vCard reader and the predicates. Uses
//! `crate::apple::shared::{described, object, properties}` and `super`'s helpers.
//!
//! Main parts, in order: the classes' table, `register`, making and copying, comparing and order.

use super::fetched::{FETCHED, FETCHED_MUTABLE, KEYS, MASK, SNAPSHOT};
use super::{list_of, name_it, text_of};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::{all_properties, describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The properties that are lists, empty until something is put in them.
const LISTS: [&str; 8] = [
    "phoneNumbers",
    "emailAddresses",
    "postalAddresses",
    "urlAddresses",
    "socialProfiles",
    "instantMessageAddresses",
    "contactRelations",
    "dates",
];

const CONTACTS: &[Described] = &[
    Described {
        name: "CNContact",
        properties: &[
            ("identifier", Kind::Copied),
            ("contactType", Kind::Whole(0)),
            ("namePrefix", Kind::Text("")),
            ("givenName", Kind::Text("")),
            ("middleName", Kind::Text("")),
            ("familyName", Kind::Text("")),
            ("previousFamilyName", Kind::Text("")),
            ("nameSuffix", Kind::Text("")),
            ("nickname", Kind::Text("")),
            ("organizationName", Kind::Text("")),
            ("departmentName", Kind::Text("")),
            ("jobTitle", Kind::Text("")),
            ("phoneticGivenName", Kind::Text("")),
            ("phoneticMiddleName", Kind::Text("")),
            ("phoneticFamilyName", Kind::Text("")),
            ("phoneticOrganizationName", Kind::Text("")),
            ("note", Kind::Text("")),
            ("imageData", Kind::Copied),
            ("thumbnailImageData", Kind::Copied),
            ("phoneNumbers", Kind::Copied),
            ("emailAddresses", Kind::Copied),
            ("postalAddresses", Kind::Copied),
            ("urlAddresses", Kind::Copied),
            ("socialProfiles", Kind::Copied),
            ("instantMessageAddresses", Kind::Copied),
            ("contactRelations", Kind::Copied),
            ("dates", Kind::Copied),
            ("birthday", Kind::Copied),
            ("nonGregorianBirthday", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "CNMutableContact",
        parent: "CNContact",
        ..BARE
    },
];

pub(super) fn register() {
    describe(CONTACTS);
    let contact = runtime::class_named("CNContact");
    methods(
        contact,
        &[
            ("init", init as usize),
            ("copyWithZone:", copy as usize),
            ("mutableCopyWithZone:", mutable_copy as usize),
            ("isKeyAvailable:", known_key as usize),
            ("areKeysAvailable:", known_keys as usize),
            ("imageDataAvailable", has_picture as usize),
            ("isUnifiedWithContactWithIdentifier:", same_identifier as usize),
            ("isEqual:", equal as usize),
            ("hash", hash as usize),
        ],
    );
    class_methods(
        contact,
        &[
            ("localizedStringForKey:", key_words as usize),
            ("descriptorForAllComparatorKeys", comparator_keys as usize),
            ("comparatorForNameSortOrder:", comparator as usize),
        ],
    );
}

/// Starts a new contact with its own identifier and empty lists.
fn begin(contact: Id) {
    name_it(contact, ":ABPerson");
    for key in LISTS {
        let empty = collections::array_from(&[]);
        property_set_object(contact, key, empty);
        counted::release(empty);
    }
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    begin(this);
    this
}

/// A new contact of `class` with the same identifier and values, owned by the caller.
fn duplicate(contact: Id, class: &str) -> Id {
    // A copy of a fetched contact holds the same keys and no more.
    let mask = property_get(contact, MASK);
    let class = match (mask, class) {
        (Some(_), "CNContact") => FETCHED,
        (Some(_), _) => FETCHED_MUTABLE,
        _ => class,
    };
    let made = runtime::alloc_instance(runtime::class_named(class));
    if let Some(mask) = mask {
        property_set(made, MASK, mask);
    }
    // Saving a copy compares with what the phone said, as saving the one it was copied from does.
    if let Some(snapshot) = property_get(contact, SNAPSHOT) {
        property_set(made, SNAPSHOT, snapshot);
    }
    for (key, kind) in all_properties(contact) {
        if let Some(value) = property_get(contact, key) {
            match kind {
                Kind::Strong | Kind::Copied | Kind::Weak | Kind::Text(_) => {
                    property_set_object(made, key, value as Id);
                }
                _ => property_set(made, key, value),
            }
        }
    }
    made
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    duplicate(this, "CNContact")
}

extern "C" fn mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    duplicate(this, "CNMutableContact")
}

/// Every key of a contact the game made or read is there; a name that is no key is not.
extern "C" fn known_key(_this: Id, _: Sel, key: Id) -> bool {
    key != 0 && KEYS.contains(&string::get(key).as_str())
}

extern "C" fn known_keys(_this: Id, _: Sel, descriptors: Id) -> bool {
    descriptors == 0
        || collections::array_items(descriptors)
            .into_iter()
            .all(|key| !string::is_string(key) || KEYS.contains(&string::get(key).as_str()))
}

extern "C" fn has_picture(this: Id, _: Sel) -> bool {
    property_get(this, "imageData").unwrap_or(0) != 0
}

extern "C" fn same_identifier(this: Id, _: Sel, identifier: Id) -> bool {
    identifier != 0 && text_of(this, "identifier") == string::get(identifier)
}

extern "C" fn equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("CNContact");
    other != 0
        && runtime::send(other, "isKindOfClass:", &[class]) & 0xFF != 0
        && text_of(this, "identifier") == text_of(other, "identifier")
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let identifier = runtime::send(this, "identifier", &[]);
    runtime::send(identifier, "hash", &[])
}

extern "C" fn key_words(_this: Class, _: Sel, key: Id) -> Id {
    let key = if key == 0 { String::new() } else { string::get(key) };
    let mut words = String::new();
    for letter in key.chars() {
        if letter.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.push(letter);
    }
    let mut letters = words.chars();
    let words = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    };
    super::autoreleased_text(&words)
}

/// The keys a fetch needs so that contacts can be put in order.
extern "C" fn comparator_keys(_this: Class, _: Sel) -> Id {
    let keys: Vec<Id> = ["givenName", "familyName", "organizationName", "nickname"]
        .iter()
        .map(|key| super::autoreleased_text(key))
        .collect();
    collections::array_autoreleased(&keys)
}

/// The text a contact is ordered by: given name first (2) or family name first.
pub(super) fn sort_text(contact: Id, order: usize) -> String {
    const GIVEN_NAME_FIRST: usize = 2;
    let given = text_of(contact, "givenName");
    let family = text_of(contact, "familyName");
    let (first, second) = if order == GIVEN_NAME_FIRST {
        (given, family)
    } else {
        (family, given)
    };
    let text = format!("{first} {second}").trim().to_lowercase();
    if text.is_empty() {
        return text_of(contact, "organizationName").to_lowercase();
    }
    text
}

/// Whether any of a contact's labeled values passes a test.
pub(super) fn any_value(contact: Id, list: &str, test: impl Fn(Id) -> bool) -> bool {
    list_of(contact, list)
        .into_iter()
        .any(|labeled| test(runtime::send(labeled, "value", &[])))
}

/// `+comparatorForNameSortOrder:`: a block that orders two contacts by name.
extern "C" fn comparator(_this: Class, _: Sel, order: usize) -> usize {
    super::predicates::comparator_block(order)
}
