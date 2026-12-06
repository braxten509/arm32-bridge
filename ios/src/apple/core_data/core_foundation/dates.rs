//! CoreFoundation `CFDate` and `CFGregorianDate` C bridges over `core_data::dates`.
//!
//! Used by `super::register` at startup, by `super::calendars` (Gregorian date conversion and
//! month-length helpers), and by the 32-bit bridge (`CFGregorianDate`, `CFGregorianUnits`).
//!
//! Uses `crate::apple::core_data::dates`, `crate::apple::services::extras`,
//! `crate::apple::shared::type_ids`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: epoch/unit constants, `CFGregorianDate` and `CFGregorianUnits` structs,
//! `register`, shared Gregorian helpers, and all 13 `CFDate*`/`CFGregorianDate*` C entry points.

use std::sync::OnceLock;

use crate::apple::core_data::dates;
use crate::apple::services::extras;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) const SECONDS_PER_MINUTE: f64 = 60.0;
pub(super) const SECONDS_PER_HOUR: f64 = 3600.0;
pub(super) const SECONDS_PER_DAY: f64 = 86_400.0;
const SECONDS_BETWEEN_1970_AND_2001: f64 = 978_307_200.0;

const GREGORIAN_UNIT_YEARS: usize = 1 << 0;
const GREGORIAN_UNIT_MONTHS: usize = 1 << 1;
const GREGORIAN_UNIT_DAYS: usize = 1 << 2;
const GREGORIAN_UNIT_HOURS: usize = 1 << 3;
const GREGORIAN_UNIT_MINUTES: usize = 1 << 4;
const GREGORIAN_UNIT_SECONDS: usize = 1 << 5;

/// C ABI layout of `CFGregorianDate` (16 bytes on both ARMv7 and AArch64).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CFGregorianDate {
    pub year: i32,
    pub month: i8,
    pub day: i8,
    pub hour: i8,
    pub minute: i8,
    pub second: f64,
}

/// C ABI layout of `CFGregorianUnits` (32 bytes on both ARMv7 AAPCS and AArch64).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CFGregorianUnits {
    pub years: i32,
    pub months: i32,
    pub days: i32,
    pub hours: i32,
    pub minutes: i32,
    pub seconds: f64,
}

static DATE_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers all 13 `CFDate*` and `CFGregorianDate*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let date_class = runtime::class_named("NSDate");
    if date_class != 0 {
        DATE_TYPE_ID.set(type_ids::register(date_class)).ok();
    }

    registry.function(
        "CFAbsoluteTimeAddGregorianUnits",
        cf_absolute_time_add_gregorian_units as usize,
    );
    registry.function("CFAbsoluteTimeGetDayOfWeek", cf_absolute_time_get_day_of_week as usize);
    registry.function("CFAbsoluteTimeGetDayOfYear", cf_absolute_time_get_day_of_year as usize);
    registry.function(
        "CFAbsoluteTimeGetDifferenceAsGregorianUnits",
        cf_absolute_time_get_difference_units as usize,
    );
    registry.function(
        "CFAbsoluteTimeGetGregorianDate",
        cf_absolute_time_get_gregorian_date as usize,
    );
    registry.function(
        "CFAbsoluteTimeGetWeekOfYear",
        cf_absolute_time_get_week_of_year as usize,
    );
    registry.function("CFDateCompare", cf_date_compare as usize);
    registry.function("CFDateCreate", cf_date_create as usize);
    registry.function("CFDateGetAbsoluteTime", cf_date_get_absolute_time as usize);
    registry.function(
        "CFDateGetTimeIntervalSinceDate",
        cf_date_get_time_interval_since_date as usize,
    );
    registry.function("CFDateGetTypeID", cf_date_get_type_id as usize);
    registry.function(
        "CFGregorianDateGetAbsoluteTime",
        cf_gregorian_date_get_absolute_time as usize,
    );
    registry.function("CFGregorianDateIsValid", cf_gregorian_date_is_valid as usize);
}

fn zone_offset_seconds(zone: Id, at: f64) -> f64 {
    if zone == 0 {
        return 0.0;
    }
    let date = extras::date(at);
    runtime::send(zone, "secondsFromGMTForDate:", &[date]) as isize as f64
}

pub(super) fn days_in_gregorian_month(year: i32, month: i32) -> i32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

pub(super) fn gregorian_from_absolute(at: f64, zone: Id) -> CFGregorianDate {
    let offset = zone_offset_seconds(zone, at);
    let local_unix = at + SECONDS_BETWEEN_1970_AND_2001 + offset;
    let whole_seconds = local_unix.floor() as i64;
    let fractional = local_unix - whole_seconds as f64;
    let days = whole_seconds.div_euclid(SECONDS_PER_DAY as i64);
    let seconds_of_day = whole_seconds.rem_euclid(SECONDS_PER_DAY as i64);
    let (year, month, day) = dates::civil_from_days(days);
    let hour = (seconds_of_day / 3600) as i8;
    let minute = ((seconds_of_day % 3600) / 60) as i8;
    let second = (seconds_of_day % 60) as f64 + fractional;
    CFGregorianDate {
        year: year as i32,
        month: month as i8,
        day: day as i8,
        hour,
        minute,
        second,
    }
}

extern "C" fn cf_date_get_type_id() -> usize {
    *DATE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_date_create(_allocator: usize, at: f64) -> Id {
    extras::date(at)
}

extern "C" fn cf_date_get_absolute_time(date: Id) -> f64 {
    if date == 0 {
        0.0
    } else {
        dates::date_seconds(date)
    }
}

extern "C" fn cf_date_get_time_interval_since_date(date: Id, other: Id) -> f64 {
    cf_date_get_absolute_time(date) - cf_date_get_absolute_time(other)
}

extern "C" fn cf_date_compare(first: Id, second: Id, _context: usize) -> isize {
    let (left, right) = (cf_date_get_absolute_time(first), cf_date_get_absolute_time(second));
    if left < right {
        -1
    } else if left > right {
        1
    } else {
        0
    }
}

extern "C" fn cf_absolute_time_get_gregorian_date(at: f64, zone: Id) -> CFGregorianDate {
    gregorian_from_absolute(at, zone)
}

pub(super) extern "C" fn cf_gregorian_date_get_absolute_time(date: CFGregorianDate, zone: Id) -> f64 {
    let days = dates::days_from_civil(date.year as i64, date.month as i64, date.day as i64);
    let local_unix = days as f64 * SECONDS_PER_DAY
        + date.hour as f64 * SECONDS_PER_HOUR
        + date.minute as f64 * SECONDS_PER_MINUTE
        + date.second;
    let rough_absolute = local_unix - SECONDS_BETWEEN_1970_AND_2001;
    let offset = zone_offset_seconds(zone, rough_absolute);
    rough_absolute - offset
}

extern "C" fn cf_gregorian_date_is_valid(date: CFGregorianDate, unit_flags: usize) -> bool {
    if unit_flags & GREGORIAN_UNIT_MONTHS != 0 && !(1..=12).contains(&date.month) {
        return false;
    }
    if unit_flags & GREGORIAN_UNIT_DAYS != 0 {
        let max_day = if unit_flags & GREGORIAN_UNIT_MONTHS != 0 {
            days_in_gregorian_month(date.year, date.month as i32)
        } else {
            31
        };
        if date.day < 1 || date.day as i32 > max_day {
            return false;
        }
    }
    if unit_flags & GREGORIAN_UNIT_HOURS != 0 && !(0..=23).contains(&date.hour) {
        return false;
    }
    if unit_flags & GREGORIAN_UNIT_MINUTES != 0 && !(0..=59).contains(&date.minute) {
        return false;
    }
    if unit_flags & GREGORIAN_UNIT_SECONDS != 0 && !(0.0..60.0).contains(&date.second) {
        return false;
    }
    let _ = GREGORIAN_UNIT_YEARS;
    true
}

extern "C" fn cf_absolute_time_add_gregorian_units(at: f64, zone: Id, units: CFGregorianUnits) -> f64 {
    let mut date = gregorian_from_absolute(at, zone);
    let total_months =
        (date.year as i64) * 12 + (date.month as i64 - 1) + (units.years as i64) * 12 + units.months as i64;
    date.year = total_months.div_euclid(12) as i32;
    date.month = (total_months.rem_euclid(12) + 1) as i8;
    let max_day = days_in_gregorian_month(date.year, date.month as i32).max(1);
    if date.day as i32 > max_day {
        date.day = max_day as i8;
    }
    let base = cf_gregorian_date_get_absolute_time(date, zone);
    base + units.days as f64 * SECONDS_PER_DAY
        + units.hours as f64 * SECONDS_PER_HOUR
        + units.minutes as f64 * SECONDS_PER_MINUTE
        + units.seconds
}

extern "C" fn cf_absolute_time_get_difference_units(
    first: f64,
    second: f64,
    _zone: Id,
    unit_flags: usize,
) -> CFGregorianUnits {
    let mut remaining = first - second;
    let mut units = CFGregorianUnits::default();
    if unit_flags & GREGORIAN_UNIT_DAYS != 0 {
        let days = (remaining / SECONDS_PER_DAY).trunc();
        units.days = days as i32;
        remaining -= days * SECONDS_PER_DAY;
    }
    if unit_flags & GREGORIAN_UNIT_HOURS != 0 {
        let hours = (remaining / SECONDS_PER_HOUR).trunc();
        units.hours = hours as i32;
        remaining -= hours * SECONDS_PER_HOUR;
    }
    if unit_flags & GREGORIAN_UNIT_MINUTES != 0 {
        let minutes = (remaining / SECONDS_PER_MINUTE).trunc();
        units.minutes = minutes as i32;
        remaining -= minutes * SECONDS_PER_MINUTE;
    }
    if unit_flags & GREGORIAN_UNIT_SECONDS != 0 {
        units.seconds = remaining;
    }
    units
}

extern "C" fn cf_absolute_time_get_day_of_week(at: f64, zone: Id) -> i32 {
    let date = gregorian_from_absolute(at, zone);
    let days = dates::days_from_civil(date.year as i64, date.month as i64, date.day as i64);
    let sunday_one = dates::weekday_of(days); // 1=Sun..7=Sat
    if sunday_one == 1 {
        7
    } else {
        (sunday_one - 1) as i32
    } // CF: 1=Mon..7=Sun
}

pub(super) extern "C" fn cf_absolute_time_get_day_of_year(at: f64, zone: Id) -> i32 {
    let date = gregorian_from_absolute(at, zone);
    let days = dates::days_from_civil(date.year as i64, date.month as i64, date.day as i64);
    let jan_one = dates::days_from_civil(date.year as i64, 1, 1);
    (days - jan_one + 1) as i32
}

extern "C" fn cf_absolute_time_get_week_of_year(at: f64, zone: Id) -> i32 {
    let date = gregorian_from_absolute(at, zone);
    let days = dates::days_from_civil(date.year as i64, date.month as i64, date.day as i64);
    dates::week_of_year(days, 2, 4).0 as i32
}
