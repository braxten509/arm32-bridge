//! `EKRecurrenceRule` and its parts, and the `RRULE` text a calendar keeps them as.
//!
//! Used by `super::register` and `super::events`. Uses `apple::shared` and `core_data`.
//!
//! Main parts, in order: the classes' table and `register`, making the objects, the rule's text, reading
//! such a text, and descriptions.

use super::{date_of, list, list_of, new_of, object_of, put_date, put_list, put_number};
use crate::apple::core_data::dates::calendar_math::{civil_from_days, days_from_civil};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Days from 1970 to 2001.
const DAYS_TO_2001: i64 = 11_323;
const DAY_NAMES: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
const FREQUENCIES: [&str; 4] = ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"];
/// The lists of numbers of a rule, and the names a calendar keeps them under.
const NUMBER_LISTS: [(&str, &str); 5] = [
    ("daysOfTheMonth", "BYMONTHDAY"),
    ("daysOfTheYear", "BYYEARDAY"),
    ("weeksOfTheYear", "BYWEEKNO"),
    ("monthsOfTheYear", "BYMONTH"),
    ("setPositions", "BYSETPOS"),
];

const RULES: &[Described] = &[
    Described {
        name: "EKRecurrenceRule",
        properties: &[
            ("frequency", Kind::Whole(0)),
            ("interval", Kind::Whole(1)),
            ("firstDayOfTheWeek", Kind::Whole(2)),
            ("daysOfTheWeek", Kind::Copied),
            ("daysOfTheMonth", Kind::Copied),
            ("daysOfTheYear", Kind::Copied),
            ("weeksOfTheYear", Kind::Copied),
            ("monthsOfTheYear", Kind::Copied),
            ("setPositions", Kind::Copied),
            ("recurrenceEnd", Kind::Copied),
            ("calendarIdentifier", Kind::Text("gregorian")),
        ],
        ..BARE
    },
    Described {
        name: "EKRecurrenceEnd",
        properties: &[("endDate", Kind::Copied), ("occurrenceCount", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "EKRecurrenceDayOfWeek",
        properties: &[("dayOfTheWeek", Kind::Whole(0)), ("weekNumber", Kind::Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(RULES);
    let rule = runtime::class_named("EKRecurrenceRule");
    methods(
        rule,
        &[
            ("initRecurrenceWithFrequency:interval:end:", init_simple as usize),
            (
                "initRecurrenceWithFrequency:interval:daysOfTheWeek:daysOfTheMonth:monthsOfTheYear:weeksOfTheYear:daysOfTheYear:setPositions:end:",
                init_full as usize,
            ),
            ("description", rule_description as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    let end = runtime::class_named("EKRecurrenceEnd");
    methods(
        end,
        &[
            ("description", end_description as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    class_methods(
        end,
        &[
            ("recurrenceEndWithEndDate:", end_with_date as usize),
            ("recurrenceEndWithOccurrenceCount:", end_with_count as usize),
        ],
    );
    let day = runtime::class_named("EKRecurrenceDayOfWeek");
    methods(
        day,
        &[
            ("initWithDayOfTheWeek:weekNumber:", init_day as usize),
            ("description", day_description as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    class_methods(
        day,
        &[
            ("dayOfWeek:", day_of_week as usize),
            ("dayOfWeek:weekNumber:", day_of_week_in as usize),
        ],
    );
}

// ----- Making the objects -----

/// Rules and their parts never change, so a copy is the object itself.
extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

fn refuse_interval() {
    collections::raise_named(
        "NSInvalidArgumentException",
        "Interval must be greater than 0".to_string(),
    );
}

extern "C" fn init_simple(this: Id, _: Sel, frequency: isize, interval: isize, end: Id) -> Id {
    if interval <= 0 {
        refuse_interval();
        return 0;
    }
    put_number(this, "frequency", frequency as i64);
    put_number(this, "interval", interval as i64);
    property_set_object(this, "recurrenceEnd", end);
    this
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init_full(
    this: Id,
    selector: Sel,
    frequency: isize,
    interval: isize,
    week_days: Id,
    month_days: Id,
    months: Id,
    weeks: Id,
    year_days: Id,
    positions: Id,
    end: Id,
) -> Id {
    let made = init_simple(this, selector, frequency, interval, end);
    if made != 0 {
        for (key, value) in [
            ("daysOfTheWeek", week_days),
            ("daysOfTheMonth", month_days),
            ("monthsOfTheYear", months),
            ("weeksOfTheYear", weeks),
            ("daysOfTheYear", year_days),
            ("setPositions", positions),
        ] {
            property_set_object(made, key, value);
        }
    }
    made
}

fn end(date: Id, count: i64) -> Id {
    let made = new_of("EKRecurrenceEnd");
    property_set_object(made, "endDate", date);
    put_number(made, "occurrenceCount", count);
    made
}

extern "C" fn end_with_date(_this: Class, _: Sel, date: Id) -> Id {
    counted::autorelease(end(date, 0))
}

extern "C" fn end_with_count(_this: Class, _: Sel, count: usize) -> Id {
    counted::autorelease(end(0, count as i64))
}

extern "C" fn init_day(this: Id, _: Sel, day: isize, week: isize) -> Id {
    put_number(this, "dayOfTheWeek", day as i64);
    put_number(this, "weekNumber", week as i64);
    this
}

fn day(day: i64, week: i64) -> Id {
    let made = new_of("EKRecurrenceDayOfWeek");
    put_number(made, "dayOfTheWeek", day);
    put_number(made, "weekNumber", week);
    made
}

extern "C" fn day_of_week(_this: Class, _: Sel, number: isize) -> Id {
    counted::autorelease(day(number as i64, 0))
}

extern "C" fn day_of_week_in(_this: Class, _: Sel, number: isize, week: isize) -> Id {
    counted::autorelease(day(number as i64, week as i64))
}

// ----- The rule's text -----

fn number(object: Id, key: &'static str) -> i64 {
    property_get(object, key).unwrap_or(0) as i64
}

/// `yyyyMMddTHHmmssZ` of seconds since 2001.
fn stamp(seconds: f64) -> String {
    let seconds = seconds.floor() as i64;
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400) + DAYS_TO_2001);
    let of_day = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

fn unstamp(text: &str) -> Option<f64> {
    let part = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let days = days_from_civil(part(0, 4)?, part(4, 6)?, part(6, 8)?) - DAYS_TO_2001;
    let time = match (part(9, 11), part(11, 13), part(13, 15)) {
        (Some(hour), Some(minute), Some(second)) => hour * 3600 + minute * 60 + second,
        // A date alone ends after its whole day.
        _ => 86_399,
    };
    Some((days * 86_400 + time) as f64)
}

fn day_text(day: Id) -> String {
    let name = DAY_NAMES[(number(day, "dayOfTheWeek").clamp(1, 7) - 1) as usize];
    match number(day, "weekNumber") {
        0 => name.to_string(),
        week => format!("{week}{name}"),
    }
}

/// The `RRULE` of a rule, without the word itself.
pub(super) fn text_of_rule(rule: Id) -> String {
    let frequency = FREQUENCIES[number(rule, "frequency").clamp(0, 3) as usize];
    let interval = property_get(rule, "interval").map_or(1, |value| value as i64);
    let mut parts = vec![format!("FREQ={frequency}"), format!("INTERVAL={interval}")];
    let days: Vec<String> = list_of(rule, "daysOfTheWeek").into_iter().map(day_text).collect();
    if !days.is_empty() {
        parts.push(format!("BYDAY={}", days.join(",")));
    }
    for (key, name) in NUMBER_LISTS {
        let values: Vec<String> = list_of(rule, key)
            .into_iter()
            .map(|value| collections::number_as_i64(value).to_string())
            .collect();
        if !values.is_empty() {
            parts.push(format!("{name}={}", values.join(",")));
        }
    }
    let first = property_get(rule, "firstDayOfTheWeek").map_or(2, |value| value as i64);
    if first != 2 {
        parts.push(format!("WKST={}", DAY_NAMES[(first.clamp(1, 7) - 1) as usize]));
    }
    let end = object_of(rule, "recurrenceEnd");
    if end != 0 {
        match date_of(end, "endDate") {
            Some(date) => parts.push(format!("UNTIL={}", stamp(date))),
            None => parts.push(format!("COUNT={}", number(end, "occurrenceCount"))),
        }
    }
    parts.join(";")
}

// ----- Reading such a text -----

fn weekday(name: &str) -> Option<i64> {
    let place = DAY_NAMES.iter().position(|&known| known == name)?;
    Some(place as i64 + 1)
}

/// The rule of an `RRULE`, owned by the caller; `None` for one EventKit has no words for.
pub(super) fn rule_of_text(text: &str) -> Option<Id> {
    let text = text.strip_prefix("RRULE:").unwrap_or(text);
    let parts: Vec<(&str, &str)> = text.split(';').filter_map(|part| part.split_once('=')).collect();
    let value = |name: &str| parts.iter().find(|(key, _)| *key == name).map(|&(_, value)| value);
    let frequency = FREQUENCIES.iter().position(|&known| Some(known) == value("FREQ"))?;
    let rule = new_of("EKRecurrenceRule");
    put_number(rule, "frequency", frequency as i64);
    let interval = value("INTERVAL").and_then(|text| text.parse().ok()).unwrap_or(1);
    put_number(rule, "interval", interval);
    if let Some(first) = value("WKST").and_then(weekday) {
        put_number(rule, "firstDayOfTheWeek", first);
    }
    if let Some(days) = value("BYDAY") {
        let days: Vec<Id> = days
            .split(',')
            .filter_map(|text| {
                let split = text.len().checked_sub(2)?;
                let (week, name) = (text.get(..split)?, text.get(split..)?);
                Some(day(weekday(name)?, week.parse().unwrap_or(0)))
            })
            .collect();
        put_list(rule, "daysOfTheWeek", &days);
        days.into_iter().for_each(counted::release);
    }
    for (key, name) in NUMBER_LISTS {
        if let Some(values) = value(name) {
            let numbers: Vec<Id> = values
                .split(',')
                .filter_map(|text| text.parse::<i64>().ok())
                .map(collections::number_int)
                .collect();
            put_list(rule, key, &numbers);
            numbers.into_iter().for_each(counted::release);
        }
    }
    let count = value("COUNT").and_then(|text| text.parse::<i64>().ok());
    let until = value("UNTIL").and_then(unstamp);
    if count.is_some() || until.is_some() {
        let made = end(0, count.unwrap_or(0));
        if let Some(until) = until {
            put_date(made, "endDate", until);
        }
        property_set_object(rule, "recurrenceEnd", made);
        counted::release(made);
    }
    Some(rule)
}

// ----- Descriptions -----

fn described(class: &str, object: Id, rest: &str) -> Id {
    counted::autorelease(string::make(&format!("{class} <{object:#x}> {rest}")))
}

extern "C" fn rule_description(this: Id, _: Sel) -> Id {
    described("EKRecurrenceRule", this, &format!("RRULE {}", text_of_rule(this)))
}

extern "C" fn end_description(this: Id, _: Sel) -> Id {
    let rest = match date_of(this, "endDate") {
        Some(date) => format!("{{ UNTIL={} }} ", stamp(date)),
        None => format!("{{ COUNT={} }}", number(this, "occurrenceCount")),
    };
    described("EKRecurrenceEnd", this, &rest)
}

extern "C" fn day_description(this: Id, _: Sel) -> Id {
    described("EKRecurrenceDayOfWeek", this, &format!("{{ {} }}", day_text(this)))
}

/// The autoreleased list of a rule's text, empty for no rule.
pub(super) fn rules_of_text(text: &str) -> Id {
    match rule_of_text(text) {
        Some(rule) => {
            let rules = list(&[rule]);
            counted::release(rule);
            rules
        }
        None => list(&[]),
    }
}
