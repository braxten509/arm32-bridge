//! The predicates of contacts, groups and containers, and the block that orders contacts by name.
//!
//! Used by `super::register` and `super::contact`. Uses `super`'s helpers, the block layout of
//! `apple_system::mach` and the loader. A predicate works on any array of contacts the game holds.
//!
//! Main parts, in order: `register`, the class methods, matching, and the comparator.

use std::sync::OnceLock;

use super::contact::{any_value, sort_text};
use super::text_of;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, lookup};

/// What a predicate compares; `OTHER` ones describe records only the store holds.
const NAME: u64 = 1;
const EMAIL: u64 = 2;
const PHONE: u64 = 3;
const IDENTIFIERS: u64 = 4;
const OTHER: u64 = 5;

const BLOCK_IS_GLOBAL: i32 = 1 << 28;

pub(super) fn register() {
    let predicate = define_class("GameBridgeContactPredicate", "NSPredicate", 8);
    methods(predicate, &[("evaluateWithObject:", evaluate as usize)]);
    class_methods(
        runtime::class_named("CNContact"),
        &[
            ("predicateForContactsMatchingName:", by_name as usize),
            ("predicateForContactsMatchingEmailAddress:", by_email as usize),
            ("predicateForContactsMatchingPhoneNumber:", by_phone as usize),
            ("predicateForContactsWithIdentifiers:", by_identifiers as usize),
            ("predicateForContactsInGroupWithIdentifier:", by_record as usize),
            ("predicateForContactsInContainerWithIdentifier:", by_record as usize),
        ],
    );
}

fn predicate(kind: u64, argument: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("GameBridgeContactPredicate"));
    property_set(made, "kind", kind);
    property_set_object(made, "argument", argument);
    counted::autorelease(made)
}

/// A predicate of `kind` for classes declared elsewhere (groups and containers).
pub(super) fn identifier_predicate(identifiers: Id) -> Id {
    predicate(IDENTIFIERS, identifiers)
}

/// A predicate about where the store keeps records, which only the store can answer.
pub(super) fn record_predicate(argument: Id) -> Id {
    predicate(OTHER, argument)
}

extern "C" fn by_name(_this: Class, _: Sel, name: Id) -> Id {
    predicate(NAME, name)
}

extern "C" fn by_email(_this: Class, _: Sel, address: Id) -> Id {
    predicate(EMAIL, address)
}

extern "C" fn by_phone(_this: Class, _: Sel, number: Id) -> Id {
    predicate(PHONE, number)
}

extern "C" fn by_identifiers(_this: Class, _: Sel, identifiers: Id) -> Id {
    predicate(IDENTIFIERS, identifiers)
}

extern "C" fn by_record(_this: Class, _: Sel, identifier: Id) -> Id {
    predicate(OTHER, identifier)
}

/// The digits of a phone number, which is what two numbers are compared by.
fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

extern "C" fn evaluate(this: Id, _: Sel, object: Id) -> bool {
    let argument = property_get(this, "argument").unwrap_or(0) as Id;
    if argument == 0 || object == 0 {
        return false;
    }
    let kind = property_get(this, "kind").unwrap_or(0);
    match kind {
        IDENTIFIERS => {
            let identifier = text_of(object, "identifier");
            collections::array_items(argument)
                .into_iter()
                .any(|wanted| string::get(wanted) == identifier)
        }
        NAME => {
            let names = ["givenName", "middleName", "familyName", "nickname", "organizationName"]
                .map(|key| text_of(object, key).to_lowercase())
                .join(" ");
            let wanted = string::get(argument).to_lowercase();
            // Every word asked for must start a part of the name.
            !wanted.trim().is_empty()
                && wanted
                    .split_whitespace()
                    .all(|word| names.split_whitespace().any(|part| part.starts_with(word)))
        }
        EMAIL => {
            let wanted = string::get(argument);
            any_value(object, "emailAddresses", |address| {
                address != 0 && string::get(address).eq_ignore_ascii_case(&wanted)
            })
        }
        PHONE => {
            let wanted = digits(&text_of(argument, "stringValue"));
            !wanted.is_empty()
                && any_value(object, "phoneNumbers", |number| {
                    digits(&text_of(number, "stringValue")) == wanted
                })
        }
        _ => false,
    }
}

/// The `NSComparisonResult` of two contacts in an order.
fn compare(first: Id, second: Id, order: usize) -> isize {
    match sort_text(first, order).cmp(&sort_text(second, order)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

extern "C" fn compare_given_first(_block: usize, first: Id, second: Id) -> isize {
    compare(first, second, 2)
}

extern "C" fn compare_family_first(_block: usize, first: Id, second: Id) -> isize {
    compare(first, second, 3)
}

fn global_block(invoke: usize) -> usize {
    let isa = lookup("__NSConcreteGlobalBlock").map_or(0, |(address, _)| address);
    let descriptor = leak([0usize, std::mem::size_of::<BlockHeader>(), 0, 0]) as *const [usize; 4];
    leak(BlockHeader {
        isa,
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke,
        descriptor,
    })
}

/// The `NSComparator` of an order: `CNContactSortOrderFamilyName` is 3, given name otherwise.
pub(super) fn comparator_block(order: usize) -> usize {
    static GIVEN: OnceLock<usize> = OnceLock::new();
    static FAMILY: OnceLock<usize> = OnceLock::new();
    if order == 3 {
        *FAMILY.get_or_init(|| global_block(compare_family_first as usize))
    } else {
        *GIVEN.get_or_init(|| global_block(compare_given_first as usize))
    }
}
