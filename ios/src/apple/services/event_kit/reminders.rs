//! Reminders. Android has no store of them, so each game keeps its own in a file of its own.
//!
//! Used by `super::store`. Uses `super::objects` and `super::recurrence`. The player's question is asked as
//! for Apple's reminders; nothing other apps made is seen.
//!
//! Main parts, in order: the file, a reminder as a line and back, the calendar, and saving, removing and
//! finding.

use std::io::Write;
use std::sync::{Mutex, MutexGuard};

use super::objects::{alarm, SAVED};
use super::{
    date_of, fail, list_of, new_of, object_of, put_date, put_list, put_number, put_text, recurrence, status, text_of,
    COLUMN, FULL_ACCESS, INTERNAL_FAILURE, NOT_AUTHORIZED, NO_CALENDAR, RECORD, REMINDER,
};
use crate::apple::core_data::foundation::bundle;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// The identifier of the one list of reminders.
pub(super) const CALENDAR: &str = "reminders";
/// The parts of `NSDateComponents` a reminder keeps.
const PARTS: [(&str, &str); 6] = [
    ("year", "setYear:"),
    ("month", "setMonth:"),
    ("day", "setDay:"),
    ("hour", "setHour:"),
    ("minute", "setMinute:"),
    ("second", "setSecond:"),
];

/// The lines of the file as last read or written.
static LINES: Mutex<Option<Vec<String>>> = Mutex::new(None);

fn file() -> String {
    format!("{}/Library/Preferences/gamebridge-reminder-list.txt", bundle::home())
}

fn lines() -> MutexGuard<'static, Option<Vec<String>>> {
    let mut lines = LINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if lines.is_none() {
        *lines = read();
    }
    lines
}

/// The lines in the file; `None` when it is there and can't be read, so that it is never written over.
fn read() -> Option<Vec<String>> {
    let text = match std::fs::read_to_string(file()) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            crate::log!("reminders: the file can't be read: {error}");
            return None;
        }
    };
    let lines = text.split(RECORD).filter(|line| !line.is_empty());
    Some(lines.map(str::to_string).collect())
}

/// Changes the lines: the file is written anew and put in the old one's place in one step, and only then are
/// the lines kept here changed.
fn write(change: impl FnOnce(&mut Vec<String>)) -> bool {
    let mut lines = lines();
    let Some(kept) = lines.as_ref() else {
        return false;
    };
    let mut new = kept.clone();
    change(&mut new);
    if new == *kept {
        return true;
    }
    if let Err(error) = replace(&file(), &new.join(&RECORD.to_string())) {
        crate::log!("reminders: the file can't be written: {error}");
        return false;
    }
    *lines = Some(new);
    true
}

fn replace(path: &str, text: &str) -> std::io::Result<()> {
    let temporary = format!("{path}.part");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)
}

// ----- A reminder as a line -----

fn components_text(components: Id) -> String {
    if components == 0 {
        return String::new();
    }
    PARTS
        .map(|(part, _)| {
            let number = runtime::send(components, part, &[]) as isize;
            if number == isize::MAX {
                String::new()
            } else {
                number.to_string()
            }
        })
        .join(",")
}

/// `NSDateComponents` owned by the caller, nil for no text.
fn components_of(text: &str) -> Id {
    if text.is_empty() {
        return 0;
    }
    let made = new_of("NSDateComponents");
    for (value, (_, setter)) in text.split(',').zip(PARTS) {
        if let Ok(number) = value.parse::<isize>() {
            runtime::send(made, setter, &[number as usize]);
        }
    }
    made
}

fn alarm_text(alarm: Id) -> String {
    match date_of(alarm, "absoluteDate") {
        Some(date) => format!("a{date}"),
        None => f64::from_bits(property_get(alarm, "relativeOffset").unwrap_or(0)).to_string(),
    }
}

fn line(reminder: Id, identifier: &str) -> String {
    let columns = [
        identifier.to_string(),
        text_of(reminder, "title"),
        text_of(reminder, "notes"),
        property_get(reminder, "priority").unwrap_or(0).to_string(),
        date_of(reminder, "completionDate").map_or(String::new(), |date| date.to_string()),
        components_text(object_of(reminder, "dueDateComponents")),
        components_text(object_of(reminder, "startDateComponents")),
        list_of(reminder, "alarms")
            .into_iter()
            .map(alarm_text)
            .collect::<Vec<_>>()
            .join(";"),
        list_of(reminder, "recurrenceRules")
            .first()
            .map_or(String::new(), |&rule| recurrence::text_of_rule(rule)),
    ];
    columns
        .map(|column| column.replace([COLUMN, RECORD], " "))
        .join(&COLUMN.to_string())
}

/// A reminder of a line, owned by the pool.
fn reminder(line: &str) -> Id {
    let columns: Vec<&str> = line.split(COLUMN).collect();
    let column = |place: usize| columns.get(place).copied().unwrap_or("");
    let made = new_of("EKReminder");
    put_text(made, "calendarItemIdentifier", column(0));
    put_text(made, "calendarItemExternalIdentifier", column(0));
    put_text(made, "title", column(1));
    if !column(2).is_empty() {
        put_text(made, "notes", column(2));
    }
    put_number(made, "priority", column(3).parse().unwrap_or(0));
    if let Ok(date) = column(4).parse() {
        put_date(made, "completionDate", date);
        put_number(made, "completed", 1);
    }
    property_set_new(made, "dueDateComponents", components_of(column(5)));
    property_set_new(made, "startDateComponents", components_of(column(6)));
    let alarms: Vec<Id> = column(7)
        .split(';')
        .filter_map(|text| match text.strip_prefix('a') {
            Some(date) => {
                let made = alarm(0.0);
                put_date(made, "absoluteDate", date.parse().ok()?);
                Some(made)
            }
            None => text.parse().ok().map(alarm),
        })
        .collect();
    put_list(made, "alarms", &alarms);
    alarms.into_iter().for_each(counted::release);
    property_set_object(made, "recurrenceRules", recurrence::rules_of_text(column(8)));
    property_set_new(made, "calendar", calendar_object());
    put_text(made, SAVED, line);
    counted::autorelease(made)
}

// ----- The calendar -----

/// The list of reminders, owned by the caller.
fn calendar_object() -> Id {
    let made = new_of("EKCalendar");
    put_text(made, "calendarIdentifier", CALENDAR);
    put_text(made, "title", "Reminders");
    put_number(made, "allowedEntityTypes", 2);
    let source = new_of("EKSource");
    put_text(source, "title", "Local");
    put_text(source, "sourceIdentifier", "LOCAL:Local");
    property_set_new(made, "source", source);
    made
}

pub(super) fn calendar() -> Id {
    if status(REMINDER) != FULL_ACCESS {
        return 0;
    }
    counted::autorelease(calendar_object())
}

// ----- Saving, removing and finding -----

pub(super) fn save(item: Id, error: *mut Id) -> bool {
    if item == 0 || object_of(item, "calendar") == 0 {
        return fail(error, NO_CALENDAR);
    }
    if status(REMINDER) != FULL_ACCESS {
        return fail(error, NOT_AUTHORIZED);
    }
    let identifier = text_of(item, "calendarItemIdentifier");
    let new = line(item, &identifier);
    let prefix = format!("{identifier}{COLUMN}");
    let kept = write(|lines| match lines.iter_mut().find(|line| line.starts_with(&prefix)) {
        Some(old) => old.clone_from(&new),
        None => lines.push(new.clone()),
    });
    if !kept {
        return fail(error, INTERNAL_FAILURE);
    }
    put_text(item, SAVED, &new);
    true
}

pub(super) fn remove(item: Id, error: *mut Id) -> bool {
    if status(REMINDER) != FULL_ACCESS {
        return fail(error, NOT_AUTHORIZED);
    }
    if item == 0 {
        return fail(error, INTERNAL_FAILURE);
    }
    let prefix = format!("{}{COLUMN}", text_of(item, "calendarItemIdentifier"));
    let mut found = false;
    let written = write(|lines| {
        let before = lines.len();
        lines.retain(|line| !line.starts_with(&prefix));
        found = lines.len() < before;
    });
    if !found || !written {
        return fail(error, INTERNAL_FAILURE);
    }
    property_set_object(item, SAVED, 0);
    true
}

/// Every reminder the game keeps.
pub(super) fn all() -> Vec<Id> {
    if status(REMINDER) != FULL_ACCESS {
        return Vec::new();
    }
    let lines = lines().clone().unwrap_or_default();
    lines.iter().map(|line| reminder(line)).collect()
}
