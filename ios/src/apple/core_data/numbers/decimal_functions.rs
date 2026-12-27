//! The `NSDecimal*` C functions of `NSDecimal.h`.
//!
//! Used by `super::register`. Uses `super::decimal` for the arithmetic,
//! `crate::apple::core_data::{collections, string}` for the locale's decimal point, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, the locale helper shared with `super::decimal_number`, and
//! the entry points.

use super::decimal::{NsDecimal, NO_ERROR, OVERFLOW};
use super::locale::{locale_identifier, locale_info};
use crate::apple::core_data::{collections, language_data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers the `NSDecimal*` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NSDecimalAdd", decimal_add as usize);
    registry.function("NSDecimalSubtract", decimal_subtract as usize);
    registry.function("NSDecimalMultiply", decimal_multiply as usize);
    registry.function("NSDecimalDivide", decimal_divide as usize);
    registry.function("NSDecimalPower", decimal_power as usize);
    registry.function("NSDecimalCompare", decimal_compare as usize);
    registry.function("NSDecimalCompact", decimal_compact as usize);
    registry.function("NSDecimalNormalize", decimal_normalize as usize);
    registry.function("NSDecimalString", decimal_string as usize);
    registry.function("NSDecimalCopy", decimal_copy as usize);
    registry.function("NSDecimalRound", decimal_round as usize);
    registry.function("NSDecimalMultiplyByPowerOf10", decimal_shift as usize);
}

/// The text that separates whole and fraction digits under `locale` (an `NSLocale` or dictionary).
pub(super) fn separator_of(locale: Id) -> String {
    let key = || string::make("kCFLocaleDecimalSeparatorKey");
    let found = if locale == 0 {
        0
    } else if collections::is_dictionary(locale) {
        match collections::dictionary_named(locale, "NSDecimalSeparator") {
            0 => collections::dictionary_get(locale, key()),
            value => value,
        }
    } else if runtime::responds(locale, "objectForKey:") {
        runtime::send(locale, "objectForKey:", &[key()])
    } else {
        0
    };
    match found {
        0 => ".".into(),
        text => string::get(text),
    }
}

/// Stores `outcome` in `result` and returns its `NSCalculationError`.
unsafe fn store(result: *mut NsDecimal, outcome: (NsDecimal, usize)) -> usize {
    if !result.is_null() {
        result.write_unaligned(outcome.0);
    }
    outcome.1
}

/// Runs `operation` on two operands read from the game.
unsafe fn combine(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    operation: fn(&NsDecimal, &NsDecimal) -> (NsDecimal, usize),
) -> usize {
    if left.is_null() || right.is_null() {
        return store(result, (NsDecimal::invalid(), OVERFLOW));
    }
    let (left, right) = (left.read_unaligned(), right.read_unaligned());
    store(result, operation(&left, &right))
}

unsafe extern "C" fn decimal_add(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    _mode: usize,
) -> usize {
    combine(result, left, right, NsDecimal::add)
}

unsafe extern "C" fn decimal_subtract(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    _mode: usize,
) -> usize {
    combine(result, left, right, NsDecimal::subtract)
}

unsafe extern "C" fn decimal_multiply(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    _mode: usize,
) -> usize {
    combine(result, left, right, NsDecimal::multiply)
}

unsafe extern "C" fn decimal_divide(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    _mode: usize,
) -> usize {
    combine(result, left, right, NsDecimal::divide)
}

unsafe extern "C" fn decimal_power(
    result: *mut NsDecimal,
    number: *const NsDecimal,
    power: usize,
    _mode: usize,
) -> usize {
    if number.is_null() {
        return store(result, (NsDecimal::invalid(), OVERFLOW));
    }
    let outcome = number.read_unaligned().power(power as u64);
    store(result, outcome)
}

unsafe extern "C" fn decimal_compare(left: *const NsDecimal, right: *const NsDecimal) -> isize {
    if left.is_null() || right.is_null() {
        return 0;
    }
    left.read_unaligned().compare(&right.read_unaligned()) as isize
}

unsafe extern "C" fn decimal_compact(number: *mut NsDecimal) {
    if !number.is_null() {
        number.write_unaligned(number.read_unaligned().compacted());
    }
}

/// Gives both numbers the same power of ten, so that their digits line up.
unsafe extern "C" fn decimal_normalize(first: *mut NsDecimal, second: *mut NsDecimal, mode: usize) -> usize {
    if first.is_null() || second.is_null() {
        return NO_ERROR;
    }
    let (left, right, error) = first.read_unaligned().lined_up(&second.read_unaligned(), mode);
    first.write_unaligned(left);
    second.write_unaligned(right);
    error
}

/// Formats `value` with `locale`'s decimal separator and native digits when applicable.
pub(super) fn localized_text(value: NsDecimal, locale: Id) -> String {
    let text = value.text(&separator_of(locale));
    if locale == 0 || collections::is_dictionary(locale) {
        return text;
    }
    let info = locale_info(&locale_identifier(locale));
    language_data::numbers::to_locale_digits(&text, &info.digits)
}

/// An autoreleased string, as the function's name implies no ownership.
unsafe extern "C" fn decimal_string(number: *const NsDecimal, locale: Id) -> Id {
    if number.is_null() {
        return 0;
    }
    let text = localized_text(number.read_unaligned(), locale);
    runtime::send(string::make(&text), "autorelease", &[])
}

unsafe extern "C" fn decimal_copy(result: *mut NsDecimal, number: *const NsDecimal) {
    if !result.is_null() && !number.is_null() {
        result.write_unaligned(number.read_unaligned());
    }
}

/// Keeps `scale` digits after the point; a negative scale rounds to tens, hundreds and so on.
unsafe extern "C" fn decimal_round(result: *mut NsDecimal, number: *const NsDecimal, scale: isize, mode: usize) {
    if !result.is_null() && !number.is_null() {
        let scale = scale.clamp(i16::MIN as isize, i16::MAX as isize) as i32;
        result.write_unaligned(number.read_unaligned().rounded(scale, mode).0);
    }
}

unsafe extern "C" fn decimal_shift(result: *mut NsDecimal, number: *const NsDecimal, power: i16, mode: usize) -> usize {
    if number.is_null() {
        return store(result, (NsDecimal::invalid(), OVERFLOW));
    }
    let outcome = number.read_unaligned().times_power_of_ten(i32::from(power), mode);
    store(result, outcome)
}
