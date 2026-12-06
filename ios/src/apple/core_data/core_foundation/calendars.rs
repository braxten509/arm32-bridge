//! CoreFoundation `CFCalendar` bridge and variadic component arithmetic helpers.
//!
//! Used by `super::register` at startup and by the 32-bit bridge (`calendar_compose_values`,
//! `calendar_add_values`, `calendar_decompose_values`, `calendar_difference_values`).
//!
//! Uses `super::dates`, `super::CFRange`, `crate::apple::core_data::{dates, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::libc`, and `crate::loader::symbols`.
//!
//! Main parts, in order: calendar-unit constants, variadic trampolines, `register`, public
//! 32-bit helpers, component-description helpers, and all 21 `CFCalendar*` C entry points.

use std::ffi::{c_char, CStr};
use std::sync::OnceLock;

use super::dates::{
    cf_absolute_time_get_day_of_year, cf_gregorian_date_get_absolute_time, days_in_gregorian_month,
    gregorian_from_absolute, SECONDS_PER_DAY, SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::CFRange;
use crate::apple::core_data::{dates, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const CALENDAR_UNIT_ERA: usize = 1 << 1;
const CALENDAR_UNIT_YEAR: usize = 1 << 2;
const CALENDAR_UNIT_MONTH: usize = 1 << 3;
const CALENDAR_UNIT_DAY: usize = 1 << 4;
const CALENDAR_UNIT_HOUR: usize = 1 << 5;
const CALENDAR_UNIT_MINUTE: usize = 1 << 6;
const CALENDAR_UNIT_SECOND: usize = 1 << 7;
const CALENDAR_UNIT_WEEK: usize = 1 << 8;
const CALENDAR_UNIT_WEEKDAY: usize = 1 << 9;
const CALENDAR_UNIT_WEEKDAY_ORDINAL: usize = 1 << 10;
const CALENDAR_UNIT_QUARTER: usize = 1 << 11;
const CALENDAR_UNIT_WEEK_OF_MONTH: usize = 1 << 12;
const CALENDAR_UNIT_WEEK_OF_YEAR: usize = 1 << 13;
const NOT_FOUND: isize = isize::MAX;

static CALENDAR_TYPE_ID: OnceLock<usize> = OnceLock::new();

// Darwin AArch64 variadic trampolines (count = GP register fixed args; f64 args live in d0/d1).
crate::apple_system::libc::variadic!(ios_cf_calendar_add_components, 4, ios_cf_calendar_add_components_impl);
crate::apple_system::libc::variadic!(ios_cf_calendar_compose_time, 3, ios_cf_calendar_compose_time_impl);
crate::apple_system::libc::variadic!(ios_cf_calendar_decompose_time, 2, ios_cf_calendar_decompose_time_impl);
crate::apple_system::libc::variadic!(
    ios_cf_calendar_component_difference,
    3,
    ios_cf_calendar_component_difference_impl
);

/// Registers all 21 `CFCalendar*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let calendar_class = runtime::class_named("NSCalendar");
    if calendar_class != 0 {
        CALENDAR_TYPE_ID.set(type_ids::register(calendar_class)).ok();
    }

    registry.function("CFCalendarAddComponents", ios_cf_calendar_add_components as usize);
    registry.function("CFCalendarComposeAbsoluteTime", ios_cf_calendar_compose_time as usize);
    registry.function("CFCalendarCopyCurrent", cf_calendar_copy_current as usize);
    registry.function("CFCalendarCopyLocale", cf_calendar_copy_locale as usize);
    registry.function("CFCalendarCopyTimeZone", cf_calendar_copy_time_zone as usize);
    registry.function(
        "CFCalendarCreateWithIdentifier",
        cf_calendar_create_with_identifier as usize,
    );
    registry.function(
        "CFCalendarDecomposeAbsoluteTime",
        ios_cf_calendar_decompose_time as usize,
    );
    registry.function(
        "CFCalendarGetComponentDifference",
        ios_cf_calendar_component_difference as usize,
    );
    registry.function("CFCalendarGetFirstWeekday", cf_calendar_get_first_weekday as usize);
    registry.function("CFCalendarGetIdentifier", cf_calendar_get_identifier as usize);
    registry.function(
        "CFCalendarGetMaximumRangeOfUnit",
        cf_calendar_get_maximum_range_of_unit as usize,
    );
    registry.function(
        "CFCalendarGetMinimumDaysInFirstWeek",
        cf_calendar_get_minimum_days_in_first_week as usize,
    );
    registry.function(
        "CFCalendarGetMinimumRangeOfUnit",
        cf_calendar_get_minimum_range_of_unit as usize,
    );
    registry.function(
        "CFCalendarGetOrdinalityOfUnit",
        cf_calendar_get_ordinality_of_unit as usize,
    );
    registry.function("CFCalendarGetRangeOfUnit", cf_calendar_get_range_of_unit as usize);
    registry.function(
        "CFCalendarGetTimeRangeOfUnit",
        cf_calendar_get_time_range_of_unit as usize,
    );
    registry.function("CFCalendarGetTypeID", cf_calendar_get_type_id as usize);
    registry.function("CFCalendarSetFirstWeekday", cf_calendar_set_first_weekday as usize);
    registry.function("CFCalendarSetLocale", cf_calendar_set_locale as usize);
    registry.function(
        "CFCalendarSetMinimumDaysInFirstWeek",
        cf_calendar_set_minimum_days_in_first_week as usize,
    );
    registry.function("CFCalendarSetTimeZone", cf_calendar_set_time_zone as usize);
}

/// Composes a `CFAbsoluteTime` from a `CFCalendar` component description and integer values.
pub fn calendar_compose_values(calendar: Id, description: &str, values: &[i32]) -> Option<f64> {
    if calendar == 0 {
        return None;
    }
    let components = make_components_from_desc(description, values);
    let date = runtime::send(calendar, "dateFromComponents:", &[components]);
    (date != 0).then(|| dates::date_seconds(date))
}

/// Adds component deltas described by `description` and `values` to `at` in `calendar`.
pub fn calendar_add_values(calendar: Id, at: f64, options: usize, description: &str, values: &[i32]) -> Option<f64> {
    if calendar == 0 {
        return None;
    }
    let components = make_components_from_desc(description, values);
    let base_date = extras::date(at);
    let updated = runtime::send(
        calendar,
        "dateByAddingComponents:toDate:options:",
        &[components, base_date, options],
    );
    (updated != 0).then(|| dates::date_seconds(updated))
}

/// Decomposes `at` in `calendar` into one integer per character of `description`.
pub fn calendar_decompose_values(calendar: Id, at: f64, description: &str) -> Option<Vec<i32>> {
    if calendar == 0 {
        return None;
    }
    let mask = description_unit_mask(description);
    let date = extras::date(at);
    let components = runtime::send(calendar, "components:fromDate:", &[mask, date]);
    if components == 0 {
        return None;
    }
    Some(extract_components_for_desc(components, description))
}

/// Computes component differences from `start` to `end` in `calendar` for `description`.
pub fn calendar_difference_values(
    calendar: Id,
    start: f64,
    end: f64,
    options: usize,
    description: &str,
) -> Option<Vec<i32>> {
    if calendar == 0 {
        return None;
    }
    let mask = description_unit_mask(description);
    let start_date = extras::date(start);
    let end_date = extras::date(end);
    let components = runtime::send(
        calendar,
        "components:fromDate:toDate:options:",
        &[mask, start_date, end_date, options],
    );
    if components == 0 {
        return None;
    }
    Some(extract_components_for_desc(components, description))
}

fn description_unit_mask(description: &str) -> usize {
    let mut mask = 0usize;
    for byte in description.bytes() {
        mask |= match byte {
            b'G' => CALENDAR_UNIT_ERA,
            b'y' | b'Y' => CALENDAR_UNIT_YEAR,
            b'M' => CALENDAR_UNIT_MONTH,
            b'd' => CALENDAR_UNIT_DAY,
            b'H' => CALENDAR_UNIT_HOUR,
            b'm' => CALENDAR_UNIT_MINUTE,
            b's' => CALENDAR_UNIT_SECOND,
            b'w' => CALENDAR_UNIT_WEEK_OF_YEAR | CALENDAR_UNIT_WEEK,
            b'W' => CALENDAR_UNIT_WEEK_OF_MONTH,
            b'E' => CALENDAR_UNIT_WEEKDAY,
            b'Q' => CALENDAR_UNIT_QUARTER,
            _ => 0,
        };
    }
    mask
}

fn make_components_from_desc(description: &str, values: &[i32]) -> Id {
    let instance = runtime::send(runtime::class_named("NSDateComponents"), "alloc", &[]);
    let components = runtime::send(instance, "init", &[]);
    for (byte, &value) in description.bytes().zip(values.iter()) {
        let selector = match byte {
            b'G' => Some("setEra:"),
            b'y' | b'Y' => Some("setYear:"),
            b'M' => Some("setMonth:"),
            b'd' => Some("setDay:"),
            b'H' => Some("setHour:"),
            b'm' => Some("setMinute:"),
            b's' => Some("setSecond:"),
            b'w' => Some("setWeekOfYear:"),
            b'W' => Some("setWeekOfMonth:"),
            b'E' => Some("setWeekday:"),
            b'Q' => Some("setQuarter:"),
            _ => None,
        };
        if let Some(name) = selector {
            runtime::send(components, name, &[value as isize as usize]);
        }
    }
    components
}

fn extract_components_for_desc(components: Id, description: &str) -> Vec<i32> {
    description
        .bytes()
        .map(|byte| {
            let selector = match byte {
                b'G' => Some("era"),
                b'y' | b'Y' => Some("year"),
                b'M' => Some("month"),
                b'd' => Some("day"),
                b'H' => Some("hour"),
                b'm' => Some("minute"),
                b's' => Some("second"),
                b'w' => Some("weekOfYear"),
                b'W' => Some("weekOfMonth"),
                b'E' => Some("weekday"),
                b'Q' => Some("quarter"),
                _ => None,
            };
            selector.map_or(0, |name| runtime::send(components, name, &[]) as isize as i32)
        })
        .collect()
}

fn read_description(pointer: *const c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned())
}

#[no_mangle]
extern "C" fn ios_cf_calendar_add_components_impl(
    calendar: Id,
    at_pointer: *mut f64,
    options: usize,
    description_pointer: *const c_char,
    arguments: *const u64,
) -> bool {
    if at_pointer.is_null() {
        return false;
    }
    let Some(description) = read_description(description_pointer) else {
        return false;
    };
    let values: Vec<i32> = (0..description.len())
        .map(|index| unsafe { *arguments.add(index) } as i32)
        .collect();
    let current = unsafe { *at_pointer };
    match calendar_add_values(calendar, current, options, &description, &values) {
        Some(updated) => {
            unsafe { *at_pointer = updated };
            true
        }
        None => false,
    }
}

#[no_mangle]
extern "C" fn ios_cf_calendar_compose_time_impl(
    calendar: Id,
    at_pointer: *mut f64,
    description_pointer: *const c_char,
    arguments: *const u64,
) -> bool {
    if at_pointer.is_null() {
        return false;
    }
    let Some(description) = read_description(description_pointer) else {
        return false;
    };
    let values: Vec<i32> = (0..description.len())
        .map(|index| unsafe { *arguments.add(index) } as i32)
        .collect();
    match calendar_compose_values(calendar, &description, &values) {
        Some(composed) => {
            unsafe { *at_pointer = composed };
            true
        }
        None => false,
    }
}

#[no_mangle]
extern "C" fn ios_cf_calendar_decompose_time_impl(
    calendar: Id,
    at: f64,
    description_pointer: *const c_char,
    arguments: *const u64,
) -> bool {
    let Some(description) = read_description(description_pointer) else {
        return false;
    };
    let Some(values) = calendar_decompose_values(calendar, at, &description) else {
        return false;
    };
    for (index, value) in values.into_iter().enumerate() {
        let out = unsafe { *arguments.add(index) } as *mut i32;
        if !out.is_null() {
            unsafe { *out = value };
        }
    }
    true
}

#[no_mangle]
extern "C" fn ios_cf_calendar_component_difference_impl(
    calendar: Id,
    start: f64,
    end: f64,
    options: usize,
    description_pointer: *const c_char,
    arguments: *const u64,
) -> bool {
    let Some(description) = read_description(description_pointer) else {
        return false;
    };
    let Some(values) = calendar_difference_values(calendar, start, end, options, &description) else {
        return false;
    };
    for (index, value) in values.into_iter().enumerate() {
        let out = unsafe { *arguments.add(index) } as *mut i32;
        if !out.is_null() {
            unsafe { *out = value };
        }
    }
    true
}

extern "C" fn cf_calendar_get_type_id() -> usize {
    *CALENDAR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_calendar_copy_current() -> Id {
    let calendar = runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]);
    if calendar != 0 {
        counted::retain(calendar);
    }
    calendar
}

extern "C" fn cf_calendar_create_with_identifier(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    runtime::send(
        runtime::class_named("NSCalendar"),
        "calendarWithIdentifier:",
        &[identifier],
    )
}

extern "C" fn cf_calendar_get_identifier(calendar: Id) -> Id {
    if calendar == 0 {
        0
    } else {
        runtime::send(calendar, "calendarIdentifier", &[])
    }
}

extern "C" fn cf_calendar_copy_locale(calendar: Id) -> Id {
    if calendar == 0 {
        return 0;
    }
    let locale = runtime::send(calendar, "locale", &[]);
    if locale != 0 {
        counted::retain(locale);
    }
    locale
}

extern "C" fn cf_calendar_set_locale(calendar: Id, locale: Id) {
    if calendar != 0 {
        runtime::send(calendar, "setLocale:", &[locale]);
    }
}

extern "C" fn cf_calendar_copy_time_zone(calendar: Id) -> Id {
    if calendar == 0 {
        return 0;
    }
    let zone = runtime::send(calendar, "timeZone", &[]);
    if zone != 0 {
        counted::retain(zone);
    }
    zone
}

extern "C" fn cf_calendar_set_time_zone(calendar: Id, zone: Id) {
    if calendar != 0 {
        runtime::send(calendar, "setTimeZone:", &[zone]);
    }
}

extern "C" fn cf_calendar_get_first_weekday(calendar: Id) -> isize {
    if calendar == 0 {
        1
    } else {
        runtime::send(calendar, "firstWeekday", &[]) as isize
    }
}

extern "C" fn cf_calendar_set_first_weekday(calendar: Id, weekday: isize) {
    if calendar != 0 {
        runtime::send(calendar, "setFirstWeekday:", &[weekday as usize]);
    }
}

extern "C" fn cf_calendar_get_minimum_days_in_first_week(calendar: Id) -> isize {
    if calendar == 0 {
        1
    } else {
        runtime::send(calendar, "minimumDaysInFirstWeek", &[]) as isize
    }
}

extern "C" fn cf_calendar_set_minimum_days_in_first_week(calendar: Id, days: isize) {
    if calendar != 0 {
        runtime::send(calendar, "setMinimumDaysInFirstWeek:", &[days as usize]);
    }
}

extern "C" fn cf_calendar_get_minimum_range_of_unit(_calendar: Id, unit: usize) -> CFRange {
    match unit {
        CALENDAR_UNIT_ERA => CFRange { location: 0, length: 2 },
        CALENDAR_UNIT_YEAR => CFRange {
            location: 1,
            length: 10_000,
        },
        CALENDAR_UNIT_MONTH => CFRange {
            location: 1,
            length: 12,
        },
        CALENDAR_UNIT_DAY => CFRange {
            location: 1,
            length: 28,
        },
        CALENDAR_UNIT_HOUR => CFRange {
            location: 0,
            length: 24,
        },
        CALENDAR_UNIT_MINUTE | CALENDAR_UNIT_SECOND => CFRange {
            location: 0,
            length: 60,
        },
        CALENDAR_UNIT_WEEKDAY => CFRange { location: 1, length: 7 },
        CALENDAR_UNIT_WEEKDAY_ORDINAL | CALENDAR_UNIT_WEEK_OF_MONTH => CFRange { location: 1, length: 4 },
        CALENDAR_UNIT_WEEK | CALENDAR_UNIT_WEEK_OF_YEAR => CFRange {
            location: 1,
            length: 52,
        },
        CALENDAR_UNIT_QUARTER => CFRange { location: 1, length: 4 },
        _ => CFRange {
            location: NOT_FOUND,
            length: NOT_FOUND,
        },
    }
}

extern "C" fn cf_calendar_get_maximum_range_of_unit(_calendar: Id, unit: usize) -> CFRange {
    match unit {
        CALENDAR_UNIT_DAY => CFRange {
            location: 1,
            length: 31,
        },
        CALENDAR_UNIT_WEEKDAY_ORDINAL => CFRange { location: 1, length: 5 },
        CALENDAR_UNIT_WEEK_OF_MONTH => CFRange { location: 1, length: 6 },
        CALENDAR_UNIT_WEEK | CALENDAR_UNIT_WEEK_OF_YEAR => CFRange {
            location: 1,
            length: 53,
        },
        _ => cf_calendar_get_minimum_range_of_unit(0, unit),
    }
}

extern "C" fn cf_calendar_get_range_of_unit(calendar: Id, smaller: usize, larger: usize, at: f64) -> CFRange {
    if calendar == 0 {
        return CFRange {
            location: NOT_FOUND,
            length: NOT_FOUND,
        };
    }
    let date = extras::date(at);
    let selector = runtime::sel("rangeOfUnit:inUnit:forDate:");
    if let Some(imp) = runtime::imp_for(calendar, selector) {
        let method: extern "C" fn(Id, runtime::Sel, usize, usize, Id) -> string::Range =
            unsafe { std::mem::transmute(imp) };
        let range = method(calendar, selector, smaller, larger, date);
        return CFRange {
            location: range.location as isize,
            length: range.length as isize,
        };
    }
    cf_calendar_get_maximum_range_of_unit(calendar, smaller)
}

extern "C" fn cf_calendar_get_ordinality_of_unit(calendar: Id, smaller: usize, larger: usize, at: f64) -> isize {
    if calendar == 0 {
        return NOT_FOUND;
    }
    let zone = runtime::send(calendar, "timeZone", &[]);
    let date = gregorian_from_absolute(at, zone);
    match (smaller, larger) {
        (CALENDAR_UNIT_DAY, CALENDAR_UNIT_YEAR) => cf_absolute_time_get_day_of_year(at, zone) as isize,
        (CALENDAR_UNIT_DAY, CALENDAR_UNIT_MONTH) => date.day as isize,
        (CALENDAR_UNIT_DAY, CALENDAR_UNIT_WEEK | CALENDAR_UNIT_WEEK_OF_MONTH | CALENDAR_UNIT_WEEK_OF_YEAR) => {
            let days = dates::days_from_civil(date.year as i64, date.month as i64, date.day as i64);
            dates::weekday_of(days) as isize
        }
        (CALENDAR_UNIT_MONTH, CALENDAR_UNIT_YEAR) => date.month as isize,
        (CALENDAR_UNIT_HOUR, CALENDAR_UNIT_DAY) => date.hour as isize + 1,
        (CALENDAR_UNIT_MINUTE, CALENDAR_UNIT_HOUR) => date.minute as isize + 1,
        (CALENDAR_UNIT_SECOND, CALENDAR_UNIT_MINUTE) => date.second.floor() as isize + 1,
        _ => 1,
    }
}

extern "C" fn cf_calendar_get_time_range_of_unit(
    calendar: Id,
    unit: usize,
    at: f64,
    start_out: *mut f64,
    duration_out: *mut f64,
) -> bool {
    if calendar == 0 {
        return false;
    }
    let zone = runtime::send(calendar, "timeZone", &[]);
    let mut date = gregorian_from_absolute(at, zone);
    let (start, duration) = match unit {
        CALENDAR_UNIT_SECOND => {
            date.second = date.second.floor();
            (cf_gregorian_date_get_absolute_time(date, zone), 1.0)
        }
        CALENDAR_UNIT_MINUTE => {
            date.second = 0.0;
            (cf_gregorian_date_get_absolute_time(date, zone), SECONDS_PER_MINUTE)
        }
        CALENDAR_UNIT_HOUR => {
            date.minute = 0;
            date.second = 0.0;
            (cf_gregorian_date_get_absolute_time(date, zone), SECONDS_PER_HOUR)
        }
        CALENDAR_UNIT_DAY => {
            date.hour = 0;
            date.minute = 0;
            date.second = 0.0;
            (cf_gregorian_date_get_absolute_time(date, zone), SECONDS_PER_DAY)
        }
        CALENDAR_UNIT_MONTH => {
            let days = days_in_gregorian_month(date.year, date.month as i32) as f64;
            date.day = 1;
            date.hour = 0;
            date.minute = 0;
            date.second = 0.0;
            (cf_gregorian_date_get_absolute_time(date, zone), days * SECONDS_PER_DAY)
        }
        CALENDAR_UNIT_YEAR => {
            let leap = (date.year % 4 == 0 && date.year % 100 != 0) || date.year % 400 == 0;
            let days = if leap { 366.0 } else { 365.0 };
            date.month = 1;
            date.day = 1;
            date.hour = 0;
            date.minute = 0;
            date.second = 0.0;
            (cf_gregorian_date_get_absolute_time(date, zone), days * SECONDS_PER_DAY)
        }
        _ => return false,
    };
    unsafe {
        if !start_out.is_null() {
            *start_out = start;
        }
        if !duration_out.is_null() {
            *duration_out = duration;
        }
    }
    true
}
