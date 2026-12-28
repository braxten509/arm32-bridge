//! The phone's address book as the game may see it: the permission, the data rows and the groups.
//!
//! Used by `super::fetched`, `super::saving`, `super::picker`, `super::store` and
//! `super::address_book`. Uses `phone_services` ("contacts" of `IosContacts.kt`) and Foundation.
//!
//! Main parts, in order: what a person is, the permission and asking, reading the rows, and news of changes.

use std::sync::{Arc, Mutex};

use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::string;
use crate::apple::services::core_location::info_text;
use crate::apple::services::phone_services::{self, permission, News};
use crate::apple_objects::runtime;

/// The phone app's services (`IosContacts.kt`).
pub(crate) const SERVICE: &str = "contacts";
pub(crate) const SAVING: &str = "contacts_save";
// `CNAuthorizationStatus`, which AddressBook's statuses number alike.
pub(crate) const NOT_DETERMINED: isize = 0;
pub(crate) const DENIED: isize = 2;
pub(crate) const AUTHORIZED: isize = 3;
/// Between the columns of a row, and between rows.
pub(crate) const COLUMN: char = '\u{1d}';
pub(crate) const RECORD: char = '\u{1e}';
/// The data columns of Android's rows.
const DATA_COLUMNS: usize = 10;

/// One row about a person: Android's kind of data and its columns (`data[0]` is `data1`).
#[derive(Clone, PartialEq)]
pub(crate) struct Row {
    pub kind: String,
    pub data: [String; DATA_COLUMNS],
    /// The row's own number and that of the account's card it is on; empty where Android told neither.
    pub id: String,
    pub card: String,
}

/// Everything known of one contact.
#[derive(Clone, PartialEq)]
pub(crate) struct Person {
    /// Android's number for the contact.
    pub number: String,
    /// Its lasting key, which games get as the identifier.
    pub key: String,
    pub rows: Vec<Row>,
}

impl Person {
    pub(crate) fn rows_of<'person>(&'person self, kind: &'person str) -> impl Iterator<Item = &'person Row> {
        self.rows.iter().filter(move |row| row.kind == kind)
    }

    /// A column of the first row of a kind, empty when there is none.
    pub(crate) fn first(&self, kind: &str, column: usize) -> &str {
        self.rows
            .iter()
            .find(|row| row.kind == kind && !row.data[column].is_empty())
            .map_or("", |row| row.data[column].as_str())
    }
}

/// Everyone, kept until the phone says something changed.
static EVERYONE: Mutex<Option<Arc<Vec<Person>>>> = Mutex::new(None);
/// Whether the game asked for access without saying why.
static UNEXPLAINED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the phone app can open contacts to the game.
pub(crate) fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

/// The game's `CNAuthorizationStatus`; only with a phone.
pub(crate) fn status() -> isize {
    match permission::state(SERVICE) {
        permission::State::Allowed => AUTHORIZED,
        permission::State::NotAsked if !UNEXPLAINED.load(std::sync::atomic::Ordering::Relaxed) => NOT_DETERMINED,
        _ => DENIED,
    }
}

pub(crate) fn allowed() -> bool {
    has_phone() && status() == AUTHORIZED
}

/// Asks the player once; `then` hears whether the game may read contacts.
pub(crate) fn ask(then: impl FnOnce(bool) + Send + 'static) {
    let reason = info_text("NSContactsUsageDescription");
    if reason.is_empty() {
        crate::log!("contacts: the game gives no purpose text in its Info.plist, so it is refused");
        UNEXPLAINED.store(true, std::sync::atomic::Ordering::Relaxed);
        return then(false);
    }
    let question = permission::Question {
        title: format!("“{}” Would Like to Access Your Contacts", permission::game_name()),
        message: reason,
    };
    permission::request_explained(SERVICE, question, move |granted| {
        forget();
        then(granted);
    });
}

fn forget() {
    *EVERYONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// The rows of a text from the phone, gathered by person.
pub(crate) fn people_in(text: &str) -> Vec<Person> {
    let mut people: Vec<Person> = Vec::new();
    for record in text.split(RECORD).filter(|record| !record.is_empty()) {
        let mut columns = record.split(COLUMN);
        let mut next = || columns.next().unwrap_or("").to_string();
        let (number, key, kind) = (next(), next(), next());
        let data = std::array::from_fn(|_| next());
        let (id, card) = (next(), next());
        let row = Row { kind, data, id, card };
        match people.iter_mut().rfind(|person| person.number == number) {
            Some(person) => person.rows.push(row),
            None => people.push(Person {
                number,
                key,
                rows: vec![row],
            }),
        }
    }
    people
}

/// Everyone in the phone's contacts; no one without the permission.
pub(crate) fn everyone() -> Arc<Vec<Person>> {
    if !allowed() {
        return Arc::default();
    }
    if let Some(known) = EVERYONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
        return known;
    }
    let text = phone_services::ask_now(SERVICE, "rows", &[]).unwrap_or_default();
    let people = Arc::new(people_in(&text));
    *EVERYONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(people.clone());
    people
}

/// The groups of the phone, each with its number and name.
pub(crate) fn groups() -> Vec<(String, String)> {
    if !allowed() {
        return Vec::new();
    }
    let text = phone_services::ask_now(SERVICE, "groups", &[]).unwrap_or_default();
    text.split(RECORD)
        .filter_map(|record| record.split_once(COLUMN))
        .map(|(number, name)| (number.to_string(), name.to_string()))
        .collect()
}

/// A contact's small picture, encoded as base 64, after the number of its row; empty for none.
pub(crate) fn picture(number: &str) -> (String, String) {
    let answer = phone_services::ask_now(SERVICE, "photo", &[number]).unwrap_or_default();
    let (row, encoded) = answer.split_once(COLUMN).unwrap_or_default();
    (row.to_string(), encoded.to_string())
}

/// Sends the game's changes; the keys of the new contacts, or `None` when the phone could not.
pub(crate) fn save(changes: &str) -> Option<Vec<String>> {
    let answer = phone_services::ask_now(SERVICE, "save", &[changes])?;
    forget();
    Some(answer.split(RECORD).map(str::to_string).collect())
}

/// The contacts changed on the phone: the game hears it on the main thread.
pub(crate) fn heard(news: &News) {
    if news.event != "changed" {
        return;
    }
    forget();
    later(|| {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let name = string::hand_out("CNContactStoreDidChangeNotification");
        runtime::send(center, "postNotificationName:object:", &[name, 0]);
    });
}
