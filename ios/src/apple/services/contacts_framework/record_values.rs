//! An AddressBook person record's values, filled from the phone and turned back into a contact.
//!
//! Used by `super::address_book`. Uses `super::fetched`, `super::values` and the record storage of
//! `services::contacts`.
//!
//! Main parts, in order: which property is which key, filling a record, making a contact, and dates.

use std::collections::HashMap;

use super::fetched;
use super::phone::Person;
use super::values::labeled;
use super::{keep_text, list_of, text_of};
use crate::apple::core_data::dates::calendar_math::{civil_from_days, days_from_civil};
use crate::apple::core_data::{collections, string};
use crate::apple::services::contacts::{self, multi_values, multi_values_mut, person_values, person_values_mut};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// `ABPropertyID`s of Apple's `ABPerson.h` whose values are texts, and the contact's key for each.
const TEXTS: [(i32, &str); 13] = [
    (0, "givenName"),
    (1, "familyName"),
    (6, "middleName"),
    (7, "phoneticGivenName"),
    (8, "phoneticFamilyName"),
    (9, "phoneticMiddleName"),
    (10, "organizationName"),
    (11, "departmentName"),
    (14, "note"),
    (18, "jobTitle"),
    (19, "nickname"),
    (20, "namePrefix"),
    (21, "nameSuffix"),
];
const PHONE: i32 = 3;
const EMAIL: i32 = 4;
const ADDRESS: i32 = 5;
const BIRTHDAY: i32 = 17;
const URL: i32 = 22;
const RELATED: i32 = 23;
/// The lists of labeled values, and the contact's key for each.
const LISTS: [(i32, &str); 5] = [
    (PHONE, "phoneNumbers"),
    (EMAIL, "emailAddresses"),
    (ADDRESS, "postalAddresses"),
    (URL, "urlAddresses"),
    (RELATED, "contactRelations"),
];
/// The keys of an address record's dictionary, and the postal address's key for each.
const PARTS: [(&str, &str); 6] = [
    ("Street", "street"),
    ("City", "city"),
    ("State", "state"),
    ("ZIP", "postalCode"),
    ("Country", "country"),
    ("CountryCode", "ISOCountryCode"),
];
/// A birthday without a year is kept in 1604, as on an iPhone.
const NO_YEAR: i64 = 1604;
/// Days from 1970 to 2001.
const DAYS_TO_2001: i64 = 11_323;
const DAY: f64 = 86_400.0;

/// Sets a record's values to this person's and gives a copy of what was set, holding the values.
pub(super) fn record_from(record: Id, person: &Person) -> HashMap<i32, Id> {
    let contact = fetched::contact(person, "CNContact", !picture_bits());
    let mut values = HashMap::new();
    for (property, key) in TEXTS {
        let value = text_of(contact, key);
        if !value.is_empty() {
            values.insert(property, string::make(&value));
        }
    }
    for (property, key) in LISTS {
        let entries = list_of(contact, key);
        if entries.is_empty() {
            continue;
        }
        let list = contacts::multi_value_create_mutable(0);
        let Some(pairs) = multi_values_mut(list) else {
            continue;
        };
        for entry in entries {
            let value = runtime::send(entry, "value", &[]);
            let value = match property {
                PHONE => runtime::send(value, "stringValue", &[]),
                RELATED => runtime::send(value, "name", &[]),
                ADDRESS => address_dictionary(value),
                _ => value,
            };
            let label = runtime::send(entry, "label", &[]);
            counted::keep(value);
            counted::keep(label);
            pairs.push((value, label));
            if property == ADDRESS {
                counted::release(value);
            }
        }
        values.insert(property, list);
    }
    let birthday = runtime::send(contact, "birthday", &[]);
    if let Some(date) = date_of(birthday) {
        values.insert(BIRTHDAY, date);
    }
    counted::release(contact);
    if let Some(kept) = person_values_mut(record) {
        kept.values().for_each(|&old| counted::release(old));
        kept.clone_from(&values);
    }
    // The copy holds them too: a value the game replaces must not end and have its place taken.
    values.values().for_each(|&value| {
        counted::retain(value);
    });
    values
}

/// Reading pictures is slow, and records read theirs when asked.
fn picture_bits() -> u64 {
    fetched::KEYS
        .iter()
        .enumerate()
        .filter(|(_, key)| ["imageData", "thumbnailImageData", "imageDataAvailable"].contains(key))
        .fold(0, |bits, (place, _)| bits | 1 << place)
}

fn address_dictionary(address: Id) -> Id {
    let mut pairs = Vec::new();
    for (name, key) in PARTS {
        let value = text_of(address, key);
        if !value.is_empty() {
            pairs.push((string::make(name), string::make(&value)));
        }
    }
    let dictionary = collections::dictionary_from(&pairs);
    for (name, value) in pairs {
        counted::release(name);
        counted::release(value);
    }
    dictionary
}

/// The contact a record stands for, owned by the caller: the person it was read from with only what the
/// game changed since `read` put over it, or a new one.
pub(super) fn contact_from(record: Id, person: Option<&Person>, read: &HashMap<i32, Id>) -> Id {
    let contact = match person {
        Some(person) => fetched::contact(person, "CNMutableContact", u64::MAX),
        None => {
            let made = runtime::send(runtime::class_named("CNMutableContact"), "alloc", &[]);
            runtime::send(made, "init", &[])
        }
    };
    let Some(values) = person_values(record) else {
        return contact;
    };
    let changed = |property: i32| values.get(&property) != read.get(&property);
    let value = |property: i32| values.get(&property).copied().unwrap_or(0);
    for (property, key) in TEXTS {
        if changed(property) {
            let text = match value(property) {
                0 => String::new(),
                text => string::get(text),
            };
            keep_text(contact, key, &text);
        }
    }
    for (property, key) in LISTS {
        if !changed(property) {
            continue;
        }
        let entries: Vec<Id> = multi_values(value(property))
            .into_iter()
            .flatten()
            .map(|&(value, label)| entry(property, value, label))
            .collect();
        let array = collections::array_from(&entries);
        entries.into_iter().for_each(counted::release);
        property_set_new(contact, key, array);
    }
    if changed(BIRTHDAY) {
        property_set_new(contact, "birthday", components_of(value(BIRTHDAY)));
    }
    contact
}

/// The labeled value of one entry of a record's list.
fn entry(property: i32, value: Id, label: Id) -> Id {
    let made = match property {
        PHONE => object_with("CNPhoneNumber", "stringValue", value),
        RELATED => object_with("CNContactRelation", "name", value),
        ADDRESS => {
            let address = object_with("CNMutablePostalAddress", "street", 0);
            for (name, key) in PARTS {
                let name = string::make(name);
                let part = collections::dictionary_get(value, name);
                counted::release(name);
                if part != 0 {
                    property_set_object(address, key, part);
                }
            }
            address
        }
        _ => counted::retain(value),
    };
    let entry = labeled(label, made);
    counted::release(made);
    entry
}

fn object_with(class: &str, key: &'static str, value: Id) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    if value != 0 {
        property_set_object(made, key, value);
    }
    made
}

/// The `NSDate` at noon GMT of `NSDateComponents`.
fn date_of(components: Id) -> Option<Id> {
    if components == 0 {
        return None;
    }
    let part = |name: &str| {
        let number = runtime::send(components, name, &[]) as isize;
        (number != isize::MAX).then_some(number as i64)
    };
    let (month, day) = (part("month")?, part("day")?);
    let since = days_from_civil(part("year").unwrap_or(NO_YEAR), month, day) - DAYS_TO_2001;
    Some(extras::date(since as f64 * DAY + DAY / 2.0))
}

fn components_of(date: Id) -> Id {
    if date == 0 {
        return 0;
    }
    let since = (extras::date_value(date) / DAY).floor() as i64;
    let (year, month, day) = civil_from_days(since + DAYS_TO_2001);
    let made = runtime::send(runtime::class_named("NSDateComponents"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    if year != NO_YEAR {
        runtime::send(made, "setYear:", &[year as usize]);
    }
    runtime::send(made, "setMonth:", &[month as usize]);
    runtime::send(made, "setDay:", &[day as usize]);
    made
}
