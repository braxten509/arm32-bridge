//! Localized human-readable formatters for file sizes, lists, and date intervals.
//!
//! Used by `super::register`: `NSByteCountFormatter`, `NSListFormatter`, and
//! `NSDateIntervalFormatter`. Uses `crate::apple::core_data::{collections, language_data,
//! numbers, string}`, `crate::apple::shared::{counted, described, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: tables and `register`, file sizes, lists, and date intervals.

use crate::apple::core_data::{collections, language_data, numbers, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self, Copied, Flag};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSByteCountFormatterCountStyleMemory` and `…Binary` count in steps of 1,024.
const MEMORY_STYLE: usize = 1;
const BINARY_STYLE: usize = 3;
const UNIT_KEYS: [&str; 6] = ["kB", "MB", "GB", "TB", "PB", "EB"];
const SIZES: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];

const CLASSES: &[Described] = &[
    Described {
        name: "NSByteCountFormatter",
        properties: &[
            ("allowedUnits", Kind::Whole(0)),
            ("countStyle", Kind::Whole(0)),
            ("allowsNonnumericFormatting", Flag(true)),
            ("includesUnit", Flag(true)),
            ("includesCount", Flag(true)),
            ("includesActualByteCount", Flag(false)),
            ("adaptive", Flag(true)),
            ("zeroPadsFractionDigits", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "NSListFormatter",
        properties: &[("locale", Copied), ("itemFormatter", Copied)],
        ..BARE
    },
    Described {
        name: "NSDateIntervalFormatter",
        properties: &[
            ("locale", Copied),
            ("calendar", Copied),
            ("timeZone", Copied),
            ("dateTemplate", Copied),
            ("dateStyle", Kind::Whole(1)),
            ("timeStyle", Kind::Whole(1)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let bytes = runtime::class_named("NSByteCountFormatter");
    class_methods(bytes, &[("stringFromByteCount:countStyle:", bytes_in_style as usize)]);
    methods(
        bytes,
        &[
            ("stringFromByteCount:", bytes_of as usize),
            ("stringForObjectValue:", bytes_of_number as usize),
        ],
    );
    let lists = runtime::class_named("NSListFormatter");
    class_methods(lists, &[("localizedStringByJoiningStrings:", joined as usize)]);
    methods(
        lists,
        &[
            ("stringFromItems:", list_text as usize),
            ("stringForObjectValue:", list_text as usize),
        ],
    );
    methods(
        runtime::class_named("NSDateIntervalFormatter"),
        &[("stringFromDate:toDate:", from_to as usize)],
    );
}

fn text(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

fn whole(this: Id, name: &str) -> usize {
    runtime::send(this, name, &[])
}

fn current_locale_id() -> String {
    numbers::locale_identifier(0)
}

// ----- File sizes -----

/// Formats `count` bytes in `locale_id`, returning `(full, number_only, unit_only)`.
fn size_parts(count: i64, style: usize, words: bool, locale_id: &str) -> (String, String, String) {
    let info = numbers::locale_info(locale_id);
    let step: f64 = if matches!(style, MEMORY_STYLE | BINARY_STYLE) {
        1024.0
    } else {
        1000.0
    };
    if count == 0 && words {
        if info.language == "en" {
            return ("Zero KB".into(), "Zero".into(), "KB".into());
        }
        let zero_digit = language_data::numbers::to_locale_digits("0", &info.digits);
        let full = numbers::format_unit_value("kB", "KB", locale_id, 2, 0.0, &zero_digit);
        let unit = numbers::standalone_unit_label("kB", "KB", locale_id, 2);
        return (full, zero_digit, unit);
    }
    let size = count.unsigned_abs() as f64;
    let sign = if count < 0 { info.minus_sign.as_str() } else { "" };
    if size < step {
        let grouped_whole = numbers::group_digits_min(
            &count.unsigned_abs().to_string(),
            &info.group,
            3,
            info.second_group,
            info.minimum_grouping_digits,
        );
        let localized = format!(
            "{sign}{}",
            language_data::numbers::to_locale_digits(&grouped_whole, &info.digits)
        );
        let full = numbers::format_unit_value("B", "bytes", locale_id, 3, size, &localized);
        let unit = numbers::standalone_unit_label("B", "bytes", locale_id, 3);
        return (full, localized, unit);
    }
    let mut value = size / step;
    let mut place = 0;
    // The next size up starts where this one would be written as a whole step.
    while place + 1 < SIZES.len() && value.round() >= step {
        value /= step;
        place += 1;
    }
    let raw = format!("{value:.*}", place.min(2));
    let trimmed = if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        raw
    };
    let (integer, fraction) = trimmed.split_once('.').unwrap_or((&trimmed, ""));
    let grouped_integer =
        numbers::group_digits_min(integer, &info.group, 3, info.second_group, info.minimum_grouping_digits);
    let formatted_number = if fraction.is_empty() {
        grouped_integer
    } else {
        format!("{grouped_integer}{}{fraction}", info.decimal)
    };
    let localized = format!(
        "{sign}{}",
        language_data::numbers::to_locale_digits(&formatted_number, &info.digits)
    );
    let unit_key = UNIT_KEYS[place];
    let fallback = SIZES[place];
    let full = if info.language == "en" && place == 0 {
        format!("{localized} KB")
    } else {
        numbers::format_unit_value(unit_key, fallback, locale_id, 2, value, &localized)
    };
    let unit = if info.language == "en" && place == 0 {
        "KB".to_string()
    } else {
        numbers::standalone_unit_label(unit_key, fallback, locale_id, 2)
    };
    (full, localized, unit)
}

extern "C" fn bytes_in_style(_: Class, _: Sel, count: i64, style: usize) -> Id {
    let locale_id = current_locale_id();
    text(&size_parts(count, style, true, &locale_id).0)
}

extern "C" fn bytes_of(this: Id, _: Sel, count: i64) -> Id {
    let locale_id = current_locale_id();
    let (full, number, unit) = size_parts(
        count,
        whole(this, "countStyle"),
        whole(this, "allowsNonnumericFormatting") & 0xFF != 0,
        &locale_id,
    );
    let shows = |name: &str| whole(this, name) & 0xFF != 0;
    text(match (shows("includesCount"), shows("includesUnit")) {
        (true, false) => &number,
        (false, true) => &unit,
        _ => &full,
    })
}

extern "C" fn bytes_of_number(this: Id, selector: Sel, number: Id) -> Id {
    if collections::is_number(number) {
        bytes_of(this, selector, collections::number_as_i64(number))
    } else {
        0
    }
}

// ----- Lists -----

fn list_in_locale(items: &[String], locale_id: &str) -> String {
    if items.is_empty() {
        return String::new();
    }
    let language = language_data::split_locale(locale_id).language;
    let is_rtl = language_data::is_rtl_language(&language);
    let wrapped: Vec<String> = if is_rtl {
        items.iter().map(|item| format!("\u{2068}{item}\u{2069}")).collect()
    } else {
        items.to_vec()
    };
    if wrapped.len() == 1 {
        return wrapped[0].clone();
    }
    let patterns = language_data::supplemental::list_patterns_for(locale_id);
    if wrapped.len() == 2 {
        return patterns[0].replace("{0}", &wrapped[0]).replace("{1}", &wrapped[1]);
    }
    let mut joined = patterns[3]
        .replace("{0}", &wrapped[wrapped.len() - 2])
        .replace("{1}", &wrapped[wrapped.len() - 1]);
    for item in wrapped[1..wrapped.len() - 2].iter().rev() {
        joined = patterns[2].replace("{0}", item).replace("{1}", &joined);
    }
    patterns[1].replace("{0}", &wrapped[0]).replace("{1}", &joined)
}

extern "C" fn joined(_: Class, _: Sel, items: Id) -> Id {
    let items: Vec<String> = collections::array_items(items).into_iter().map(string::get).collect();
    let locale_id = current_locale_id();
    text(&list_in_locale(&items, &locale_id))
}

extern "C" fn list_text(this: Id, _: Sel, items: Id) -> Id {
    if items == 0 {
        return 0;
    }
    let formatter = runtime::send(this, "itemFormatter", &[]);
    let words = |item: Id| {
        let made = if formatter == 0 {
            0
        } else {
            runtime::send(formatter, "stringForObjectValue:", &[item])
        };
        if made == 0 {
            string::describe(item)
        } else {
            string::get(made)
        }
    };
    let items: Vec<String> = collections::array_items(items).into_iter().map(words).collect();
    let locale_object = runtime::send(this, "locale", &[]);
    let locale_id = numbers::locale_identifier(locale_object);
    text(&list_in_locale(&items, &locale_id))
}

// ----- Date spans -----

/// Formats a localized date interval using CLDR `intervalFormats` (collapsing shared fields)
/// with `intervalFormatFallback` when no matching interval pattern exists.
extern "C" fn from_to(this: Id, _: Sel, from: Id, to: Id) -> Id {
    let class = runtime::class_named("NSDateFormatter");
    let formatter = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let locale_object = runtime::send(this, "locale", &[]);
    let calendar_object = runtime::send(this, "calendar", &[]);
    let zone_object = runtime::send(this, "timeZone", &[]);
    let template_object = runtime::send(this, "dateTemplate", &[]);
    for (value, setter) in [
        (locale_object, "setLocale:"),
        (calendar_object, "setCalendar:"),
        (zone_object, "setTimeZone:"),
    ] {
        if value != 0 {
            runtime::send(formatter, setter, &[value]);
        }
    }
    let locale_id = numbers::locale_identifier(locale_object);
    let calendar_name = if calendar_object != 0 {
        string::get(runtime::send(calendar_object, "calendarIdentifier", &[]))
    } else {
        language_data::supplemental::preferred_calendar_for_locale(&locale_id)
    };
    let date_style = whole(this, "dateStyle") as i64;
    let time_style = whole(this, "timeStyle") as i64;
    let template = if template_object != 0 {
        string::get(template_object)
    } else {
        String::new()
    };
    let effective_skeleton = if !template.is_empty() {
        template.clone()
    } else {
        language_data::dates::style_pattern_for(&locale_id, &calendar_name, date_style, time_style)
    };
    if let Some(diff_letter) =
        greatest_interval_diff(calendar_object, zone_object, &locale_id, &calendar_name, from, to)
    {
        if let Some((first_pattern, second_pattern)) =
            language_data::dates::interval_pattern_parts(&locale_id, &calendar_name, &effective_skeleton, diff_letter)
        {
            runtime::send(formatter, "setDateFormat:", &[string::make(&first_pattern)]);
            let first_piece = string::get(runtime::send(formatter, "stringFromDate:", &[from]));
            runtime::send(formatter, "setDateFormat:", &[string::make(&second_pattern)]);
            let second_piece = string::get(runtime::send(formatter, "stringFromDate:", &[to]));
            counted::release(formatter);
            return text(&format!("{first_piece}{second_piece}"));
        }
    }
    if !template.is_empty() {
        let pattern = language_data::dates::format_from_template(&locale_id, &calendar_name, &template);
        runtime::send(formatter, "setDateFormat:", &[string::make(&pattern)]);
    } else {
        runtime::send(formatter, "setDateStyle:", &[date_style as usize]);
        runtime::send(formatter, "setTimeStyle:", &[time_style as usize]);
    }
    let written = |date: Id| string::get(runtime::send(formatter, "stringFromDate:", &[date]));
    let (first, second) = (written(from), written(to));
    counted::release(formatter);
    if first == second {
        text(&first)
    } else {
        let cal_data = language_data::dates::calendar_date_data(&locale_id, &calendar_name);
        text(
            &cal_data
                .interval_fallback
                .replace("{0}", &first)
                .replace("{1}", &second),
        )
    }
}

fn greatest_interval_diff(
    calendar_object: Id,
    zone_object: Id,
    locale_id: &str,
    calendar_name: &str,
    from: Id,
    to: Id,
) -> Option<char> {
    let owned_calendar = if calendar_object != 0 {
        0
    } else {
        let cal_class = runtime::class_named("NSCalendar");
        let created = runtime::send(cal_class, "calendarWithIdentifier:", &[string::make(calendar_name)]);
        if created != 0 && zone_object != 0 {
            runtime::send(created, "setTimeZone:", &[zone_object]);
        }
        created
    };
    let active = if calendar_object != 0 {
        calendar_object
    } else {
        owned_calendar
    };
    if active == 0 {
        return None;
    }
    // NSCalendarUnit: Era(2) | Year(4) | Month(8) | Day(16) | Hour(32) | Minute(64)
    let unit_mask: usize = 2 | 4 | 8 | 16 | 32 | 64;
    let from_parts = runtime::send(active, "components:fromDate:", &[unit_mask, from]);
    let to_parts = runtime::send(active, "components:fromDate:", &[unit_mask, to]);
    if from_parts == 0 || to_parts == 0 {
        return None;
    }
    let read = |components: Id, selector: &str| runtime::send(components, selector, &[]) as isize;
    if read(from_parts, "era") != read(to_parts, "era") {
        return Some('G');
    }
    if read(from_parts, "year") != read(to_parts, "year") {
        return Some('y');
    }
    if read(from_parts, "month") != read(to_parts, "month") {
        return Some('M');
    }
    if read(from_parts, "day") != read(to_parts, "day") {
        return Some('d');
    }
    let from_hour = read(from_parts, "hour");
    let to_hour = read(to_parts, "hour");
    if from_hour != to_hour {
        let locale_parts = language_data::split_locale(locale_id);
        let hour_cycle =
            language_data::supplemental::preferred_hour_cycle(&locale_parts.language, locale_parts.region.as_deref());
        if matches!(hour_cycle, "h" | "K") && (from_hour < 12) != (to_hour < 12) {
            return Some('a');
        }
        return Some(if matches!(hour_cycle, "h" | "K") { 'h' } else { 'H' });
    }
    if read(from_parts, "minute") != read(to_parts, "minute") {
        return Some('m');
    }
    None
}
