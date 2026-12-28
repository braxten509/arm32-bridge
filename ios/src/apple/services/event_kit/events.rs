//! The phone's calendars and events as EventKit objects, and saving and removing events.
//!
//! Used by `super::store`, `super::screens` and `super::objects`. Uses `services::phone_services`
//! ("calendar" of `IosCalendar.kt`), `super::recurrence` and `services::extras`.
//!
//! Main parts, in order: rows, calendars and their accounts, times, reading events, what is written, and
//! saving and removing.

use super::objects::{alarm, SAVED};
use super::{
    date_of, fail, list_of, new_of, object_of, put_date, put_list, put_number, put_text, recurrence, status, text_of,
    COLUMN, EVENT, RECORD, SERVICE,
};
use super::{
    CALENDAR_READ_ONLY, DATES_INVERTED, FULL_ACCESS, INTERNAL_FAILURE, NOT_AUTHORIZED, NO_CALENDAR, NO_END_DATE,
    NO_START_DATE, WRITE_ONLY,
};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::color_space::make_color;
use crate::apple::services::extras;
use crate::apple::services::phone_services;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// Seconds from 1970 to 2001.
const TO_2001: f64 = 978_307_200.0;
/// What an event's identifier starts with, before Android's number.
const PREFIX: &str = "event-";
/// The longest span of days a search covers, as on an iPhone: four years.
const LONGEST_SEARCH: f64 = 4.0 * 365.25 * 86_400.0;
/// Android's access level from which a calendar can be written.
const CONTRIBUTOR: i64 = 500;

fn ask(command: &str, words: &[&str]) -> Option<String> {
    phone_services::ask_now(SERVICE, command, words)
}

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.split(RECORD)
        .filter(|record| !record.is_empty())
        .map(|record| record.split(COLUMN).collect())
}

fn column<'a>(row: &[&'a str], place: usize) -> &'a str {
    row.get(place).copied().unwrap_or("")
}

fn number(row: &[&str], place: usize) -> i64 {
    column(row, place).parse().unwrap_or(0)
}

// ----- Calendars -----

fn source(account: &str, kind: &str) -> Id {
    let made = new_of("EKSource");
    put_text(made, "title", account);
    put_text(made, "sourceIdentifier", &format!("{kind}:{account}"));
    // `EKSourceTypeLocal` or `EKSourceTypeCalDAV`.
    put_number(made, "sourceType", if kind == "LOCAL" { 0 } else { 2 });
    made
}

fn calendar_of(row: &[&str]) -> Id {
    let made = new_of("EKCalendar");
    put_text(made, "calendarIdentifier", column(row, 0));
    put_text(made, "title", column(row, 1));
    let argb = number(row, 2) as u32;
    let channel = |shift: u32| f64::from((argb >> shift) & 0xFF) / 255.0;
    property_set_new(made, "CGColor", make_color([channel(16), channel(8), channel(0), 1.0]));
    let writable = number(row, 3) >= CONTRIBUTOR;
    put_number(made, "allowsContentModifications", i64::from(writable));
    put_number(made, "immutable", i64::from(!writable));
    let (account, kind) = (column(row, 4), column(row, 5));
    put_number(made, "type", i64::from(kind != "LOCAL"));
    property_set_new(made, "source", source(account, kind));
    // Busy, free and tentative.
    put_number(made, "supportedEventAvailabilities", 0b111);
    made
}

/// The phone's calendars with whether each is the main one, each owned by the pool.
fn read_calendars() -> Vec<(Id, bool)> {
    let text = ask("calendars", &[]).unwrap_or_default();
    rows(&text)
        .map(|row| (counted::autorelease(calendar_of(&row)), column(&row, 6) == "1"))
        .collect()
}

/// The calendars a game may see; with "add only" none.
pub(super) fn calendars() -> Vec<Id> {
    if status(EVENT) != FULL_ACCESS {
        return Vec::new();
    }
    read_calendars().into_iter().map(|(calendar, _)| calendar).collect()
}

/// Stands for the calendar a game that may only add puts its events in; the phone app chooses which.
const UNNAMED: &str = "default";

/// Where new events go: the main calendar, else the first that can be written.
pub(super) fn default_calendar() -> Id {
    // A game that may only add learns nothing of the player's calendars or accounts.
    if status(EVENT) == WRITE_ONLY {
        let made = new_of("EKCalendar");
        put_text(made, "calendarIdentifier", UNNAMED);
        put_text(made, "title", "Calendar");
        put_number(made, "allowsContentModifications", 1);
        put_number(made, "supportedEventAvailabilities", 0b111);
        return counted::autorelease(made);
    }
    if status(EVENT) != FULL_ACCESS {
        return 0;
    }
    let calendars = read_calendars();
    let writable = |calendar: Id| property_get(calendar, "allowsContentModifications").unwrap_or(0) != 0;
    calendars
        .iter()
        .find(|&&(calendar, main)| main && writable(calendar))
        .or_else(|| calendars.iter().find(|&&(calendar, _)| writable(calendar)))
        .map_or(0, |&(calendar, _)| calendar)
}

/// Each account once.
pub(super) fn sources() -> Vec<Id> {
    let mut known: Vec<String> = Vec::new();
    let mut sources = Vec::new();
    for calendar in calendars() {
        let source = object_of(calendar, "source");
        let name = text_of(source, "sourceIdentifier");
        if !known.contains(&name) {
            known.push(name);
            sources.push(source);
        }
    }
    sources
}

// ----- Times -----

fn zone() -> Id {
    runtime::send(runtime::class_named("NSTimeZone"), "systemTimeZone", &[])
}

/// Seconds the player's zone is ahead of GMT at a time.
fn ahead(seconds: f64) -> f64 {
    let date = extras::date(seconds);
    let ahead = runtime::send(zone(), "secondsFromGMTForDate:", &[date]) as isize;
    counted::release(date);
    ahead as f64
}

fn from_milliseconds(milliseconds: i64) -> f64 {
    milliseconds as f64 / 1000.0 - TO_2001
}

pub(super) fn milliseconds(seconds: f64) -> i64 {
    ((seconds + TO_2001) * 1000.0).round() as i64
}

// ----- Reading -----

/// An event from a row of number, start, end, and what `IosCalendar.kt` names in `EVENT_COLUMNS`.
fn event_of(row: &[&str], calendars: &[(Id, bool)]) -> Id {
    let made = new_of("EKEvent");
    let id = column(row, 0);
    put_text(made, "eventIdentifier", &format!("{PREFIX}{id}"));
    put_text(made, "calendarItemIdentifier", &format!("{PREFIX}{id}"));
    put_text(made, "calendarItemExternalIdentifier", &format!("{PREFIX}{id}"));
    put_text(made, "title", column(row, 3));
    for (key, place) in [("location", 4), ("notes", 5)] {
        if !column(row, place).is_empty() {
            put_text(made, key, column(row, place));
        }
    }
    let all_day = column(row, 6) == "1";
    put_number(made, "allDay", i64::from(all_day));
    let mut start = from_milliseconds(number(row, 1));
    let mut end = from_milliseconds(number(row, 2)).max(start);
    if all_day {
        // Android keeps whole days at GMT midnights; an iPhone from midnight to the last second.
        start -= ahead(start);
        end = end - ahead(end) - 1.0;
    }
    put_date(made, "startDate", start);
    put_date(made, "endDate", end);
    put_date(made, "occurrenceDate", start);
    let calendar = column(row, 7);
    if let Some(&(calendar, _)) = calendars
        .iter()
        .find(|&&(known, _)| text_of(known, "calendarIdentifier") == calendar)
    {
        property_set_object(made, "calendar", calendar);
    }
    let zone_name = column(row, 8);
    if !zone_name.is_empty() && !all_day {
        let name = string::make(zone_name);
        let zone = runtime::send(runtime::class_named("NSTimeZone"), "timeZoneWithName:", &[name]);
        counted::release(name);
        if zone != 0 {
            property_set_object(made, "timeZone", zone);
        }
    }
    let rules = recurrence::rules_of_text(column(row, 9));
    property_set_object(made, "recurrenceRules", rules);
    put_number(made, "availability", number(row, 10));
    // Android counts tentative, confirmed, canceled from 0; EventKit none, confirmed, tentative, canceled.
    let states = match column(row, 11) {
        "0" => 2,
        "1" => 1,
        "2" => 3,
        _ => 0,
    };
    put_number(made, "status", states);
    let alarms: Vec<Id> = rows(&ask("alarms", &[id]).unwrap_or_default())
        .filter_map(|row| column(&row, 0).parse::<i64>().ok())
        .filter(|&minutes| minutes >= 0)
        .map(|minutes| alarm(-60.0 * minutes as f64))
        .collect();
    put_list(made, "alarms", &alarms);
    alarms.into_iter().for_each(counted::release);
    put_text(made, SAVED, &written(made));
    made
}

fn read(text: &str) -> Vec<Id> {
    let calendars = read_calendars();
    rows(text)
        .map(|row| counted::autorelease(event_of(&row, &calendars)))
        .collect()
}

/// The occurrences between two times in the given calendars (all of them for none named).
pub(super) fn between(start: f64, end: f64, wanted: Id) -> Vec<Id> {
    if status(EVENT) != FULL_ACCESS || end < start {
        return Vec::new();
    }
    let end = end.min(start + LONGEST_SEARCH);
    let text = ask(
        "events",
        &[&milliseconds(start).to_string(), &milliseconds(end).to_string()],
    )
    .unwrap_or_default();
    let mut events = read(&text);
    if wanted != 0 {
        let names: Vec<String> = crate::apple::core_data::collections::array_items(wanted)
            .into_iter()
            .map(|calendar| text_of(calendar, "calendarIdentifier"))
            .collect();
        events.retain(|&event| names.contains(&text_of(object_of(event, "calendar"), "calendarIdentifier")));
    }
    events
}

/// The event of an identifier, or nil.
pub(super) fn with_identifier(identifier: &str) -> Id {
    if status(EVENT) != FULL_ACCESS {
        return 0;
    }
    let Some(id) = identifier.strip_prefix(PREFIX) else {
        return 0;
    };
    let mut text = ask("event", &[id]).unwrap_or_default();
    // A repeating event has a length instead of an end, such as `P3600S`.
    let parts: Vec<&str> = text.split(COLUMN).collect();
    if parts.len() > 13 && parts[2].is_empty() {
        let length: String = parts[13].chars().filter(char::is_ascii_digit).collect();
        let unit = if parts[13].ends_with('D') { 86_400_000 } else { 1000 };
        let end = parts[1].parse::<i64>().unwrap_or(0) + length.parse::<i64>().unwrap_or(0) * unit;
        let mut parts: Vec<String> = parts.iter().map(|part| part.to_string()).collect();
        parts[2] = end.to_string();
        text = parts.join(&COLUMN.to_string());
    }
    read(&text).first().copied().unwrap_or(0)
}

/// The number Android has for a saved event, empty for a new one.
pub(super) fn number_of(event: Id) -> String {
    text_of(event, "eventIdentifier")
        .strip_prefix(PREFIX)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn identifier_of(number: &str) -> String {
    format!("{PREFIX}{number}")
}

// ----- What is written -----

/// Start and end as Android keeps them: milliseconds, whole days at GMT midnights.
pub(super) fn span_of(event: Id) -> (i64, i64) {
    let start = date_of(event, "startDate").unwrap_or(0.0);
    let end = date_of(event, "endDate").unwrap_or(start);
    if property_get(event, "allDay").unwrap_or(0) == 0 {
        return (milliseconds(start), milliseconds(end));
    }
    let day = |seconds: f64| ((seconds + ahead(seconds) + TO_2001) / 86_400.0).floor() as i64;
    (day(start) * 86_400_000, (day(end) + 1) * 86_400_000)
}

fn rule_text(event: Id) -> String {
    list_of(event, "recurrenceRules")
        .first()
        .map_or(String::new(), |&rule| recurrence::text_of_rule(rule))
}

/// The columns `save` of `IosCalendar.kt` takes, without the span and the occurrence.
fn written(event: Id) -> String {
    let (start, end) = span_of(event);
    let zone = match object_of(event, "timeZone") {
        0 => zone(),
        zone => zone,
    };
    let start_date = date_of(event, "startDate").unwrap_or(0.0);
    let minutes: Vec<String> = list_of(event, "alarms")
        .into_iter()
        .map(|alarm| {
            let offset = match date_of(alarm, "absoluteDate") {
                Some(date) => date - start_date,
                None => f64::from_bits(property_get(alarm, "relativeOffset").unwrap_or(0)),
            };
            // Android counts minutes before the start.
            ((-offset / 60.0).round().max(0.0) as i64).to_string()
        })
        .collect();
    let columns = [
        number_of(event),
        text_of(object_of(event, "calendar"), "calendarIdentifier"),
        text_of(event, "title"),
        text_of(event, "location"),
        text_of(event, "notes"),
        start.to_string(),
        end.to_string(),
        property_get(event, "allDay").unwrap_or(0).to_string(),
        string::get(runtime::send(zone, "name", &[])),
        rule_text(event),
        (property_get(event, "availability").unwrap_or(u64::MAX) as i64)
            .clamp(-1, 2)
            .to_string(),
        minutes.join(","),
    ];
    columns
        .map(|column| column.replace([COLUMN, RECORD], " "))
        .join(&COLUMN.to_string())
}

/// Whether a kept event differs from what was read or saved.
pub(super) fn changed(event: Id) -> bool {
    let kind = runtime::class_named("EKEvent");
    runtime::send(event, "isKindOfClass:", &[kind]) & 0xFF != 0 && written(event) != text_of(event, SAVED)
}

// ----- Saving and removing -----

/// The occurrence an event stands for, as Android names it; empty for a new one.
fn occurrence(event: Id) -> String {
    date_of(event, "occurrenceDate").map_or(String::new(), |date| milliseconds(date).to_string())
}

pub(super) fn save(event: Id, span: isize, error: *mut Id) -> bool {
    if event == 0 || object_of(event, "calendar") == 0 {
        return fail(error, NO_CALENDAR);
    }
    let Some(start) = date_of(event, "startDate") else {
        return fail(error, NO_START_DATE);
    };
    let Some(end) = date_of(event, "endDate") else {
        return fail(error, NO_END_DATE);
    };
    if end < start {
        return fail(error, DATES_INVERTED);
    }
    // With "add only" a game may make events, never change them.
    let adding_only = status(EVENT) == WRITE_ONLY;
    if !(status(EVENT) == FULL_ACCESS || adding_only && number_of(event).is_empty()) {
        return fail(error, NOT_AUTHORIZED);
    }
    let calendar = object_of(event, "calendar");
    if property_get(calendar, "allowsContentModifications").unwrap_or(0) == 0 {
        return fail(error, CALENDAR_READ_ONLY);
    }
    // The event as it was read or last saved goes along: only what differs from it is written.
    let payload = format!(
        "{}{COLUMN}{span}{COLUMN}{}{RECORD}{}",
        written(event),
        occurrence(event),
        text_of(event, SAVED)
    );
    let Some(number) = ask("save", &[&payload]) else {
        return fail(error, INTERNAL_FAILURE);
    };
    let identifier = identifier_of(&number);
    for key in [
        "eventIdentifier",
        "calendarItemIdentifier",
        "calendarItemExternalIdentifier",
    ] {
        put_text(event, key, &identifier);
    }
    put_date(event, "occurrenceDate", start);
    put_text(event, SAVED, &written(event));
    true
}

pub(super) fn remove(event: Id, span: isize, error: *mut Id) -> bool {
    if status(EVENT) != FULL_ACCESS {
        return fail(error, NOT_AUTHORIZED);
    }
    let number = if event == 0 { String::new() } else { number_of(event) };
    let done = !number.is_empty() && ask("remove", &[&number, &span.to_string(), &occurrence(event)]).is_some();
    if !done {
        return fail(error, INTERNAL_FAILURE);
    }
    property_set_object(event, SAVED, 0);
    true
}
