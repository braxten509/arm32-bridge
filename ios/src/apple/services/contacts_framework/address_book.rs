//! The older AddressBook framework over the phone's contacts, where there is a phone.
//!
//! Used by `super::register`; its functions take the place of the empty books of `services::contacts`
//! and `services::contact_access`, whose records and lists of values it fills. Uses `super::phone`,
//! `super::fetched` and `super::saving`. AddressBook's groups, instant messages and dated events are not
//! carried over.
//!
//! Main parts, in order: what the book keeps, `register`, access, reading records, changing and saving,
//! news of changes, and the picker.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::phone::{self, Person};
use super::record_values::{contact_from, record_from};
use super::{saving, text_of};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::services::contacts::{self, person_values};
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const ERROR_DOMAIN: &str = "ABAddressBookErrorDomain";
/// `kABOperationNotPermittedByUserError`.
const NOT_PERMITTED: isize = 1;
/// `kABRecordInvalidID`.
const NO_NUMBER: i32 = -1;
/// `kABPersonSortByFirstName`; the other order is by last name.
const BY_FIRST_NAME: i32 = 0;

/// The record of one contact of the phone.
struct Kept {
    record: Id,
    /// Android's number and the lasting key.
    number: String,
    key: String,
    /// The record's values as read, to tell what the game changed.
    values: HashMap<i32, Id>,
}

#[derive(Default)]
struct Book {
    people: Vec<Kept>,
    /// The reading of the phone the records were filled from.
    from: Option<Arc<Vec<Person>>>,
    added: Vec<Id>,
    removed: Vec<Id>,
    /// The game's callbacks for changes: book, function and context.
    watchers: Vec<(Id, usize, usize)>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn book() -> MutexGuard<'static, Option<Book>> {
    BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_book<T>(change: impl FnOnce(&mut Book) -> T) -> T {
    change(book().get_or_insert_with(Book::default))
}

pub(super) fn register(registry: &mut Registry) {
    for (name, value) in [
        ("kABPersonAddressStreetKey", "Street"),
        ("kABPersonAddressCityKey", "City"),
        ("kABPersonAddressStateKey", "State"),
        ("kABPersonAddressZIPKey", "ZIP"),
        ("kABPersonAddressCountryKey", "Country"),
        ("kABPersonAddressCountryCodeKey", "CountryCode"),
    ] {
        registry.data(name, leak(string::make(value)));
    }
    if !phone::has_phone() {
        return;
    }
    for (name, function) in [
        ("ABAddressBookGetAuthorizationStatus", access_status as usize),
        ("ABAddressBookRequestAccessWithCompletion", ask_access as usize),
        ("ABAddressBookCopyArrayOfAllPeople", all_people as usize),
        ("ABAddressBookCopyArrayOfAllPeopleInSource", all_people as usize),
        (
            "ABAddressBookCopyArrayOfAllPeopleInSourceWithSortOrdering",
            all_people_ordered as usize,
        ),
        ("ABAddressBookGetPersonCount", count as usize),
        ("ABAddressBookGetPersonWithRecordID", with_number as usize),
        ("ABAddressBookCopyPeopleWithName", with_name as usize),
        ("ABRecordGetRecordID", record_number as usize),
        ("ABPersonHasImageData", has_picture as usize),
        ("ABPersonCopyImageData", picture as usize),
        ("ABPersonCopyImageDataWithFormat", picture as usize),
        ("ABAddressBookAddRecord", add as usize),
        ("ABAddressBookRemoveRecord", remove as usize),
        ("ABAddressBookSave", save as usize),
        ("ABAddressBookHasUnsavedChanges", unsaved as usize),
        ("ABAddressBookRevert", revert as usize),
        ("ABAddressBookRegisterExternalChangeCallback", watch as usize),
        ("ABAddressBookUnregisterExternalChangeCallback", unwatch as usize),
    ] {
        registry.function(name, function);
    }
}

// ----- Access -----

extern "C" fn access_status() -> isize {
    phone::status()
}

fn denied() -> Id {
    extras::error(
        ERROR_DOMAIN,
        NOT_PERMITTED,
        "The user has not allowed access to contacts.",
    )
}

/// `void (^)(bool granted, CFErrorRef error)`, off the main thread.
extern "C" fn ask_access(_book: Id, block: usize) {
    let block = DoneBlock::new(block, &[]);
    let tell = move |granted: bool| {
        let Some(block) = block else {
            return;
        };
        done_blocks::run(0, move || {
            let error = if granted { 0 } else { counted::autorelease(denied()) };
            block.give(&[usize::from(granted), error]);
        });
    };
    match phone::status() {
        phone::NOT_DETERMINED => phone::ask(tell),
        status => tell(status == phone::AUTHORIZED),
    }
}

// ----- Reading -----

/// Fills the records anew when the phone's contacts were read again.
fn refresh() {
    let everyone = phone::everyone();
    if with_book(|book| book.from.as_ref().is_some_and(|from| Arc::ptr_eq(from, &everyone))) {
        return;
    }
    let mut old = with_book(|book| std::mem::take(&mut book.people));
    let people = everyone
        .iter()
        .map(|person| {
            let record = match old.iter().position(|kept| kept.number == person.number) {
                Some(place) => {
                    let kept = old.swap_remove(place);
                    let_go(&kept.values);
                    kept.record
                }
                None => contacts::person_create(),
            };
            let values = record_from(record, person);
            Kept {
                record,
                number: person.number.clone(),
                key: person.key.clone(),
                values,
            }
        })
        .collect();
    old.iter().for_each(|gone| let_go(&gone.values));
    with_book(|book| {
        book.people = people;
        book.from = Some(everyone);
    });
}

/// Ends the hold a record's copy of its values had on them.
fn let_go(values: &HashMap<i32, Id>) {
    values.values().for_each(|&value| counted::release(value));
}

fn records() -> Vec<Id> {
    refresh();
    with_book(|book| book.people.iter().map(|kept| kept.record).collect())
}

/// A new array the caller owns, as Apple's copies are.
extern "C" fn all_people(_book: Id) -> Id {
    collections::array_from(&records())
}

extern "C" fn all_people_ordered(_book: Id, _source: Id, order: i32) -> Id {
    let first = if order == BY_FIRST_NAME {
        [contacts::FIRST_NAME_PROPERTY, contacts::LAST_NAME_PROPERTY]
    } else {
        [contacts::LAST_NAME_PROPERTY, contacts::FIRST_NAME_PROPERTY]
    };
    let mut people = records();
    people.sort_by_cached_key(|&record| first.map(|property| contacts::property_text(record, property).to_lowercase()));
    collections::array_from(&people)
}

extern "C" fn count(_book: Id) -> isize {
    records().len() as isize
}

extern "C" fn with_number(_book: Id, number: i32) -> Id {
    refresh();
    let wanted = number.to_string();
    with_book(|book| {
        book.people
            .iter()
            .find(|kept| kept.number == wanted)
            .map_or(0, |kept| kept.record)
    })
}

extern "C" fn with_name(_book: Id, name: Id) -> Id {
    let wanted = if name == 0 {
        String::new()
    } else {
        string::get(name).to_lowercase()
    };
    let mut people = records();
    people.retain(|&record| {
        [contacts::FIRST_NAME_PROPERTY, contacts::LAST_NAME_PROPERTY]
            .iter()
            .any(|&property| {
                contacts::property_text(record, property)
                    .to_lowercase()
                    .starts_with(&wanted)
            })
    });
    collections::array_from(&people)
}

/// The number and key of the contact behind a record.
fn behind(record: Id) -> Option<(String, String)> {
    with_book(|book| {
        book.people
            .iter()
            .find(|kept| kept.record == record)
            .map(|kept| (kept.number.clone(), kept.key.clone()))
    })
}

extern "C" fn record_number(record: Id) -> i32 {
    behind(record)
        .and_then(|(number, _)| number.parse().ok())
        .unwrap_or(NO_NUMBER)
}

fn picture_of(record: Id) -> Vec<u8> {
    behind(record).map_or_else(Vec::new, |(number, _)| {
        crate::apple::core_data::plist::xml_format::base64_decode(&phone::picture(&number).1)
    })
}

extern "C" fn has_picture(record: Id) -> bool {
    !picture_of(record).is_empty()
}

extern "C" fn picture(record: Id) -> Id {
    match picture_of(record) {
        bytes if bytes.is_empty() => 0,
        bytes => data::make(&bytes),
    }
}

// ----- Changing and saving -----

extern "C" fn add(_book: Id, record: Id, _error: *mut Id) -> bool {
    if person_values(record).is_none() {
        return false;
    }
    if behind(record).is_none() {
        counted::keep(record);
        with_book(|book| book.added.push(record));
    }
    true
}

extern "C" fn remove(_book: Id, record: Id, _error: *mut Id) -> bool {
    with_book(|book| {
        if let Some(place) = book.added.iter().position(|&added| added == record) {
            book.added.remove(place);
        } else {
            book.removed.push(record);
        }
    });
    true
}

/// The records the game changed since they were read, with their keys and the values as read.
fn changed() -> Vec<(Id, String, HashMap<i32, Id>)> {
    let kept: Vec<(Id, String, HashMap<i32, Id>)> = with_book(|book| {
        book.people
            .iter()
            .filter(|kept| !book.removed.contains(&kept.record))
            .map(|kept| (kept.record, kept.key.clone(), kept.values.clone()))
            .collect()
    });
    kept.into_iter()
        .filter(|(record, _, read)| person_values(*record).is_some_and(|now| now != read))
        .collect()
}

extern "C" fn unsaved(_book: Id) -> bool {
    with_book(|book| !book.added.is_empty() || !book.removed.is_empty()) || !changed().is_empty()
}

extern "C" fn revert(_book: Id) {
    with_book(|book| {
        book.added.clear();
        book.removed.clear();
        book.from = None;
    });
}

fn refuse(error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = denied() };
    }
    false
}

extern "C" fn save(_book: Id, error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    let changes = changed();
    let (added, removed) = with_book(|book| (book.added.clone(), book.removed.clone()));
    if added.is_empty() && removed.is_empty() && changes.is_empty() {
        return true;
    }
    if phone::status() != phone::AUTHORIZED || !saving::may_write() {
        return refuse(error);
    }
    let everyone = phone::everyone();
    let mut operations = Vec::new();
    for &record in &added {
        operations.push((
            "addContact:".to_string(),
            contact_from(record, None, &HashMap::new()),
            0,
        ));
    }
    for (record, key, read) in changes {
        if let Some(person) = everyone.iter().find(|person| person.key == key) {
            let contact = contact_from(record, Some(person), &read);
            operations.push(("updateContact:".to_string(), contact, 0));
        }
    }
    for record in removed {
        if let Some((_, key)) = behind(record) {
            let contact = runtime::send(runtime::class_named("CNMutableContact"), "alloc", &[]);
            let contact = runtime::send(contact, "init", &[]);
            let identifier = string::make(&key);
            crate::apple::shared::properties::property_set_new(contact, "identifier", identifier);
            operations.push(("deleteContact:".to_string(), contact, 0));
        }
    }
    let written = saving::write(&operations);
    if written.is_ok() {
        keep_added(&added, &operations);
    }
    operations.iter().for_each(|&(_, contact, _)| counted::release(contact));
    if written.is_err() {
        return refuse(error);
    }
    revert(0);
    true
}

/// Records the game added keep standing for their contacts, so that they have numbers from now on.
fn keep_added(added: &[Id], operations: &[(String, Id, Id)]) {
    let everyone = phone::everyone();
    // The additions are the first operations, one for each record, in order.
    for (&record, &(_, contact, _)) in added.iter().zip(operations) {
        let key = text_of(contact, "identifier");
        if let Some(person) = everyone.iter().find(|person| person.key == key) {
            let kept = Kept {
                record,
                number: person.number.clone(),
                key,
                values: record_from(record, person),
            };
            with_book(|book| book.people.push(kept));
        }
    }
}

// ----- News -----

extern "C" fn watch(book: Id, callback: usize, context: usize) {
    if callback != 0 {
        with_book(|kept| kept.watchers.push((book, callback, context)));
    }
}

extern "C" fn unwatch(book: Id, callback: usize, context: usize) {
    with_book(|kept| kept.watchers.retain(|&watcher| watcher != (book, callback, context)));
}

/// The phone's contacts changed: both frameworks hear it.
fn heard(news: &News) {
    phone::heard(news);
    if news.event != "changed" {
        return;
    }
    run_loop::later::later(|| {
        for (book, callback, context) in with_book(|kept| kept.watchers.clone()) {
            // `void (*)(ABAddressBookRef book, CFDictionaryRef info, void *context)`.
            let tell: extern "C" fn(Id, Id, usize) = unsafe { std::mem::transmute(callback) };
            tell(book, 0, context);
        }
    });
}

// ----- The picker -----

/// `ABPeoplePickerNavigationController` through Android's contact picker.
pub(super) fn register_picker() {
    if phone::has_phone() {
        phone_services::listen(phone::SERVICE, heard);
        let picker = runtime::class_named("ABPeoplePickerNavigationController");
        methods(picker, &[("gamebridgeAnswerShown", shown as usize)]);
    }
}

extern "C" fn shown(this: Id, _: Sel) {
    counted::retain(this);
    let sent = phone_services::ask_and_wait_for_news(phone::SERVICE, "pick", &["contact"], None, move |news| {
        run_loop::later::later(move || answered(this, news));
    });
    if !sent {
        answered(this, None);
    }
}

fn answered(picker: Id, news: Option<News>) {
    let delegate = property_get(picker, "peoplePickerDelegate").unwrap_or(0) as Id;
    let wants = |message: &str| delegate != 0 && runtime::responds(delegate, message);
    let picked = news
        .filter(|news| news.event == "picked")
        .map(|news| phone::people_in(news.words.first().map_or("", String::as_str)));
    let chosen = "peoplePickerNavigationController:didSelectPerson:";
    let older = "peoplePickerNavigationController:shouldContinueAfterSelectingPerson:";
    let cancelled = "peoplePickerNavigationControllerDidCancel:";
    // Since iOS 8 the picker goes by itself; before, the game dismisses it.
    let goes = wants(chosen) || !wants(older);
    if goes && runtime::send(picker, "presentingViewController", &[]) != 0 {
        runtime::send(picker, "dismissViewControllerAnimated:completion:", &[1, 0]);
    }
    match picked.as_deref().and_then(<[_]>::first) {
        Some(person) => {
            refresh();
            let known = with_book(|book| {
                book.people
                    .iter()
                    .find(|kept| kept.number == person.number)
                    .map(|kept| kept.record)
            });
            let record = known.unwrap_or_else(|| {
                let record = contacts::person_create();
                record_from(record, person);
                record
            });
            if wants(chosen) {
                runtime::send(delegate, chosen, &[picker, record]);
            } else if wants(older) {
                runtime::send(delegate, older, &[picker, record]);
            }
        }
        None => {
            if wants(cancelled) {
                runtime::send(delegate, cancelled, &[picker]);
            }
        }
    }
    counted::release(picker);
}
