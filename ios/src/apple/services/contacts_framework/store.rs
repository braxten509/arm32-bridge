//! The contact store's classes, its requests and records, and its answers without a phone.
//!
//! Used by `super::register` and the vCard reader. Uses `crate::apple::shared`, `screens::controls`,
//! `services::extras` and `predicates`. Without a phone the store refuses every request; with one,
//! `phone_store` answers instead.
//!
//! Main parts, in order: the classes' tables, `register`, the store's answers, and the save request.

use super::predicates::{container_predicate, identifier_predicate, record_predicate};
use super::{name_it, text_of};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const ERROR_DOMAIN: &str = "CNErrorDomain";
/// `CNErrorCodeAuthorizationDenied`.
const DENIED_CODE: isize = 100;
/// `CNErrorCodeVCardMalformed`.
pub(super) const PARSE_ERROR: isize = 700;
/// `CNAuthorizationStatusDenied`.
const DENIED: isize = 2;
const DENIED_TEXT: &str = "The player has not allowed access to contacts.";

const RECORDS: &[Described] = &[
    Described {
        name: "CNContactStore",
        of_class: &[("authorizationStatusForEntityType:", Answer::Whole(DENIED))],
        of_object: &[
            ("defaultContainerIdentifier", Answer::Nothing),
            ("currentHistoryToken", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CNFetchRequest",
        ..BARE
    },
    Described {
        name: "CNContactFetchRequest",
        parent: "CNFetchRequest",
        properties: &[
            ("keysToFetch", Kind::Copied),
            ("predicate", Kind::Copied),
            ("mutableObjects", Kind::Flag(false)),
            ("unifyResults", Kind::Flag(true)),
            ("sortOrder", Kind::Whole(0)),
        ],
        of_object: &[("initWithKeysToFetch:", Answer::Fill(&["keysToFetch"]))],
        ..BARE
    },
    Described {
        name: "CNChangeHistoryFetchRequest",
        parent: "CNFetchRequest",
        properties: &[
            ("startingToken", Kind::Copied),
            ("additionalContactKeyDescriptors", Kind::Copied),
            ("shouldUnifyResults", Kind::Flag(true)),
            ("mutableObjects", Kind::Flag(false)),
            ("includeGroupChanges", Kind::Flag(false)),
            ("transactionAuthor", Kind::Copied),
            ("excludedTransactionAuthors", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "CNFetchResult",
        properties: &[("value", Kind::Strong), ("currentHistoryToken", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "CNGroup",
        properties: &[("identifier", Kind::Copied), ("name", Kind::Text(""))],
        ..BARE
    },
    Described {
        name: "CNMutableGroup",
        parent: "CNGroup",
        ..BARE
    },
    Described {
        name: "CNContainer",
        properties: &[
            ("identifier", Kind::Copied),
            ("name", Kind::Text("")),
            ("type", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CNContactProperty",
        properties: &[
            ("contact", Kind::Strong),
            ("key", Kind::Copied),
            ("value", Kind::Strong),
            ("identifier", Kind::Copied),
            ("label", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "CNSaveRequest",
        properties: &[
            ("transactionAuthor", Kind::Copied),
            ("shouldRefetchContacts", Kind::Flag(true)),
        ],
        ..BARE
    },
];

const EVENT: Described = Described {
    parent: "CNChangeHistoryEvent",
    ..BARE
};

/// The history events a fetch could answer with; none arrive while the store is closed.
const EVENTS: &[Described] = &[
    Described {
        name: "CNChangeHistoryEvent",
        ..BARE
    },
    Described {
        name: "CNChangeHistoryDropEverythingEvent",
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryAddContactEvent",
        properties: &[("contact", Kind::Strong), ("containerIdentifier", Kind::Copied)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryUpdateContactEvent",
        properties: &[("contact", Kind::Strong)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryDeleteContactEvent",
        properties: &[("contactIdentifier", Kind::Copied)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryAddGroupEvent",
        properties: &[("group", Kind::Strong), ("containerIdentifier", Kind::Copied)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryUpdateGroupEvent",
        properties: &[("group", Kind::Strong)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryDeleteGroupEvent",
        properties: &[("groupIdentifier", Kind::Copied)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryAddMemberToGroupEvent",
        properties: &[("member", Kind::Strong), ("group", Kind::Strong)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryRemoveMemberFromGroupEvent",
        properties: &[("member", Kind::Strong), ("group", Kind::Strong)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryAddSubgroupToGroupEvent",
        properties: &[("subgroup", Kind::Strong), ("group", Kind::Strong)],
        ..EVENT
    },
    Described {
        name: "CNChangeHistoryRemoveSubgroupFromGroupEvent",
        properties: &[("subgroup", Kind::Strong), ("group", Kind::Strong)],
        ..EVENT
    },
];

pub(super) fn register(_registry: &mut Registry) {
    let operations = [
        ("updateContact:", one as usize),
        ("deleteContact:", one as usize),
        ("updateGroup:", one as usize),
        ("deleteGroup:", one as usize),
    ];
    let paired = [
        ("addContact:toContainerWithIdentifier:", two as usize),
        ("addGroup:toContainerWithIdentifier:", two as usize),
        ("addMember:toGroup:", two as usize),
        ("removeMember:fromGroup:", two as usize),
        ("addSubgroup:toGroup:", two as usize),
        ("removeSubgroup:fromGroup:", two as usize),
    ];
    describe(RECORDS);
    describe(EVENTS);
    let store = runtime::class_named("CNContactStore");
    methods(
        store,
        &[
            ("requestAccessForEntityType:completionHandler:", ask as usize),
            ("unifiedContactsMatchingPredicate:keysToFetch:error:", fetch as usize),
            ("unifiedContactWithIdentifier:keysToFetch:error:", fetch as usize),
            ("unifiedMeContactWithKeysToFetch:error:", fetch_me as usize),
            ("groupsMatchingPredicate:error:", matching as usize),
            ("containersMatchingPredicate:error:", matching as usize),
            (
                "enumerateContactsWithFetchRequest:error:usingBlock:",
                enumerate as usize,
            ),
            ("enumeratorForContactFetchRequest:error:", matching as usize),
            ("enumeratorForChangeHistoryFetchRequest:error:", matching as usize),
            ("executeSaveRequest:error:", execute as usize),
        ],
    );
    methods(runtime::class_named("CNSaveRequest"), &operations);
    methods(runtime::class_named("CNSaveRequest"), &paired);
    methods(runtime::class_named("CNMutableGroup"), &[("init", new_group as usize)]);
    methods(runtime::class_named("CNContainer"), &[("init", new_container as usize)]);
    class_methods(
        runtime::class_named("CNGroup"),
        &[
            ("predicateForGroupsWithIdentifiers:", with_identifiers as usize),
            ("predicateForGroupsInContainerWithIdentifier:", with_container as usize),
            ("predicateForSubgroupsInGroupWithIdentifier:", with_record as usize),
        ],
    );
    class_methods(
        runtime::class_named("CNContainer"),
        &[
            ("predicateForContainersWithIdentifiers:", with_identifiers as usize),
            ("predicateForContainerOfContactWithIdentifier:", with_record as usize),
            ("predicateForContainerOfGroupWithIdentifier:", with_record as usize),
        ],
    );
    if super::phone::has_phone() {
        super::phone_store::register();
    }
}

/// Puts a Contacts error where the caller asked for one.
pub(super) fn give_error(error: *mut Id, code: isize, why: &str) {
    if !error.is_null() {
        unsafe { *error = counted::autorelease(extras::error(ERROR_DOMAIN, code, why)) };
    }
}

/// `void (^)(BOOL granted, NSError *error)`.
extern "C" fn ask(_this: Id, _: Sel, _entity: isize, completion: usize) {
    let error = extras::error(ERROR_DOMAIN, DENIED_CODE, DENIED_TEXT);
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}

extern "C" fn fetch(_this: Id, _: Sel, _what: Id, _keys: Id, error: *mut Id) -> Id {
    give_error(error, DENIED_CODE, DENIED_TEXT);
    0
}

extern "C" fn fetch_me(_this: Id, _: Sel, _keys: Id, error: *mut Id) -> Id {
    give_error(error, DENIED_CODE, DENIED_TEXT);
    0
}

extern "C" fn matching(_this: Id, _: Sel, _what: Id, error: *mut Id) -> Id {
    give_error(error, DENIED_CODE, DENIED_TEXT);
    0
}

extern "C" fn enumerate(_this: Id, _: Sel, _request: Id, error: *mut Id, _block: usize) -> bool {
    give_error(error, DENIED_CODE, DENIED_TEXT);
    false
}

extern "C" fn execute(_this: Id, _: Sel, _request: Id, error: *mut Id) -> bool {
    give_error(error, DENIED_CODE, DENIED_TEXT);
    false
}

/// Adds to the request's list the operation's name, its record and the group or container named with it.
fn remember(request: Id, selector: Sel, record: Id, other: Id) {
    let name = runtime::lock().sel_name(selector).to_string();
    let kept = property_get(request, "operations").unwrap_or(0) as Id;
    let mut list = match kept {
        0 => Vec::new(),
        kept => collections::array_items(kept),
    };
    let operation = string::make(&name);
    // An array holds no nil.
    let other = match other {
        0 => runtime::send(runtime::class_named("NSNull"), "null", &[]),
        other => other,
    };
    list.extend([operation, record, other]);
    let list = collections::array_from(&list);
    property_set_object(request, "operations", list);
    counted::release(list);
    counted::release(operation);
}

extern "C" fn one(this: Id, selector: Sel, record: Id) {
    remember(this, selector, record, 0);
}

extern "C" fn two(this: Id, selector: Sel, record: Id, other: Id) {
    remember(this, selector, record, other);
}

/// A new group or container, with an identifier of its own.
fn new_record(this: Id, kind: &str) -> Id {
    if text_of(this, "identifier").is_empty() {
        name_it(this, kind);
    }
    this
}

extern "C" fn new_group(this: Id, _: Sel) -> Id {
    new_record(this, ":ABGroup")
}

extern "C" fn new_container(this: Id, _: Sel) -> Id {
    new_record(this, ":ABAccount")
}

extern "C" fn with_container(_this: Class, _: Sel, identifier: Id) -> Id {
    container_predicate(identifier)
}

extern "C" fn with_identifiers(_this: Class, _: Sel, identifiers: Id) -> Id {
    identifier_predicate(identifiers)
}

extern "C" fn with_record(_this: Class, _: Sel, identifier: Id) -> Id {
    record_predicate(identifier)
}
