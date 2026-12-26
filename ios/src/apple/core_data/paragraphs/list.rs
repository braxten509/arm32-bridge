//! `NSTextList`: what stands before each item of a list.
//!
//! Used by `super::style` and `crate::apple::core_data::rich_text`.
//! Uses `crate::apple::core_data::{collections, string}` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, making one from Rust, the class's own messages, and the markers.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FORMAT: &str = "list.format";
const CHOICES: &str = "list.options";
const START: &str = "list.start";
const GREEK_LETTERS: i64 = 24;
const LATIN_LETTERS: i64 = 26;
/// Roman numbers have no sign for five thousand, so Apple starts over at four.
const ROMAN_THOUSANDS: i64 = 4;

pub(super) fn register() {
    let class = define_class("NSTextList", "NSObject", 8);
    class_methods(
        class,
        &[
            ("includesTextListMarkers", includes_markers as usize),
            ("supportsSecureCoding", supports_secure_coding as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithMarkerFormat:options:", init_simple as usize),
            ("initWithMarkerFormat:options:startingItemNumber:", init as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("markerFormat", marker_format as usize),
            ("listOptions", list_options as usize),
            ("startingItemNumber", start as usize),
            ("setStartingItemNumber:", set_start as usize),
            ("isOrdered", is_ordered as usize),
            ("markerForItemNumber:", marker_for_item as usize),
            ("copyWithZone:", copy as usize),
            ("description", description as usize),
        ],
    );
}

/// A new list whose items start at `first`.
pub(in crate::apple::core_data) fn make(format: &str, first: i64) -> Id {
    let list = runtime::send(runtime::class_named("NSTextList"), "alloc", &[]);
    init(list, 0, string::hand_out(format), 0, first as isize)
}

/// The marker's form, such as `{decimal}.`.
pub(in crate::apple::core_data) fn format_of(this: Id) -> String {
    match property_get(this, FORMAT).unwrap_or(0) as Id {
        0 => String::new(),
        text => string::get(text),
    }
}

extern "C" fn includes_markers(_: Class, _: Sel) -> bool {
    false
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init_simple(this: Id, selector: Sel, format: Id, choices: usize) -> Id {
    init(this, selector, format, choices, 1)
}

extern "C" fn init(this: Id, _: Sel, format: Id, choices: usize, first: isize) -> Id {
    let format = if format == 0 { string::hand_out("") } else { format };
    let copy = runtime::send(format, "copy", &[]);
    property_set_object(this, FORMAT, copy);
    counted::release_extra_copy(copy);
    property_set(this, CHOICES, choices as u64);
    property_set(this, START, first as u64);
    this
}

extern "C" fn marker_format(this: Id, _: Sel) -> Id {
    property_get(this, FORMAT).unwrap_or(0) as Id
}

extern "C" fn list_options(this: Id, _: Sel) -> usize {
    property_get(this, CHOICES).unwrap_or(0) as usize
}

pub(in crate::apple::core_data) extern "C" fn start(this: Id, _: Sel) -> isize {
    property_get(this, START).unwrap_or(1) as isize
}

extern "C" fn set_start(this: Id, _: Sel, first: isize) {
    property_set(this, START, first as u64);
}

/// Counting lists name a way to count that isn't a picture.
extern "C" fn is_ordered(this: Id, _: Sel) -> bool {
    let format = format_of(this);
    name_in(&format).is_some_and(|name| picture(name).is_none())
}

extern "C" fn marker_for_item(this: Id, _: Sel, number: isize) -> Id {
    string::hand_out(&marker(&format_of(this), number as i64))
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    for (value, key) in [
        (list_options(this, 0), "NSOptions"),
        (start(this, 0) as usize, "NSStartingItemNumber"),
    ] {
        runtime::send(coder, "encodeInteger:forKey:", &[value, string::hand_out(key)]);
    }
    let format = marker_format(this, 0);
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[format, string::hand_out("NSMarkerFormat")],
    );
}

extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let whole = |key: &str| runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out(key)]);
    let format = collections::saved_object(coder, "NSMarkerFormat", &["NSString"]);
    init(
        this,
        selector,
        format,
        whole("NSOptions"),
        whole("NSStartingItemNumber") as isize,
    )
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    string::hand_out(&format!(
        "NSTextList {this:#x} format <{}> options {:#x} start at {}",
        format_of(this),
        list_options(this, 0),
        start(this, 0)
    ))
}

/// The word between the braces of a marker's form.
fn name_in(format: &str) -> Option<&str> {
    let (_, rest) = format.split_once('{')?;
    rest.split_once('}').map(|(name, _)| name)
}

fn picture(name: &str) -> Option<&'static str> {
    Some(match name {
        "disc" => "\u{2022}",
        "circle" => "\u{25E6}",
        "square" => "\u{25AA}",
        "hyphen" => "\u{2043}",
        "box" => "\u{25AB}",
        "check" => "\u{2713}",
        "diamond" => "\u{25C6}",
        _ => return None,
    })
}

/// The marker before the item with this number.
pub(in crate::apple::core_data) fn marker(format: &str, number: i64) -> String {
    let Some(name) = name_in(format) else {
        return format.to_string();
    };
    let value = match name {
        "lower-alpha" | "lower-latin" => letter('a', LATIN_LETTERS, number),
        "upper-alpha" | "upper-latin" => letter('A', LATIN_LETTERS, number),
        "lower-greek" => greek(number),
        "lower-roman" => roman(number),
        "upper-roman" => roman(number).to_uppercase(),
        "octal" => format!("{number:o}"),
        "lower-hexadecimal" => format!("{number:x}"),
        "upper-hexadecimal" => format!("{number:X}"),
        _ => picture(name).map_or_else(|| number.to_string(), str::to_string),
    };
    format.replacen(&format!("{{{name}}}"), &value, 1)
}

/// Letters start over after the last one; numbers below one give signs before the first, as Apple's do.
fn letter(first: char, count: i64, number: i64) -> String {
    let code = i64::from(first as u32) + (number - 1) % count;
    char::from_u32(code as u32).map(String::from).unwrap_or_default()
}

fn greek(number: i64) -> String {
    // The second form of sigma, only used at the end of words, is left out.
    const FINAL_SIGMA: i64 = 17;
    let place = (number - 1) % GREEK_LETTERS;
    let skipped = i64::from(place >= FINAL_SIGMA);
    letter('\u{3B1}', i64::MAX, place + skipped + 1)
}

fn roman(number: i64) -> String {
    const SIGNS: [(i64, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    if number <= 0 {
        return number.to_string();
    }
    let mut rest = number % (ROMAN_THOUSANDS * SIGNS[0].0);
    let mut text = String::new();
    for (value, sign) in SIGNS {
        while rest >= value {
            text.push_str(sign);
            rest -= value;
        }
    }
    text
}
