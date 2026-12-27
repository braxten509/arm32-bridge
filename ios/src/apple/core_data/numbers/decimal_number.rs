//! `NSDecimalNumber` arithmetic and `NSDecimalNumberHandler`.
//!
//! Used by `super::register`. The number itself (storage, `NSNumber` accessors) lives in
//! `crate::apple::core_data::collections`; this file adds what works on its exact decimal value.
//!
//! Uses `super::{decimal, decimal_functions}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: behaviour constants, `register`, construction, arithmetic with its
//! rounding and exception behaviour, and the handler class.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::decimal::{NsDecimal, DIVIDE_BY_ZERO, LOSS_OF_PRECISION, NO_ERROR, OVERFLOW, ROUND_PLAIN, UNDERFLOW};
use super::decimal_functions::{localized_text, separator_of};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSDecimalNoScale`: keep every digit.
const NO_SCALE: i16 = i16::MAX;
const HANDLER_INSTANCE_SIZE: usize = 8;
const BOOL_MASK: usize = 0xFF;

const ROUNDING_MODE: &str = "roundingMode";
const SCALE: &str = "scale";
const RAISE_FLAGS: &str = "raiseFlags";
const RAISE_ON_EXACTNESS: u64 = 1 << 0;
const RAISE_ON_OVERFLOW: u64 = 1 << 1;
const RAISE_ON_UNDERFLOW: u64 = 1 << 2;
const RAISE_ON_DIVIDE_BY_ZERO: u64 = 1 << 3;

/// The behaviour `+setDefaultBehavior:` chose, or 0 for the standard handler.
static DEFAULT_BEHAVIOR: AtomicUsize = AtomicUsize::new(0);
static STANDARD_HANDLER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
enum Operation {
    Add(NsDecimal),
    Subtract(NsDecimal),
    Multiply(NsDecimal),
    Divide(NsDecimal),
    Power(u64),
    PowerOfTen(i16),
    Round,
}

/// Registers `NSDecimalNumberHandler` and the decimal methods of `NSNumber` and `NSDecimalNumber`.
pub(super) fn register() {
    let handler = define_class("NSDecimalNumberHandler", "NSObject", HANDLER_INSTANCE_SIZE);
    class_methods(
        handler,
        &[
            ("defaultDecimalNumberHandler", standard_handler_method as usize),
            (
                "decimalNumberHandlerWithRoundingMode:scale:raiseOnExactness:raiseOnOverflow:raiseOnUnderflow:raiseOnDivideByZero:",
                handler_make as usize,
            ),
        ],
    );
    methods(
        handler,
        &[
            (
                "initWithRoundingMode:scale:raiseOnExactness:raiseOnOverflow:raiseOnUnderflow:raiseOnDivideByZero:",
                handler_init as usize,
            ),
            ("roundingMode", handler_rounding_mode as usize),
            ("scale", handler_scale as usize),
            (
                "exceptionDuringOperation:error:leftOperand:rightOperand:",
                handler_exception as usize,
            ),
            ("encodeWithCoder:", handler_encode as usize),
            ("initWithCoder:", handler_decode as usize),
        ],
    );

    methods(
        runtime::class_named("NSNumber"),
        &[("decimalValue", number_decimal_value as usize)],
    );
    let number = runtime::class_named("NSDecimalNumber");
    class_methods(
        number,
        &[
            ("zero", zero as usize),
            ("one", one as usize),
            ("notANumber", invalid_number as usize),
            ("maximumDecimalNumber", maximum as usize),
            ("minimumDecimalNumber", minimum as usize),
            ("decimalNumberWithMantissa:exponent:isNegative:", with_mantissa as usize),
            ("decimalNumberWithDecimal:", with_decimal as usize),
            ("decimalNumberWithString:", with_string as usize),
            ("decimalNumberWithString:locale:", with_string_locale as usize),
            ("defaultBehavior", default_behavior as usize),
            ("setDefaultBehavior:", set_default_behavior as usize),
        ],
    );
    methods(
        number,
        &[
            ("encodeWithCoder:", decimal_encode as usize),
            ("initWithCoder:", decimal_decode as usize),
            ("initWithMantissa:exponent:isNegative:", init_with_mantissa as usize),
            ("initWithDecimal:", init_with_decimal as usize),
            ("initWithString:", init_with_string as usize),
            ("initWithString:locale:", init_with_string_locale as usize),
            ("descriptionWithLocale:", description_with_locale as usize),
            ("decimalNumberByAdding:", adding as usize),
            ("decimalNumberByAdding:withBehavior:", adding_with as usize),
            ("decimalNumberBySubtracting:", subtracting as usize),
            ("decimalNumberBySubtracting:withBehavior:", subtracting_with as usize),
            ("decimalNumberByMultiplyingBy:", multiplying as usize),
            ("decimalNumberByMultiplyingBy:withBehavior:", multiplying_with as usize),
            ("decimalNumberByDividingBy:", dividing as usize),
            ("decimalNumberByDividingBy:withBehavior:", dividing_with as usize),
            ("decimalNumberByRaisingToPower:", raising as usize),
            ("decimalNumberByRaisingToPower:withBehavior:", raising_with as usize),
            ("decimalNumberByMultiplyingByPowerOf10:", shifting as usize),
            (
                "decimalNumberByMultiplyingByPowerOf10:withBehavior:",
                shifting_with as usize,
            ),
            ("decimalNumberByRoundingAccordingToBehavior:", rounding as usize),
        ],
    );
}

extern "C" fn decimal_encode(this: Id, _: Sel, coder: Id) {
    let (exponent, length, negative, compact, words) = collections::decimal_of(this).archive_parts();
    for (key, value) in [("NS.exponent", exponent as usize), ("NS.length", length), ("NS.bo", 2)] {
        runtime::send(coder, "encodeInt32:forKey:", &[value, string::make(key)]);
    }
    for (key, value) in [("NS.negative", negative), ("NS.compact", compact)] {
        runtime::send(coder, "encodeBool:forKey:", &[usize::from(value), string::make(key)]);
    }
    let bytes: Vec<_> = words.into_iter().flat_map(u16::to_be_bytes).collect();
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[super::super::data::make(&bytes), string::make("NS.mantissa")],
    );
}

extern "C" fn decimal_decode(this: Id, _: Sel, coder: Id) -> Id {
    let integer = |key| runtime::send(coder, "decodeInt32ForKey:", &[string::make(key)]) as i32;
    let flag = |key| runtime::send(coder, "decodeBoolForKey:", &[string::make(key)]) & 0xff != 0;
    let mantissa = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSData"), string::make("NS.mantissa")],
    );
    let bytes = super::super::data::bytes(mantissa);
    let length = integer("NS.length") as usize;
    let Ok(exponent) = i8::try_from(integer("NS.exponent")) else {
        return 0;
    };
    let mut words = [0; 8];
    if bytes.len() != words.len() * 2 || length > words.len() {
        return 0;
    }
    let little = integer("NS.bo") == 1;
    for (word, pair) in words.iter_mut().zip(bytes.chunks_exact(2)) {
        let pair = [pair[0], pair[1]];
        *word = if little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        };
    }
    collections::store_decimal(
        this,
        NsDecimal::from_archive(exponent, length, flag("NS.negative"), flag("NS.compact"), words),
    )
}

fn value_of(number: Id) -> NsDecimal {
    if number != 0 && collections::is_number(number) {
        collections::decimal_of(number)
    } else {
        NsDecimal::invalid()
    }
}

/// An autoreleased `NSDecimalNumber`, as the convenience constructors answer.
fn convenience(value: NsDecimal) -> Id {
    runtime::send(collections::decimal_object(value), "autorelease", &[])
}

extern "C" fn number_decimal_value(this: Id, _: Sel) -> NsDecimal {
    value_of(this)
}

extern "C" fn zero(_: Class, _: Sel) -> Id {
    convenience(NsDecimal::from_signed(0))
}

extern "C" fn one(_: Class, _: Sel) -> Id {
    convenience(NsDecimal::from_signed(1))
}

extern "C" fn invalid_number(_: Class, _: Sel) -> Id {
    convenience(NsDecimal::invalid())
}

extern "C" fn maximum(_: Class, _: Sel) -> Id {
    convenience(NsDecimal::fitted(false, u128::MAX, i8::MAX as i32))
}

extern "C" fn minimum(_: Class, _: Sel) -> Id {
    convenience(NsDecimal::fitted(true, u128::MAX, i8::MAX as i32))
}

fn from_mantissa(mantissa: u64, exponent: i16, negative: u8) -> NsDecimal {
    NsDecimal::fitted(negative != 0, mantissa as u128, exponent as i32)
}

extern "C" fn with_mantissa(_: Class, _: Sel, mantissa: u64, exponent: i16, negative: u8) -> Id {
    convenience(from_mantissa(mantissa, exponent, negative))
}

extern "C" fn with_decimal(_: Class, _: Sel, value: NsDecimal) -> Id {
    convenience(value)
}

fn parsed(text: Id, locale: Id) -> NsDecimal {
    NsDecimal::parse(&string::get(text), &separator_of(locale))
}

extern "C" fn with_string(_: Class, _: Sel, text: Id) -> Id {
    convenience(parsed(text, 0))
}

extern "C" fn with_string_locale(_: Class, _: Sel, text: Id, locale: Id) -> Id {
    convenience(parsed(text, locale))
}

extern "C" fn init_with_mantissa(this: Id, _: Sel, mantissa: u64, exponent: i16, negative: u8) -> Id {
    collections::store_decimal(this, from_mantissa(mantissa, exponent, negative))
}

extern "C" fn init_with_decimal(this: Id, _: Sel, value: NsDecimal) -> Id {
    collections::store_decimal(this, value)
}

extern "C" fn init_with_string(this: Id, _: Sel, text: Id) -> Id {
    collections::store_decimal(this, parsed(text, 0))
}

extern "C" fn init_with_string_locale(this: Id, _: Sel, text: Id, locale: Id) -> Id {
    collections::store_decimal(this, parsed(text, locale))
}

extern "C" fn description_with_locale(this: Id, _: Sel, locale: Id) -> Id {
    let text = localized_text(value_of(this), locale);
    runtime::send(string::make(&text), "autorelease", &[])
}

/// Works `operation` on `this` as `behavior` says: its rounding, its scale, and its exceptions.
fn perform(this: Id, selector: Sel, other: Id, operation: Operation, behavior: Id) -> Id {
    let behavior = if behavior == 0 { current_behavior() } else { behavior };
    let mode = runtime::send(behavior, "roundingMode", &[]);
    let scale = runtime::send(behavior, "scale", &[]) as u16 as i16;
    let value = value_of(this);
    let (mut result, mut error) = match operation {
        Operation::Add(right) => value.add(&right),
        Operation::Subtract(right) => value.subtract(&right),
        Operation::Multiply(right) => value.multiply(&right),
        Operation::Divide(right) => value.divide(&right),
        Operation::Power(power) => value.power(power),
        Operation::PowerOfTen(power) => value.times_power_of_ten(power as i32, mode),
        Operation::Round => (value, NO_ERROR),
    };
    if scale != NO_SCALE {
        let (rounded, lost) = result.rounded(scale as i32, mode);
        result = rounded;
        if lost && error == NO_ERROR {
            error = LOSS_OF_PRECISION;
        }
    }
    if error != NO_ERROR {
        let replacement = runtime::send(
            behavior,
            "exceptionDuringOperation:error:leftOperand:rightOperand:",
            &[selector, error, this, other],
        );
        if replacement != 0 {
            return replacement;
        }
    }
    convenience(result)
}

extern "C" fn adding(this: Id, selector: Sel, other: Id) -> Id {
    perform(this, selector, other, Operation::Add(value_of(other)), 0)
}

extern "C" fn adding_with(this: Id, selector: Sel, other: Id, behavior: Id) -> Id {
    perform(this, selector, other, Operation::Add(value_of(other)), behavior)
}

extern "C" fn subtracting(this: Id, selector: Sel, other: Id) -> Id {
    perform(this, selector, other, Operation::Subtract(value_of(other)), 0)
}

extern "C" fn subtracting_with(this: Id, selector: Sel, other: Id, behavior: Id) -> Id {
    perform(this, selector, other, Operation::Subtract(value_of(other)), behavior)
}

extern "C" fn multiplying(this: Id, selector: Sel, other: Id) -> Id {
    perform(this, selector, other, Operation::Multiply(value_of(other)), 0)
}

extern "C" fn multiplying_with(this: Id, selector: Sel, other: Id, behavior: Id) -> Id {
    perform(this, selector, other, Operation::Multiply(value_of(other)), behavior)
}

extern "C" fn dividing(this: Id, selector: Sel, other: Id) -> Id {
    perform(this, selector, other, Operation::Divide(value_of(other)), 0)
}

extern "C" fn dividing_with(this: Id, selector: Sel, other: Id, behavior: Id) -> Id {
    perform(this, selector, other, Operation::Divide(value_of(other)), behavior)
}

extern "C" fn raising(this: Id, selector: Sel, power: usize) -> Id {
    perform(this, selector, 0, Operation::Power(power as u64), 0)
}

extern "C" fn raising_with(this: Id, selector: Sel, power: usize, behavior: Id) -> Id {
    perform(this, selector, 0, Operation::Power(power as u64), behavior)
}

extern "C" fn shifting(this: Id, selector: Sel, power: i16) -> Id {
    perform(this, selector, 0, Operation::PowerOfTen(power), 0)
}

extern "C" fn shifting_with(this: Id, selector: Sel, power: i16, behavior: Id) -> Id {
    perform(this, selector, 0, Operation::PowerOfTen(power), behavior)
}

extern "C" fn rounding(this: Id, selector: Sel, behavior: Id) -> Id {
    perform(this, selector, 0, Operation::Round, behavior)
}

// ----- NSDecimalNumberHandler -----

fn configure(handler: Id, mode: usize, scale: i16, flags: u64) -> Id {
    property_set(handler, ROUNDING_MODE, mode as u64);
    property_set(handler, SCALE, scale as u16 as u64);
    property_set(handler, RAISE_FLAGS, flags);
    handler
}

/// The standard behaviour: plain rounding, no scale, raising on everything but inexactness.
fn standard_handler() -> Id {
    let existing = STANDARD_HANDLER.load(Ordering::Acquire);
    if existing != 0 {
        return existing;
    }
    let made = configure(
        runtime::alloc_instance(runtime::class_named("NSDecimalNumberHandler")),
        ROUND_PLAIN,
        NO_SCALE,
        RAISE_ON_OVERFLOW | RAISE_ON_UNDERFLOW | RAISE_ON_DIVIDE_BY_ZERO,
    );
    match STANDARD_HANDLER.compare_exchange(0, made, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => made,
        Err(first) => first,
    }
}

fn current_behavior() -> Id {
    match DEFAULT_BEHAVIOR.load(Ordering::Acquire) {
        0 => standard_handler(),
        chosen => chosen,
    }
}

extern "C" fn standard_handler_method(_: Class, _: Sel) -> Id {
    standard_handler()
}

extern "C" fn default_behavior(_: Class, _: Sel) -> Id {
    current_behavior()
}

extern "C" fn set_default_behavior(_: Class, _: Sel, behavior: Id) {
    counted::keep(behavior);
    let previous = DEFAULT_BEHAVIOR.swap(behavior, Ordering::AcqRel);
    counted::release(previous);
}

fn flag_bits(exactness: u8, overflow: u8, underflow: u8, divide_by_zero: u8) -> u64 {
    [
        (exactness, RAISE_ON_EXACTNESS),
        (overflow, RAISE_ON_OVERFLOW),
        (underflow, RAISE_ON_UNDERFLOW),
        (divide_by_zero, RAISE_ON_DIVIDE_BY_ZERO),
    ]
    .into_iter()
    .filter(|&(asked, _)| asked != 0)
    .fold(0, |bits, (_, bit)| bits | bit)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn handler_make(
    class: Class,
    _: Sel,
    mode: usize,
    scale: i16,
    exactness: u8,
    overflow: u8,
    underflow: u8,
    divide_by_zero: u8,
) -> Id {
    let flags = flag_bits(exactness, overflow, underflow, divide_by_zero);
    let handler = configure(runtime::alloc_instance(class), mode, scale, flags);
    runtime::send(handler, "autorelease", &[])
}

#[allow(clippy::too_many_arguments)]
extern "C" fn handler_init(
    this: Id,
    _: Sel,
    mode: usize,
    scale: i16,
    exactness: u8,
    overflow: u8,
    underflow: u8,
    divide_by_zero: u8,
) -> Id {
    let flags = flag_bits(exactness, overflow, underflow, divide_by_zero);
    configure(this, mode, scale, flags)
}

extern "C" fn handler_rounding_mode(this: Id, _: Sel) -> usize {
    property_get(this, ROUNDING_MODE).unwrap_or(ROUND_PLAIN as u64) as usize
}

/// Answers widened: Apple's callers use the whole 32-bit register.
extern "C" fn handler_scale(this: Id, _: Sel) -> i32 {
    property_get(this, SCALE).map_or(NO_SCALE, |value| value as u16 as i16) as i32
}

/// Raises the exception this handler was asked to raise for `error`; otherwise answers nil.
extern "C" fn handler_exception(this: Id, _: Sel, _operation: Sel, error: usize, _left: Id, _right: Id) -> Id {
    let flags = property_get(this, RAISE_FLAGS).unwrap_or(0);
    let (flag, name, reason) = match error {
        LOSS_OF_PRECISION => (RAISE_ON_EXACTNESS, "NSDecimalNumberExactnessException", "exactness"),
        OVERFLOW => (RAISE_ON_OVERFLOW, "NSDecimalNumberOverflowException", "overflow"),
        UNDERFLOW => (RAISE_ON_UNDERFLOW, "NSDecimalNumberUnderflowException", "underflow"),
        DIVIDE_BY_ZERO => (
            RAISE_ON_DIVIDE_BY_ZERO,
            "NSDecimalNumberDivideByZeroException",
            "divide by zero",
        ),
        _ => return 0,
    };
    if flags & flag != 0 {
        collections::raise_named(name, format!("NSDecimalNumber {reason} exception"));
    }
    0
}

extern "C" fn handler_encode(this: Id, selector: Sel, coder: Id) {
    let values = [
        ("NS.roundingmode", handler_rounding_mode(this, selector) as i64),
        ("NS.scale", handler_scale(this, selector) as i64),
        ("NS.raise", property_get(this, RAISE_FLAGS).unwrap_or(0) as i64),
    ];
    for (key, value) in values {
        runtime::send(coder, "encodeInteger:forKey:", &[value as usize, string::make(key)]);
    }
}

extern "C" fn handler_decode(this: Id, _: Sel, coder: Id) -> Id {
    let read = |key: &str| runtime::send(coder, "decodeIntegerForKey:", &[string::make(key)]);
    if runtime::send(coder, "containsValueForKey:", &[string::make("NS.scale")]) & BOOL_MASK == 0 {
        return handler_init(this, 0, ROUND_PLAIN, NO_SCALE, 0, 1, 1, 1);
    }
    let mode = read("NS.roundingmode");
    let scale = read("NS.scale") as u16 as i16;
    configure(this, mode, scale, read("NS.raise") as u64)
}
