//! `NSDateComponentsFormatter`: a span of time as text, such as "1:02:03" or "2 hr, 5 min".
//!
//! Used by `super::{register, duration_parts}`. Uses `core_data::{dates, string}`, `shared::{counted, described, object}` and
//! `apple_objects::runtime`.
//!
//! Months and years are those of the formatter's calendar, counted from its reference date, or from the
//! first day of 2001.
//!
//! Main parts, in order: the units, `register`, which zeros are told, writing the units (`written`), and
//! the methods. `super::duration_parts` splits a span into units.

use super::duration_parts::parts_of;
use crate::apple::core_data::dates::{date_seconds, time_after};
use crate::apple::core_data::language_data::numbers::NumberLocaleData;
use crate::apple::core_data::{language_data, numbers, string};
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) struct Unit {
    /// Its bit in `NSCalendarUnit`, and what `NSDateComponents` calls it.
    pub(super) bit: usize,
    part: &'static str,
    letter: &'static str,
    /// One and several of it, for the short style.
    short: [&'static str; 2],
    full: &'static str,
}

const fn unit(
    (bit, part): (usize, &'static str),
    letter: &'static str,
    short: [&'static str; 2],
    full: &'static str,
) -> Unit {
    Unit {
        bit,
        part,
        letter,
        short,
        full,
    }
}

pub(super) const UNITS: [Unit; 7] = [
    unit((4, "year"), "y", ["yr", "yrs"], "year"),
    unit((8, "month"), "mo", ["mth", "mths"], "month"),
    unit((4096, "weekOfMonth"), "w", ["wk", "wks"], "week"),
    unit((16, "day"), "d", ["day", "days"], "day"),
    unit((32, "hour"), "h", ["hr", "hr"], "hour"),
    unit((64, "minute"), "m", ["min", "min"], "minute"),
    unit((128, "second"), "s", ["sec", "sec"], "second"),
];
/// `NSCalendarUnitWeekOfYear`: counted when a game asks for it, but never told.
pub(super) const WEEK_OF_YEAR: usize = 8192;
/// So many seconds are told at the most, about 30,000 years.
const MOST_SECONDS: f64 = 1e12;
/// Where the units of a clock begin in `UNITS`.
const CLOCK: usize = 4;
/// Digits stand in groups of three.
const GROUP: usize = 3;

/// `NSDateComponentsFormatterUnitsStyle`.
pub(super) const POSITIONAL: isize = 0;
const ABBREVIATED: isize = 1;
const SHORT: isize = 2;
const SPELLED: isize = 4;
const BRIEF: isize = 5;
/// `NSDateComponentsFormatterZeroFormattingBehavior`.
const ZEROS_USUAL: usize = 1;
const DROP_LEADING: usize = 2;
const DROP_MIDDLE: usize = 4;
const DROP_TRAILING: usize = 8;
const PAD: usize = 1 << 16;

const CLASS: &[Described] = &[Described {
    name: "NSDateComponentsFormatter",
    parent: "NSFormatter",
    properties: &[
        ("unitsStyle", Whole(POSITIONAL)),
        ("allowedUnits", Whole(0)),
        ("zeroFormattingBehavior", Whole(ZEROS_USUAL as isize)),
        ("calendar", Strong),
        ("referenceDate", Strong),
        ("allowsFractionalUnits", Flag(false)),
        ("maximumUnitCount", Whole(0)),
        ("collapsesLargestUnit", Flag(false)),
        ("includesApproximationPhrase", Flag(false)),
        ("includesTimeRemainingPhrase", Flag(false)),
        ("formattingContext", Whole(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASS);
    let class = runtime::class_named("NSDateComponentsFormatter");
    class_methods(
        class,
        &[("localizedStringFromDateComponents:unitsStyle:", in_style as usize)],
    );
    methods(
        class,
        &[
            ("stringFromTimeInterval:", from_seconds as usize),
            ("stringFromDate:toDate:", from_dates as usize),
            ("stringFromDateComponents:", from_components as usize),
            ("stringForObjectValue:", from_components as usize),
            ("calendar", calendar_of as usize),
        ],
    );
}

/// How a game wants a span told.
pub(super) struct Manner {
    pub(super) style: isize,
    pub(super) allowed: usize,
    zeros: usize,
    pub(super) most: usize,
    pub(super) collapses: bool,
    before: &'static str,
    after: &'static str,
    locale_id: String,
    pub(super) calendar: Id,
    /// Where the span begins, in seconds since 2001.
    pub(super) start: f64,
}

/// The calendar a game gave the formatter, or else the usual one.
extern "C" fn calendar_of(this: Id, _: Sel) -> Id {
    match property_get(this, "calendar").unwrap_or(0) as Id {
        0 => runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]),
        given => given,
    }
}

fn manner_of(this: Id) -> Manner {
    let whole = |name: &str| runtime::send(this, name, &[]);
    let flag = |name: &str| whole(name) & 0xFF != 0;
    let calendar = whole("calendar");
    let start = match whole("referenceDate") {
        0 => 0.0,
        date => date_seconds(date),
    };
    Manner {
        style: whole("unitsStyle") as isize,
        allowed: whole("allowedUnits"),
        zeros: whole("zeroFormattingBehavior"),
        most: whole("maximumUnitCount"),
        collapses: flag("collapsesLargestUnit"),
        before: if flag("includesApproximationPhrase") {
            "About "
        } else {
            ""
        },
        after: if flag("includesTimeRemainingPhrase") {
            " remaining"
        } else {
            ""
        },
        locale_id: numbers::locale_identifier(runtime::send(calendar, "locale", &[])),
        calendar,
        start,
    }
}

fn without_zeros(mut parts: Vec<(usize, i64)>, manner: &Manner) -> Vec<(usize, i64)> {
    let mut drops = manner.zeros;
    if drops & ZEROS_USUAL != 0 {
        drops = match manner.style {
            POSITIONAL => DROP_LEADING,
            _ => DROP_LEADING | DROP_MIDDLE | DROP_TRAILING,
        };
    }
    let last = parts[parts.len() - 1];
    let smallest = parts.len() - 1;
    let start = parts.iter().position(|part| part.1 != 0).unwrap_or(parts.len());
    let end = parts.iter().rposition(|part| part.1 != 0).map_or(0, |place| place + 1);
    let mut place = 0;
    parts.retain(|part| {
        let here = place;
        place += 1;
        // The "middle" is every unit but the smallest, as Apple counts it.
        part.1 != 0
            || !(here < start && drops & DROP_LEADING != 0
                || here < smallest && drops & DROP_MIDDLE != 0
                || here >= end && drops & DROP_TRAILING != 0)
    });
    // Nothing at all is still told as none of the smallest unit.
    if parts.is_empty() {
        parts.push(last);
    }
    parts
}

fn spelled(number: i64, locale_id: &str) -> String {
    language_data::rbnf::format_spellout(locale_id, number as f64, Some(i128::from(number)))
        .unwrap_or_else(|| number.to_string())
}

/// A number in the digits and groups of the language.
fn localized(number: i64, data: &NumberLocaleData) -> String {
    let second = language_data::numbers::parse_number_pattern(&data.decimal_pattern).secondary_group;
    let grouped = numbers::group_digits_min(
        &number.to_string(),
        &data.group,
        GROUP,
        second,
        data.minimum_grouping_digits,
    );
    language_data::numbers::to_locale_digits(&grouped, &data.digits)
}

/// One unit with its number; `number` is negative for the first unit of a span that goes back.
fn format_unit_piece(place: usize, number: i64, style: isize, locale_id: &str, data: &NumberLocaleData) -> String {
    let unit = &UNITS[place];
    let number_text = match (style, number < 0) {
        (SPELLED, _) => spelled(number, locale_id),
        (_, true) => format!("{}{}", data.minus_sign, localized(-number, data)),
        _ => localized(number, data),
    };
    let width_index = match style {
        POSITIONAL | ABBREVIATED => 2,
        SHORT | BRIEF => 1,
        _ => 0,
    };
    let parts = language_data::split_locale(locale_id);
    if width_index == 2 && parts.language == "en" {
        return format!("{number_text}{}", unit.letter);
    }
    let size = number.abs();
    let plural = language_data::numbers::plural_category_for(locale_id, size as f64, 0);
    if let Some(template) = language_data::supplemental::duration_unit_template(locale_id, place, width_index, plural) {
        let rendered = template.replace("{0}", &number_text);
        let compact_brief = matches!(parts.language.as_str(), "en" | "de" | "th" | "vi" | "ms")
            || (parts.language == "fr" && parts.region.as_deref() == Some("CA"));
        if style == BRIEF && compact_brief {
            return rendered.replace(' ', "");
        }
        return rendered;
    }
    let several = usize::from(size != 1);
    let ending = ["", "s"][several];
    match style {
        POSITIONAL | ABBREVIATED => format!("{number_text}{}", unit.letter),
        SHORT => format!("{number_text} {}", unit.short[several]),
        BRIEF => format!("{number_text}{}", unit.short[several]),
        _ => format!("{number_text} {}{ending}", unit.full),
    }
}

fn join_unit_pieces(pieces: &[String], style: isize, locale_id: &str) -> String {
    if pieces.is_empty() {
        return String::new();
    }
    if pieces.len() == 1 {
        return pieces[0].clone();
    }
    let list_style = match style {
        POSITIONAL | ABBREVIATED | BRIEF => language_data::supplemental::LIST_STYLE_UNIT_NARROW,
        SHORT => language_data::supplemental::LIST_STYLE_UNIT_SHORT,
        _ => language_data::supplemental::LIST_STYLE_UNIT,
    };
    let patterns = language_data::supplemental::list_patterns_styled(locale_id, list_style);
    // The two shortest styles tell their units with spaces between, where the language writes any.
    let language = language_data::split_locale(locale_id).language;
    let is_narrow = list_style == language_data::supplemental::LIST_STYLE_UNIT_NARROW;
    if is_narrow && patterns[2].contains(' ') && !matches!(language.as_str(), "he" | "nb" | "bg" | "sl") {
        return pieces.join(" ");
    }
    if pieces.len() == 2 {
        return patterns[0].replace("{0}", &pieces[0]).replace("{1}", &pieces[1]);
    }
    let mut joined = patterns[3]
        .replace("{0}", &pieces[pieces.len() - 2])
        .replace("{1}", &pieces[pieces.len() - 1]);
    for item in pieces[1..pieces.len() - 2].iter().rev() {
        joined = patterns[2].replace("{0}", item).replace("{1}", &joined);
    }
    patterns[1].replace("{0}", &pieces[0]).replace("{1}", &joined)
}

/// The units of a clock, such as "2:03:04".
fn clock_text(parts: &[(usize, i64)], pads_first: bool, data: &NumberLocaleData) -> String {
    let number = |(index, &(_, number)): (usize, &(usize, i64))| {
        if index > 0 || pads_first {
            language_data::numbers::to_locale_digits(&format!("{number:02}"), &data.digits)
        } else {
            localized(number, data)
        }
    };
    let numbers: Vec<String> = parts.iter().enumerate().map(number).collect();
    numbers.join(&data.time_separator)
}

fn written(seconds: f64, manner: &Manner) -> Option<String> {
    let seconds = seconds.trunc().clamp(-MOST_SECONDS, MOST_SECONDS);
    let parts = without_zeros(parts_of(seconds, manner)?, manner);
    let is_back = seconds < 0.0;
    let data = language_data::numbers::number_locale_data(&manner.locale_id);
    let clock_start = parts.iter().position(|part| part.0 >= CLOCK).unwrap_or(parts.len());
    // After days, hours alone are not a clock: "1d 2h".
    let has_clock = manner.style == POSITIONAL
        && match parts.len() - clock_start {
            0 => false,
            1 => clock_start == 0,
            // Nor are units with one missing between them: "1h 5s".
            count => parts[parts.len() - 1].0 - parts[clock_start].0 + 1 == count,
        };
    let (units, clock) = parts.split_at(if has_clock { clock_start } else { parts.len() });
    let piece = |(index, &(place, number)): (usize, &(usize, i64))| {
        let number = if is_back && index == 0 { -number } else { number };
        format_unit_piece(place, number, manner.style, &manner.locale_id, &data)
    };
    let pieces: Vec<String> = units.iter().enumerate().map(piece).collect();
    let mut text = String::from(manner.before) + &join_unit_pieces(&pieces, manner.style, &manner.locale_id);
    if has_clock {
        if !units.is_empty() {
            text.push(' ');
        }
        // The clock tells for itself that it goes back.
        if is_back && clock.iter().any(|part| part.1 != 0) {
            text.push_str(&data.minus_sign);
        }
        text.push_str(&clock_text(clock, manner.zeros & PAD != 0, &data));
    }
    Some(text + manner.after)
}

fn text(seconds: f64, manner: &Manner) -> Id {
    if !seconds.is_finite() {
        return 0;
    }
    written(seconds, manner).map_or(0, |text| string::hand_out(&text))
}

extern "C" fn from_seconds(this: Id, _: Sel, seconds: f64) -> Id {
    text(seconds, &manner_of(this))
}

extern "C" fn from_dates(this: Id, _: Sel, from: Id, to: Id) -> Id {
    if from == 0 || to == 0 {
        return 0;
    }
    let mut manner = manner_of(this);
    manner.start = date_seconds(from);
    text(date_seconds(to) - manner.start, &manner)
}

/// What a game set of the components, by unit.
fn amounts_in(components: Id) -> Vec<(u64, i64)> {
    let ask = |bit: usize, part: &str| {
        let number = runtime::send(components, part, &[]) as isize;
        // `NSDateComponentUndefined`, of either kind of game.
        (number != isize::MAX && number != i32::MAX as isize).then_some((bit as u64, number as i64))
    };
    let mut amounts: Vec<_> = UNITS.iter().filter_map(|unit| ask(unit.bit, unit.part)).collect();
    amounts.extend(ask(WEEK_OF_YEAR, "weekOfYear"));
    amounts
}

/// Components are told in the units they have, unless the game allows others.
fn text_of_components(components: Id, mut manner: Manner) -> Id {
    let amounts = amounts_in(components);
    if manner.allowed == 0 {
        manner.allowed = amounts.iter().map(|&(bit, _)| bit as usize).sum();
    }
    let end = time_after(manner.calendar, &amounts, manner.start);
    text(end - manner.start, &manner)
}

extern "C" fn from_components(this: Id, _: Sel, components: Id) -> Id {
    if components == 0 || !runtime::responds(components, "weekOfMonth") {
        return 0;
    }
    text_of_components(components, manner_of(this))
}

extern "C" fn in_style(_class: Class, _: Sel, components: Id, style: isize) -> Id {
    if components == 0 {
        return 0;
    }
    let manner = Manner {
        style,
        allowed: 0,
        zeros: ZEROS_USUAL,
        most: 0,
        collapses: false,
        before: "",
        after: "",
        locale_id: numbers::locale_identifier(0),
        calendar: runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]),
        start: 0.0,
    };
    text_of_components(components, manner)
}
