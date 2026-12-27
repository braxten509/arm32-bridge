//! `NSCalendar` Objective-C class state, component queries, date arithmetic, and registration.
//!
//! Used by `super::register`, `super::components` (for `-date`), and `super::date_formatter` (to
//! inspect calendar settings). Uses sibling `string`, `super::{calendar_math, component_math,
//! components, time_zone}`, `apple::services::extras`, `apple::shared::object`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, `Calendar` state struct, `register` and shared helpers,
//! configuration accessors, and component/date arithmetic Objective-C methods.

use super::super::{language_data, string};
use super::calendar_math::{
    add_months, add_years_checked, cal_date, cal_wall, cal_wall_leap_checked, kind_of, split_wall, wall_of,
    year_months, Kind,
};
use super::component_math::{
    add_components, components_of, components_of_full, difference, wall_from_components_checked, SLOTS, UNIT_CALENDAR,
    UNIT_DAY, UNIT_ERA, UNIT_HOUR, UNIT_MINUTE, UNIT_MONTH, UNIT_QUARTER, UNIT_SECOND, UNIT_SLOTS, UNIT_TIME_ZONE,
    UNIT_WEEK, UNIT_WEEKDAY, UNIT_WEEKDAY_ORDINAL, UNIT_WEEK_OF_MONTH, UNIT_WEEK_OF_YEAR, UNIT_YEAR,
    UNIT_YEAR_FOR_WEEK,
};
use super::components::{components, make_components};
use super::time_zone::{date_seconds, or_default, unix_to_wall, wall_to_unix, zone_offset};
use super::{log_once, SINCE_1970, UNDEFINED};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CALENDAR_INSTANCE_SIZE: usize = 16;
const CALENDAR_SLOT_OFFSET: usize = 8;

pub(super) struct Calendar {
    pub(super) identifier: String,
    pub(super) kind: Kind,
    pub(super) zone: Id,
    pub(super) locale: Id,
    pub(super) first_weekday: i64,
    pub(super) min_days: i64,
}

/// Registers the `NSCalendar` class and all calendar configuration and arithmetic methods.
pub(super) fn register() {
    let calendar_class = define_class("NSCalendar", "NSObject", CALENDAR_INSTANCE_SIZE);
    class_methods(
        calendar_class,
        &[
            ("currentCalendar", calendar_current as usize),
            ("autoupdatingCurrentCalendar", calendar_current as usize),
            ("calendarWithIdentifier:", calendar_with_identifier as usize),
        ],
    );
    methods(
        calendar_class,
        &[
            ("init", calendar_init as usize),
            ("initWithCalendarIdentifier:", calendar_init_with_identifier as usize),
            ("calendarIdentifier", calendar_identifier as usize),
            ("timeZone", calendar_time_zone as usize),
            ("setTimeZone:", calendar_set_time_zone as usize),
            ("locale", calendar_locale as usize),
            ("setLocale:", calendar_set_locale as usize),
            ("firstWeekday", calendar_first_weekday as usize),
            ("setFirstWeekday:", calendar_set_first_weekday as usize),
            ("minimumDaysInFirstWeek", calendar_min_days as usize),
            ("setMinimumDaysInFirstWeek:", calendar_set_min_days as usize),
            ("copyWithZone:", calendar_copy as usize),
            ("components:fromDate:", calendar_components_from_date as usize),
            ("component:fromDate:", calendar_component_from_date as usize),
            ("components:fromDate:toDate:options:", calendar_difference as usize),
            ("dateFromComponents:", calendar_date_from_components as usize),
            (
                "dateByAddingComponents:toDate:options:",
                calendar_date_by_adding as usize,
            ),
            (
                "dateByAddingUnit:value:toDate:options:",
                calendar_date_by_adding_unit as usize,
            ),
            ("startOfDayForDate:", calendar_start_of_day as usize),
            ("isDate:inSameDayAsDate:", calendar_is_same_day as usize),
            ("isDateInToday:", calendar_is_today as usize),
            ("minimumRangeOfUnit:", calendar_minimum_range as usize),
            ("maximumRangeOfUnit:", calendar_maximum_range as usize),
            ("rangeOfUnit:inUnit:forDate:", calendar_range_of_unit as usize),
            (
                "rangeOfUnit:startDate:interval:forDate:",
                calendar_range_start_interval as usize,
            ),
            ("ordinalityOfUnit:inUnit:forDate:", calendar_ordinality as usize),
        ],
    );
}

pub(super) fn calendar(this: Id) -> &'static mut Calendar {
    unsafe {
        let slot = (this + CALENDAR_SLOT_OFFSET) as *mut *mut Calendar;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(new_calendar("gregorian")));
        }
        &mut **slot
    }
}

pub(super) extern "C" fn calendar_current(class: Class, _: Sel) -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    let locale_id = string::get(runtime::send(locale, "localeIdentifier", &[]));
    let preferred = language_data::supplemental::preferred_calendar_for_locale(&locale_id);
    let object = make_calendar(class, &preferred);
    calendar_set_locale(object, 0, locale);
    object
}

pub(super) extern "C" fn calendar_date_from_components(this: Id, _: Sel, component_object: Id) -> Id {
    if component_object == 0 {
        return 0;
    }
    let state = calendar(this);
    let given = components(component_object);
    // A missing era is the one dates fall in today.
    let default_era = cal_date(
        state.kind,
        unix_to_wall(state.zone, extras::now_since_2001() + SINCE_1970),
    )
    .era;
    let Some(wall) = wall_from_components_checked(
        state.kind,
        &given.values,
        given.leap_month,
        state.first_weekday,
        state.min_days,
        default_era,
    ) else {
        return 0;
    };
    let zone = if given.zone != 0 { given.zone } else { state.zone };
    extras::date(wall_to_unix(zone, wall) - SINCE_1970)
}

fn new_calendar(identifier: &str) -> Calendar {
    let kind = kind_of(identifier).unwrap_or(Kind::Gregorian);
    let (first_weekday, min_days) = if kind == Kind::Iso8601 { (2, 4) } else { (1, 1) };
    Calendar {
        identifier: identifier.to_string(),
        kind,
        zone: 0,
        locale: 0,
        first_weekday,
        min_days,
    }
}

fn make_calendar(class: Class, identifier: &str) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe {
        *((object + CALENDAR_SLOT_OFFSET) as *mut *mut Calendar) = Box::into_raw(Box::new(new_calendar(identifier)));
    }
    object
}

extern "C" fn calendar_with_identifier(class: Class, _: Sel, identifier: Id) -> Id {
    let name = string::get(identifier);
    if kind_of(&name).is_none() {
        crate::log!("NSCalendar {name}: not a calendar iOS knows; nil");
        return 0;
    }
    make_calendar(class, &name)
}

extern "C" fn calendar_init_with_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    let name = string::get(identifier);
    if kind_of(&name).is_none() {
        crate::log!("NSCalendar {name}: not a calendar iOS knows; nil");
        return 0;
    }
    unsafe {
        *((this + CALENDAR_SLOT_OFFSET) as *mut *mut Calendar) = Box::into_raw(Box::new(new_calendar(&name)));
    }
    this
}

extern "C" fn calendar_init(this: Id, _: Sel) -> Id {
    calendar(this);
    this
}

extern "C" fn calendar_identifier(this: Id, _: Sel) -> Id {
    string::make(&calendar(this).identifier)
}

extern "C" fn calendar_time_zone(this: Id, _: Sel) -> Id {
    or_default(calendar(this).zone)
}

extern "C" fn calendar_set_time_zone(this: Id, _: Sel, zone: Id) {
    calendar(this).zone = zone;
}

extern "C" fn calendar_locale(this: Id, _: Sel) -> Id {
    match calendar(this).locale {
        0 => runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]),
        locale => locale,
    }
}

extern "C" fn calendar_set_locale(this: Id, _: Sel, locale: Id) {
    let state = calendar(this);
    state.locale = locale;
    if locale != 0 && state.kind != Kind::Iso8601 {
        let locale_id = string::get(runtime::send(locale, "localeIdentifier", &[]));
        let (first_weekday, min_days) = language_data::supplemental::week_rules_for_locale(&locale_id);
        state.first_weekday = first_weekday;
        state.min_days = min_days;
    }
}

extern "C" fn calendar_first_weekday(this: Id, _: Sel) -> isize {
    calendar(this).first_weekday as isize
}

extern "C" fn calendar_set_first_weekday(this: Id, _: Sel, value: isize) {
    calendar(this).first_weekday = (value as i64).clamp(1, 7);
}

extern "C" fn calendar_min_days(this: Id, _: Sel) -> isize {
    calendar(this).min_days as isize
}

extern "C" fn calendar_set_min_days(this: Id, _: Sel, value: isize) {
    calendar(this).min_days = (value as i64).clamp(1, 7);
}

pub(super) extern "C" fn calendar_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let source = calendar(this);
    let copy = make_calendar(runtime::class_named("NSCalendar"), &source.identifier);
    let destination = calendar(copy);
    destination.zone = source.zone;
    destination.locale = source.locale;
    destination.first_weekday = source.first_weekday;
    destination.min_days = source.min_days;
    copy
}

pub(super) fn wall_in(this: Id, date: Id) -> f64 {
    unix_to_wall(calendar(this).zone, date_seconds(date) + SINCE_1970)
}

fn date_from_wall(this: Id, wall: f64) -> Id {
    extras::date(wall_to_unix(calendar(this).zone, wall) - SINCE_1970)
}

pub(super) extern "C" fn calendar_components_from_date(this: Id, _: Sel, units: u64, date: Id) -> Id {
    if date == 0 {
        return 0;
    }
    let state = calendar(this);
    let (all, is_leap_month) = components_of_full(state.kind, wall_in(this, date), state.first_weekday, state.min_days);
    let mut values = [UNDEFINED; SLOTS];
    for (unit, slot) in UNIT_SLOTS {
        if units & unit != 0 {
            values[slot] = all[slot];
        }
    }
    let result = make_components(values);
    if units & UNIT_MONTH != 0 {
        components(result).leap_month = is_leap_month;
    }
    if units & UNIT_CALENDAR != 0 {
        components(result).calendar = this;
    }
    if units & UNIT_TIME_ZONE != 0 {
        components(result).zone = calendar_time_zone(this, 0);
    }
    result
}

extern "C" fn calendar_component_from_date(this: Id, selector: Sel, unit: u64, date: Id) -> isize {
    let result = calendar_components_from_date(this, selector, unit, date);
    UNIT_SLOTS
        .iter()
        .find(|(candidate, _)| *candidate == unit)
        .map(|(_, slot)| components(result).values[*slot] as isize)
        .unwrap_or(0)
}

extern "C" fn calendar_difference(this: Id, _: Sel, units: u64, from: Id, to: Id, _options: u64) -> Id {
    if from == 0 || to == 0 {
        return 0;
    }
    let zone = calendar(this).zone;
    let (from, to) = (date_seconds(from) + SINCE_1970, date_seconds(to) + SINCE_1970);
    let values = difference(calendar(this).kind, units, from, to, &|unix| zone_offset(zone, unix));
    make_components(values)
}

/// How many of each of `units` lie between two times (seconds since 2001), by the calendar `this`.
pub(crate) fn units_between(this: Id, units: &[u64], from: f64, to: f64) -> Vec<i64> {
    let zone = calendar(this).zone;
    let every = units.iter().fold(0, |all, unit| all | unit);
    let values = difference(
        calendar(this).kind,
        every,
        from + SINCE_1970,
        to + SINCE_1970,
        &|unix| zone_offset(zone, unix),
    );
    let told = |unit: &u64| UNIT_SLOTS.iter().find(|(candidate, _)| candidate == unit);
    units
        .iter()
        .map(|unit| told(unit).map_or(0, |&(_, slot)| values[slot]))
        .map(|value| if value == UNDEFINED { 0 } else { value })
        .collect()
}

/// The time (seconds since 2001) that lies `amounts` of units after `from`, by the calendar `this`.
pub(crate) fn time_after(this: Id, amounts: &[(u64, i64)], from: f64) -> f64 {
    let zone = calendar(this).zone;
    let mut values = [UNDEFINED; SLOTS];
    for &(unit, amount) in amounts {
        if let Some(&(_, slot)) = UNIT_SLOTS.iter().find(|(candidate, _)| *candidate == unit) {
            values[slot] = amount;
        }
    }
    add_components(calendar(this).kind, from + SINCE_1970, &values, &|unix| {
        zone_offset(zone, unix)
    }) - SINCE_1970
}

fn add_to_date(this: Id, date: Id, values: &[i64; SLOTS]) -> Id {
    let zone = calendar(this).zone;
    let unix = add_components(calendar(this).kind, date_seconds(date) + SINCE_1970, values, &|unix| {
        zone_offset(zone, unix)
    });
    extras::date(unix - SINCE_1970)
}

extern "C" fn calendar_date_by_adding(this: Id, _: Sel, component_object: Id, date: Id, _options: u64) -> Id {
    if component_object == 0 || date == 0 {
        return 0;
    }
    add_to_date(this, date, &components(component_object).values)
}

extern "C" fn calendar_date_by_adding_unit(this: Id, _: Sel, unit: u64, value: isize, date: Id, _options: u64) -> Id {
    let mut values = [UNDEFINED; SLOTS];
    match UNIT_SLOTS.iter().find(|(candidate, _)| *candidate == unit) {
        Some((_, slot)) => values[*slot] = value as i64,
        None => return 0,
    }
    if date == 0 {
        return 0;
    }
    add_to_date(this, date, &values)
}

extern "C" fn calendar_start_of_day(this: Id, _: Sel, date: Id) -> Id {
    let wall = wall_in(this, date);
    date_from_wall(this, wall_of(split_wall(wall).0, 0, 0, 0, 0))
}

fn same_day(this: Id, first: Id, second: Id) -> bool {
    split_wall(wall_in(this, first)).0 == split_wall(wall_in(this, second)).0
}

extern "C" fn calendar_is_same_day(this: Id, _: Sel, first: Id, second: Id) -> bool {
    first != 0 && second != 0 && same_day(this, first, second)
}

extern "C" fn calendar_is_today(this: Id, _: Sel, date: Id) -> bool {
    date != 0 && same_day(this, date, extras::date(extras::now_since_2001()))
}

/// Computes `rangeOfUnit:inUnit:forDate:` for days in month/year, months in year, and time units.
extern "C" fn calendar_range_of_unit(this: Id, _: Sel, smaller: u64, larger: u64, date: Id) -> string::Range {
    let state = calendar(this);
    let wall = wall_in(this, date);
    let now = cal_date(state.kind, wall);
    let range = |location: i64, length: i64| string::Range {
        location: location as usize,
        length: length as usize,
    };
    let months = year_months(state.kind, now.era, now.year);
    let month_days = || {
        months
            .iter()
            .find(|&&(month, is_leap, _)| month == now.month && is_leap == now.is_leap_month)
            .or_else(|| months.iter().find(|&&(month, _, _)| month == now.month))
            .map(|&(_, _, length)| length)
            .unwrap_or(30)
    };
    match (smaller, larger) {
        (UNIT_DAY, UNIT_MONTH) => range(1, month_days()),
        (UNIT_DAY, UNIT_WEEK_OF_MONTH) => {
            let total_days = month_days();
            let weekday = super::calendar_math::weekday_of(now.days);
            let back = (weekday - state.first_weekday).rem_euclid(7);
            let start = (now.day - back).max(1);
            let end = (now.day - back + 6).min(total_days);
            range(start, (end - start + 1).max(1))
        }
        (UNIT_DAY, UNIT_YEAR) => range(1, months.iter().map(|&(_, _, length)| length).sum()),
        (UNIT_MONTH, UNIT_YEAR) => range(1, months.len() as i64),
        (UNIT_HOUR, UNIT_DAY) => range(0, 24),
        (UNIT_MINUTE, UNIT_HOUR) | (UNIT_SECOND, UNIT_MINUTE) => range(0, 60),
        (UNIT_WEEKDAY, _) => range(1, 7),
        _ => {
            log_once(format!(
                "NSCalendar rangeOfUnit {smaller:#x} inUnit {larger:#x}: not known"
            ));
            range(i64::MAX, i64::MAX)
        }
    }
}

extern "C" fn calendar_minimum_range(_this: Id, _: Sel, unit: u64) -> string::Range {
    let make = |location: usize, length: usize| string::Range { location, length };
    match unit {
        UNIT_ERA => make(0, 2),
        UNIT_YEAR | UNIT_YEAR_FOR_WEEK => make(1, 10_000),
        UNIT_QUARTER => make(1, 4),
        UNIT_MONTH => make(1, 12),
        UNIT_DAY => make(1, 28),
        UNIT_HOUR => make(0, 24),
        UNIT_MINUTE | UNIT_SECOND => make(0, 60),
        UNIT_WEEK | UNIT_WEEK_OF_YEAR => make(1, 52),
        UNIT_WEEK_OF_MONTH | UNIT_WEEKDAY_ORDINAL => make(1, 4),
        UNIT_WEEKDAY => make(1, 7),
        _ => make(usize::MAX, 0),
    }
}

extern "C" fn calendar_maximum_range(_this: Id, _: Sel, unit: u64) -> string::Range {
    let make = |location: usize, length: usize| string::Range { location, length };
    match unit {
        UNIT_ERA => make(0, 2),
        UNIT_YEAR | UNIT_YEAR_FOR_WEEK => make(1, 10_000),
        UNIT_QUARTER => make(1, 4),
        UNIT_MONTH => make(1, 12),
        UNIT_DAY => make(1, 31),
        UNIT_HOUR => make(0, 24),
        UNIT_MINUTE | UNIT_SECOND => make(0, 60),
        UNIT_WEEK | UNIT_WEEK_OF_YEAR => make(1, 53),
        UNIT_WEEK_OF_MONTH => make(1, 6),
        UNIT_WEEKDAY_ORDINAL => make(1, 5),
        UNIT_WEEKDAY => make(1, 7),
        _ => make(usize::MAX, 0),
    }
}

extern "C" fn calendar_range_start_interval(
    this: Id,
    _: Sel,
    unit: u64,
    start_out: *mut Id,
    interval_out: *mut f64,
    date: Id,
) -> bool {
    if date == 0 {
        return false;
    }
    let state = calendar(this);
    let wall = wall_in(this, date);
    let now = cal_date(state.kind, wall);
    let (days, hour, minute, second, _) = split_wall(wall);
    let (start_wall, end_wall) = match unit {
        UNIT_YEAR => {
            let start = cal_wall(state.kind, now.era, now.year, 1, 1, 0, 0, 0, 0);
            (start, add_years_checked(state.kind, start, 1).unwrap_or(start))
        }
        UNIT_QUARTER => {
            let quarter_month = ((now.month - 1) / 3) * 3 + 1;
            let start = cal_wall(state.kind, now.era, now.year, quarter_month, 1, 0, 0, 0, 0);
            (start, add_months(state.kind, start, 3))
        }
        UNIT_MONTH => {
            let start = cal_wall_leap_checked(
                state.kind,
                now.era,
                now.year,
                now.month,
                now.is_leap_month,
                1,
                0,
                0,
                0,
                0,
            )
            .unwrap_or(wall);
            (start, add_months(state.kind, start, 1))
        }
        UNIT_WEEK | UNIT_WEEK_OF_MONTH | UNIT_WEEK_OF_YEAR => {
            let weekday = super::calendar_math::weekday_of(days);
            let back = (weekday - state.first_weekday).rem_euclid(7);
            let start = wall_of(days - back, 0, 0, 0, 0);
            (start, wall_of(days - back + 7, 0, 0, 0, 0))
        }
        UNIT_DAY | UNIT_WEEKDAY => (wall_of(days, 0, 0, 0, 0), wall_of(days + 1, 0, 0, 0, 0)),
        UNIT_HOUR => (wall_of(days, hour, 0, 0, 0), wall_of(days, hour, 0, 0, 0) + 3600.0),
        UNIT_MINUTE => (
            wall_of(days, hour, minute, 0, 0),
            wall_of(days, hour, minute, 0, 0) + 60.0,
        ),
        UNIT_SECOND => (
            wall_of(days, hour, minute, second, 0),
            wall_of(days, hour, minute, second, 0) + 1.0,
        ),
        _ => return false,
    };
    let start_unix = wall_to_unix(state.zone, start_wall);
    let end_unix = wall_to_unix(state.zone, end_wall);
    if !start_out.is_null() {
        unsafe { *start_out = extras::date(start_unix - SINCE_1970) };
    }
    if !interval_out.is_null() {
        unsafe { *interval_out = (end_unix - start_unix).max(0.0) };
    }
    true
}

extern "C" fn calendar_ordinality(this: Id, _: Sel, smaller: u64, larger: u64, date: Id) -> usize {
    if date == 0 {
        return usize::MAX;
    }
    let state = calendar(this);
    let wall = wall_in(this, date);
    let now = cal_date(state.kind, wall);
    let (days, hour, minute, second, _) = split_wall(wall);
    let weekday = super::calendar_math::weekday_of(days);
    let result: Option<i64> = match (smaller, larger) {
        (UNIT_DAY, UNIT_MONTH) => Some(now.day),
        (UNIT_DAY, UNIT_YEAR) => {
            let year_start = split_wall(cal_wall(state.kind, now.era, now.year, 1, 1, 0, 0, 0, 0)).0;
            Some(days - year_start + 1)
        }
        (UNIT_DAY | UNIT_WEEKDAY, UNIT_WEEK | UNIT_WEEK_OF_MONTH | UNIT_WEEK_OF_YEAR) => {
            Some((weekday - state.first_weekday).rem_euclid(7) + 1)
        }
        (UNIT_WEEKDAY, UNIT_MONTH) => Some((now.day - 1) / 7 + 1),
        (UNIT_WEEK | UNIT_WEEK_OF_MONTH, UNIT_MONTH) => {
            let slots = components_of(state.kind, wall, state.first_weekday, state.min_days);
            Some(slots[super::component_math::WEEK_OF_MONTH])
        }
        (UNIT_WEEK | UNIT_WEEK_OF_YEAR, UNIT_YEAR) => {
            let slots = components_of(state.kind, wall, state.first_weekday, state.min_days);
            Some(slots[super::component_math::WEEK_OF_YEAR])
        }
        (UNIT_MONTH, UNIT_YEAR) => Some(now.month),
        (UNIT_MONTH, UNIT_QUARTER) => Some((now.month - 1) % 3 + 1),
        (UNIT_QUARTER, UNIT_YEAR) => Some((now.month - 1) / 3 + 1),
        (UNIT_HOUR, UNIT_DAY) => Some(hour + 1),
        (UNIT_MINUTE, UNIT_HOUR) => Some(minute + 1),
        (UNIT_MINUTE, UNIT_DAY) => Some(hour * 60 + minute + 1),
        (UNIT_SECOND, UNIT_MINUTE) => Some(second + 1),
        (UNIT_SECOND, UNIT_HOUR) => Some(minute * 60 + second + 1),
        (UNIT_SECOND, UNIT_DAY) => Some(hour * 3600 + minute * 60 + second + 1),
        _ => None,
    };
    result
        .filter(|&value| value >= 1)
        .map_or(usize::MAX, |value| value as usize)
}
