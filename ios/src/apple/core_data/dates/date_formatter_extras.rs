//! Extended `NSDateFormatter` symbol arrays, behavior default, and range-parsing methods.
//!
//! Companion module called by `super::date_formatter::register` so `date_formatter.rs` stays under
//! the file-size limit while exposing Apple's full iOS 6.1 `NSDateFormatter` selector table.
//!
//! Uses `super::{calendar_math, format_pattern, SINCE_1970}`, `super::super::{collections,
//! string}`, `crate::apple::services::extras`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default symbol arrays and `DEFAULT_BEHAVIOR`, `register` and setter helper,
//! reusable array/property macros, and Objective-C getters, setters, and range parser.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::{collections, string};
use super::calendar_math::{cal_wall, Kind};
use super::format_pattern::{MONTHS, WEEKDAYS};
use super::SINCE_1970;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_copy};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_FORMATTER_BEHAVIOR: usize = 1040;
const ERA_SYMBOLS: [&str; 2] = ["BC", "AD"];
const LONG_ERA_SYMBOLS: [&str; 2] = ["Before Christ", "Anno Domini"];
const QUARTER_SYMBOLS: [&str; 4] = ["1st quarter", "2nd quarter", "3rd quarter", "4th quarter"];
const SHORT_QUARTER_SYMBOLS: [&str; 4] = ["Q1", "Q2", "Q3", "Q4"];
const PARSE_ERROR_CODE: isize = 2048;

static DEFAULT_BEHAVIOR: AtomicUsize = AtomicUsize::new(DEFAULT_FORMATTER_BEHAVIOR);

/// Stores the process-wide default formatter behavior set via `+setDefaultFormatterBehavior:`.
pub(super) fn set_default_behavior(behavior: usize) {
    DEFAULT_BEHAVIOR.store(behavior, Ordering::Relaxed);
}

/// Attaches extended `NSDateFormatter` class and instance symbol, flag, and parsing methods.
pub(super) fn register(date_formatter: Class) {
    class_methods(
        date_formatter,
        &[("defaultFormatterBehavior", default_formatter_behavior as usize)],
    );
    methods(
        date_formatter,
        &[
            ("monthSymbols", get_month_symbols as usize),
            ("setMonthSymbols:", set_month_symbols as usize),
            ("shortMonthSymbols", get_short_month_symbols as usize),
            ("setShortMonthSymbols:", set_short_month_symbols as usize),
            ("veryShortMonthSymbols", get_very_short_month_symbols as usize),
            ("setVeryShortMonthSymbols:", set_very_short_month_symbols as usize),
            ("standaloneMonthSymbols", get_standalone_month_symbols as usize),
            ("setStandaloneMonthSymbols:", set_standalone_month_symbols as usize),
            (
                "shortStandaloneMonthSymbols",
                get_short_standalone_month_symbols as usize,
            ),
            (
                "setShortStandaloneMonthSymbols:",
                set_short_standalone_month_symbols as usize,
            ),
            (
                "veryShortStandaloneMonthSymbols",
                get_very_short_standalone_month_symbols as usize,
            ),
            (
                "setVeryShortStandaloneMonthSymbols:",
                set_very_short_standalone_month_symbols as usize,
            ),
            ("weekdaySymbols", get_weekday_symbols as usize),
            ("setWeekdaySymbols:", set_weekday_symbols as usize),
            ("shortWeekdaySymbols", get_short_weekday_symbols as usize),
            ("setShortWeekdaySymbols:", set_short_weekday_symbols as usize),
            ("veryShortWeekdaySymbols", get_very_short_weekday_symbols as usize),
            ("setVeryShortWeekdaySymbols:", set_very_short_weekday_symbols as usize),
            ("standaloneWeekdaySymbols", get_standalone_weekday_symbols as usize),
            ("setStandaloneWeekdaySymbols:", set_standalone_weekday_symbols as usize),
            (
                "shortStandaloneWeekdaySymbols",
                get_short_standalone_weekday_symbols as usize,
            ),
            (
                "setShortStandaloneWeekdaySymbols:",
                set_short_standalone_weekday_symbols as usize,
            ),
            (
                "veryShortStandaloneWeekdaySymbols",
                get_very_short_standalone_weekday_symbols as usize,
            ),
            (
                "setVeryShortStandaloneWeekdaySymbols:",
                set_very_short_standalone_weekday_symbols as usize,
            ),
            ("eraSymbols", get_era_symbols as usize),
            ("setEraSymbols:", set_era_symbols as usize),
            ("longEraSymbols", get_long_era_symbols as usize),
            ("setLongEraSymbols:", set_long_era_symbols as usize),
            ("quarterSymbols", get_quarter_symbols as usize),
            ("setQuarterSymbols:", set_quarter_symbols as usize),
            ("shortQuarterSymbols", get_short_quarter_symbols as usize),
            ("setShortQuarterSymbols:", set_short_quarter_symbols as usize),
            ("standaloneQuarterSymbols", get_standalone_quarter_symbols as usize),
            ("setStandaloneQuarterSymbols:", set_standalone_quarter_symbols as usize),
            (
                "shortStandaloneQuarterSymbols",
                get_short_standalone_quarter_symbols as usize,
            ),
            (
                "setShortStandaloneQuarterSymbols:",
                set_short_standalone_quarter_symbols as usize,
            ),
            ("generatesCalendarDates", generates_calendar_dates as usize),
            ("setGeneratesCalendarDates:", set_generates_calendar_dates as usize),
            ("gregorianStartDate", gregorian_start_date as usize),
            ("setGregorianStartDate:", set_gregorian_start_date as usize),
            (
                "getObjectValue:forString:range:error:",
                get_object_value_range_error as usize,
            ),
        ],
    );
}

fn string_array(items: &[&str]) -> Id {
    let objects: Vec<Id> = items.iter().map(|item| string::hand_out(item)).collect();
    collections::array_from(&objects)
}

fn prefix_array(items: &[&str], count: usize) -> Id {
    let objects: Vec<Id> = items
        .iter()
        .map(|item| {
            let short: String = item.chars().take(count).collect();
            string::hand_out(&short)
        })
        .collect();
    collections::array_from(&objects)
}

fn stored_or(this: Id, key: &'static str, build_default: impl FnOnce() -> Id) -> Id {
    match property_get(this, key) {
        Some(value) if value != 0 => value as Id,
        _ => build_default(),
    }
}

fn store_copy(this: Id, key: &'static str, value: Id) {
    let copied = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_copy(this, key, value, copied);
}

macro_rules! symbol_property {
    ($getter:ident, $setter:ident, $key:literal, $default:expr) => {
        extern "C" fn $getter(this: Id, _: Sel) -> Id {
            stored_or(this, $key, || $default)
        }
        extern "C" fn $setter(this: Id, _: Sel, value: Id) {
            store_copy(this, $key, value);
        }
    };
}

symbol_property!(
    get_month_symbols,
    set_month_symbols,
    "df.monthSymbols",
    string_array(&MONTHS)
);
symbol_property!(
    get_short_month_symbols,
    set_short_month_symbols,
    "df.shortMonthSymbols",
    prefix_array(&MONTHS, 3)
);
symbol_property!(
    get_very_short_month_symbols,
    set_very_short_month_symbols,
    "df.veryShortMonthSymbols",
    prefix_array(&MONTHS, 1)
);
symbol_property!(
    get_standalone_month_symbols,
    set_standalone_month_symbols,
    "df.standaloneMonthSymbols",
    string_array(&MONTHS)
);
symbol_property!(
    get_short_standalone_month_symbols,
    set_short_standalone_month_symbols,
    "df.shortStandaloneMonthSymbols",
    prefix_array(&MONTHS, 3)
);
symbol_property!(
    get_very_short_standalone_month_symbols,
    set_very_short_standalone_month_symbols,
    "df.veryShortStandaloneMonthSymbols",
    prefix_array(&MONTHS, 1)
);
symbol_property!(
    get_weekday_symbols,
    set_weekday_symbols,
    "df.weekdaySymbols",
    string_array(&WEEKDAYS)
);
symbol_property!(
    get_short_weekday_symbols,
    set_short_weekday_symbols,
    "df.shortWeekdaySymbols",
    prefix_array(&WEEKDAYS, 3)
);
symbol_property!(
    get_very_short_weekday_symbols,
    set_very_short_weekday_symbols,
    "df.veryShortWeekdaySymbols",
    prefix_array(&WEEKDAYS, 1)
);
symbol_property!(
    get_standalone_weekday_symbols,
    set_standalone_weekday_symbols,
    "df.standaloneWeekdaySymbols",
    string_array(&WEEKDAYS)
);
symbol_property!(
    get_short_standalone_weekday_symbols,
    set_short_standalone_weekday_symbols,
    "df.shortStandaloneWeekdaySymbols",
    prefix_array(&WEEKDAYS, 3)
);
symbol_property!(
    get_very_short_standalone_weekday_symbols,
    set_very_short_standalone_weekday_symbols,
    "df.veryShortStandaloneWeekdaySymbols",
    prefix_array(&WEEKDAYS, 1)
);
symbol_property!(
    get_era_symbols,
    set_era_symbols,
    "df.eraSymbols",
    string_array(&ERA_SYMBOLS)
);
symbol_property!(
    get_long_era_symbols,
    set_long_era_symbols,
    "df.longEraSymbols",
    string_array(&LONG_ERA_SYMBOLS)
);
symbol_property!(
    get_quarter_symbols,
    set_quarter_symbols,
    "df.quarterSymbols",
    string_array(&QUARTER_SYMBOLS)
);
symbol_property!(
    get_short_quarter_symbols,
    set_short_quarter_symbols,
    "df.shortQuarterSymbols",
    string_array(&SHORT_QUARTER_SYMBOLS)
);
symbol_property!(
    get_standalone_quarter_symbols,
    set_standalone_quarter_symbols,
    "df.standaloneQuarterSymbols",
    string_array(&QUARTER_SYMBOLS)
);
symbol_property!(
    get_short_standalone_quarter_symbols,
    set_short_standalone_quarter_symbols,
    "df.shortStandaloneQuarterSymbols",
    string_array(&SHORT_QUARTER_SYMBOLS)
);

extern "C" fn default_formatter_behavior(_class: Class, _: Sel) -> usize {
    DEFAULT_BEHAVIOR.load(Ordering::Relaxed)
}

extern "C" fn generates_calendar_dates(this: Id, _: Sel) -> bool {
    property_get(this, "df.generatesCalendarDates").unwrap_or(0) != 0
}

extern "C" fn set_generates_calendar_dates(this: Id, _: Sel, flag: u8) {
    property_set(this, "df.generatesCalendarDates", u64::from(flag != 0));
}

extern "C" fn gregorian_start_date(this: Id, _: Sel) -> Id {
    stored_or(this, "df.gregorianStartDate", || {
        extras::date(cal_wall(Kind::Gregorian, 1, 1582, 10, 15, 0, 0, 0, 0) - SINCE_1970)
    })
}

extern "C" fn set_gregorian_start_date(this: Id, _: Sel, value: Id) {
    store_copy(this, "df.gregorianStartDate", value);
}

extern "C" fn get_object_value_range_error(
    this: Id,
    _: Sel,
    object_out: *mut Id,
    text: Id,
    range_inout: *mut string::Range,
    error_out: *mut Id,
) -> bool {
    if text == 0 {
        return false;
    }
    let slice = if !range_inout.is_null() {
        let requested = unsafe { *range_inout };
        let units: Vec<u16> = string::get(text).encode_utf16().collect();
        let start = requested.location.min(units.len());
        let end = requested.location.saturating_add(requested.length).min(units.len());
        string::make(&String::from_utf16_lossy(&units[start..end]))
    } else {
        text
    };
    let parsed = runtime::send(this, "dateFromString:", &[slice]);
    if parsed != 0 {
        if !object_out.is_null() {
            unsafe { *object_out = parsed };
        }
        return true;
    }
    if !error_out.is_null() {
        unsafe {
            *error_out = extras::error_autoreleased("NSCocoaErrorDomain", PARSE_ERROR_CODE, "invalid date format");
        }
    }
    false
}
