//! The calendar view's date arithmetic: months, day numbers and date components.
//!
//! Used by `super` and its parts. Uses `core_data::{dates, string}`, `controls::helpers` and
//! `apple_objects::runtime`.
//!
//! Days are counted from 1970 in the view's own calendar, so that comparing and stepping are plain numbers.
//!
//! Main parts, in order: the calendar, months, and `NSDateComponents`.

use crate::apple::core_data::dates::{cal_date, cal_wall, kind_of, weekday_of, CalDate, Kind, UNDEFINED};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const DAY_SECONDS: f64 = 86_400.0;
/// `NSCalendarUnit` era, year, month and day.
const DATE_UNITS: usize = 2 | 4 | 8 | 16;

pub(super) fn kind(calendar: Id) -> Kind {
    let name = runtime::send(calendar, "calendarIdentifier", &[]);
    let found = if name == 0 { None } else { kind_of(&string::get(name)) };
    found.unwrap_or(Kind::Gregorian)
}

pub(super) fn date_of(kind: Kind, days: i64) -> CalDate {
    cal_date(kind, days as f64 * DAY_SECONDS + DAY_SECONDS / 2.0)
}

pub(super) fn day_number(kind: Kind, era: i64, year: i64, month: i64, day: i64) -> i64 {
    (cal_wall(kind, era, year, month, day, 0, 0, 0, 0) / DAY_SECONDS).floor() as i64
}

/// The first day of the month `step` months after the one holding `days`.
pub(super) fn month_start(kind: Kind, days: i64, step: i64) -> i64 {
    let date = date_of(kind, days);
    day_number(kind, date.era, date.year, date.month + step, 1)
}

/// How many cells of the first week stand before the month's first day.
pub(super) fn lead(calendar: Id, start: i64) -> i64 {
    let first = runtime::send(calendar, "firstWeekday", &[]) as i64;
    (weekday_of(start) - first).rem_euclid(7)
}

/// The day an `NSDate` falls on in the calendar.
pub(super) fn day_of_date(calendar: Id, date: Id) -> i64 {
    let parts = runtime::send(calendar, "components:fromDate:", &[DATE_UNITS, date]);
    day_of_components(kind(calendar), parts).unwrap_or(0)
}

pub(super) fn today(calendar: Id) -> i64 {
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    day_of_date(calendar, now)
}

fn part(components: Id, name: &str) -> Option<i64> {
    let value = runtime::send(components, name, &[]) as i64;
    (value != UNDEFINED).then_some(value)
}

/// The day the components name; a missing day means the month's first.
pub(super) fn day_of_components(kind: Kind, components: Id) -> Option<i64> {
    if components == 0 {
        return None;
    }
    let year = part(components, "year")?;
    let month = part(components, "month")?;
    let day = part(components, "day").unwrap_or(1);
    // Calendars with one era in use need none said.
    let era = part(components, "era").unwrap_or_else(|| date_of(kind, 20_000).era);
    Some(day_number(kind, era, year, month, day))
}

/// The components of a day, autoreleased.
pub(super) fn components_of_day(calendar: Id, days: i64) -> Id {
    let date = date_of(kind(calendar), days);
    let made = runtime::send(runtime::class_named("NSDateComponents"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    runtime::send(made, "setCalendar:", &[calendar]);
    runtime::send(made, "setEra:", &[date.era as usize]);
    runtime::send(made, "setYear:", &[date.year as usize]);
    runtime::send(made, "setMonth:", &[date.month as usize]);
    runtime::send(made, "setDay:", &[date.day as usize]);
    counted::autorelease(made)
}
