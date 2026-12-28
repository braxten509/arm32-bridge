//! `CNContactStore` over the phone's contacts.
//!
//! Used by `super::store`, where there is a phone; these answers take the place of the closed store's.
//! Uses `super::phone`, `super::fetched`, `super::saving` and `super::predicates`. Android has one place
//! for contacts to this game, told as a local container, and no "me" card.
//!
//! Main parts, in order: `register`, access, fetching, groups and containers, and history.

use super::fetched::{self, FETCHED, FETCHED_MUTABLE};
use super::phone::{self, Person};
use super::predicates::{self, parts};
use super::store::give_error;
use super::{autoreleased_text, contact, keep_text, saving};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `CNErrorCodeRecordDoesNotExist`.
const NO_RECORD: isize = 200;
const NOT_ALLOWED: isize = 100;
/// The identifier of the one container.
const CONTAINER: &str = "local";
/// `CNContainerTypeLocal`.
const LOCAL: usize = 1;

pub(super) fn register() {
    let store = runtime::class_named("CNContactStore");
    class_methods(store, &[("authorizationStatusForEntityType:", status as usize)]);
    methods(
        store,
        &[
            ("defaultContainerIdentifier", default_container as usize),
            ("requestAccessForEntityType:completionHandler:", ask as usize),
            ("unifiedContactsMatchingPredicate:keysToFetch:error:", fetch as usize),
            ("unifiedContactWithIdentifier:keysToFetch:error:", one as usize),
            ("unifiedMeContactWithKeysToFetch:error:", fetch_me as usize),
            ("groupsMatchingPredicate:error:", groups as usize),
            ("containersMatchingPredicate:error:", containers as usize),
            (
                "enumerateContactsWithFetchRequest:error:usingBlock:",
                enumerate as usize,
            ),
            ("enumeratorForContactFetchRequest:error:", contact_walk as usize),
            ("enumeratorForChangeHistoryFetchRequest:error:", history_walk as usize),
            ("executeSaveRequest:error:", execute as usize),
        ],
    );
}

// ----- Access -----

extern "C" fn status(_this: Class, _: Sel, _entity: isize) -> isize {
    phone::status()
}

/// Whether contacts may be read; else the error says why.
fn open(error: *mut Id) -> bool {
    let open = phone::allowed();
    if !open {
        give_error(error, NOT_ALLOWED, "The player has not allowed access to contacts.");
    }
    open
}

/// `void (^)(BOOL granted, NSError *error)`, off the main thread.
extern "C" fn ask(_this: Id, _: Sel, _entity: isize, completion: usize) {
    let block = DoneBlock::new(completion, &[]);
    let tell = move |granted: bool| {
        let Some(block) = block else {
            return;
        };
        done_blocks::run(0, move || {
            let mut error = 0;
            give_error(
                &mut error,
                NOT_ALLOWED,
                "The player has not allowed access to contacts.",
            );
            block.give(&[usize::from(granted), if granted { 0 } else { error }]);
        });
    };
    match phone::status() {
        phone::NOT_DETERMINED => phone::ask(tell),
        status => tell(status == phone::AUTHORIZED),
    }
}

// ----- Fetching -----

/// Those who pass the predicate, as contacts of `class` holding the keys of `mask`, in the order asked.
/// Each is owned by the pool.
fn matching(predicate: Id, class: &str, mask: u64, order: usize) -> Vec<Id> {
    let (kind, argument) = parts(predicate);
    let group = if kind == predicates::GROUP && argument != 0 {
        string::get(argument)
    } else {
        String::new()
    };
    let in_group = |person: &Person| person.rows_of("group_membership").any(|row| row.data[0] == group);
    let mut found = Vec::new();
    for person in phone::everyone().iter() {
        if kind == predicates::GROUP && !in_group(person) {
            continue;
        }
        let made = counted::autorelease(fetched::contact(person, class, mask));
        let passes = predicate == 0
            || kind == predicates::GROUP
            || runtime::send(predicate, "evaluateWithObject:", &[made]) & 0xFF != 0;
        if passes {
            found.push(made);
        }
    }
    // 1 is the player's own choice of order, which is by family name.
    if order != 0 {
        let by = if order == 2 { 2 } else { 3 };
        found.sort_by_cached_key(|&made| contact::sort_text(made, by));
    }
    found.iter().for_each(|&made| fetched::restrict(made, mask));
    found
}

fn list(items: &[Id]) -> Id {
    counted::autorelease(collections::array_from(items))
}

extern "C" fn fetch(_this: Id, _: Sel, predicate: Id, keys: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    let found = match predicate {
        0 => Vec::new(),
        predicate => matching(predicate, FETCHED, fetched::mask_of(keys), 0),
    };
    list(&found)
}

extern "C" fn one(_this: Id, _: Sel, identifier: Id, keys: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    let wanted = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    let everyone = phone::everyone();
    let Some(person) = everyone.iter().find(|person| person.key == wanted) else {
        give_error(error, NO_RECORD, "The contact does not exist.");
        return 0;
    };
    let mask = fetched::mask_of(keys);
    let made = counted::autorelease(fetched::contact(person, FETCHED, mask));
    fetched::restrict(made, mask);
    made
}

extern "C" fn fetch_me(_this: Id, _: Sel, _keys: Id, error: *mut Id) -> Id {
    if open(error) {
        give_error(error, NO_RECORD, "This phone has no contact of the player's own.");
    }
    0
}

/// The contacts a `CNContactFetchRequest` asks for.
fn requested(request: Id) -> Vec<Id> {
    let of = |key: &'static str| property_get(request, key).unwrap_or(0);
    let class = if of("mutableObjects") != 0 {
        FETCHED_MUTABLE
    } else {
        FETCHED
    };
    let mask = fetched::mask_of(of("keysToFetch") as Id);
    matching(of("predicate") as Id, class, mask, of("sortOrder") as usize)
}

/// `void (^)(CNContact *contact, BOOL *stop)`.
extern "C" fn enumerate(_this: Id, _: Sel, request: Id, error: *mut Id, block: usize) -> bool {
    if !open(error) {
        return false;
    }
    if block == 0 {
        return true;
    }
    let invoke: extern "C" fn(usize, Id, *mut u8) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = 0u8;
    for made in requested(request) {
        invoke(block, made, &mut stop);
        if stop != 0 {
            break;
        }
    }
    true
}

/// A `CNFetchResult` whose value walks over `items`.
fn walk(items: Vec<Id>) -> Id {
    let result = runtime::alloc_instance(runtime::class_named("CNFetchResult"));
    property_set_object(result, "value", collections::enumerator(items));
    let token = data::make(b"contacts");
    property_set_object(result, "currentHistoryToken", token);
    counted::release(token);
    counted::autorelease(result)
}

extern "C" fn contact_walk(_this: Id, _: Sel, request: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    walk(requested(request))
}

// ----- Groups and containers -----

fn group(number: &str, name: &str) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("CNMutableGroup"));
    keep_text(made, "identifier", number);
    keep_text(made, "name", name);
    counted::autorelease(made)
}

/// The identifiers a predicate asks for, when it asks by identifier.
fn asked(predicate: Id) -> Option<Vec<String>> {
    let (kind, argument) = parts(predicate);
    (kind == predicates::IDENTIFIERS && argument != 0).then(|| {
        collections::array_items(argument)
            .into_iter()
            .map(string::get)
            .collect()
    })
}

fn every_group(predicate: Id) -> Vec<Id> {
    let (kind, argument) = parts(predicate);
    let wanted = asked(predicate);
    phone::groups()
        .into_iter()
        .filter(|(number, _)| match kind {
            0 => true,
            predicates::CONTAINER => argument != 0 && string::get(argument) == CONTAINER,
            _ => wanted.as_ref().is_some_and(|wanted| wanted.contains(number)),
        })
        .map(|(number, name)| group(&number, &name))
        .collect()
}

extern "C" fn groups(_this: Id, _: Sel, predicate: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    list(&every_group(predicate))
}

extern "C" fn default_container(_this: Id, _: Sel) -> Id {
    if phone::allowed() {
        autoreleased_text(CONTAINER)
    } else {
        0
    }
}

extern "C" fn containers(_this: Id, _: Sel, predicate: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    if asked(predicate).is_some_and(|wanted| !wanted.iter().any(|name| name == CONTAINER)) {
        return list(&[]);
    }
    let made = runtime::alloc_instance(runtime::class_named("CNContainer"));
    keep_text(made, "identifier", CONTAINER);
    crate::apple::shared::properties::property_set(made, "type", LOCAL as u64);
    list(&[counted::autorelease(made)])
}

// ----- History and saving -----

/// Android keeps no history a game could read, so every token is out of date: as an iPhone then does,
/// the game is told to drop everything and gets everyone as added.
extern "C" fn history_walk(_this: Id, _: Sel, request: Id, error: *mut Id) -> Id {
    if !open(error) {
        return 0;
    }
    let of = |key: &'static str| property_get(request, key).unwrap_or(0);
    let event = |class: &str| counted::autorelease(runtime::alloc_instance(runtime::class_named(class)));
    let mut events = vec![event("CNChangeHistoryDropEverythingEvent")];
    let class = if of("mutableObjects") != 0 {
        FETCHED_MUTABLE
    } else {
        FETCHED
    };
    let mask = fetched::mask_of(of("additionalContactKeyDescriptors") as Id);
    for made in matching(0, class, mask, 0) {
        let added = event("CNChangeHistoryAddContactEvent");
        property_set_object(added, "contact", made);
        keep_text(added, "containerIdentifier", CONTAINER);
        events.push(added);
    }
    if of("includeGroupChanges") != 0 {
        for group in every_group(0) {
            let added = event("CNChangeHistoryAddGroupEvent");
            property_set_object(added, "group", group);
            keep_text(added, "containerIdentifier", CONTAINER);
            events.push(added);
        }
    }
    walk(events)
}

extern "C" fn execute(_this: Id, _: Sel, request: Id, error: *mut Id) -> bool {
    saving::execute(request, error)
}
