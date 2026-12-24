//! The `NSDecimal*` C functions of `NSDecimal.h`.
//!
//! Used by `super::register`. Uses `super::decimal` for the arithmetic,
//! `crate::apple::core_data::{collections, string}` for the locale's decimal point, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, the locale helper shared with `super::decimal_number`, and
//! the entry points.

use super::decimal::{NsDecimal, OVERFLOW};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers the eight `NSDecimal*` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NSDecimalAdd", decimal_add as usize);
    registry.function("NSDecimalSubtract", decimal_subtract as usize);
    registry.function("NSDecimalMultiply", decimal_multiply as usize);
    registry.function("NSDecimalDivide", decimal_divide as usize);
    registry.function("NSDecimalPower", decimal_power as usize);
    registry.function("NSDecimalCompare", decimal_compare as usize);
    registry.function("NSDecimalCompact", decimal_compact as usize);
    registry.function("NSDecimalString", decimal_string as usize);
}

/// The text that separates whole and fraction digits under `locale` (an `NSLocale` or dictionary).
pub(super) fn separator_of(locale: Id) -> String {
    let key = || string::make("kCFLocaleDecimalSeparatorKey");
    let found = if locale == 0 {
        0
    } else if collections::is_dictionary(locale) {
        match collections::dictionary_get(locale, string::make("NSDecimalSeparator")) {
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
    mode: usize,
    operation: fn(&NsDecimal, &NsDecimal, usize) -> (NsDecimal, usize),
) -> usize {
    if left.is_null() || right.is_null() {
        return store(result, (NsDecimal::invalid(), OVERFLOW));
    }
    let (left, right) = (left.read_unaligned(), right.read_unaligned());
    store(result, operation(&left, &right, mode))
}

unsafe extern "C" fn decimal_add(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    mode: usize,
) -> usize {
    combine(result, left, right, mode, NsDecimal::add)
}

unsafe extern "C" fn decimal_subtract(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    mode: usize,
) -> usize {
    combine(result, left, right, mode, NsDecimal::subtract)
}

unsafe extern "C" fn decimal_multiply(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    mode: usize,
) -> usize {
    combine(result, left, right, mode, NsDecimal::multiply)
}

unsafe extern "C" fn decimal_divide(
    result: *mut NsDecimal,
    left: *const NsDecimal,
    right: *const NsDecimal,
    mode: usize,
) -> usize {
    combine(result, left, right, mode, NsDecimal::divide)
}

unsafe extern "C" fn decimal_power(
    result: *mut NsDecimal,
    number: *const NsDecimal,
    power: usize,
    mode: usize,
) -> usize {
    if number.is_null() {
        return store(result, (NsDecimal::invalid(), OVERFLOW));
    }
    let outcome = number.read_unaligned().power(power as u64, mode);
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

/// An autoreleased string, as the function's name implies no ownership.
unsafe extern "C" fn decimal_string(number: *const NsDecimal, locale: Id) -> Id {
    if number.is_null() {
        return 0;
    }
    let text = number.read_unaligned().text(&separator_of(locale));
    runtime::send(string::make(&text), "autorelease", &[])
}
