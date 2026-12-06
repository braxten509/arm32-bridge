//! CoreFoundation `CFTimeZone` and `CFDateFormatter` bridges over Foundation types.
//!
//! Used by `super::register` at startup to expose all 19 `CFTimeZone*` and all 14
//! `CFDateFormatter*` functions backed by `NSTimeZone` and `NSDateFormatter`.
//!
//! Uses `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{collections, data, dates, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and global caches, `register`, time-zone helpers and
//! `CFTimeZone*` C entry points, and `CFDateFormatter*` C entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::strings_extras::{clamp_range, utf16_units};
use super::CFRange;
use crate::apple::core_data::{collections, data, dates, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_BETWEEN_1970_AND_2001: f64 = 978_307_200.0;
const TIME_ZONE_NAME_STYLE_SHORT_STANDARD: isize = 1;
const TIME_ZONE_NAME_STYLE_SHORT_DAYLIGHT: isize = 3;
const TIME_ZONE_NAME_STYLE_SHORT_GENERIC: isize = 5;

const DEFAULT_ABBREVIATIONS: &[(&str, &str)] = &[
    ("UTC", "UTC"),
    ("GMT", "GMT"),
    ("EST", "America/New_York"),
    ("EDT", "America/New_York"),
    ("CST", "America/Chicago"),
    ("CDT", "America/Chicago"),
    ("MST", "America/Denver"),
    ("MDT", "America/Denver"),
    ("PST", "America/Los_Angeles"),
    ("PDT", "America/Los_Angeles"),
    ("CET", "Europe/Paris"),
    ("JST", "Asia/Tokyo"),
];

const KNOWN_TIME_ZONES: &[&str] = &[
    "GMT",
    "UTC",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "Europe/London",
    "Europe/Paris",
    "Europe/Berlin",
    "Asia/Tokyo",
    "Asia/Shanghai",
    "Australia/Sydney",
];

static TIME_ZONE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static DATE_FORMATTER_TYPE_ID: OnceLock<usize> = OnceLock::new();
static DEFAULT_TIME_ZONE: AtomicUsize = AtomicUsize::new(0);
static ABBREVIATION_DICT: AtomicUsize = AtomicUsize::new(0);

fn formatter_properties() -> &'static Mutex<HashMap<Id, HashMap<String, Id>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HashMap<String, Id>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 19 `CFTimeZone*` and all 14 `CFDateFormatter*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let zone_class = runtime::class_named("NSTimeZone");
    if zone_class != 0 {
        TIME_ZONE_TYPE_ID.set(type_ids::register(zone_class)).ok();
    }
    let formatter_class = runtime::class_named("NSDateFormatter");
    if formatter_class != 0 {
        DATE_FORMATTER_TYPE_ID.set(type_ids::register(formatter_class)).ok();
    }

    registry.function("CFTimeZoneCopyAbbreviation", cf_time_zone_copy_abbreviation as usize);
    registry.function(
        "CFTimeZoneCopyAbbreviationDictionary",
        cf_time_zone_copy_abbreviation_dictionary as usize,
    );
    registry.function("CFTimeZoneCopyDefault", cf_time_zone_copy_default as usize);
    registry.function("CFTimeZoneCopyKnownNames", cf_time_zone_copy_known_names as usize);
    registry.function("CFTimeZoneCopyLocalizedName", cf_time_zone_copy_localized_name as usize);
    registry.function("CFTimeZoneCopySystem", cf_time_zone_copy_system as usize);
    registry.function("CFTimeZoneCreate", cf_time_zone_create as usize);
    registry.function("CFTimeZoneCreateWithName", cf_time_zone_create_with_name as usize);
    registry.function(
        "CFTimeZoneCreateWithTimeIntervalFromGMT",
        cf_time_zone_create_with_interval as usize,
    );
    registry.function("CFTimeZoneGetData", cf_time_zone_get_data as usize);
    registry.function(
        "CFTimeZoneGetDaylightSavingTimeOffset",
        cf_time_zone_get_daylight_saving_offset as usize,
    );
    registry.function("CFTimeZoneGetName", cf_time_zone_get_name as usize);
    registry.function(
        "CFTimeZoneGetNextDaylightSavingTimeTransition",
        cf_time_zone_get_next_daylight_saving_transition as usize,
    );
    registry.function(
        "CFTimeZoneGetSecondsFromGMT",
        cf_time_zone_get_seconds_from_gmt as usize,
    );
    registry.function("CFTimeZoneGetTypeID", cf_time_zone_get_type_id as usize);
    registry.function(
        "CFTimeZoneIsDaylightSavingTime",
        cf_time_zone_is_daylight_saving_time as usize,
    );
    registry.function("CFTimeZoneResetSystem", cf_time_zone_reset_system as usize);
    registry.function(
        "CFTimeZoneSetAbbreviationDictionary",
        cf_time_zone_set_abbreviation_dictionary as usize,
    );
    registry.function("CFTimeZoneSetDefault", cf_time_zone_set_default as usize);

    registry.function("CFDateFormatterCopyProperty", cf_date_formatter_copy_property as usize);
    registry.function("CFDateFormatterCreate", cf_date_formatter_create as usize);
    registry.function(
        "CFDateFormatterCreateDateFormatFromTemplate",
        cf_date_formatter_create_format_from_template as usize,
    );
    registry.function(
        "CFDateFormatterCreateDateFromString",
        cf_date_formatter_create_date_from_string as usize,
    );
    registry.function(
        "CFDateFormatterCreateStringWithAbsoluteTime",
        cf_date_formatter_create_string_with_time as usize,
    );
    registry.function(
        "CFDateFormatterCreateStringWithDate",
        cf_date_formatter_create_string_with_date as usize,
    );
    registry.function(
        "CFDateFormatterGetAbsoluteTimeFromString",
        cf_date_formatter_get_time_from_string as usize,
    );
    registry.function("CFDateFormatterGetDateStyle", cf_date_formatter_get_date_style as usize);
    registry.function("CFDateFormatterGetFormat", cf_date_formatter_get_format as usize);
    registry.function("CFDateFormatterGetLocale", cf_date_formatter_get_locale as usize);
    registry.function("CFDateFormatterGetTimeStyle", cf_date_formatter_get_time_style as usize);
    registry.function("CFDateFormatterGetTypeID", cf_date_formatter_get_type_id as usize);
    registry.function("CFDateFormatterSetFormat", cf_date_formatter_set_format as usize);
    registry.function("CFDateFormatterSetProperty", cf_date_formatter_set_property as usize);
}

fn fixed_offset_for_name(name: &str) -> Option<isize> {
    match name {
        "GMT" | "UTC" | "Z" => Some(0),
        "EST" => Some(-5 * SECONDS_PER_HOUR as isize),
        "EDT" | "AST" => Some(-4 * SECONDS_PER_HOUR as isize),
        "CST" => Some(-6 * SECONDS_PER_HOUR as isize),
        "CDT" | "MST" => Some(-7 * SECONDS_PER_HOUR as isize),
        "MDT" | "PST" => Some(-8 * SECONDS_PER_HOUR as isize),
        "PDT" => Some(-7 * SECONDS_PER_HOUR as isize),
        "CET" | "Europe/Paris" | "Europe/Berlin" => Some(SECONDS_PER_HOUR as isize),
        "Europe/London" => Some(0),
        "America/New_York" => Some(-5 * SECONDS_PER_HOUR as isize),
        "America/Chicago" => Some(-6 * SECONDS_PER_HOUR as isize),
        "America/Denver" => Some(-7 * SECONDS_PER_HOUR as isize),
        "America/Los_Angeles" => Some(-8 * SECONDS_PER_HOUR as isize),
        "Asia/Tokyo" | "JST" => Some(9 * SECONDS_PER_HOUR as isize),
        "Asia/Shanghai" => Some(8 * SECONDS_PER_HOUR as isize),
        "Australia/Sydney" => Some(10 * SECONDS_PER_HOUR as isize),
        _ => {
            let trimmed = name.strip_prefix("GMT").or_else(|| name.strip_prefix("UTC"))?;
            let sign = if trimmed.starts_with('-') { -1 } else { 1 };
            let digits = trimmed.trim_start_matches(['+', '-']);
            let hours: i64 = digits.get(0..2)?.parse().ok()?;
            let minutes: i64 = digits.get(2..4).and_then(|part| part.parse().ok()).unwrap_or(0);
            Some((sign * (hours * SECONDS_PER_HOUR + minutes * 60)) as isize)
        }
    }
}

extern "C" fn cf_time_zone_get_type_id() -> usize {
    *TIME_ZONE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_time_zone_copy_system() -> Id {
    let zone = runtime::send(runtime::class_named("NSTimeZone"), "systemTimeZone", &[]);
    if zone != 0 {
        counted::retain(zone);
    }
    zone
}

extern "C" fn cf_time_zone_copy_default() -> Id {
    let current = DEFAULT_TIME_ZONE.load(Ordering::Relaxed);
    if current != 0 {
        counted::retain(current);
        return current;
    }
    cf_time_zone_copy_system()
}

extern "C" fn cf_time_zone_set_default(zone: Id) {
    let previous = DEFAULT_TIME_ZONE.swap(zone, Ordering::SeqCst);
    if zone != previous {
        if zone != 0 {
            counted::retain(zone);
        }
        if previous != 0 {
            counted::release(previous);
        }
    }
}

extern "C" fn cf_time_zone_reset_system() {}

extern "C" fn cf_time_zone_create(_allocator: usize, name: Id, _data: Id) -> Id {
    cf_time_zone_create_with_name(0, name, true)
}

extern "C" fn cf_time_zone_create_with_name(_allocator: usize, name: Id, try_abbreviation: bool) -> Id {
    if name == 0 {
        return 0;
    }
    let class = runtime::class_named("NSTimeZone");
    let direct = runtime::send(class, "timeZoneWithName:", &[name]);
    if direct != 0 {
        return direct;
    }
    let text = string::get(name);
    if try_abbreviation {
        let abbrev_dict = cf_time_zone_copy_abbreviation_dictionary();
        let mapped = collections::dictionary_get(abbrev_dict, name);
        if mapped != 0 {
            let mapped_name = string::get(mapped);
            if let Some(offset) = fixed_offset_for_name(&mapped_name) {
                return runtime::send(class, "timeZoneForSecondsFromGMT:", &[offset as usize]);
            }
        }
    }
    if let Some(offset) = fixed_offset_for_name(&text) {
        return runtime::send(class, "timeZoneForSecondsFromGMT:", &[offset as usize]);
    }
    0
}

extern "C" fn cf_time_zone_create_with_interval(_allocator: usize, interval: f64) -> Id {
    let seconds = interval.round() as isize;
    runtime::send(
        runtime::class_named("NSTimeZone"),
        "timeZoneForSecondsFromGMT:",
        &[seconds as usize],
    )
}

extern "C" fn cf_time_zone_copy_abbreviation(zone: Id, _at: f64) -> Id {
    if zone == 0 {
        return 0;
    }
    let abbrev = runtime::send(zone, "abbreviation", &[]);
    if abbrev == 0 {
        string::make("GMT")
    } else {
        string::make(&string::get(abbrev))
    }
}

extern "C" fn cf_time_zone_copy_abbreviation_dictionary() -> Id {
    let existing = ABBREVIATION_DICT.load(Ordering::Relaxed);
    if existing != 0 {
        return collections::dictionary_from(&collections::dictionary_pairs(existing));
    }
    let pairs: Vec<(Id, Id)> = DEFAULT_ABBREVIATIONS
        .iter()
        .map(|&(key, value)| (string::make(key), string::make(value)))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_time_zone_set_abbreviation_dictionary(dictionary: Id) {
    let copy = if dictionary == 0 {
        0
    } else {
        collections::dictionary_from(&collections::dictionary_pairs(dictionary))
    };
    ABBREVIATION_DICT.store(copy, Ordering::SeqCst);
}

extern "C" fn cf_time_zone_copy_known_names() -> Id {
    let names: Vec<Id> = KNOWN_TIME_ZONES.iter().map(|&name| string::make(name)).collect();
    collections::array_from(&names)
}

extern "C" fn cf_time_zone_copy_localized_name(zone: Id, style: isize, _locale: Id) -> Id {
    if zone == 0 {
        return 0;
    }
    if matches!(
        style,
        TIME_ZONE_NAME_STYLE_SHORT_STANDARD | TIME_ZONE_NAME_STYLE_SHORT_DAYLIGHT | TIME_ZONE_NAME_STYLE_SHORT_GENERIC
    ) {
        cf_time_zone_copy_abbreviation(zone, 0.0)
    } else {
        let name = cf_time_zone_get_name(zone);
        string::make(&string::get(name))
    }
}

extern "C" fn cf_time_zone_get_data(_zone: Id) -> Id {
    data::make(&[])
}

extern "C" fn cf_time_zone_get_name(zone: Id) -> Id {
    if zone == 0 {
        0
    } else {
        runtime::send(zone, "name", &[])
    }
}

extern "C" fn cf_time_zone_get_seconds_from_gmt(zone: Id, at: f64) -> f64 {
    if zone == 0 {
        return 0.0;
    }
    let date = extras::date(at);
    runtime::send(zone, "secondsFromGMTForDate:", &[date]) as isize as f64
}

extern "C" fn cf_time_zone_is_daylight_saving_time(zone: Id, at: f64) -> bool {
    if zone == 0 {
        return false;
    }
    let unix_seconds = (at + SECONDS_BETWEEN_1970_AND_2001) as libc::time_t;
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&unix_seconds, &mut parts) };
    let name = string::get(cf_time_zone_get_name(zone));
    if name.starts_with("GMT") || name.starts_with("UTC") {
        false
    } else {
        parts.tm_isdst > 0
    }
}

extern "C" fn cf_time_zone_get_daylight_saving_offset(zone: Id, at: f64) -> f64 {
    if cf_time_zone_is_daylight_saving_time(zone, at) {
        SECONDS_PER_HOUR as f64
    } else {
        0.0
    }
}

extern "C" fn cf_time_zone_get_next_daylight_saving_transition(_zone: Id, _at: f64) -> f64 {
    0.0
}

extern "C" fn cf_date_formatter_get_type_id() -> usize {
    *DATE_FORMATTER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_date_formatter_create(_allocator: usize, locale: Id, date_style: isize, time_style: isize) -> Id {
    let instance = runtime::send(runtime::class_named("NSDateFormatter"), "alloc", &[]);
    let formatter = runtime::send(instance, "init", &[]);
    if locale != 0 {
        runtime::send(formatter, "setLocale:", &[locale]);
    }
    runtime::send(formatter, "setDateStyle:", &[date_style as usize]);
    runtime::send(formatter, "setTimeStyle:", &[time_style as usize]);
    formatter
}

extern "C" fn cf_date_formatter_create_format_from_template(
    _allocator: usize,
    template: Id,
    options: usize,
    locale: Id,
) -> Id {
    let result = runtime::send(
        runtime::class_named("NSDateFormatter"),
        "dateFormatFromTemplate:options:locale:",
        &[template, options, locale],
    );
    if result == 0 {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_date_formatter_create_string_with_date(_allocator: usize, formatter: Id, date: Id) -> Id {
    if formatter == 0 || date == 0 {
        return 0;
    }
    let result = runtime::send(formatter, "stringFromDate:", &[date]);
    if result == 0 {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_date_formatter_create_string_with_time(_allocator: usize, formatter: Id, at: f64) -> Id {
    let date = extras::date(at);
    cf_date_formatter_create_string_with_date(0, formatter, date)
}

extern "C" fn cf_date_formatter_get_time_from_string(
    formatter: Id,
    text: Id,
    range_pointer: *mut CFRange,
    at_out: *mut f64,
) -> bool {
    if formatter == 0 || text == 0 {
        return false;
    }
    let units = utf16_units(text);
    let (start, end) = if range_pointer.is_null() {
        (0, units.len())
    } else {
        clamp_range(units.len(), unsafe { *range_pointer })
    };
    let slice = string::make(&String::from_utf16_lossy(&units[start..end]));
    let parsed = runtime::send(formatter, "dateFromString:", &[slice]);
    if parsed == 0 {
        return false;
    }
    if !at_out.is_null() {
        unsafe { *at_out = dates::date_seconds(parsed) };
    }
    if !range_pointer.is_null() {
        unsafe {
            *range_pointer = CFRange {
                location: start as isize,
                length: (end - start) as isize,
            };
        }
    }
    true
}

extern "C" fn cf_date_formatter_create_date_from_string(
    _allocator: usize,
    formatter: Id,
    text: Id,
    range_pointer: *mut CFRange,
) -> Id {
    let mut at = 0.0;
    if cf_date_formatter_get_time_from_string(formatter, text, range_pointer, &mut at) {
        extras::date(at)
    } else {
        0
    }
}

extern "C" fn cf_date_formatter_get_date_style(formatter: Id) -> isize {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "dateStyle", &[]) as isize
    }
}

extern "C" fn cf_date_formatter_get_time_style(formatter: Id) -> isize {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "timeStyle", &[]) as isize
    }
}

extern "C" fn cf_date_formatter_get_format(formatter: Id) -> Id {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "dateFormat", &[])
    }
}

extern "C" fn cf_date_formatter_set_format(formatter: Id, format: Id) {
    if formatter != 0 {
        runtime::send(formatter, "setDateFormat:", &[format]);
    }
}

extern "C" fn cf_date_formatter_get_locale(formatter: Id) -> Id {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "locale", &[])
    }
}

extern "C" fn cf_date_formatter_copy_property(formatter: Id, key: Id) -> Id {
    if formatter == 0 || key == 0 {
        return 0;
    }
    let key_name = string::get(key);
    let value = match key_name.as_str() {
        "kCFDateFormatterIsLenientKey" => {
            collections::number_bool(runtime::send(formatter, "isLenient", &[]) as u8 != 0)
        }
        "kCFDateFormatterTimeZoneKey" => runtime::send(formatter, "timeZone", &[]),
        "kCFDateFormatterCalendarKey" => runtime::send(formatter, "calendar", &[]),
        "kCFDateFormatterAMSymbolKey" => runtime::send(formatter, "AMSymbol", &[]),
        "kCFDateFormatterPMSymbolKey" => runtime::send(formatter, "PMSymbol", &[]),
        "kCFDateFormatterDefaultFormatKey" => runtime::send(formatter, "dateFormat", &[]),
        "kCFDateFormatterDoesRelativeDateFormattingKey" => {
            collections::number_bool(runtime::send(formatter, "doesRelativeDateFormatting", &[]) as u8 != 0)
        }
        "kCFDateFormatterMonthSymbolsKey" => runtime::send(formatter, "monthSymbols", &[]),
        "kCFDateFormatterShortMonthSymbolsKey" => runtime::send(formatter, "shortMonthSymbols", &[]),
        "kCFDateFormatterWeekdaySymbolsKey" => runtime::send(formatter, "weekdaySymbols", &[]),
        "kCFDateFormatterShortWeekdaySymbolsKey" => runtime::send(formatter, "shortWeekdaySymbols", &[]),
        _ => formatter_properties()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&formatter)
            .and_then(|map| map.get(&key_name).copied())
            .unwrap_or(0),
    };
    if value != 0 {
        counted::retain(value);
    }
    value
}

extern "C" fn cf_date_formatter_set_property(formatter: Id, key: Id, value: Id) {
    if formatter == 0 || key == 0 {
        return;
    }
    let key_name = string::get(key);
    match key_name.as_str() {
        "kCFDateFormatterIsLenientKey" => {
            let flag = usize::from(value != 0 && collections::number_as_i64(value) != 0);
            runtime::send(formatter, "setLenient:", &[flag]);
        }
        "kCFDateFormatterTimeZoneKey" => {
            runtime::send(formatter, "setTimeZone:", &[value]);
        }
        "kCFDateFormatterCalendarKey" => {
            runtime::send(formatter, "setCalendar:", &[value]);
        }
        "kCFDateFormatterAMSymbolKey" => {
            runtime::send(formatter, "setAMSymbol:", &[value]);
        }
        "kCFDateFormatterPMSymbolKey" => {
            runtime::send(formatter, "setPMSymbol:", &[value]);
        }
        "kCFDateFormatterDoesRelativeDateFormattingKey" => {
            let flag = usize::from(value != 0 && collections::number_as_i64(value) != 0);
            runtime::send(formatter, "setDoesRelativeDateFormatting:", &[flag]);
        }
        _ => {
            if value != 0 {
                counted::keep(value);
            }
            formatter_properties()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(formatter)
                .or_default()
                .insert(key_name, value);
        }
    }
}
