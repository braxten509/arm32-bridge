//! AddressBook C bindings for 32-bit iPhone games.
//!
//! Used by `apple::register` and `apple::contacts_tests`. Forwards AddressBook record and
//! multi-value calls to the 64-bit host stand-ins (the book itself is empty, while records and
//! multi-values store real values) and exports `ABPropertyID` data constants.
//!
//! Uses `super::{host_data, host_functions, register_all}`, `super::super::{alloc_permanent,
//! data}`, and `arm32_bridge::engine::runtime::mem`.
//!
//! Main parts, in order: property constant names, public `register`, and internal `property_id`.

use arm32_bridge::engine::runtime::mem;

use super::{host_functions, register_all, Bool, Long, Obj, Ptr, I32};

const PROPERTY_CONSTANTS: &[&str] = &[
    "kABPersonFirstNameProperty",
    "kABPersonLastNameProperty",
    "kABPersonEmailProperty",
    "kABPersonPhoneProperty",
];

/// Registers every 32-bit AddressBook C function and property constant.
pub fn register() {
    // ABPersonComparePeopleByName is a function; a game that takes its
    // address (a data bind) gets this stand-in's address from the loader.
    register_all(host_functions! {
        "ABAddressBookCreate" => fn() -> Obj;
        "ABAddressBookCopyArrayOfAllPeople" => fn(book: Obj) -> Obj;
        "ABPersonCreate" => fn() -> Obj;
        "ABPersonGetSortOrdering" => fn() -> I32;
        "ABPersonComparePeopleByName" => fn(first: Obj, second: Obj, ordering: I32) -> Long;
        "ABRecordCopyValue" => fn(record: Obj, property: I32) -> Obj;
        "ABRecordSetValue" => fn(record: Obj, property: I32, value: Obj) -> Bool;
        "ABMultiValueCreateMutable" => fn(kind: I32) -> Obj;
        "ABMultiValueAddValueAndLabel" => fn(multi: Obj, value: Obj, label: Obj, identifier: Ptr) -> Bool;
        "ABMultiValueGetCount" => fn(multi: Obj) -> Long;
        "ABMultiValueCopyValueAtIndex" => fn(multi: Obj, index: Long) -> Obj;
    });
    // ABPropertyID constants are 4-byte int variables, as on Apple.
    for name in PROPERTY_CONSTANTS {
        super::super::data(name, move || {
            let variable = super::super::alloc_permanent(4, 4);
            mem().write_u32(variable, property_id(name));
            variable
        });
    }
}

/// Reads the host's 32-bit `ABPropertyID` variable `name`.
fn property_id(name: &str) -> u32 {
    super::host_data(name).map_or(0, |address| unsafe { *(address as *const i32) as u32 })
}
