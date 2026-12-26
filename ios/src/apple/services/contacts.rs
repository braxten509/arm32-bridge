//! The AddressBook framework: address books, person records, multi values, and name sorting.
//!
//! Used by `crate::apple::register` to expose AddressBook C functions and property constants.
//! Game Bridge has no contacts store, so books hold no people while records and multi values
//! act as real in-memory objects following Apple's property and label rules.
//!
//! Uses `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::fw::{collections, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: property and ordering constants, class handles, `register`,
//! internal record/multi-value storage helpers, and exported AddressBook C functions.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};

const PAYLOAD_OFFSET: usize = 8;

/// `ABPropertyID` values from Apple's `ABPerson.h`.
pub(super) const FIRST_NAME_PROPERTY: i32 = 0;
pub(super) const LAST_NAME_PROPERTY: i32 = 1;
const PHONE_PROPERTY: i32 = 3;
const EMAIL_PROPERTY: i32 = 4;

const SORT_BY_FIRST_NAME: i32 = 0;
const SORT_BY_LAST_NAME: i32 = 1;

static BOOK_CLASS: OnceLock<Class> = OnceLock::new();
pub(super) static PERSON_CLASS: OnceLock<Class> = OnceLock::new();
static MULTI_VALUE_CLASS: OnceLock<Class> = OnceLock::new();

/// Registers AddressBook classes, C entry points, and exported property/label constants.
pub fn register(registry: &mut Registry) {
    let _ = BOOK_CLASS.set(define_class("ABAddressBook", "NSObject", 8));
    let _ = PERSON_CLASS.set(define_class("ABPerson", "NSObject", 16));
    let _ = MULTI_VALUE_CLASS.set(define_class("ABMultiValue", "NSObject", 16));
    registry.function("ABAddressBookCreate", address_book_create as usize);
    registry.function(
        "ABAddressBookCopyArrayOfAllPeople",
        address_book_copy_all_people as usize,
    );
    registry.function("ABPersonCreate", person_create as usize);
    registry.function("ABPersonGetSortOrdering", person_get_sort_ordering as usize);
    registry.function("ABPersonComparePeopleByName", person_compare_people_by_name as usize);
    registry.function("ABRecordCopyValue", record_copy_value as usize);
    registry.function("ABRecordSetValue", record_set_value as usize);
    registry.function("ABMultiValueCreateMutable", multi_value_create_mutable as usize);
    registry.function("ABMultiValueAddValueAndLabel", multi_value_add_value_and_label as usize);
    registry.function("ABMultiValueGetCount", multi_value_get_count as usize);
    registry.function("ABMultiValueCopyValueAtIndex", multi_value_copy_value_at_index as usize);
    for (name, value) in [
        ("kABPersonFirstNameProperty", FIRST_NAME_PROPERTY),
        ("kABPersonLastNameProperty", LAST_NAME_PROPERTY),
        ("kABPersonPhoneProperty", PHONE_PROPERTY),
        ("kABPersonEmailProperty", EMAIL_PROPERTY),
    ] {
        registry.data(name, leak(value));
    }
    registry.data("kABWorkLabel", leak(string::make("_$!<Work>!$_")));
    super::contact_access::register(registry);
}

/// Checks whether `record` is an instance of `class`.
///
/// `ABPerson` stores `{ isa, HashMap<ABPropertyID, id> }` and `ABMultiValue`
/// stores `{ isa, Vec<(value, label)> }`. Objects are never freed here, so
/// the boxed maps and lists remain valid for the run.
pub(super) fn is_of(record: Id, class: &OnceLock<Class>) -> bool {
    record != 0
        && class
            .get()
            .is_some_and(|&expected| runtime::lock().class_of(record) == expected)
}

pub(super) fn person_values(record: Id) -> Option<&'static HashMap<i32, Id>> {
    if !is_of(record, &PERSON_CLASS) {
        return None;
    }
    let map = unsafe { *((record + PAYLOAD_OFFSET) as *const *const HashMap<i32, Id>) };
    (!map.is_null()).then(|| unsafe { &*map })
}

pub(super) fn person_values_mut(record: Id) -> Option<&'static mut HashMap<i32, Id>> {
    if !is_of(record, &PERSON_CLASS) {
        return None;
    }
    let map = unsafe { *((record + PAYLOAD_OFFSET) as *mut *mut HashMap<i32, Id>) };
    (!map.is_null()).then(|| unsafe { &mut *map })
}

pub(super) fn multi_values(record: Id) -> Option<&'static Vec<(Id, Id)>> {
    if !is_of(record, &MULTI_VALUE_CLASS) {
        return None;
    }
    let list = unsafe { *((record + PAYLOAD_OFFSET) as *const *const Vec<(Id, Id)>) };
    (!list.is_null()).then(|| unsafe { &*list })
}

pub(super) fn multi_values_mut(record: Id) -> Option<&'static mut Vec<(Id, Id)>> {
    if !is_of(record, &MULTI_VALUE_CLASS) {
        return None;
    }
    let list = unsafe { *((record + PAYLOAD_OFFSET) as *mut *mut Vec<(Id, Id)>) };
    (!list.is_null()).then(|| unsafe { &mut *list })
}

pub(super) extern "C" fn address_book_create() -> Id {
    let Some(&class) = BOOK_CLASS.get() else { return 0 };
    runtime::alloc_instance(class)
}

/// There is no contacts store: every book is empty (+1, as Apple's copy).
extern "C" fn address_book_copy_all_people(book: Id) -> Id {
    if book == 0 {
        return 0;
    }
    collections::array_from(&[])
}

pub(super) extern "C" fn person_create() -> Id {
    let Some(&class) = PERSON_CLASS.get() else { return 0 };
    let record = runtime::alloc_instance(class);
    unsafe { *((record + PAYLOAD_OFFSET) as *mut *mut HashMap<i32, Id>) = Box::into_raw(Box::new(HashMap::new())) };
    record
}

/// Reports first-name sort ordering for contacts.
extern "C" fn person_get_sort_ordering() -> i32 {
    SORT_BY_FIRST_NAME
}

/// ABRecordCopyValue: the stored value (+1), or NULL when the record has none.
extern "C" fn record_copy_value(record: Id, property: i32) -> Id {
    person_values(record)
        .and_then(|values| values.get(&property).copied())
        .map_or(0, counted::retain)
}

/// ABRecordSetValue: stores the value (+1) for the property, replacing (and
/// letting go of) an older one. False for anything that isn't a person record.
extern "C" fn record_set_value(record: Id, property: i32, value: Id) -> bool {
    let Some(values) = person_values_mut(record) else {
        return false;
    };
    let old = values.get(&property).copied().unwrap_or(0);
    counted::replace(old, value);
    values.insert(property, value);
    true
}

pub(super) extern "C" fn multi_value_create_mutable(_kind: i32) -> Id {
    let Some(&class) = MULTI_VALUE_CLASS.get() else {
        return 0;
    };
    let multi = runtime::alloc_instance(class);
    unsafe { *((multi + PAYLOAD_OFFSET) as *mut *mut Vec<(Id, Id)>) = Box::into_raw(Box::new(Vec::new())) };
    multi
}

/// ABMultiValueAddValueAndLabel: appends the pair (retaining both) and writes
/// the new identifier (its index) when the caller wants it.
extern "C" fn multi_value_add_value_and_label(multi: Id, value: Id, label: Id, identifier: *mut i32) -> bool {
    let Some(values) = multi_values_mut(multi) else {
        return false;
    };
    counted::keep(value);
    counted::keep(label);
    values.push((value, label));
    if !identifier.is_null() {
        unsafe { *identifier = (values.len() - 1) as i32 };
    }
    true
}

extern "C" fn multi_value_get_count(multi: Id) -> isize {
    multi_values(multi).map_or(0, |values| values.len() as isize)
}

/// ABMultiValueCopyValueAtIndex: the value (+1), or NULL past the end.
extern "C" fn multi_value_copy_value_at_index(multi: Id, index: isize) -> Id {
    if index < 0 {
        return 0;
    }
    multi_values(multi)
        .and_then(|values| values.get(index as usize))
        .map_or(0, |&(value, _)| counted::retain(value))
}

pub(super) fn property_text(record: Id, property: i32) -> String {
    person_values(record)
        .and_then(|values| values.get(&property).copied())
        .map(string::get)
        .unwrap_or_default()
}

/// Names sort the way Contacts sorted them on iPhone: case-insensitively,
/// first then last name (or last then first for kABPersonSortByLastName).
fn compare_text(first: &str, second: &str) -> isize {
    match first.to_lowercase().cmp(&second.to_lowercase()) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

extern "C" fn person_compare_people_by_name(first: Id, second: Id, ordering: i32) -> isize {
    let order = if ordering == SORT_BY_LAST_NAME {
        [LAST_NAME_PROPERTY, FIRST_NAME_PROPERTY]
    } else {
        [FIRST_NAME_PROPERTY, LAST_NAME_PROPERTY]
    };
    for property in order {
        let result = compare_text(&property_text(first, property), &property_text(second, property));
        if result != 0 {
            return result;
        }
    }
    0
}
