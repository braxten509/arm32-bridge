//! `NSRelativeDateTimeFormatter`: localized relative date and time strings across CLDR locales.
//!
//! Used by `super::register`. Uses `relative_date_patterns.tsv` (Unicode CLDR relative time
//! patterns), `crate::apple::core_data::string::plural_category` for plural forms,
//! `NSNumberFormatter` for locale number and spell-out formatting, and `NSCalendar` for date
//! differences.
//!
//! Main parts, in order: style/unit constants, pattern table types and parsing, `register`,
//! Objective-C methods, and formatting helpers.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PATTERNS_DATA: &str = include_str!("relative_date_patterns.tsv");

const STYLE_NUMERIC: usize = 0;
const STYLE_NAMED: usize = 1;

const UNITS_FULL: usize = 0;
const UNITS_SPELL_OUT: usize = 1;
const UNITS_SHORT: usize = 2;
const UNITS_ABBREVIATED: usize = 3;

const CONTEXT_BEGINNING_OF_SENTENCE: usize = 4;

const NUMBER_STYLE_DECIMAL: usize = 1;
const NUMBER_STYLE_SPELL_OUT: usize = 5;

const UNDEFINED_COMPONENT: isize = isize::MAX;

/// `NSCalendarUnit`: year | month | day | hour | minute | second | weekOfMonth.
const DIFFERENCE_UNITS: usize = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 12);

const LATIN_AMERICAN_SPANISH_REGIONS: [&str; 20] = [
    "419", "AR", "BO", "CL", "CO", "CR", "CU", "DO", "EC", "GT", "HN", "MX", "NI", "PA", "PE", "PR", "PY", "SV", "UY",
    "VE",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum PatternWidth {
    Long,
    Short,
    Narrow,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum RelativeUnit {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
}

impl RelativeUnit {
    fn from_name(name: &str) -> Option<RelativeUnit> {
        Some(match name {
            "year" => RelativeUnit::Year,
            "quarter" => RelativeUnit::Quarter,
            "month" => RelativeUnit::Month,
            "week" => RelativeUnit::Week,
            "day" => RelativeUnit::Day,
            "hour" => RelativeUnit::Hour,
            "minute" => RelativeUnit::Minute,
            "second" => RelativeUnit::Second,
            _ => return None,
        })
    }
}

/// Key into the CLDR pattern table: `(locale, width, unit, key)`.
type PatternKey = (&'static str, PatternWidth, RelativeUnit, &'static str);

/// Registers `NSRelativeDateTimeFormatter` as a subclass of `NSFormatter`.
pub(super) fn register() {
    let class = define_class("NSRelativeDateTimeFormatter", "NSFormatter", 8);
    methods(
        class,
        &[
            ("dateTimeStyle", date_time_style as usize),
            ("setDateTimeStyle:", set_date_time_style as usize),
            ("unitsStyle", units_style as usize),
            ("setUnitsStyle:", set_units_style as usize),
            ("formattingContext", formatting_context as usize),
            ("setFormattingContext:", set_formatting_context as usize),
            ("calendar", calendar as usize),
            ("setCalendar:", set_calendar as usize),
            ("locale", locale as usize),
            ("setLocale:", set_locale as usize),
            ("localizedStringFromDateComponents:", from_date_components as usize),
            ("localizedStringForDate:relativeToDate:", for_date_relative_to as usize),
            ("localizedStringFromTimeInterval:", from_time_interval as usize),
            ("stringForObjectValue:", string_for_object_value as usize),
            ("copyWithZone:", copy_with_zone as usize),
        ],
    );
}

// ----- Properties -----

extern "C" fn date_time_style(this: Id, _: Sel) -> usize {
    property_get(this, "dateTimeStyle").unwrap_or(STYLE_NUMERIC as u64) as usize
}

extern "C" fn set_date_time_style(this: Id, _: Sel, value: usize) {
    property_set(this, "dateTimeStyle", value as u64);
}

extern "C" fn units_style(this: Id, _: Sel) -> usize {
    property_get(this, "unitsStyle").unwrap_or(UNITS_FULL as u64) as usize
}

extern "C" fn set_units_style(this: Id, _: Sel, value: usize) {
    property_set(this, "unitsStyle", value as u64);
}

extern "C" fn formatting_context(this: Id, _: Sel) -> usize {
    property_get(this, "formattingContext").unwrap_or(0) as usize
}

extern "C" fn set_formatting_context(this: Id, _: Sel, value: usize) {
    property_set(this, "formattingContext", value as u64);
}

extern "C" fn calendar(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "calendar").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    runtime::send(runtime::class_named("NSCalendar"), "autoupdatingCurrentCalendar", &[])
}

extern "C" fn set_calendar(this: Id, _: Sel, value: Id) {
    let copied = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "calendar", copied);
    if copied != 0 {
        counted::release(copied);
    }
}

extern "C" fn locale(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "locale").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let stored_calendar = property_get(this, "calendar").unwrap_or(0) as Id;
    if stored_calendar != 0 {
        let calendar_locale = runtime::send(stored_calendar, "locale", &[]);
        if calendar_locale != 0 {
            return calendar_locale;
        }
    }
    runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
}

extern "C" fn set_locale(this: Id, _: Sel, value: Id) {
    let copied = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "locale", copied);
    if copied != 0 {
        counted::release(copied);
    }
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let copy = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    set_date_time_style(copy, 0, date_time_style(this, 0));
    set_units_style(copy, 0, units_style(this, 0));
    set_formatting_context(copy, 0, formatting_context(this, 0));
    let stored_calendar = property_get(this, "calendar").unwrap_or(0) as Id;
    if stored_calendar != 0 {
        set_calendar(copy, 0, stored_calendar);
    }
    let stored_locale = property_get(this, "locale").unwrap_or(0) as Id;
    if stored_locale != 0 {
        set_locale(copy, 0, stored_locale);
    }
    copy
}

// ----- Formatting entry points -----

extern "C" fn from_date_components(this: Id, _: Sel, components: Id) -> Id {
    if components == 0 {
        return 0;
    }
    let Some((unit, amount)) = pick_component(components) else {
        return 0;
    };
    autoreleased_string(&format_relative(this, unit, amount))
}

extern "C" fn for_date_relative_to(this: Id, _: Sel, date: Id, reference_date: Id) -> Id {
    if date == 0 || reference_date == 0 {
        return 0;
    }
    let active_calendar = calendar(this, 0);
    let components = if active_calendar != 0 {
        runtime::send(
            active_calendar,
            "components:fromDate:toDate:options:",
            &[DIFFERENCE_UNITS, reference_date, date, 0],
        )
    } else {
        0
    };
    if components != 0 {
        if let Some((unit, amount)) = pick_component(components) {
            return autoreleased_string(&format_relative(this, unit, amount));
        }
    }
    let delta = extras::date_value(date) - extras::date_value(reference_date);
    from_time_interval(this, 0, delta)
}

extern "C" fn from_time_interval(this: Id, _: Sel, seconds: f64) -> Id {
    let origin = extras::date(0.0);
    let target = extras::date(seconds);
    let result = for_date_relative_to(this, 0, target, origin);
    counted::release(origin);
    counted::release(target);
    result
}

extern "C" fn string_for_object_value(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    let date_class = runtime::class_named("NSDate");
    if runtime::send(object, "isKindOfClass:", &[date_class]) & 0xFF == 0 {
        return 0;
    }
    let now = runtime::send(date_class, "date", &[]);
    for_date_relative_to(this, 0, object, now)
}

// ----- Component selection and pattern lookup -----

fn pick_component(components: Id) -> Option<(RelativeUnit, i64)> {
    let read = |selector: &str| -> Option<i64> {
        let value = runtime::send(components, selector, &[]) as isize;
        (value != UNDEFINED_COMPONENT).then_some(value as i64)
    };
    let week = read("weekOfMonth")
        .or_else(|| read("weekOfYear"))
        .or_else(|| read("week"));
    let ordered = [
        (RelativeUnit::Year, read("year")),
        (RelativeUnit::Quarter, read("quarter")),
        (RelativeUnit::Month, read("month")),
        (RelativeUnit::Week, week),
        (RelativeUnit::Day, read("day")),
        (RelativeUnit::Hour, read("hour")),
        (RelativeUnit::Minute, read("minute")),
        (RelativeUnit::Second, read("second")),
    ];
    if let Some((unit, Some(value))) = ordered
        .iter()
        .copied()
        .find(|(_, value)| matches!(value, Some(number) if *number != 0))
    {
        return Some((unit, value));
    }
    // All defined fields are zero: choose the smallest defined field (matches Foundation).
    ordered
        .iter()
        .rev()
        .copied()
        .find_map(|(unit, value)| value.map(|zero| (unit, zero)))
}

fn pattern_table() -> &'static HashMap<PatternKey, &'static str> {
    static TABLE: OnceLock<HashMap<PatternKey, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for line in PATTERNS_DATA.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.splitn(5, '\t');
            let (Some(locale_code), Some(width_code), Some(unit_name), Some(key), Some(pattern)) =
                (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let width = match width_code {
                "L" => PatternWidth::Long,
                "S" => PatternWidth::Short,
                "N" => PatternWidth::Narrow,
                _ => continue,
            };
            let Some(unit) = RelativeUnit::from_name(unit_name) else {
                continue;
            };
            map.insert((locale_code, width, unit, key), pattern);
        }
        map
    })
}

/// Resolves an Apple locale identifier to a chain of table keys to try before falling back to `"en"`.
fn locale_chain(identifier: &str) -> (Vec<&'static str>, String) {
    let base = identifier.split('@').next().unwrap_or("en");
    let parts: Vec<String> = base
        .split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| part.to_ascii_lowercase())
        .collect();
    let raw_language = parts.first().map(String::as_str).unwrap_or("en");
    let language = match raw_language {
        "no" => "nb",
        "iw" => "he",
        "tl" => "fil",
        "mo" => "ro",
        "sh" => "sr",
        other => other,
    };
    let script = parts.iter().skip(1).find(|part| part.len() == 4).map(String::as_str);
    let region = parts
        .iter()
        .skip(1)
        .find(|part| part.len() == 2 || (part.len() == 3 && part.chars().all(|character| character.is_ascii_digit())))
        .map(|part| part.to_ascii_uppercase());

    let mut chain: Vec<&'static str> = Vec::new();
    match (language, script, region.as_deref()) {
        ("zh", Some("hant"), _) | ("zh", _, Some("TW" | "HK" | "MO")) => chain.push("zh_Hant"),
        ("pt", _, Some("PT")) => chain.push("pt_PT"),
        ("en", _, Some("GB" | "AU" | "NZ" | "IE" | "IN" | "SG" | "ZA")) => chain.push("en_GB"),
        ("fr", _, Some("CA")) => chain.push("fr_CA"),
        ("es", _, Some(code)) if LATIN_AMERICAN_SPANISH_REGIONS.contains(&code) => chain.push("es_419"),
        _ => {}
    }
    if let Some(static_language) = known_locale(language) {
        if !chain.contains(&static_language) {
            chain.push(static_language);
        }
    }
    if !chain.contains(&"en") {
        chain.push("en");
    }
    (chain, language.to_string())
}

fn known_locale(code: &str) -> Option<&'static str> {
    const KNOWN: [&str; 69] = [
        "ar", "az", "be", "bg", "bn", "bs", "ca", "cs", "cy", "da", "de", "el", "en", "es", "et", "eu", "fa", "fi",
        "fil", "fr", "ga", "gu", "he", "hi", "hr", "hu", "hy", "id", "is", "it", "ja", "jv", "ka", "kk", "km", "kn",
        "ko", "lo", "lt", "lv", "mk", "ml", "mn", "mr", "ms", "mt", "my", "nb", "ne", "nl", "nn", "pl", "pt", "ro",
        "ru", "sk", "sl", "sq", "sr", "sv", "ta", "te", "th", "tr", "uk", "uz", "vi", "yue", "zh",
    ];
    KNOWN
        .iter()
        .copied()
        .find(|&entry| entry == code)
        .or_else(|| if code == "zu" { Some("zu") } else { None })
}

/// The pattern of the first of `keys` that is known, in the nearest language and then the nearest width. The table
/// leaves out what is the same as the next key, so all keys are tried before going on to a wider form.
fn lookup_pattern(
    chain: &[&'static str],
    width: PatternWidth,
    unit: RelativeUnit,
    keys: &[&str],
) -> Option<&'static str> {
    let table = pattern_table();
    let widths: &[PatternWidth] = match width {
        PatternWidth::Long => &[PatternWidth::Long],
        PatternWidth::Short => &[PatternWidth::Short, PatternWidth::Long],
        PatternWidth::Narrow => &[PatternWidth::Narrow, PatternWidth::Short, PatternWidth::Long],
    };
    for &locale_code in chain {
        for &candidate_width in widths {
            let known = keys
                .iter()
                .find_map(|&key| table.get(&(locale_code, candidate_width, unit, key)));
            if let Some(&pattern) = known {
                return Some(pattern);
            }
        }
    }
    None
}

/// Looks up the localized standalone relative day word (`-2..=2`, e.g. `"Today"`, `"Yesterday"`,
/// `"Tomorrow"`) from the shared `relative_date_patterns.tsv` table for `NSDateFormatter`.
pub(crate) fn relative_day_word(locale_id: &str, offset_days: i64) -> Option<String> {
    let named_key = match offset_days {
        -2 => "r-2",
        -1 => "r-1",
        0 => "r0",
        1 => "r1",
        2 => "r2",
        _ => return None,
    };
    let (chain, _) = locale_chain(locale_id);
    lookup_pattern(&chain, PatternWidth::Long, RelativeUnit::Day, &[named_key]).map(capitalize_first)
}

fn format_relative(this: Id, unit: RelativeUnit, amount: i64) -> String {
    let style = date_time_style(this, 0);
    let unit_style = units_style(this, 0);
    let context = formatting_context(this, 0);
    let active_locale = locale(this, 0);
    let identifier = if active_locale != 0 {
        string::get(runtime::send(active_locale, "localeIdentifier", &[]))
    } else {
        "en_US".to_string()
    };
    let (chain, language) = locale_chain(&identifier);
    let width = match unit_style {
        UNITS_SHORT => PatternWidth::Short,
        UNITS_ABBREVIATED => PatternWidth::Narrow,
        _ => PatternWidth::Long,
    };

    let formatted = if style == STYLE_NAMED && (-2..=2).contains(&amount) {
        let named_key = match amount {
            -2 => "r-2",
            -1 => "r-1",
            0 => "r0",
            1 => "r1",
            _ => "r2",
        };
        if let Some(named) = lookup_pattern(&chain, width, unit, &[named_key]) {
            named.to_string()
        } else {
            format_numeric(&chain, &language, width, unit, amount, unit_style, active_locale)
        }
    } else {
        format_numeric(&chain, &language, width, unit, amount, unit_style, active_locale)
    };

    if context == CONTEXT_BEGINNING_OF_SENTENCE {
        capitalize_first(&formatted)
    } else {
        formatted
    }
}

fn format_numeric(
    chain: &[&'static str],
    language: &str,
    width: PatternWidth,
    unit: RelativeUnit,
    amount: i64,
    unit_style: usize,
    active_locale: Id,
) -> String {
    let magnitude = amount.unsigned_abs();
    let category = string::plural_category(language, magnitude as f64);
    let direction = if amount < 0 { 'p' } else { 'f' };
    let specific_key = format!("{direction}:{category}");
    let fallback_key = format!("{direction}:other");
    let pattern = lookup_pattern(chain, width, unit, &[&specific_key, &fallback_key]).unwrap_or("{0}");
    let number_text = format_number(magnitude, unit_style == UNITS_SPELL_OUT, active_locale);
    pattern.replace("{0}", &number_text)
}

fn format_number(magnitude: u64, spell_out: bool, active_locale: Id) -> String {
    let formatter_class = runtime::class_named("NSNumberFormatter");
    let formatter = runtime::send(runtime::send(formatter_class, "alloc", &[]), "init", &[]);
    if formatter == 0 {
        return magnitude.to_string();
    }
    let number_style = if spell_out {
        NUMBER_STYLE_SPELL_OUT
    } else {
        NUMBER_STYLE_DECIMAL
    };
    runtime::send(formatter, "setNumberStyle:", &[number_style]);
    if active_locale != 0 {
        runtime::send(formatter, "setLocale:", &[active_locale]);
    }
    let number = collections::number_int(magnitude as i64);
    let formatted = runtime::send(formatter, "stringFromNumber:", &[number]);
    let result = if formatted != 0 {
        string::get(formatted)
    } else {
        magnitude.to_string()
    };
    counted::release(formatter);
    result
}

fn capitalize_first(text: &str) -> String {
    let mut characters = text.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    let mut output = String::with_capacity(text.len());
    for upper in first.to_uppercase() {
        output.push(upper);
    }
    output.push_str(characters.as_str());
    output
}

fn autoreleased_string(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// One second once came out in its long form, as the short ones have no pattern of their own for "one".
    #[own_test]
    fn short_times_stay_short_for_one_unit() {
        let keys = ["f:one", "f:other"];
        let long = lookup_pattern(&["en"], PatternWidth::Long, RelativeUnit::Second, &keys);
        let short = lookup_pattern(&["en"], PatternWidth::Short, RelativeUnit::Second, &keys);
        let narrow = lookup_pattern(&["en"], PatternWidth::Narrow, RelativeUnit::Second, &keys);
        assert!(long.is_some() && short.is_some() && narrow.is_some());
        assert!(long != short && short != narrow);
    }
}
