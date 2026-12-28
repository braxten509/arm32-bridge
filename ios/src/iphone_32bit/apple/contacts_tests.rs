//! Tests for 32-bit AddressBook C bindings and property constants.
//!
//! Covers `ABAddressBook`, `ABPerson` record properties, `ABMultiValue` ordered entries,
//! `ABPersonComparePeopleByName` sorting, and `kABPerson*` / `kABWorkLabel` data constants.
//!
//! Uses `super::test_support`, `arm32_bridge::engine::runtime::mem`, `arm32_bridge::iphone_32bit`,
//! and `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: the AddressBook round-trip test.

use arm32_bridge::engine::runtime::mem;
use arm32_bridge::iphone_32bit;

use crate::apple::core_data::{collections, string};

use super::test_support::{alloc, call, guest_of, host_of, setup};

#[own_test]
fn address_book_records_and_multivalues_round_trip() {
    setup();
    let word = |name: &str| mem().read_u32(crate::iphone_32bit::data_address(name).unwrap_or_else(|| panic!("{name}")));
    assert_eq!(word("kABPersonFirstNameProperty"), 0);
    assert_eq!(word("kABPersonLastNameProperty"), 1);
    assert_eq!(word("kABPersonEmailProperty"), 4);
    assert_eq!(word("kABPersonPhoneProperty"), 3);
    assert_eq!(string::get(host_of(word("kABWorkLabel"))), "_$!<Work>!$_");

    // An address book with no people in it.
    let book = call("ABAddressBookCreate", [0; 4], &[]).0;
    assert_ne!(book, 0);
    let people = call("ABAddressBookCopyArrayOfAllPeople", [book, 0, 0, 0], &[]).0;
    assert_ne!(people, 0);
    assert_eq!(call("CFArrayGetCount", [people, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("CFArrayGetValueAtIndex", [people, 0, 0, 0], &[]).0, 0);
    // CFArrayGetValueAtIndex hands back the item itself (array objects are NSArray here).
    let list = guest_of(collections::array_from(&[string::make("one")]));
    assert_eq!(
        string::get(host_of(call("CFArrayGetValueAtIndex", [list, 0, 0, 0], &[]).0)),
        "one"
    );
    assert_eq!(
        call("CFArrayGetValueAtIndex", [list, 1, 0, 0], &[]).0,
        0,
        "past the end is NULL"
    );

    // Record values are stored per property, replaced on a second set, and read back +1.
    let person = call("ABPersonCreate", [0; 4], &[]).0;
    assert_ne!(person, 0);
    let (first, last) = (word("kABPersonFirstNameProperty"), word("kABPersonLastNameProperty"));
    let grace = guest_of(string::make("Grace"));
    let hopper = guest_of(string::make("Hopper"));
    assert_eq!(call("ABRecordSetValue", [person, first, grace, 0], &[]).0, 1);
    assert_eq!(call("ABRecordSetValue", [person, last, hopper, 0], &[]).0, 1);
    assert_eq!(call("ABRecordCopyValue", [person, first, 0, 0], &[]).0, grace);
    assert_eq!(
        string::get(host_of(call("ABRecordCopyValue", [person, last, 0, 0], &[]).0)),
        "Hopper"
    );
    assert_eq!(
        call("ABRecordCopyValue", [person, word("kABPersonEmailProperty"), 0, 0], &[]).0,
        0
    );
    let admiral = guest_of(string::make("Admiral"));
    assert_eq!(call("ABRecordSetValue", [person, first, admiral, 0], &[]).0, 1);
    assert_eq!(
        string::get(host_of(call("ABRecordCopyValue", [person, first, 0, 0], &[]).0)),
        "Admiral"
    );
    assert_eq!(
        call("ABPersonGetSortOrdering", [0; 4], &[]).0,
        0,
        "kABPersonSortByFirstName"
    );

    // A multi value keeps its (value, label) pairs in order; identifiers are their indexes.
    let phones = call(
        "ABMultiValueCreateMutable",
        [word("kABPersonPhoneProperty"), 0, 0, 0],
        &[],
    )
    .0;
    assert_ne!(phones, 0);
    let work = guest_of(string::make("_$!<Work>!$_"));
    let home = guest_of(string::make("_$!<Home>!$_"));
    let number1 = guest_of(string::make("+1 555 0100"));
    let number2 = guest_of(string::make("+1 555 0199"));
    let identifier = alloc(4);
    mem().write_u32(identifier, 0xDEAD_BEEF);
    assert_eq!(
        call("ABMultiValueAddValueAndLabel", [phones, number1, work, identifier], &[]).0,
        1
    );
    assert_eq!(mem().read_u32(identifier), 0);
    assert_eq!(
        call("ABMultiValueAddValueAndLabel", [phones, number2, home, 0], &[]).0,
        1
    );
    assert_eq!(call("ABMultiValueGetCount", [phones, 0, 0, 0], &[]).0, 2);
    assert_eq!(call("ABMultiValueCopyValueAtIndex", [phones, 1, 0, 0], &[]).0, number2);
    assert_eq!(
        string::get(host_of(call("ABMultiValueCopyValueAtIndex", [phones, 0, 0, 0], &[]).0)),
        "+1 555 0100"
    );
    assert_eq!(call("ABMultiValueCopyValueAtIndex", [phones, 2, 0, 0], &[]).0, 0);

    // The comparator: first then last name, or last then first with ordering 1.
    let other = call("ABPersonCreate", [0; 4], &[]).0;
    call(
        "ABRecordSetValue",
        [other, first, guest_of(string::make("Ada")), 0],
        &[],
    );
    assert_eq!(
        call("ABPersonComparePeopleByName", [other, person, 0, 0], &[]).0 as i32,
        -1
    );
    assert_eq!(
        call("ABPersonComparePeopleByName", [person, other, 0, 0], &[]).0 as i32,
        1
    );
    assert_eq!(
        call("ABPersonComparePeopleByName", [person, person, 0, 0], &[]).0 as i32,
        0
    );
    assert_eq!(
        call("ABPersonComparePeopleByName", [other, person, 1, 0], &[]).0 as i32,
        -1
    );
    // Taken as data (a pointer bind), the loader resolves the function stand-in.
    assert!(iphone_32bit::provides_function("ABPersonComparePeopleByName"));
}
