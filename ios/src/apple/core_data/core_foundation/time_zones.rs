//! CoreFoundation `CFTimeZone` and `CFDateFormatter` bridges over Foundation types.
//!
//! Used by `super::register` at startup to expose all 19 `CFTimeZone*` and all 14
//! `CFDateFormatter*` functions backed by `NSTimeZone` and `NSDateFormatter`.
//!
//! Uses `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{collections, data, dates, string}`,
//! `crate::apple::services::{extras, system::time_zone}`, `crate::apple::shared::{counted, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and global caches, `register`, time-zone helpers and
//! `CFTimeZone*` C entry points, and `CFDateFormatter*` C entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::strings_extras::{clamp_range, utf16_units};
use super::CFRange;
use crate::apple::core_data::{collections, dates, string};
use crate::apple::services::extras;
use crate::apple::services::system::time_zone as zones;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::heap;
use crate::loader::symbols::Registry;

const SECONDS_BETWEEN_1970_AND_2001: f64 = 978_307_200.0;

static TIME_ZONE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static DATE_FORMATTER_TYPE_ID: OnceLock<usize> = OnceLock::new();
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
    registry.function("xamarin_timezone_get_data", xamarin_timezone_get_data as usize);
    registry.function("xamarin_timezone_get_names", xamarin_timezone_get_names as usize);
    registry.function(
        "xamarin_timezone_get_local_name",
        xamarin_timezone_get_local_name as usize,
    );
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
    zones::default_zone()
}

extern "C" fn cf_time_zone_set_default(zone: Id) {
    runtime::send(runtime::class_named("NSTimeZone"), "setDefaultTimeZone:", &[zone]);
}

extern "C" fn cf_time_zone_reset_system() {}

extern "C" fn cf_time_zone_create(_allocator: usize, name: Id, zone_data: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let class = runtime::class_named("NSTimeZone");
    if zone_data != 0 {
        runtime::send(class, "timeZoneWithName:data:", &[name, zone_data])
    } else {
        cf_time_zone_create_with_name(0, name, true)
    }
}

extern "C" fn cf_time_zone_create_with_name(_allocator: usize, name: Id, try_abbreviation: bool) -> Id {
    if name == 0 {
        return 0;
    }
    let class = runtime::class_named("NSTimeZone");
    if try_abbreviation {
        let meant = collections::dictionary_get(cf_time_zone_copy_abbreviation_dictionary(), name);
        if meant != 0 {
            return runtime::send(class, "timeZoneWithName:", &[meant]);
        }
    }
    runtime::send(class, "timeZoneWithName:", &[name])
}

extern "C" fn cf_time_zone_create_with_interval(_allocator: usize, interval: f64) -> Id {
    let seconds = interval.round() as isize;
    runtime::send(
        runtime::class_named("NSTimeZone"),
        "timeZoneForSecondsFromGMT:",
        &[seconds as usize],
    )
}

extern "C" fn cf_time_zone_copy_abbreviation(zone: Id, at: f64) -> Id {
    if zone == 0 {
        return 0;
    }
    string::make(&zones::letters_at(zone, at + SECONDS_BETWEEN_1970_AND_2001))
}

extern "C" fn cf_time_zone_copy_abbreviation_dictionary() -> Id {
    let existing = ABBREVIATION_DICT.load(Ordering::Relaxed);
    if existing != 0 {
        return collections::dictionary_from(&collections::dictionary_pairs(existing));
    }
    runtime::send(runtime::class_named("NSTimeZone"), "abbreviationDictionary", &[])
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
    runtime::send(runtime::class_named("NSTimeZone"), "knownTimeZoneNames", &[])
}

extern "C" fn cf_time_zone_copy_localized_name(zone: Id, style: isize, locale: Id) -> Id {
    if zone == 0 {
        return 0;
    }
    runtime::send(zone, "localizedName:locale:", &[style as usize, locale])
}

extern "C" fn cf_time_zone_get_data(zone: Id) -> Id {
    if zone == 0 {
        0
    } else {
        runtime::send(zone, "data", &[])
    }
}

/// Xamarin/Mono `xamarin_timezone_get_data(name, &size)`: returns heap-allocated TZif bytes.
unsafe extern "C" fn xamarin_timezone_get_data(name: *const libc::c_char, size: *mut u32) -> *mut u8 {
    if !size.is_null() {
        *size = 0;
    }
    let zone_class = runtime::class_named("NSTimeZone");
    let zone = if name.is_null() {
        runtime::send(zone_class, "localTimeZone", &[])
    } else {
        let name_text = std::ffi::CStr::from_ptr(name).to_string_lossy();
        runtime::send(zone_class, "timeZoneWithName:", &[string::make(&name_text)])
    };
    if zone == 0 {
        return std::ptr::null_mut();
    }
    let bytes = zones::tzif_bytes_of(zone);
    if bytes.is_empty() {
        return std::ptr::null_mut();
    }
    let buffer = heap::malloc(bytes.len()) as *mut u8;
    if buffer.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
    if !size.is_null() {
        *size = bytes.len() as u32;
    }
    buffer
}

/// Xamarin/Mono `xamarin_timezone_get_names(&count)`: returns a heap-allocated array of C strings.
unsafe extern "C" fn xamarin_timezone_get_names(count: *mut u32) -> *mut *mut libc::c_char {
    let names = dates::zone_data::names();
    let list = heap::malloc(names.len().max(1) * std::mem::size_of::<*mut libc::c_char>()) as *mut *mut libc::c_char;
    if list.is_null() {
        if !count.is_null() {
            *count = 0;
        }
        return std::ptr::null_mut();
    }
    let mut written = 0usize;
    for name in &names {
        let copy = heap::malloc(name.len() + 1) as *mut u8;
        if copy.is_null() {
            break;
        }
        std::ptr::copy_nonoverlapping(name.as_ptr(), copy, name.len());
        *copy.add(name.len()) = 0;
        *list.add(written) = copy.cast();
        written += 1;
    }
    if !count.is_null() {
        *count = written as u32;
    }
    list
}

/// Xamarin/Mono `xamarin_timezone_get_local_name()`: returns a heap-allocated C string.
unsafe extern "C" fn xamarin_timezone_get_local_name() -> *mut libc::c_char {
    let zone = runtime::send(runtime::class_named("NSTimeZone"), "localTimeZone", &[]);
    if zone == 0 {
        return std::ptr::null_mut();
    }
    let name = zones::name_of(zone);
    let copy = heap::malloc(name.len() + 1) as *mut u8;
    if copy.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(name.as_ptr(), copy, name.len());
    *copy.add(name.len()) = 0;
    copy.cast()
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
    zones::offset_at(zone, at + SECONDS_BETWEEN_1970_AND_2001) as f64
}

extern "C" fn cf_time_zone_is_daylight_saving_time(zone: Id, at: f64) -> bool {
    cf_time_zone_get_daylight_saving_offset(zone, at) != 0.0
}

extern "C" fn cf_time_zone_get_daylight_saving_offset(zone: Id, at: f64) -> f64 {
    zones::daylight_offset_at(zone, unix_second(at))
}

/// When the clocks next change, or 0 for a zone whose clocks never do.
extern "C" fn cf_time_zone_get_next_daylight_saving_transition(zone: Id, at: f64) -> f64 {
    zones::next_change_after(zone, unix_second(at)).map_or(0.0, |unix| unix as f64 - SECONDS_BETWEEN_1970_AND_2001)
}

fn unix_second(at: f64) -> i64 {
    (at + SECONDS_BETWEEN_1970_AND_2001).floor() as i64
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
        "kCFDateFormatterVeryShortMonthSymbolsKey" => runtime::send(formatter, "veryShortMonthSymbols", &[]),
        "kCFDateFormatterStandaloneMonthSymbolsKey" => runtime::send(formatter, "standaloneMonthSymbols", &[]),
        "kCFDateFormatterShortStandaloneMonthSymbolsKey" => {
            runtime::send(formatter, "shortStandaloneMonthSymbols", &[])
        }
        "kCFDateFormatterVeryShortStandaloneMonthSymbolsKey" => {
            runtime::send(formatter, "veryShortStandaloneMonthSymbols", &[])
        }
        "kCFDateFormatterWeekdaySymbolsKey" => runtime::send(formatter, "weekdaySymbols", &[]),
        "kCFDateFormatterShortWeekdaySymbolsKey" => runtime::send(formatter, "shortWeekdaySymbols", &[]),
        "kCFDateFormatterVeryShortWeekdaySymbolsKey" => runtime::send(formatter, "veryShortWeekdaySymbols", &[]),
        "kCFDateFormatterStandaloneWeekdaySymbolsKey" => runtime::send(formatter, "standaloneWeekdaySymbols", &[]),
        "kCFDateFormatterShortStandaloneWeekdaySymbolsKey" => {
            runtime::send(formatter, "shortStandaloneWeekdaySymbols", &[])
        }
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbolsKey" => {
            runtime::send(formatter, "veryShortStandaloneWeekdaySymbols", &[])
        }
        "kCFDateFormatterEraSymbolsKey" => runtime::send(formatter, "eraSymbols", &[]),
        "kCFDateFormatterLongEraSymbolsKey" => runtime::send(formatter, "longEraSymbols", &[]),
        "kCFDateFormatterQuarterSymbolsKey" => runtime::send(formatter, "quarterSymbols", &[]),
        "kCFDateFormatterShortQuarterSymbolsKey" => runtime::send(formatter, "shortQuarterSymbols", &[]),
        "kCFDateFormatterStandaloneQuarterSymbolsKey" => runtime::send(formatter, "standaloneQuarterSymbols", &[]),
        "kCFDateFormatterShortStandaloneQuarterSymbolsKey" => {
            runtime::send(formatter, "shortStandaloneQuarterSymbols", &[])
        }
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
        "kCFDateFormatterMonthSymbolsKey" => {
            runtime::send(formatter, "setMonthSymbols:", &[value]);
        }
        "kCFDateFormatterShortMonthSymbolsKey" => {
            runtime::send(formatter, "setShortMonthSymbols:", &[value]);
        }
        "kCFDateFormatterVeryShortMonthSymbolsKey" => {
            runtime::send(formatter, "setVeryShortMonthSymbols:", &[value]);
        }
        "kCFDateFormatterStandaloneMonthSymbolsKey" => {
            runtime::send(formatter, "setStandaloneMonthSymbols:", &[value]);
        }
        "kCFDateFormatterShortStandaloneMonthSymbolsKey" => {
            runtime::send(formatter, "setShortStandaloneMonthSymbols:", &[value]);
        }
        "kCFDateFormatterVeryShortStandaloneMonthSymbolsKey" => {
            runtime::send(formatter, "setVeryShortStandaloneMonthSymbols:", &[value]);
        }
        "kCFDateFormatterWeekdaySymbolsKey" => {
            runtime::send(formatter, "setWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterShortWeekdaySymbolsKey" => {
            runtime::send(formatter, "setShortWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterVeryShortWeekdaySymbolsKey" => {
            runtime::send(formatter, "setVeryShortWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterStandaloneWeekdaySymbolsKey" => {
            runtime::send(formatter, "setStandaloneWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterShortStandaloneWeekdaySymbolsKey" => {
            runtime::send(formatter, "setShortStandaloneWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterVeryShortStandaloneWeekdaySymbolsKey" => {
            runtime::send(formatter, "setVeryShortStandaloneWeekdaySymbols:", &[value]);
        }
        "kCFDateFormatterEraSymbolsKey" => {
            runtime::send(formatter, "setEraSymbols:", &[value]);
        }
        "kCFDateFormatterLongEraSymbolsKey" => {
            runtime::send(formatter, "setLongEraSymbols:", &[value]);
        }
        "kCFDateFormatterQuarterSymbolsKey" => {
            runtime::send(formatter, "setQuarterSymbols:", &[value]);
        }
        "kCFDateFormatterShortQuarterSymbolsKey" => {
            runtime::send(formatter, "setShortQuarterSymbols:", &[value]);
        }
        "kCFDateFormatterStandaloneQuarterSymbolsKey" => {
            runtime::send(formatter, "setStandaloneQuarterSymbols:", &[value]);
        }
        "kCFDateFormatterShortStandaloneQuarterSymbolsKey" => {
            runtime::send(formatter, "setShortStandaloneQuarterSymbols:", &[value]);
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
