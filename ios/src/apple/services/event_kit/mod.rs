//! EventKit over the phone's calendars, its events and reminders, and Android's own event editor.
//!
//! Used by `apple::register`. Uses `services::phone_services`, whose "calendar", "calendar_write" and
//! "reminders" services are the phone app's `IosCalendar.kt`, and `apple::shared`, `core_data` and
//! `screens::controls`. Where there is no phone the store answers as an iPhone does where the player said
//! no; events, reminders and repeat rules a game makes itself work everywhere.
//!
//! Main parts, in order: the parts, errors, `register`, access, and what the parts share.

mod events;
mod objects;
mod recurrence;
mod reminders;
mod screens;
mod store;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::apple::core_data::{collections, string};
use crate::apple::services::core_location::info_text;
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// The phone app's services (`IosCalendar.kt`).
const SERVICE: &str = "calendar";
const ADDING: &str = "calendar_write";
const REMINDING: &str = "reminders";
/// Between the columns of a row, and between rows.
const COLUMN: char = '\u{1d}';
const RECORD: char = '\u{1e}';
/// `EKEntityType`.
const EVENT: isize = 0;
const REMINDER: isize = 1;
// `EKAuthorizationStatus`.
const NOT_DETERMINED: isize = 0;
const DENIED: isize = 2;
const FULL_ACCESS: isize = 3;
const WRITE_ONLY: isize = 4;
const ERROR_DOMAIN: &str = "EKErrorDomain";
// `EKErrorCode`s.
const NO_CALENDAR: isize = 1;
const NO_START_DATE: isize = 2;
const NO_END_DATE: isize = 3;
const DATES_INVERTED: isize = 4;
const INTERNAL_FAILURE: isize = 5;
const CALENDAR_READ_ONLY: isize = 6;
const NO_CALENDAR_CHANGES: isize = 17;
const NOT_AUTHORIZED: isize = 29;

/// Whether the game asked for access without saying why.
static UNEXPLAINED: AtomicBool = AtomicBool::new(false);

/// Registers the classes and constants.
pub fn register(registry: &mut Registry) {
    recurrence::register();
    objects::register();
    store::register();
    screens::register();
    for (name, value) in [
        ("EKErrorDomain", ERROR_DOMAIN),
        ("EKEventStoreChangedNotification", "EKEventStoreChangedNotification"),
    ] {
        registry.data(name, leak(string::make(value)));
    }
    if has_phone() {
        phone_services::listen(SERVICE, store::heard);
    }
}

/// Whether the phone app can open calendars to the game.
fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

// ----- Access -----

/// The game's `EKAuthorizationStatus` for events or reminders.
fn status(entity: isize) -> isize {
    if !has_phone() {
        return DENIED;
    }
    let unexplained = UNEXPLAINED.load(Ordering::Relaxed);
    if entity == REMINDER {
        return match permission::state(REMINDING) {
            permission::State::Allowed => FULL_ACCESS,
            permission::State::NotAsked if !unexplained => NOT_DETERMINED,
            _ => DENIED,
        };
    }
    let adding = permission::state(ADDING);
    match permission::state(SERVICE) {
        permission::State::Allowed => FULL_ACCESS,
        _ if adding == permission::State::Allowed => WRITE_ONLY,
        permission::State::NotAsked if adding == permission::State::NotAsked && !unexplained => NOT_DETERMINED,
        _ => DENIED,
    }
}

/// Asks the player; `then` hears whether the game got what it asked for. `adding` asks to add events only.
fn ask(entity: isize, adding: bool, then: impl FnOnce(bool) + Send + 'static) {
    if !has_phone() {
        return then(false);
    }
    let (service, keys, words) = match (entity, adding) {
        (REMINDER, _) => (
            REMINDING,
            ["NSRemindersFullAccessUsageDescription", "NSRemindersUsageDescription"],
            "Your Reminders",
        ),
        (_, false) => (
            SERVICE,
            ["NSCalendarsFullAccessUsageDescription", "NSCalendarsUsageDescription"],
            "Your Calendar",
        ),
        (_, true) => (
            ADDING,
            [
                "NSCalendarsWriteOnlyAccessUsageDescription",
                "NSCalendarsUsageDescription",
            ],
            "Add to Your Calendar",
        ),
    };
    // Full access holds adding too.
    if adding && status(EVENT) == FULL_ACCESS {
        return then(true);
    }
    let reason = keys
        .iter()
        .map(|key| info_text(key))
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    if reason.is_empty() {
        crate::log!("calendar: the game gives no purpose text in its Info.plist, so it is refused");
        UNEXPLAINED.store(true, Ordering::Relaxed);
        return then(false);
    }
    let question = permission::Question {
        title: format!("“{}” Would Like to Access {words}", permission::game_name()),
        message: reason,
    };
    permission::request_explained(service, question, then);
}

// ----- What the parts share -----

/// A new object of a class, owned by the caller.
fn new_of(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "init", &[])
}

/// The object a property holds, nil for none.
fn object_of(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// The text a property holds, empty for none.
fn text_of(object: Id, key: &'static str) -> String {
    match object_of(object, key) {
        0 => String::new(),
        text => string::get(text),
    }
}

fn put_text(object: Id, key: &'static str, value: &str) {
    let text = string::make(value);
    property_set_object(object, key, text);
    counted::release(text);
}

/// Seconds since 2001 of the date a property holds.
fn date_of(object: Id, key: &'static str) -> Option<f64> {
    match object_of(object, key) {
        0 => None,
        date => Some(extras::date_value(date)),
    }
}

fn put_date(object: Id, key: &'static str, seconds: f64) {
    let date = extras::date(seconds);
    property_set_object(object, key, date);
    counted::release(date);
}

fn put_number(object: Id, key: &'static str, value: i64) {
    property_set(object, key, value as u64);
}

/// The members of the list a property holds.
fn list_of(object: Id, key: &'static str) -> Vec<Id> {
    match object_of(object, key) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn put_list(object: Id, key: &'static str, items: &[Id]) {
    let list = collections::array_from(items);
    property_set_object(object, key, list);
    counted::release(list);
}

/// An autoreleased `NSArray`.
fn list(items: &[Id]) -> Id {
    counted::autorelease(collections::array_from(items))
}

/// A new identifier as `NSUUID` writes one.
fn identifier() -> String {
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    string::get(runtime::send(uuid, "UUIDString", &[]))
}

/// Puts an EventKit error where the caller asked for one, and answers no.
fn fail(error: *mut Id, code: isize) -> bool {
    if !error.is_null() {
        let why = match code {
            NO_CALENDAR => "No calendar has been set.",
            NO_START_DATE => "No start date has been set.",
            NO_END_DATE => "No end date has been set.",
            DATES_INVERTED => "The start date must be before the end date.",
            CALENDAR_READ_ONLY => "Calendar is read only.",
            NO_CALENDAR_CHANGES => "That account does not allow calendars to be added or removed.",
            INTERNAL_FAILURE => "An internal error occurred.",
            _ => "The operation couldn’t be completed. (EKErrorDomain error 29.)",
        };
        unsafe { *error = counted::autorelease(extras::error(ERROR_DOMAIN, code, why)) };
    }
    false
}
