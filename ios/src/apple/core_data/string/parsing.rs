//! `NSString`'s number reading: `intValue`, `integerValue`, `doubleValue`, `boolValue` and friends.
//!
//! Used by `super::register`, and by `collections::number` readers through those methods. Uses
//! `text_rules` for the digits of other scripts.
//!
//! Each reads the number at the start of a text and ignores what follows. Text without a number
//! gives 0, and whole numbers that don't fit stop at the largest or smallest value.
//!
//! Main parts, in order: `register_methods`, the Objective-C handlers, and the two readers.

use super::get;
use crate::apple::core_data::text_rules::digit_value;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("intValue", int_value as usize),
            ("integerValue", integer_value as usize),
            ("longLongValue", integer_value as usize),
            ("floatValue", float_value as usize),
            ("doubleValue", double_value as usize),
            ("boolValue", bool_value as usize),
        ],
    );
}

extern "C" fn int_value(this: Id, _: Sel) -> i32 {
    leading_number(&get(this)).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

extern "C" fn integer_value(this: Id, _: Sel) -> isize {
    leading_number(&get(this)) as isize
}

extern "C" fn float_value(this: Id, _: Sel) -> f32 {
    leading_float(&get(this)) as f32
}

extern "C" fn double_value(this: Id, _: Sel) -> f64 {
    leading_float(&get(this))
}

/// Returns true for `Y`/`y`/`T`/`t`/`1`..=`9` after spaces, an optional sign, and leading zeros.
extern "C" fn bool_value(this: Id, _: Sel) -> bool {
    let text = get(this);
    let trimmed = skip_spaces(&text);
    let trimmed = trimmed
        .strip_prefix(['+', '-'])
        .unwrap_or(trimmed)
        .trim_start_matches('0');
    matches!(trimmed.chars().next(), Some('Y' | 'y' | 'T' | 't' | '1'..='9'))
}

/// Spaces and tabs may stand before a number; a line break ends the search.
fn skip_spaces(text: &str) -> &str {
    text.trim_start_matches(|character: char| {
        character.is_whitespace()
            && !matches!(
                character,
                '\n' | '\r' | '\u{B}' | '\u{C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
            )
    })
}

/// Splits a sign off the front: whether it was a minus, and what follows.
fn split_sign(text: &str) -> (bool, &str) {
    match text.strip_prefix(['+', '-']) {
        Some(rest) => (text.starts_with('-'), rest),
        None => (false, text),
    }
}

/// The whole number a text starts with, stopping at the largest value; spaces may follow the sign.
fn leading_number(text: &str) -> i64 {
    let (negative, digits) = split_sign(skip_spaces(text));
    let mut value = 0i64;
    for digit in skip_spaces(digits).chars().map_while(digit_value) {
        let digit = if negative { -(digit as i64) } else { digit as i64 };
        value = value.saturating_mul(10).saturating_add(digit);
    }
    value
}

/// The decimal number a text starts with, with an optional fraction and exponent.
fn leading_float(text: &str) -> f64 {
    let (negative, rest) = split_sign(skip_spaces(text));
    let mut number = String::from(if negative { "-" } else { "" });
    let mut characters = rest.chars().peekable();
    let take_digits = |number: &mut String, characters: &mut std::iter::Peekable<std::str::Chars>| {
        let before = number.len();
        while let Some(digit) = characters.peek().copied().and_then(digit_value) {
            number.push((b'0' + digit as u8) as char);
            characters.next();
        }
        number.len() - before
    };
    let mut digits = take_digits(&mut number, &mut characters);
    if characters.next_if_eq(&'.').is_some() {
        number.push('.');
        digits += take_digits(&mut number, &mut characters);
    }
    if digits == 0 {
        return 0.0;
    }
    if characters
        .next_if(|&character| matches!(character, 'e' | 'E'))
        .is_some()
    {
        let mut exponent = String::from("e");
        exponent.extend(characters.next_if(|&character| matches!(character, '+' | '-')));
        if take_digits(&mut exponent, &mut characters) > 0 {
            number.push_str(&exponent);
        }
    }
    number.parse().unwrap_or(0.0)
}
