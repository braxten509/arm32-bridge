//! Unit tests for `NSNumberFormatter` locale formatting, decimal rounding, and parsing.
//!
//! Run under `cargo test` alongside `super`. Uses `super`, sibling `collections` and `string`,
//! `apple::shared::object`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: locale settings helper and test cases for iOS-style formatting, subclass
//! dispatch through `-stringForObjectValue:`, ICU decimal rounding, and localized parsing.

use super::super::{collections, string};
use super::formatter::number_value;
use super::formatting::rounded_text;
use super::locale::split_identifier;
use super::parsing::apply_pattern;
use super::{
    currency_symbol, format_amount, format_number, locale_info, parse_amount, parse_number, Amount, Settings,
    STYLE_CURRENCY, STYLE_DECIMAL, STYLE_NONE, STYLE_ORDINAL, STYLE_PERCENT, STYLE_SPELL_OUT,
};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

fn settings_for(style: i64, identifier: &str) -> Settings {
    let info = locale_info(identifier);
    let country = split_identifier(identifier).1;
    let code = info.currency_code.clone();
    let symbol = currency_symbol(&info, &code, &country);
    Settings::for_style(style, &info, &code, &symbol)
}

#[own_test]
fn numbers_format_like_ios() {
    let us = |style| settings_for(style, "en_US");
    assert_eq!(format_number(1234.5, &us(STYLE_CURRENCY)), "$1,234.50");
    assert_eq!(format_number(-0.99, &us(STYLE_CURRENCY)), "-$0.99");
    assert_eq!(format_number(1234567.891, &us(STYLE_DECIMAL)), "1,234,567.891");
    assert_eq!(format_number(2.5, &us(STYLE_NONE)), "2");
    assert_eq!(format_number(0.256, &us(STYLE_PERCENT)), "26%");
    assert_eq!(format_number(21.0, &us(STYLE_ORDINAL)), "21st");
    assert_eq!(
        format_number(1234.0, &us(STYLE_SPELL_OUT)),
        "one thousand two hundred thirty-four"
    );
    assert_eq!(
        format_number(1.99, &settings_for(STYLE_CURRENCY, "de_DE")),
        "1,99\u{a0}€"
    );
    assert_eq!(format_number(1200.0, &settings_for(STYLE_CURRENCY, "ja_JP")), "¥1,200");
    assert_eq!(
        format_number(5.0, &settings_for(STYLE_CURRENCY, "en_CA@currency=CAD")),
        "$5.00"
    );
    assert_eq!(
        format_number(5.0, &settings_for(STYLE_CURRENCY, "en_US@currency=CAD")),
        "CA$5.00"
    );
    // A double of 2^63 stays a double (it is not i64::MAX).
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let two_63 = 9_223_372_036_854_775_808.0f64;
    assert_eq!(number_value(collections::number_float(two_63)), Amount::Float(two_63));
    assert_eq!(
        number_value(collections::number_int(i64::MAX)),
        Amount::Integer(i64::MAX as i128)
    );
    // Integers keep every digit.
    assert_eq!(
        format_amount(Amount::Integer(i64::MAX as i128), &us(STYLE_DECIMAL)),
        "9,223,372,036,854,775,807"
    );
    assert_eq!(
        format_amount(Amount::Integer(-(1 << 53) - 1), &us(STYLE_NONE)),
        "-9007199254740993"
    );
    let mut pattern = us(STYLE_DECIMAL);
    apply_pattern("#,##0.00", &mut pattern, false);
    assert_eq!(format_number(1234.0, &pattern), "1,234.00");
}

/// `-stringFromNumber:` routes through `-stringForObjectValue:` so subclasses control output.
#[own_test]
fn string_from_number_asks_string_for_object_value() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn own_text(_: Id, _: Sel, _: Id) -> Id {
        string::make("30 gold")
    }
    let class = define_class("G32VirtualCurrencyFormatter", "NSNumberFormatter", 8);
    methods(class, &[("stringForObjectValue:", own_text as usize)]);
    let formatter = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let text = runtime::send(formatter, "stringFromNumber:", &[collections::number_int(30)]);
    assert_eq!(string::get(text), "30 gold");
}

/// Rounding uses the 15-significant-digit decimal form like ICU rather than raw binary floats.
#[own_test]
fn apple_rounding_uses_the_decimal_form() {
    assert_eq!(rounded_text(2.675, 2, 4), "2.68", "half even, 7 is odd");
    assert_eq!(rounded_text(0.125, 2, 4), "0.12", "half even, a true half");
    assert_eq!(rounded_text(1.005, 2, 6), "1.01", "half up");
    assert_eq!(rounded_text(1.115, 2, 5), "1.11", "half down");
    assert_eq!(
        rounded_text(0.29, 2, 1),
        "0.29",
        "floor of a number already at two places"
    );
    assert_eq!(rounded_text(0.281, 2, 0), "0.29", "ceiling");
    assert_eq!(rounded_text(999.995, 2, 6), "1000.00", "carries into a new digit");
    assert_eq!(rounded_text(0.0004, 2, 6), "0.00");
    assert_eq!(rounded_text(1.5e20, 0, 4), "150000000000000000000");
}

#[own_test]
fn numbers_parse_back() {
    assert_eq!(
        parse_number("$1,234.50", &settings_for(STYLE_CURRENCY, "en_US"), false),
        Some(1234.5)
    );
    assert_eq!(
        parse_number("1.234,5", &settings_for(STYLE_DECIMAL, "de_DE"), false),
        Some(1234.5)
    );
    assert_eq!(
        parse_number("-42", &settings_for(STYLE_DECIMAL, "en_US"), false),
        Some(-42.0)
    );
    assert_eq!(
        parse_number("50%", &settings_for(STYLE_PERCENT, "en_US"), false),
        Some(0.5)
    );
    assert_eq!(
        parse_number("12abc", &settings_for(STYLE_DECIMAL, "en_US"), false),
        None
    );
    assert_eq!(
        parse_amount("9,007,199,254,740,993", &settings_for(STYLE_DECIMAL, "en_US"), false),
        Some(Amount::Integer((1 << 53) + 1))
    );
}
