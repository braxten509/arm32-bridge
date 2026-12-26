//! The rest of AddressBook: asking for access, groups and sources, and changing records and lists of values.
//!
//! Used by `super::contacts`, which holds the records. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, described}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, access, books (there are no contacts, groups, or sources), records,
//! and lists of values.

use super::contacts::{
    self, multi_values, multi_values_mut, person_values, person_values_mut, FIRST_NAME_PROPERTY, LAST_NAME_PROPERTY,
};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{tell_block_elsewhere, Told};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// `kABAuthorizationStatusDenied`.
const DENIED: isize = 2;
const ERROR_DOMAIN: &str = "ABAddressBookErrorDomain";
/// `kABOperationNotPermittedByUserError`.
const NOT_PERMITTED: isize = 1;
const NOT_PERMITTED_TEXT: &str = "The user has not allowed access to contacts.";
/// `kABRecordInvalidID` and `kABPropertyInvalidID`.
const NO_NUMBER: i32 = -1;
/// `kABMultiStringPropertyType`.
const MANY_TEXTS: u32 = 0x101;
/// The numbers of the properties, from Apple's `ABPerson.h`.
const PROPERTIES: [(&str, i32); 24] = [
    ("kABPersonKindProperty", 2),
    ("kABPersonAddressProperty", 5),
    ("kABPersonMiddleNameProperty", 6),
    ("kABPersonFirstNamePhoneticProperty", 7),
    ("kABPersonLastNamePhoneticProperty", 8),
    ("kABPersonMiddleNamePhoneticProperty", 9),
    ("kABPersonOrganizationProperty", 10),
    ("kABPersonDepartmentProperty", 11),
    ("kABPersonDateProperty", 12),
    ("kABPersonInstantMessageProperty", 13),
    ("kABPersonNoteProperty", 14),
    ("kABPersonCreationDateProperty", 15),
    ("kABPersonModificationDateProperty", 16),
    ("kABPersonBirthdayProperty", 17),
    ("kABPersonJobTitleProperty", 18),
    ("kABPersonNicknameProperty", 19),
    ("kABPersonPrefixProperty", 20),
    ("kABPersonSuffixProperty", 21),
    ("kABPersonURLProperty", 22),
    ("kABPersonRelatedNamesProperty", 23),
    ("kABPersonAlternateBirthdayProperty", 24),
    ("kABPersonSocialProfileProperty", 46),
    ("kABSourceNameProperty", 2),
    ("kABSourceTypeProperty", 0),
];

/// Registers the functions and numbers.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("ABAddressBookGetAuthorizationStatus", access_status as usize),
        ("ABAddressBookRequestAccessWithCompletion", ask_access as usize),
        ("ABAddressBookCreateWithOptions", create_with_options as usize),
        ("ABAddressBookSave", refuse_change as usize),
        ("ABAddressBookHasUnsavedChanges", answer_no as usize),
        ("ABAddressBookRevert", ignore as usize),
        ("ABAddressBookRegisterExternalChangeCallback", ignore as usize),
        ("ABAddressBookUnregisterExternalChangeCallback", ignore as usize),
        ("ABAddressBookAddRecord", refuse_record as usize),
        ("ABAddressBookRemoveRecord", refuse_record as usize),
        ("ABAddressBookGetPersonCount", answer_none as usize),
        ("ABAddressBookGetGroupCount", answer_none as usize),
        ("ABAddressBookGetPersonWithRecordID", answer_none as usize),
        ("ABAddressBookGetGroupWithRecordID", answer_none as usize),
        ("ABAddressBookGetSourceWithRecordID", answer_none as usize),
        ("ABAddressBookCopyDefaultSource", answer_none as usize),
        ("ABAddressBookCopyLocalizedLabel", shown_label as usize),
        ("ABAddressBookCopyArrayOfAllGroups", copy_empty as usize),
        ("ABAddressBookCopyArrayOfAllSources", copy_empty as usize),
        ("ABAddressBookCopyArrayOfAllGroupsInSource", copy_empty as usize),
        ("ABAddressBookCopyArrayOfAllPeopleInSource", copy_empty as usize),
        (
            "ABAddressBookCopyArrayOfAllPeopleInSourceWithSortOrdering",
            copy_empty as usize,
        ),
        ("ABAddressBookCopyPeopleWithName", copy_empty as usize),
        ("ABPersonCopyArrayOfAllLinkedPeople", copy_empty as usize),
        ("ABGroupCopyArrayOfAllMembers", copy_empty as usize),
        ("ABGroupCopyArrayOfAllMembersWithSortOrdering", copy_empty as usize),
        ("ABGroupAddMember", refuse_record as usize),
        ("ABGroupRemoveMember", refuse_record as usize),
        ("ABGroupCreate", answer_none as usize),
        ("ABGroupCreateInSource", answer_none as usize),
        ("ABGroupCopySource", answer_none as usize),
        ("ABPersonCreateInSource", create_in_source as usize),
        ("ABPersonCopySource", answer_none as usize),
        ("ABPersonHasImageData", answer_no as usize),
        ("ABPersonCopyImageData", answer_none as usize),
        ("ABPersonCopyImageDataWithFormat", answer_none as usize),
        ("ABPersonSetImageData", refuse_record as usize),
        ("ABPersonRemoveImageData", refuse_record as usize),
        ("ABPersonGetCompositeNameFormat", answer_none as usize),
        ("ABPersonGetCompositeNameFormatForRecord", answer_none as usize),
        ("ABRecordGetRecordID", record_number as usize),
        ("ABRecordGetRecordType", answer_none as usize),
        ("ABRecordRemoveValue", remove_value as usize),
        ("ABRecordCopyCompositeName", whole_name as usize),
        ("ABMultiValueCreateMutableCopy", copy_values as usize),
        ("ABMultiValueGetPropertyType", values_kind as usize),
        ("ABMultiValueCopyLabelAtIndex", copy_label as usize),
        ("ABMultiValueCopyArrayOfAllValues", copy_all_values as usize),
        ("ABMultiValueGetIdentifierAtIndex", number_at as usize),
        ("ABMultiValueGetIndexForIdentifier", place_of_number as usize),
        ("ABMultiValueGetFirstIndexOfValue", place_of_value as usize),
        ("ABMultiValueInsertValueAndLabelAtIndex", insert_value as usize),
        ("ABMultiValueRemoveValueAndLabelAtIndex", remove_at as usize),
        ("ABMultiValueReplaceValueAtIndex", replace_value as usize),
        ("ABMultiValueReplaceLabelAtIndex", replace_label as usize),
    ] {
        registry.function(name, function);
    }
    for (name, number) in PROPERTIES {
        registry.data(name, leak(number));
    }
}

// ----- Access -----

extern "C" fn access_status() -> isize {
    DENIED
}

fn denied() -> Id {
    extras::error(ERROR_DOMAIN, NOT_PERMITTED, NOT_PERMITTED_TEXT)
}

/// Told on another thread.
extern "C" fn ask_access(_book: Id, block: usize) {
    let refusal = Told::Failure(ERROR_DOMAIN, NOT_PERMITTED, NOT_PERMITTED_TEXT);
    tell_block_elsewhere(block, &[Told::Whole(0), refusal]);
}

extern "C" fn create_with_options(_options: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    contacts::address_book_create()
}

// ----- Books -----

fn refuse(error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = denied() };
    }
    false
}

extern "C" fn refuse_change(_book: Id, error: *mut Id) -> bool {
    refuse(error)
}

extern "C" fn refuse_record(_book: Id, _record: Id, error: *mut Id) -> bool {
    refuse(error)
}

extern "C" fn answer_no() -> bool {
    false
}

extern "C" fn answer_none() -> usize {
    0
}

extern "C" fn ignore() {}

extern "C" fn copy_empty() -> Id {
    collections::array_from(&[])
}

/// `_$!<Home>!$_` is shown as "home"; a label of the user's own as it is.
extern "C" fn shown_label(label: Id) -> Id {
    if label == 0 {
        return 0;
    }
    let text = string::get(label);
    let plain = text.strip_prefix("_$!<").and_then(|rest| rest.strip_suffix(">!$_"));
    string::make(&plain.map_or(text.clone(), str::to_lowercase))
}

// ----- Records -----

extern "C" fn create_in_source(_source: Id) -> Id {
    contacts::person_create()
}

/// No record is in a book, so none has a number.
extern "C" fn record_number(_record: Id) -> i32 {
    NO_NUMBER
}

extern "C" fn remove_value(record: Id, property: i32, error: *mut Id) -> bool {
    let Some(values) = person_values_mut(record) else {
        return refuse(error);
    };
    if let Some(old) = values.remove(&property) {
        counted::release(old);
    }
    true
}

extern "C" fn whole_name(record: Id) -> Id {
    if person_values(record).is_none() {
        return 0;
    }
    let names = [FIRST_NAME_PROPERTY, LAST_NAME_PROPERTY].map(|property| contacts::property_text(record, property));
    let name = names.join(" ");
    match name.trim() {
        "" => 0,
        name => string::make(name),
    }
}

// ----- Lists of values -----

fn place_in(list: Id, place: isize) -> Option<usize> {
    let count = multi_values(list)?.len();
    usize::try_from(place).ok().filter(|&place| place < count)
}

extern "C" fn copy_values(list: Id) -> Id {
    let copy = contacts::multi_value_create_mutable(0);
    if let (Some(old), Some(new)) = (multi_values(list), multi_values_mut(copy)) {
        for &(value, label) in old {
            counted::keep(value);
            counted::keep(label);
            new.push((value, label));
        }
    }
    copy
}

extern "C" fn values_kind(_list: Id) -> u32 {
    MANY_TEXTS
}

extern "C" fn copy_label(list: Id, place: isize) -> Id {
    let pair = place_in(list, place).and_then(|place| multi_values(list)?.get(place));
    pair.map_or(0, |&(_, label)| counted::retain(label))
}

extern "C" fn copy_all_values(list: Id) -> Id {
    let values: Vec<Id> = multi_values(list)
        .into_iter()
        .flatten()
        .map(|&(value, _)| value)
        .collect();
    if values.is_empty() {
        return 0;
    }
    collections::array_from(&values)
}

/// A value's number is its place.
extern "C" fn number_at(list: Id, place: isize) -> i32 {
    place_in(list, place).map_or(NO_NUMBER, |place| place as i32)
}

extern "C" fn place_of_number(list: Id, number: i32) -> isize {
    place_in(list, number as isize).map_or(-1, |place| place as isize)
}

extern "C" fn place_of_value(list: Id, value: Id) -> isize {
    let place = multi_values(list).and_then(|values| {
        values
            .iter()
            .position(|&(stored, _)| stored == value || runtime::send(stored, "isEqual:", &[value]) & 0xFF != 0)
    });
    place.map_or(-1, |place| place as isize)
}

extern "C" fn insert_value(list: Id, value: Id, label: Id, place: isize, number: *mut i32) -> bool {
    let Some(values) = multi_values_mut(list) else {
        return false;
    };
    let Some(place) = usize::try_from(place).ok().filter(|&place| place <= values.len()) else {
        return false;
    };
    counted::keep(value);
    counted::keep(label);
    values.insert(place, (value, label));
    if !number.is_null() {
        unsafe { *number = place as i32 };
    }
    true
}

extern "C" fn remove_at(list: Id, place: isize) -> bool {
    let place = place_in(list, place);
    let Some((place, values)) = place.zip(multi_values_mut(list)) else {
        return false;
    };
    let (value, label) = values.remove(place);
    counted::release(value);
    counted::release(label);
    true
}

fn replaced(list: Id, place: isize, new: Id, part: impl FnOnce(&mut (Id, Id)) -> &mut Id) -> bool {
    let place = place_in(list, place);
    let Some(pair) = place.and_then(|place| multi_values_mut(list)?.get_mut(place)) else {
        return false;
    };
    counted::keep(new);
    counted::release(std::mem::replace(part(pair), new));
    true
}

extern "C" fn replace_value(list: Id, value: Id, place: isize) -> bool {
    replaced(list, place, value, |pair| &mut pair.0)
}

extern "C" fn replace_label(list: Id, label: Id, place: isize) -> bool {
    replaced(list, place, label, |pair| &mut pair.1)
}
