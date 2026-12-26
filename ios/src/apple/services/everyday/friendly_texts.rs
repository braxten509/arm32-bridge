//! Texts for people from plain values: file sizes, "5 minutes ago", lists, spans of dates, and names.
//!
//! Used by `super::register`: `NSByteCountFormatter`, `NSRelativeDateTimeFormatter`, `NSListFormatter`,
//! `NSDateIntervalFormatter`, `NSPersonNameComponents` and its formatter. Uses
//! `crate::apple::shared::described` for their settings, and `crate::apple::services::extras` for dates.
//!
//! All texts are in American English.
//!
//! Main parts, in order: the tables and `register`, file sizes, times from now, lists, date spans, names.

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self, Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSByteCountFormatterCountStyleMemory` and `…Binary` count in steps of 1,024.
const MEMORY_STYLE: usize = 1;
const BINARY_STYLE: usize = 3;
const SIZES: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
/// `NSRelativeDateTimeFormatterStyleNamed`.
const NAMED: usize = 1;
/// `NSRelativeDateTimeFormatterUnitsStyleShort` and `…Abbreviated`.
const SHORT: usize = 2;
const ABBREVIATED: usize = 3;

struct Span {
    seconds: f64,
    name: &'static str,
    short: &'static str,
    brief: &'static str,
}

const SPANS: [Span; 7] = [
    span(365.0 * 86_400.0, "year", "yr.", "y"),
    span(30.0 * 86_400.0, "month", "mo.", "mo"),
    span(7.0 * 86_400.0, "week", "wk.", "w"),
    span(86_400.0, "day", "day", "d"),
    span(3_600.0, "hour", "hr.", "h"),
    span(60.0, "minute", "min.", "m"),
    span(1.0, "second", "sec.", "s"),
];

const fn span(seconds: f64, name: &'static str, short: &'static str, brief: &'static str) -> Span {
    Span {
        seconds,
        name,
        short,
        brief,
    }
}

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
        name: "NSRelativeDateTimeFormatter",
        properties: &[
            ("dateTimeStyle", Kind::Whole(0)),
            ("unitsStyle", Kind::Whole(0)),
            ("formattingContext", Kind::Whole(0)),
            ("calendar", Copied),
            ("locale", Copied),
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
    Described {
        name: "NSPersonNameComponents",
        parent: "NSObject",
        properties: &[
            ("namePrefix", Copied),
            ("givenName", Copied),
            ("middleName", Copied),
            ("familyName", Copied),
            ("nameSuffix", Copied),
            ("nickname", Copied),
            ("phoneticRepresentation", Strong),
        ],
        ..BARE
    },
    Described {
        name: "NSPersonNameComponentsFormatter",
        properties: &[("style", Kind::Whole(0)), ("phonetic", Flag(false))],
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
    methods(
        runtime::class_named("NSRelativeDateTimeFormatter"),
        &[
            ("localizedStringFromTimeInterval:", from_interval as usize),
            ("localizedStringForDate:relativeToDate:", between_dates as usize),
            ("stringForObjectValue:", from_now as usize),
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
    let names = runtime::class_named("NSPersonNameComponentsFormatter");
    class_methods(
        names,
        &[(
            "localizedStringFromPersonNameComponents:style:options:",
            name_in_style as usize,
        )],
    );
    methods(
        names,
        &[
            ("stringFromPersonNameComponents:", full_name as usize),
            ("stringForObjectValue:", full_name as usize),
        ],
    );
}

fn text(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

fn whole(this: Id, name: &str) -> usize {
    runtime::send(this, name, &[])
}

// ----- File sizes -----

/// `count` bytes in words: whole kilobytes, tenths of megabytes, hundredths from gigabytes on.
fn size_text(count: i64, style: usize, words: bool) -> String {
    let step: f64 = if matches!(style, MEMORY_STYLE | BINARY_STYLE) {
        1024.0
    } else {
        1000.0
    };
    if count == 0 && words {
        return "Zero KB".into();
    }
    let size = count.unsigned_abs() as f64;
    let sign = if count < 0 { "-" } else { "" };
    if size < step {
        let word = if count.unsigned_abs() == 1 { "byte" } else { "bytes" };
        return format!("{sign}{} {word}", grouped(count.unsigned_abs()));
    }
    let mut value = size / step;
    let mut place = 0;
    // The next size up starts where this one would be written as a whole step.
    while place + 1 < SIZES.len() && value.round() >= step {
        value /= step;
        place += 1;
    }
    let number = format!("{value:.*}", place.min(2));
    let number = if number.contains('.') {
        number.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        number
    };
    format!("{sign}{number} {}", SIZES[place])
}

/// A whole number with a comma between each three digits.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

extern "C" fn bytes_in_style(_: Class, _: Sel, count: i64, style: usize) -> Id {
    text(&size_text(count, style, true))
}

extern "C" fn bytes_of(this: Id, _: Sel, count: i64) -> Id {
    let made = size_text(
        count,
        whole(this, "countStyle"),
        whole(this, "allowsNonnumericFormatting") & 0xFF != 0,
    );
    let (number, unit) = made.split_once(' ').unwrap_or((&made, ""));
    let shows = |name: &str| whole(this, name) & 0xFF != 0;
    text(match (shows("includesCount"), shows("includesUnit")) {
        (true, false) => number,
        (false, true) => unit,
        _ => &made,
    })
}

extern "C" fn bytes_of_number(this: Id, selector: Sel, number: Id) -> Id {
    if collections::is_number(number) {
        bytes_of(this, selector, collections::number_as_i64(number))
    } else {
        0
    }
}

// ----- Times from now -----

fn relative_text(seconds: f64, style: usize, units: usize) -> String {
    let size = seconds.abs();
    let last = SPANS.len() - 1;
    let place = SPANS.iter().position(|span| size >= span.seconds).unwrap_or(last);
    let span = &SPANS[place];
    let count = (size / span.seconds) as u64;
    let past = seconds < 0.0;
    if style == NAMED {
        let word = if matches!(units, SHORT | ABBREVIATED) {
            span.short
        } else {
            span.name
        };
        let named = match (span.name, count, past) {
            ("second", 0, _) => Some("now".to_string()),
            ("day", 1, true) => Some("yesterday".into()),
            ("day", 1, false) => Some("tomorrow".into()),
            ("year" | "month" | "week", 1, true) => Some(format!("last {word}")),
            ("year" | "month" | "week", 1, false) => Some(format!("next {word}")),
            _ => None,
        };
        if let Some(named) = named {
            return named;
        }
    }
    let amount = match units {
        ABBREVIATED => format!("{count}{}", span.brief),
        SHORT if span.name != "day" => format!("{count} {}", span.short),
        _ => format!("{count} {}{}", span.name, if count == 1 { "" } else { "s" }),
    };
    if past {
        format!("{amount} ago")
    } else {
        format!("in {amount}")
    }
}

extern "C" fn from_interval(this: Id, _: Sel, seconds: f64) -> Id {
    text(&relative_text(
        seconds,
        whole(this, "dateTimeStyle"),
        whole(this, "unitsStyle"),
    ))
}

extern "C" fn between_dates(this: Id, selector: Sel, date: Id, base: Id) -> Id {
    if date == 0 || base == 0 {
        return 0;
    }
    from_interval(this, selector, extras::date_value(date) - extras::date_value(base))
}

extern "C" fn from_now(this: Id, selector: Sel, date: Id) -> Id {
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    between_dates(this, selector, date, now)
}

// ----- Lists -----

fn list_in_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [start @ .., last] => format!("{}, and {last}", start.join(", ")),
    }
}

extern "C" fn joined(_: Class, _: Sel, items: Id) -> Id {
    let items: Vec<String> = collections::array_items(items).into_iter().map(string::get).collect();
    text(&list_in_words(&items))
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
    text(&list_in_words(&items))
}

// ----- Date spans -----

/// Both dates as `NSDateFormatter` writes them, with a dash between; one if they read the same.
extern "C" fn from_to(this: Id, _: Sel, from: Id, to: Id) -> Id {
    let class = runtime::class_named("NSDateFormatter");
    let formatter = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(formatter, "setDateStyle:", &[whole(this, "dateStyle")]);
    runtime::send(formatter, "setTimeStyle:", &[whole(this, "timeStyle")]);
    for (getter, setter) in [("locale", "setLocale:"), ("timeZone", "setTimeZone:")] {
        let value = runtime::send(this, getter, &[]);
        if value != 0 {
            runtime::send(formatter, setter, &[value]);
        }
    }
    let written = |date: Id| string::get(runtime::send(formatter, "stringFromDate:", &[date]));
    let (first, second) = (written(from), written(to));
    counted::release(formatter);
    if first == second {
        text(&first)
    } else {
        text(&format!("{first} \u{2013} {second}"))
    }
}

// ----- Names -----

/// `NSPersonNameComponentsFormatterStyleShort`, `…Long` and `…Abbreviated`.
const SHORT_NAME: usize = 1;
const LONG_NAME: usize = 3;
const INITIALS: usize = 4;

fn name_text(name: Id, style: usize) -> String {
    let part = |key: &str| match runtime::send(name, key, &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    let keys: &[&str] = match style {
        SHORT_NAME => {
            let nickname = part("nickname");
            if !nickname.is_empty() {
                return nickname;
            }
            &["givenName"]
        }
        LONG_NAME => &["namePrefix", "givenName", "middleName", "familyName", "nameSuffix"],
        _ => &["givenName", "familyName"],
    };
    let parts: Vec<String> = keys
        .iter()
        .map(|key| part(key))
        .filter(|part| !part.is_empty())
        .collect();
    if style == INITIALS {
        parts.iter().filter_map(|part| part.chars().next()).collect()
    } else {
        parts.join(" ")
    }
}

extern "C" fn name_in_style(_: Class, _: Sel, name: Id, style: usize, _options: usize) -> Id {
    text(&name_text(name, style))
}

extern "C" fn full_name(this: Id, _: Sel, name: Id) -> Id {
    if name == 0 {
        return 0;
    }
    text(&name_text(name, whole(this, "style")))
}
