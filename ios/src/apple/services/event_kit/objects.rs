//! EventKit's objects: events, reminders, calendars, sources, alarms and places.
//!
//! Used by `super::register`, `super::events` and `super::reminders`. Uses `apple::shared`, `services::extras`
//! and `super::events` to tell whether an event was changed.
//!
//! Main parts, in order: the classes' table, `register`, new objects, items, reminders, and alarms.

use super::events;
use super::{identifier, list_of, new_of, object_of, put_date, put_list, put_number, put_text, text_of};
use super::{EVENT, REMINDER};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The text a saved event was read or written as, to tell what the game changed.
pub(super) const SAVED: &str = "savedAs";

const OBJECTS: &[Described] = &[
    Described {
        name: "EKObject",
        ..BARE
    },
    Described {
        name: "EKCalendarItem",
        parent: "EKObject",
        properties: &[
            ("title", Kind::Text("")),
            ("location", Kind::Copied),
            ("notes", Kind::Copied),
            ("URL", Kind::Copied),
            ("calendar", Kind::Strong),
            ("alarms", Kind::Copied),
            ("recurrenceRules", Kind::Copied),
            ("timeZone", Kind::Copied),
            ("attendees", Kind::Copied),
            ("creationDate", Kind::Copied),
            ("lastModifiedDate", Kind::Copied),
            ("calendarItemIdentifier", Kind::Copied),
            ("calendarItemExternalIdentifier", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "EKEvent",
        parent: "EKCalendarItem",
        properties: &[
            ("startDate", Kind::Copied),
            ("endDate", Kind::Copied),
            ("allDay", Kind::Flag(false)),
            ("availability", Kind::Whole(-1)),
            ("status", Kind::Whole(0)),
            ("eventIdentifier", Kind::Copied),
            ("occurrenceDate", Kind::Copied),
            ("structuredLocation", Kind::Copied),
            ("organizer", Kind::Strong),
            ("birthdayContactIdentifier", Kind::Copied),
            ("detached", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "EKReminder",
        parent: "EKCalendarItem",
        properties: &[
            ("priority", Kind::Whole(0)),
            ("completed", Kind::Flag(false)),
            ("completionDate", Kind::Copied),
            ("dueDateComponents", Kind::Copied),
            ("startDateComponents", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "EKCalendar",
        parent: "EKObject",
        properties: &[
            ("title", Kind::Text("")),
            ("type", Kind::Whole(0)),
            ("allowsContentModifications", Kind::Flag(true)),
            ("source", Kind::Strong),
            ("CGColor", Kind::Strong),
            ("calendarIdentifier", Kind::Copied),
            ("immutable", Kind::Flag(false)),
            ("subscribed", Kind::Flag(false)),
            ("allowedEntityTypes", Kind::Whole(1)),
            ("supportedEventAvailabilities", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "EKSource",
        parent: "EKObject",
        properties: &[
            ("sourceIdentifier", Kind::Copied),
            ("sourceType", Kind::Whole(0)),
            ("title", Kind::Text("")),
        ],
        ..BARE
    },
    Described {
        name: "EKAlarm",
        parent: "EKObject",
        properties: &[
            ("relativeOffset", Kind::Real(0.0)),
            ("absoluteDate", Kind::Copied),
            ("proximity", Kind::Whole(0)),
            ("type", Kind::Whole(0)),
            ("structuredLocation", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "EKStructuredLocation",
        parent: "EKObject",
        properties: &[
            ("title", Kind::Copied),
            ("geoLocation", Kind::Strong),
            ("radius", Kind::Real(0.0)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(OBJECTS);
    let class = runtime::class_named;
    methods(
        class("EKObject"),
        &[
            ("hasChanges", has_changes as usize),
            ("isNew", is_new as usize),
            ("refresh", refresh as usize),
            ("reset", ignore as usize),
            ("rollback", ignore as usize),
        ],
    );
    methods(
        class("EKCalendarItem"),
        &[
            ("init", init_item as usize),
            ("addAlarm:", add_alarm as usize),
            ("removeAlarm:", remove_alarm as usize),
            ("addRecurrenceRule:", add_rule as usize),
            ("removeRecurrenceRule:", remove_rule as usize),
            ("hasAlarms", has_alarms as usize),
            ("hasRecurrenceRules", has_rules as usize),
            ("hasAttendees", has_attendees as usize),
            ("hasNotes", has_notes as usize),
        ],
    );
    methods(class("EKEvent"), &[("compareStartDateWithEvent:", compare as usize)]);
    methods(
        class("EKReminder"),
        &[
            ("setCompleted:", set_completed as usize),
            ("setCompletionDate:", set_completion as usize),
        ],
    );
    methods(class("EKCalendar"), &[("init", init_calendar as usize)]);
    methods(class("EKAlarm"), &[("copyWithZone:", copy_alarm as usize)]);
    class_methods(class("EKEvent"), &[("eventWithEventStore:", new_event as usize)]);
    class_methods(
        class("EKReminder"),
        &[("reminderWithEventStore:", new_reminder as usize)],
    );
    class_methods(
        class("EKCalendar"),
        &[
            ("calendarForEntityType:eventStore:", new_calendar as usize),
            ("calendarWithEventStore:", new_event_calendar as usize),
        ],
    );
    class_methods(
        class("EKAlarm"),
        &[
            ("alarmWithRelativeOffset:", alarm_after as usize),
            ("alarmWithAbsoluteDate:", alarm_at as usize),
        ],
    );
    class_methods(class("EKStructuredLocation"), &[("locationWithTitle:", place as usize)]);
    for name in [
        "EKEvent",
        "EKReminder",
        "EKCalendar",
        "EKSource",
        "EKAlarm",
        "EKStructuredLocation",
        "EKRecurrenceRule",
        "EKRecurrenceEnd",
        "EKRecurrenceDayOfWeek",
    ] {
        sweeper::sweep_releasing_class(class(name), |_| {});
    }
}

// ----- New objects -----

extern "C" fn init_item(this: Id, _: Sel) -> Id {
    put_list(this, "alarms", &[]);
    put_list(this, "recurrenceRules", &[]);
    // The zone by its name: the system's own object would follow later changes of the phone.
    let zones = runtime::class_named("NSTimeZone");
    let name = runtime::send(runtime::send(zones, "systemTimeZone", &[]), "name", &[]);
    let zone = runtime::send(zones, "timeZoneWithName:", &[name]);
    property_set_object(this, "timeZone", zone);
    put_text(this, "calendarItemIdentifier", &identifier());
    put_text(this, "calendarItemExternalIdentifier", &identifier());
    this
}

extern "C" fn init_calendar(this: Id, _: Sel) -> Id {
    put_text(this, "calendarIdentifier", &identifier());
    this
}

extern "C" fn new_event(_this: Class, _: Sel, _store: Id) -> Id {
    counted::autorelease(new_of("EKEvent"))
}

extern "C" fn new_reminder(_this: Class, _: Sel, _store: Id) -> Id {
    counted::autorelease(new_of("EKReminder"))
}

extern "C" fn new_calendar(_this: Class, _: Sel, entity: isize, _store: Id) -> Id {
    let made = new_of("EKCalendar");
    put_number(made, "allowedEntityTypes", if entity == REMINDER { 2 } else { 1 });
    counted::autorelease(made)
}

extern "C" fn new_event_calendar(this: Class, selector: Sel, store: Id) -> Id {
    new_calendar(this, selector, EVENT, store)
}

extern "C" fn place(_this: Class, _: Sel, title: Id) -> Id {
    let made = new_of("EKStructuredLocation");
    property_set_object(made, "title", title);
    counted::autorelease(made)
}

// ----- Items -----

/// Events and reminders tell whether they differ from what is kept; a new one always does.
extern "C" fn has_changes(this: Id, _: Sel) -> bool {
    match object_of(this, SAVED) {
        0 => true,
        _ => events::changed(this),
    }
}

extern "C" fn is_new(this: Id, _: Sel) -> bool {
    object_of(this, SAVED) == 0
}

/// Whether the object is still good to use.
extern "C" fn refresh(this: Id, _: Sel) -> bool {
    object_of(this, SAVED) != 0
}

extern "C" fn ignore(_this: Id, _: Sel) {}

fn add_to(item: Id, key: &'static str, entry: Id) {
    if entry == 0 {
        return;
    }
    let mut entries = list_of(item, key);
    entries.push(entry);
    put_list(item, key, &entries);
}

fn remove_from(item: Id, key: &'static str, entry: Id) {
    let mut entries = list_of(item, key);
    entries.retain(|&known| known != entry);
    put_list(item, key, &entries);
}

extern "C" fn add_alarm(this: Id, _: Sel, alarm: Id) {
    add_to(this, "alarms", alarm);
}

extern "C" fn remove_alarm(this: Id, _: Sel, alarm: Id) {
    remove_from(this, "alarms", alarm);
}

extern "C" fn add_rule(this: Id, _: Sel, rule: Id) {
    add_to(this, "recurrenceRules", rule);
}

extern "C" fn remove_rule(this: Id, _: Sel, rule: Id) {
    remove_from(this, "recurrenceRules", rule);
}

extern "C" fn has_alarms(this: Id, _: Sel) -> bool {
    !list_of(this, "alarms").is_empty()
}

extern "C" fn has_rules(this: Id, _: Sel) -> bool {
    !list_of(this, "recurrenceRules").is_empty()
}

extern "C" fn has_attendees(this: Id, _: Sel) -> bool {
    !list_of(this, "attendees").is_empty()
}

extern "C" fn has_notes(this: Id, _: Sel) -> bool {
    !text_of(this, "notes").is_empty()
}

/// `NSComparisonResult` of two events' starts.
extern "C" fn compare(this: Id, _: Sel, other: Id) -> isize {
    let start = |event: Id| {
        let date = if event == 0 { 0 } else { object_of(event, "startDate") };
        if date == 0 {
            0.0
        } else {
            extras::date_value(date)
        }
    };
    match start(this).total_cmp(&start(other)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

// ----- Reminders -----

extern "C" fn set_completed(this: Id, _: Sel, completed: bool) {
    let done = object_of(this, "completionDate") != 0;
    if completed && !done {
        put_date(this, "completionDate", extras::now_since_2001());
    } else if !completed {
        property_set_object(this, "completionDate", 0);
    }
    put_number(this, "completed", i64::from(completed));
}

extern "C" fn set_completion(this: Id, _: Sel, date: Id) {
    property_set_object(this, "completionDate", date);
    put_number(this, "completed", i64::from(date != 0));
}

// ----- Alarms -----

/// An alarm `offset` seconds from the start, owned by the caller.
pub(super) fn alarm(offset: f64) -> Id {
    let made = new_of("EKAlarm");
    property_set(made, "relativeOffset", offset.to_bits());
    made
}

extern "C" fn alarm_after(_this: Class, _: Sel, offset: f64) -> Id {
    counted::autorelease(alarm(offset))
}

extern "C" fn alarm_at(_this: Class, _: Sel, date: Id) -> Id {
    let made = new_of("EKAlarm");
    property_set_object(made, "absoluteDate", date);
    counted::autorelease(made)
}

extern "C" fn copy_alarm(this: Id, _: Sel, _zone: usize) -> Id {
    let made = new_of("EKAlarm");
    for key in ["absoluteDate", "structuredLocation"] {
        property_set_object(made, key, object_of(this, key));
    }
    for key in ["relativeOffset", "proximity", "type"] {
        if let Some(value) = property_get(this, key) {
            property_set(made, key, value);
        }
    }
    made
}
