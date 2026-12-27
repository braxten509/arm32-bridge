//! `NSTextCheckingResult`: where something was found in a text, and what it says.
//!
//! Used by `super` for matches of patterns and by programs that make results of their own. Uses `super::detector` for
//! what a detector found, `shared::{object, properties}`, `core_data::{collections, string}` and `services::extras`.
//!
//! Main parts, in order: the kinds, `register`, making results, their places, moving, and what they say.

use super::detector::{Item, ADDRESS, DATE, LINK, PHONE, TRANSIT};
use super::{copy_unchanging, payload, set_payload, Expression, NOT_FOUND, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{
    property_get, property_set, property_set_new, property_set_object, stored_properties,
};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

// `NSTextCheckingType`; the others are in `detector`.
const ORTHOGRAPHY: u64 = 1;
const SPELLING: u64 = 1 << 1;
const GRAMMAR: u64 = 1 << 2;
const QUOTE: u64 = 1 << 6;
const DASH: u64 = 1 << 7;
const REPLACEMENT: u64 = 1 << 8;
const CORRECTION: u64 = 1 << 9;
const REGULAR_EXPRESSION: u64 = 1 << 10;

/// What an `NSTextCheckingResult` object holds; what it says are its properties.
struct Found {
    kind: u64,
    expression: Id,
    ranges: Vec<Range>,
}

pub(super) fn register() {
    let class = define_class("NSTextCheckingResult", "NSObject", OBJECT_INSTANCE_SIZE);
    register_makers(class);
    methods(
        class,
        &[
            ("range", range as usize),
            ("rangeAtIndex:", range_at as usize),
            ("rangeWithName:", range_with_name as usize),
            ("numberOfRanges", number_of_ranges as usize),
            ("resultType", result_type as usize),
            ("regularExpression", expression as usize),
            ("resultByAdjustingRangesWithOffset:", moved as usize),
            ("copyWithZone:", copy_unchanging as usize),
            ("URL", url as usize),
            ("phoneNumber", phone_number as usize),
            ("date", date as usize),
            ("timeZone", time_zone as usize),
            ("duration", duration as usize),
            ("components", components as usize),
            ("addressComponents", components as usize),
            ("replacementString", replacement as usize),
            ("alternativeStrings", alternatives as usize),
            ("orthography", orthography as usize),
            ("grammarDetails", grammar_details as usize),
            ("description", description as usize),
        ],
    );
}

fn register_makers(class: Class) {
    class_methods(
        class,
        &[
            (
                "regularExpressionCheckingResultWithRanges:count:regularExpression:",
                with_ranges as usize,
            ),
            ("spellCheckingResultWithRange:", spelling as usize),
            (
                "orthographyCheckingResultWithRange:orthography:",
                with_orthography as usize,
            ),
            ("grammarCheckingResultWithRange:details:", with_grammar as usize),
            ("dateCheckingResultWithRange:date:", with_date as usize),
            (
                "dateCheckingResultWithRange:date:timeZone:duration:",
                with_date_and_zone as usize,
            ),
            ("addressCheckingResultWithRange:components:", with_address as usize),
            ("linkCheckingResultWithRange:URL:", with_link as usize),
            ("quoteCheckingResultWithRange:replacementString:", with_quote as usize),
            ("dashCheckingResultWithRange:replacementString:", with_dash as usize),
            (
                "replacementCheckingResultWithRange:replacementString:",
                with_replacement as usize,
            ),
            (
                "correctionCheckingResultWithRange:replacementString:",
                with_correction as usize,
            ),
            (
                "correctionCheckingResultWithRange:replacementString:alternativeStrings:",
                with_corrections as usize,
            ),
            (
                "phoneNumberCheckingResultWithRange:phoneNumber:",
                with_phone_number as usize,
            ),
            (
                "transitInformationCheckingResultWithRange:components:",
                with_transit as usize,
            ),
        ],
    );
}

// ----- Making results -----

fn make(kind: u64, expression: Id, ranges: Vec<Range>) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSTextCheckingResult"));
    set_payload(
        object,
        Found {
            kind,
            expression,
            ranges,
        },
    );
    object
}

/// A match of a pattern, or what a detector found.
pub(super) fn make_result(expression: Id, ranges: Vec<Range>, item: Option<Item>) -> Id {
    let Some(item) = item else {
        return make(REGULAR_EXPRESSION, expression, ranges);
    };
    let result = make(item.kind(), 0, ranges);
    match item {
        Item::Link(link) => {
            let link = runtime::send(
                runtime::class_named("NSURL"),
                "URLWithString:",
                &[string::hand_out(&link)],
            );
            property_set_object(result, "URL", link);
        }
        Item::Phone(number) => property_set_object(result, "phoneNumber", string::hand_out(&number)),
        Item::Date(seconds, length) => {
            property_set_object(result, "date", extras::date_from_unix_seconds(seconds));
            property_set(result, "duration", length.to_bits());
        }
        Item::Address(parts) | Item::Transit(parts) => {
            let pairs: Vec<_> = parts
                .iter()
                .map(|(name, value)| (string::hand_out(name), string::hand_out(value)))
                .collect();
            property_set_new(result, "components", collections::dictionary_from(&pairs));
        }
    }
    result
}

/// A result of a program's own that says one thing.
fn telling(kind: u64, range: Range, name: &'static str, value: Id) -> Id {
    let result = make(kind, 0, vec![range]);
    property_set_object(result, name, value);
    result
}

extern "C" fn with_ranges(_: Class, _: Sel, ranges: *const Range, count: usize, expression: Id) -> Id {
    let ranges = if ranges.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(ranges, count) }.to_vec()
    };
    make(REGULAR_EXPRESSION, expression, ranges)
}

extern "C" fn spelling(_: Class, _: Sel, range: Range) -> Id {
    make(SPELLING, 0, vec![range])
}

macro_rules! makers {
    ($($maker:ident: $kind:ident, $name:literal;)*) => {
        $(extern "C" fn $maker(_: Class, _: Sel, range: Range, value: Id) -> Id {
            telling($kind, range, $name, value)
        })*
    };
}

makers! {
    with_orthography: ORTHOGRAPHY, "orthography";
    with_grammar: GRAMMAR, "grammarDetails";
    with_date: DATE, "date";
    with_address: ADDRESS, "components";
    with_link: LINK, "URL";
    with_quote: QUOTE, "replacementString";
    with_dash: DASH, "replacementString";
    with_replacement: REPLACEMENT, "replacementString";
    with_correction: CORRECTION, "replacementString";
    with_phone_number: PHONE, "phoneNumber";
    with_transit: TRANSIT, "components";
}

extern "C" fn with_date_and_zone(_: Class, _: Sel, range: Range, date: Id, zone: Id, length: f64) -> Id {
    let result = telling(DATE, range, "date", date);
    property_set_object(result, "timeZone", zone);
    property_set(result, "duration", length.to_bits());
    result
}

extern "C" fn with_corrections(_: Class, _: Sel, range: Range, text: Id, others: Id) -> Id {
    let result = telling(CORRECTION, range, "replacementString", text);
    property_set_object(result, "alternativeStrings", others);
    result
}

// ----- Places -----

pub(super) fn ranges_of(result: Id) -> &'static [Range] {
    payload::<Found>(result).map_or(&[], |found| &found.ranges)
}

extern "C" fn range(this: Id, selector: Sel) -> Range {
    range_at(this, selector, 0)
}

extern "C" fn range_at(this: Id, _: Sel, index: usize) -> Range {
    ranges_of(this).get(index).copied().unwrap_or(NOT_FOUND)
}

extern "C" fn range_with_name(this: Id, _: Sel, name: Id) -> Range {
    let named = || {
        let found = payload::<Found>(this)?;
        let index = payload::<Expression>(found.expression)?.group_named(&string::get(name))?;
        found.ranges.get(index).copied()
    };
    match expression(this, 0) {
        0 => NOT_FOUND,
        _ => named().unwrap_or(NOT_FOUND),
    }
}

extern "C" fn number_of_ranges(this: Id, _: Sel) -> usize {
    ranges_of(this).len()
}

extern "C" fn result_type(this: Id, _: Sel) -> u64 {
    payload::<Found>(this).map_or(0, |found| found.kind)
}

extern "C" fn expression(this: Id, _: Sel) -> Id {
    payload::<Found>(this).map_or(0, |found| found.expression)
}

/// The same result with every place moved by `offset`.
extern "C" fn moved(this: Id, selector: Sel, offset: isize) -> Id {
    let ranges = ranges_of(this).iter().map(|range| match *range {
        Range { location, length } if location != NOT_FOUND.location => Range {
            location: location.saturating_add_signed(offset),
            length,
        },
        missing => missing,
    });
    let result = make(
        result_type(this, selector),
        expression(this, selector),
        ranges.collect(),
    );
    for (name, value, is_object) in stored_properties(this) {
        match is_object {
            true => property_set_object(result, name, value as Id),
            false => property_set(result, name, value),
        }
    }
    result
}

// ----- What it says -----

fn told(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

macro_rules! answers {
    ($($answer:ident: $name:literal;)*) => {
        $(extern "C" fn $answer(this: Id, _: Sel) -> Id {
            told(this, $name)
        })*
    };
}

answers! {
    url: "URL";
    phone_number: "phoneNumber";
    date: "date";
    time_zone: "timeZone";
    components: "components";
    replacement: "replacementString";
    alternatives: "alternativeStrings";
    orthography: "orthography";
    grammar_details: "grammarDetails";
}

extern "C" fn duration(this: Id, _: Sel) -> f64 {
    property_get(this, "duration").map_or(0.0, f64::from_bits)
}

extern "C" fn description(this: Id, selector: Sel) -> Id {
    let place = range(this, selector);
    let says = ["URL", "phoneNumber", "date", "components", "replacementString"];
    let first = says.into_iter().map(|name| told(this, name)).find(|&value| value != 0);
    let value = first.unwrap_or(expression(this, selector));
    let value = match value {
        0 => String::new(),
        value => format!("{{{}}}", string::get(runtime::send(value, "description", &[]))),
    };
    let (start, length) = (place.location, place.length);
    string::hand_out(&format!(
        "<NSTextCheckingResult: {this:#x}>{{{start}, {length}}}{value}"
    ))
}
