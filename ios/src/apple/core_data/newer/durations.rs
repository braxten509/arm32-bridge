//! `NSDateComponentsFormatter`: a span of time as text, such as "1:02:03" or "2 hr, 5 min".
//!
//! Used by `super::register`. Uses `core_data::string`, `shared::{counted, described, object}` and
//! `apple_objects::runtime`.
//!
//! The words are English ones. A year has 365 days here and a month 30, as no starting day is known.
//!
//! Main parts, in order: the units, `register`, splitting a span into units (`parts_of`), writing them
//! (`written`), and the methods.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

struct Unit {
    /// Its bit in `NSCalendarUnit`, and what `NSDateComponents` calls it.
    bit: usize,
    part: &'static str,
    seconds: i64,
    letter: &'static str,
    /// One and several of it, for the short style.
    short: [&'static str; 2],
    full: &'static str,
}

const fn unit(
    (bit, part): (usize, &'static str),
    seconds: i64,
    letter: &'static str,
    short: [&'static str; 2],
    full: &'static str,
) -> Unit {
    Unit {
        bit,
        part,
        seconds,
        letter,
        short,
        full,
    }
}

const DAY: i64 = 86_400;
const UNITS: [Unit; 7] = [
    unit((4, "year"), 365 * DAY, "y", ["yr", "yrs"], "year"),
    unit((8, "month"), 30 * DAY, "mo", ["mth", "mths"], "month"),
    unit((4096, "weekOfMonth"), 7 * DAY, "w", ["wk", "wks"], "week"),
    unit((16, "day"), DAY, "d", ["day", "days"], "day"),
    unit((32, "hour"), 3600, "h", ["hr", "hr"], "hour"),
    unit((64, "minute"), 60, "m", ["min", "min"], "minute"),
    unit((128, "second"), 1, "s", ["sec", "sec"], "second"),
];
/// Where weeks are in `UNITS`, and the other number for them, `NSCalendarUnitWeekOfYear`.
const WEEK: usize = 2;
const WEEK_OF_YEAR: usize = 8192;
/// So many seconds are told at the most, about 30,000 years.
const MOST_SECONDS: f64 = 1e12;
/// Where the units of a clock begin in `UNITS`.
const CLOCK: usize = 4;

/// `NSDateComponentsFormatterUnitsStyle`.
const POSITIONAL: isize = 0;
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
/// `NSNumberFormatterSpellOutStyle`.
const NUMBERS_AS_WORDS: usize = 5;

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
        ],
    );
}

/// How a formatter writes.
struct Manner {
    style: isize,
    allowed: usize,
    zeros: usize,
    most: usize,
    collapses: bool,
    before: &'static str,
    after: &'static str,
}

fn manner_of(this: Id) -> Manner {
    let whole = |name: &str| runtime::send(this, name, &[]);
    let flag = |name: &str| whole(name) & 0xFF != 0;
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
    }
}

/// How many of each allowed unit `seconds` has, by the unit's place in `UNITS`.
fn parts_of(seconds: i64, manner: &Manner) -> Vec<(usize, i64)> {
    let usual = if manner.style == POSITIONAL { CLOCK } else { 0 };
    let mut allowed: Vec<usize> = (0..UNITS.len())
        .filter(|&place| match manner.allowed {
            // Weeks are only told when a game asks for them.
            0 => place >= usual && place != WEEK,
            allowed if place == WEEK => allowed & (UNITS[WEEK].bit | WEEK_OF_YEAR) != 0,
            allowed => allowed & UNITS[place].bit != 0,
        })
        .collect();
    if allowed.is_empty() {
        allowed.push(UNITS.len() - 1);
    }
    if manner.collapses && allowed.len() > 1 {
        let is_one = |place: usize| seconds / UNITS[place].seconds == 1;
        if let Some(first) = allowed.iter().position(|&place| seconds >= UNITS[place].seconds) {
            if is_one(allowed[first]) && first + 1 < allowed.len() {
                allowed.drain(..=first);
            }
        }
    }
    let mut left = seconds;
    if manner.most > 0 {
        let first = allowed
            .iter()
            .position(|&place| left >= UNITS[place].seconds)
            .unwrap_or(allowed.len() - 1);
        // What is left out is rounded into the last unit that is told.
        if let Some(&last) = allowed.get(first + manner.most - 1) {
            let size = UNITS[last].seconds;
            left = (left + size / 2) / size * size;
            allowed.truncate(first + manner.most);
            // Units before the first that counts would take the place of others.
            allowed.drain(..first);
        }
    }
    let mut parts = Vec::with_capacity(allowed.len());
    for place in allowed {
        parts.push((place, left / UNITS[place].seconds));
        left %= UNITS[place].seconds;
    }
    parts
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
    let start = parts.iter().position(|part| part.1 != 0).unwrap_or(parts.len());
    let end = parts
        .iter()
        .rposition(|part| part.1 != 0)
        .map_or(start, |place| place + 1);
    let mut place = 0;
    parts.retain(|part| {
        let here = place;
        place += 1;
        part.1 != 0
            || !(here < start && drops & DROP_LEADING != 0
                || here >= start && here < end && drops & DROP_MIDDLE != 0
                || here >= end && drops & DROP_TRAILING != 0)
    });
    // Nothing at all is still told as none of the smallest unit.
    if parts.is_empty() {
        parts.push(last);
    }
    parts
}

fn spelled(number: i64) -> String {
    let value = runtime::send(
        runtime::class_named("NSNumber"),
        "numberWithLongLong:",
        &[number as usize],
    );
    let words = runtime::send(
        runtime::class_named("NSNumberFormatter"),
        "localizedStringFromNumber:numberStyle:",
        &[value, NUMBERS_AS_WORDS],
    );
    match words {
        0 => number.to_string(),
        words => string::get(words),
    }
}

fn written(seconds: f64, manner: &Manner) -> String {
    let parts = without_zeros(parts_of(seconds.abs().min(MOST_SECONDS) as i64, manner), manner);
    let mut text = String::from(manner.before);
    if seconds <= -1.0 {
        text.push('-');
    }
    for (index, &(place, number)) in parts.iter().enumerate() {
        let unit = &UNITS[place];
        if manner.style == POSITIONAL {
            let is_clock = place >= CLOCK;
            if index > 0 {
                text.push_str(if is_clock && parts[index - 1].0 >= CLOCK {
                    ":"
                } else {
                    " "
                });
            }
            let is_first = index == 0 || parts[index - 1].0 < CLOCK;
            let pads = is_clock && (!is_first || manner.zeros & PAD != 0);
            text.push_str(&if pads {
                format!("{number:02}")
            } else {
                number.to_string()
            });
            if !is_clock {
                text.push_str(unit.letter);
            }
            continue;
        }
        if index > 0 {
            text.push_str(match manner.style {
                ABBREVIATED | BRIEF => " ",
                _ => ", ",
            });
        }
        let several = usize::from(number != 1);
        let ending = ["", "s"][several];
        text.push_str(&match manner.style {
            ABBREVIATED => format!("{number}{}", unit.letter),
            SHORT => format!("{number} {}", unit.short[several]),
            BRIEF => format!("{number}{}", unit.short[several]),
            SPELLED => format!("{} {}{ending}", spelled(number), unit.full),
            _ => format!("{number} {}{ending}", unit.full),
        });
    }
    text + manner.after
}

fn text(seconds: f64, manner: &Manner) -> Id {
    if !seconds.is_finite() {
        return 0;
    }
    counted::autorelease(string::make(&written(seconds, manner)))
}

extern "C" fn from_seconds(this: Id, _: Sel, seconds: f64) -> Id {
    text(seconds, &manner_of(this))
}

extern "C" fn from_dates(this: Id, _: Sel, from: Id, to: Id) -> Id {
    if from == 0 || to == 0 {
        return 0;
    }
    let selector = runtime::sel("timeIntervalSinceDate:");
    let Some(found) = runtime::imp_for(to, selector) else {
        return 0;
    };
    let ask: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(found) };
    text(ask(to, selector, from), &manner_of(this))
}

/// What a game set of one part of the components.
fn part_in(components: Id, part: &str) -> Option<f64> {
    let number = runtime::send(components, part, &[]) as isize;
    // `NSDateComponentUndefined`, of either kind of game.
    (number != isize::MAX && number != i32::MAX as isize).then_some(number as f64)
}

/// A clock made of components ends with the smallest unit they have: two hours and five minutes are "2:05".
fn only_given(mut manner: Manner, components: Id) -> Manner {
    let last = (CLOCK..UNITS.len()).rfind(|&place| part_in(components, UNITS[place].part).is_some());
    if let Some(last) = last.filter(|_| manner.style == POSITIONAL && manner.allowed == 0) {
        manner.allowed = UNITS[CLOCK..=last].iter().map(|unit| unit.bit).sum();
    }
    manner
}

fn seconds_in(components: Id) -> f64 {
    let ask = |part: &str| part_in(components, part);
    let told = |unit: &Unit| {
        let other = || (unit.part == "weekOfMonth").then(|| ask("weekOfYear")).flatten();
        ask(unit.part).or_else(other).unwrap_or(0.0) * unit.seconds as f64
    };
    UNITS.iter().map(told).sum()
}

extern "C" fn from_components(this: Id, _: Sel, components: Id) -> Id {
    if components == 0 || !runtime::responds(components, "weekOfMonth") {
        return 0;
    }
    text(seconds_in(components), &only_given(manner_of(this), components))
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
    };
    text(seconds_in(components), &only_given(manner, components))
}
