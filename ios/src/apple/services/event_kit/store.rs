//! `EKEventStore`: access, searching, saving, and news that the calendar changed.
//!
//! Used by `super::register`. Uses `super::events`, `super::reminders`, `apple::shared` and `core_data`.
//! Changes are written at once, whatever `commit:` says, so `reset` takes nothing back.
//!
//! Main parts, in order: `register`, access, calendars, predicates, events, reminders, saving, and news.

use std::sync::{Mutex, MutexGuard};

use super::events;
use super::reminders;
use super::{
    ask, date_of, fail, has_phone, identifier, list, new_of, object_of, put_number, status, EVENT, FULL_ACCESS,
    NO_CALENDAR_CHANGES, REMINDER,
};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::services::phone_services::News;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const PREDICATE: &str = "GameBridgeCalendarPredicate";
/// What a predicate looks for.
const EVENTS: i64 = 1;
const REMINDERS: i64 = 2;
const INCOMPLETE: i64 = 3;
const COMPLETED: i64 = 4;

/// The stores the game has, which hear of changes.
static STORES: Mutex<Vec<Id>> = Mutex::new(Vec::new());

fn stores() -> MutexGuard<'static, Vec<Id>> {
    STORES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let store = define_class("EKEventStore", "NSObject", 8);
    class_methods(
        store,
        &[("authorizationStatusForEntityType:", authorization_status as usize)],
    );
    methods(
        store,
        &[
            ("init", init as usize),
            ("initWithAccessToEntityTypes:", init_with as usize),
            ("initWithSources:", init_with as usize),
            ("eventStoreIdentifier", store_identifier as usize),
            ("requestAccessToEntityType:completion:", request as usize),
            ("requestFullAccessToEventsWithCompletion:", request_events as usize),
            ("requestWriteOnlyAccessToEventsWithCompletion:", request_adding as usize),
            (
                "requestFullAccessToRemindersWithCompletion:",
                request_reminders as usize,
            ),
            ("calendarsForEntityType:", calendars as usize),
            ("calendarWithIdentifier:", calendar as usize),
            ("defaultCalendarForNewEvents", default_events as usize),
            ("defaultCalendarForNewReminders", default_reminders as usize),
            ("sources", sources as usize),
            ("delegateSources", nothing_listed as usize),
            ("sourceWithIdentifier:", source as usize),
            (
                "predicateForEventsWithStartDate:endDate:calendars:",
                for_events as usize,
            ),
            ("predicateForRemindersInCalendars:", for_reminders as usize),
            (
                "predicateForIncompleteRemindersWithDueDateStarting:ending:calendars:",
                for_incomplete as usize,
            ),
            (
                "predicateForCompletedRemindersWithCompletionDateStarting:ending:calendars:",
                for_completed as usize,
            ),
            ("eventsMatchingPredicate:", matching as usize),
            ("enumerateEventsMatchingPredicate:usingBlock:", enumerate as usize),
            ("eventWithIdentifier:", event as usize),
            ("calendarItemWithIdentifier:", item as usize),
            ("calendarItemsWithExternalIdentifier:", items as usize),
            ("fetchRemindersMatchingPredicate:completion:", fetch as usize),
            ("cancelFetchRequest:", ignore_one as usize),
            ("saveEvent:span:error:", save as usize),
            ("saveEvent:span:commit:error:", save_committing as usize),
            ("removeEvent:span:error:", remove as usize),
            ("removeEvent:span:commit:error:", remove_committing as usize),
            ("saveReminder:commit:error:", save_reminder as usize),
            ("removeReminder:commit:error:", remove_reminder as usize),
            ("saveCalendar:commit:error:", change_calendar as usize),
            ("removeCalendar:commit:error:", change_calendar as usize),
            ("commit:", commit as usize),
            ("reset", ignore as usize),
            ("refreshSourcesIfNecessary", ignore as usize),
        ],
    );
    sweeper::sweep_releasing_class(store, |gone| stores().retain(|&store| store != gone));
    let predicate = define_class(PREDICATE, "NSPredicate", 8);
    methods(predicate, &[("evaluateWithObject:", evaluate as usize)]);
    sweeper::sweep_releasing_class(predicate, |_| {});
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    stores().push(this);
    this
}

extern "C" fn init_with(this: Id, selector: Sel, _what: usize) -> Id {
    init(this, selector)
}

extern "C" fn store_identifier(_this: Id, _: Sel) -> Id {
    if !has_phone() {
        return 0;
    }
    counted::autorelease(string::make(&identifier()))
}

extern "C" fn ignore(_this: Id, _: Sel) {}

extern "C" fn ignore_one(_this: Id, _: Sel, _what: Id) {}

// ----- Access -----

/// What the player has said about events or reminders, from Android's permissions.
extern "C" fn authorization_status(_this: Id, _: Sel, entity: isize) -> isize {
    status(entity)
}

/// `void (^)(BOOL granted, NSError *error)`, off the main thread.
fn request_for(entity: isize, adding: bool, completion: usize) {
    let block = DoneBlock::new(completion, &[]);
    ask(entity, adding, move |granted| {
        let Some(block) = block else {
            return;
        };
        done_blocks::run(0, move || {
            // Without a phone the refusal comes with an error; a player's "no" without one.
            let error = if has_phone() {
                0
            } else {
                counted::autorelease(extras::error("EKErrorDomain", 1, "Access denied"))
            };
            block.give(&[usize::from(granted), if granted { 0 } else { error }]);
        });
    });
}

extern "C" fn request(_this: Id, _: Sel, entity: isize, completion: usize) {
    request_for(entity, false, completion);
}

extern "C" fn request_events(_this: Id, _: Sel, completion: usize) {
    request_for(EVENT, false, completion);
}

extern "C" fn request_adding(_this: Id, _: Sel, completion: usize) {
    request_for(EVENT, true, completion);
}

extern "C" fn request_reminders(_this: Id, _: Sel, completion: usize) {
    request_for(REMINDER, false, completion);
}

// ----- Calendars -----

fn all_calendars(entity: isize) -> Vec<Id> {
    if entity != REMINDER {
        return events::calendars();
    }
    match reminders::calendar() {
        0 => Vec::new(),
        calendar => vec![calendar],
    }
}

extern "C" fn calendars(_this: Id, _: Sel, entity: isize) -> Id {
    list(&all_calendars(entity))
}

/// The object of a list whose property holds this text.
fn named(objects: Vec<Id>, key: &'static str, wanted: Id) -> Id {
    if wanted == 0 {
        return 0;
    }
    let wanted = string::get(wanted);
    objects
        .into_iter()
        .find(|&object| {
            let name = object_of(object, key);
            name != 0 && string::get(name) == wanted
        })
        .unwrap_or(0)
}

extern "C" fn calendar(_this: Id, _: Sel, identifier: Id) -> Id {
    let mut all = all_calendars(EVENT);
    all.extend(all_calendars(REMINDER));
    named(all, "calendarIdentifier", identifier)
}

extern "C" fn default_events(_this: Id, _: Sel) -> Id {
    events::default_calendar()
}

extern "C" fn default_reminders(_this: Id, _: Sel) -> Id {
    reminders::calendar()
}

fn all_sources() -> Vec<Id> {
    let mut sources = events::sources();
    let reminders = reminders::calendar();
    if reminders != 0 {
        sources.push(object_of(reminders, "source"));
    }
    sources
}

extern "C" fn sources(_this: Id, _: Sel) -> Id {
    list(&all_sources())
}

extern "C" fn nothing_listed(_this: Id, _: Sel) -> Id {
    list(&[])
}

extern "C" fn source(_this: Id, _: Sel, identifier: Id) -> Id {
    named(all_sources(), "sourceIdentifier", identifier)
}

// ----- Predicates -----

fn predicate(kind: i64, from: Id, to: Id, calendars: Id) -> Id {
    let made = new_of(PREDICATE);
    put_number(made, "kind", kind);
    property_set_object(made, "from", from);
    property_set_object(made, "to", to);
    property_set_object(made, "calendars", calendars);
    counted::autorelease(made)
}

extern "C" fn for_events(_this: Id, _: Sel, from: Id, to: Id, calendars: Id) -> Id {
    predicate(EVENTS, from, to, calendars)
}

extern "C" fn for_reminders(_this: Id, _: Sel, calendars: Id) -> Id {
    predicate(REMINDERS, 0, 0, calendars)
}

extern "C" fn for_incomplete(_this: Id, _: Sel, from: Id, to: Id, calendars: Id) -> Id {
    predicate(INCOMPLETE, from, to, calendars)
}

extern "C" fn for_completed(_this: Id, _: Sel, from: Id, to: Id, calendars: Id) -> Id {
    predicate(COMPLETED, from, to, calendars)
}

fn kind_of(predicate: Id) -> i64 {
    if predicate == 0 {
        return 0;
    }
    let ours = runtime::class_named(PREDICATE);
    if runtime::send(predicate, "isKindOfClass:", &[ours]) & 0xFF == 0 {
        return 0;
    }
    property_get(predicate, "kind").unwrap_or(0) as i64
}

/// When a reminder is due, from its components.
fn due(reminder: Id) -> Option<f64> {
    let components = object_of(reminder, "dueDateComponents");
    if components == 0 {
        return None;
    }
    let calendar = runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]);
    match runtime::send(calendar, "dateFromComponents:", &[components]) {
        0 => None,
        date => Some(extras::date_value(date)),
    }
}

fn passes(predicate: Id, item: Id) -> bool {
    let within = |time: Option<f64>| {
        let from = date_of(predicate, "from");
        let to = date_of(predicate, "to");
        // A range without ends takes reminders without dates too.
        match time {
            Some(time) => from.is_none_or(|from| time >= from) && to.is_none_or(|to| time <= to),
            None => from.is_none() && to.is_none(),
        }
    };
    let done = property_get(item, "completed").unwrap_or(0) != 0;
    match kind_of(predicate) {
        EVENTS => {
            let start = date_of(item, "startDate").unwrap_or(0.0);
            let end = date_of(item, "endDate").unwrap_or(start);
            date_of(predicate, "from").is_none_or(|from| end >= from)
                && date_of(predicate, "to").is_none_or(|to| start <= to)
        }
        REMINDERS => true,
        INCOMPLETE => !done && within(due(item)),
        COMPLETED => done && within(date_of(item, "completionDate")),
        _ => false,
    }
}

extern "C" fn evaluate(this: Id, _: Sel, object: Id) -> bool {
    object != 0 && passes(this, object)
}

// ----- Events -----

fn found(predicate: Id) -> Vec<Id> {
    if kind_of(predicate) != EVENTS {
        return Vec::new();
    }
    let (Some(from), Some(to)) = (date_of(predicate, "from"), date_of(predicate, "to")) else {
        return Vec::new();
    };
    events::between(from, to, object_of(predicate, "calendars"))
}

extern "C" fn matching(_this: Id, _: Sel, predicate: Id) -> Id {
    list(&found(predicate))
}

/// `void (^)(EKEvent *event, BOOL *stop)`.
extern "C" fn enumerate(_this: Id, _: Sel, predicate: Id, block: usize) {
    if block == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, Id, *mut u8) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = 0u8;
    for event in found(predicate) {
        invoke(block, event, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn event(_this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    events::with_identifier(&string::get(identifier))
}

extern "C" fn item(_this: Id, selector: Sel, identifier: Id) -> Id {
    match named(reminders::all(), "calendarItemIdentifier", identifier) {
        0 => event(0, selector, identifier),
        reminder => reminder,
    }
}

extern "C" fn items(this: Id, selector: Sel, identifier: Id) -> Id {
    match item(this, selector, identifier) {
        0 => list(&[]),
        item => list(&[item]),
    }
}

// ----- Reminders -----

/// `void (^)(NSArray<EKReminder *> *reminders)`, off the main thread; answers what `cancelFetchRequest:` takes.
extern "C" fn fetch(_this: Id, _: Sel, predicate: Id, completion: usize) -> Id {
    let request = new_of("NSObject");
    let Some(block) = DoneBlock::new(completion, &[]) else {
        return counted::autorelease(request);
    };
    counted::retain(predicate);
    done_blocks::run(0, move || {
        let array = if status(REMINDER) == FULL_ACCESS {
            let wanted = object_of(predicate, "calendars");
            let ours = wanted == 0
                || collections::array_items(wanted).into_iter().any(|calendar| {
                    let name = object_of(calendar, "calendarIdentifier");
                    name != 0 && string::get(name) == reminders::CALENDAR
                });
            let mut found = if ours { reminders::all() } else { Vec::new() };
            found.retain(|&reminder| passes(predicate, reminder));
            list(&found)
        } else {
            0
        };
        block.give(&[array]);
        counted::release(predicate);
    });
    counted::autorelease(request)
}

// ----- Saving -----

extern "C" fn save(_this: Id, _: Sel, event: Id, span: isize, error: *mut Id) -> bool {
    events::save(event, span, error)
}

extern "C" fn save_committing(this: Id, selector: Sel, event: Id, span: isize, _commit: bool, error: *mut Id) -> bool {
    save(this, selector, event, span, error)
}

extern "C" fn remove(_this: Id, _: Sel, event: Id, span: isize, error: *mut Id) -> bool {
    events::remove(event, span, error)
}

extern "C" fn remove_committing(
    this: Id,
    selector: Sel,
    event: Id,
    span: isize,
    _commit: bool,
    error: *mut Id,
) -> bool {
    remove(this, selector, event, span, error)
}

extern "C" fn save_reminder(_this: Id, _: Sel, reminder: Id, _commit: bool, error: *mut Id) -> bool {
    reminders::save(reminder, error)
}

extern "C" fn remove_reminder(_this: Id, _: Sel, reminder: Id, _commit: bool, error: *mut Id) -> bool {
    reminders::remove(reminder, error)
}

/// Android lets only an account's own app add or remove calendars.
extern "C" fn change_calendar(_this: Id, _: Sel, _calendar: Id, _commit: bool, error: *mut Id) -> bool {
    fail(error, NO_CALENDAR_CHANGES)
}

extern "C" fn commit(_this: Id, _: Sel, _error: *mut Id) -> bool {
    has_phone()
}

// ----- News -----

/// The calendar changed on the phone: each store tells it on the main thread.
pub(super) fn heard(news: &News) {
    if news.event != "changed" {
        return;
    }
    later(|| {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let name = string::hand_out("EKEventStoreChangedNotification");
        let stores = stores().clone();
        for store in stores {
            runtime::send(center, "postNotificationName:object:", &[name, store]);
        }
    });
}
