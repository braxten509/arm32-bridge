//! `NSNumber` and `NSDecimalNumber` stand-in storage, formatting, and Apple `CFNumber` hashing.
//!
//! Used by `super::register`, `super::hash_order`, and callers across Apple frameworks (plists,
//! JSON, CoreFoundation, KVC, StoreKit) to box and inspect integers, booleans, floats, and
//! decimals. Instances lay out `{ isa, kind | c_type << 8, value_bits }`.
//!
//! Uses `super::{classes, return_self_copy}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `libc::snprintf`.
//!
//! Main parts, in order: kind and hash constants, public number constructors and accessors,
//! sibling `cf_number_hash` and `register_methods`, `NSNumber` methods, and `NSDecimalNumber`
//! methods.

use std::ffi::c_char;

use super::{classes, return_self_copy, PAYLOAD_OFFSET, SECOND_WORD_OFFSET};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const KIND_INT: usize = 0;
const KIND_FLOAT: usize = 1;
const KIND_BOOL: usize = 2;
const KIND_MASK: usize = 0xFF;
const TYPE_CODE_SHIFT: usize = 8;
const CF_NUMBER_HASH_FACTOR: i32 = 0x9E37_79B1u32 as i32;
const CF_NUMBER_HASH_MODULUS: f64 = 4_294_967_295.0;
const DECIMAL_EXACT_INT_LIMIT: f64 = 9.0e15;
const FLOAT_FORMAT_BUFFER_SIZE: usize = 64;

/// Allocates an `NSNumber` with raw `kind` tag (optionally carrying a C type byte) and 64-bit `bits`.
pub fn number(kind: usize, bits: u64) -> Id {
    let object = runtime::alloc_instance(classes().number);
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = kind;
        *((object + SECOND_WORD_OFFSET) as *mut u64) = bits;
    }
    object
}

/// Allocates a signed 64-bit integer `NSNumber`.
pub fn number_int(value: i64) -> Id {
    number(KIND_INT, value as u64)
}

/// Allocates a boolean `NSNumber` (also used for `kCFBooleanTrue` and `kCFBooleanFalse`).
pub fn number_bool(value: bool) -> Id {
    number(KIND_BOOL, value as u64)
}

/// Allocates a double-precision floating-point `NSNumber`.
pub fn number_float(value: f64) -> Id {
    number(KIND_FLOAT, value.to_bits())
}

/// Allocates an `NSDecimalNumber` holding a whole integer value.
pub fn decimal_number(value: i64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSDecimalNumber"));
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_INT;
        *((object + SECOND_WORD_OFFSET) as *mut i64) = value;
    }
    object
}

/// Reports whether `object` is an instance of `NSNumber` or any subclass.
pub fn is_number(object: Id) -> bool {
    let runtime_state = lock();
    object != 0 && runtime_state.is_subclass(runtime_state.class_of(object), classes().number)
}

/// Reports whether `object` was created as a boolean (`CFBoolean`).
pub fn number_is_bool(object: Id) -> bool {
    number_parts(object).0 == KIND_BOOL
}

/// Reports whether `object` was created from a floating-point `f32` or `f64`.
pub fn number_is_float(object: Id) -> bool {
    number_parts(object).0 == KIND_FLOAT
}

/// Reads an `NSNumber`'s value as `f64`.
pub fn number_as_f64(object: Id) -> f64 {
    let (kind, bits) = number_parts(object);
    if kind == KIND_FLOAT {
        f64::from_bits(bits)
    } else if number_code(object) == b'Q' {
        bits as f64
    } else {
        bits as i64 as f64
    }
}

/// Reads an `NSNumber`'s value as `i64`.
pub fn number_as_i64(object: Id) -> i64 {
    let (kind, bits) = number_parts(object);
    if kind == KIND_FLOAT {
        f64::from_bits(bits) as i64
    } else {
        bits as i64
    }
}

/// Computes Apple's `__CFNumberHash` (CoreFoundation 6.1) for an `NSNumber`.
///
/// 8-, 16-, and 32-bit signed integers hash as `abs(value) * 0x9E3779B1`; 64-bit and floating-point
/// numbers convert to `f64`, round, and combine `(whole % (2^32 - 1)) * 0x9E3779B1 + fraction`.
pub(super) fn cf_number_hash(object: Id) -> u32 {
    match number_code(object) {
        // `kCFNumberSInt8`/`16`/`32Type` take the integer path; 64-bit and floats take the double path.
        b'c' | b'i' | b's' => {
            let value = number_as_i64(object) as i32;
            let sign = value >> 31;
            (value.wrapping_add(sign) ^ sign).wrapping_mul(CF_NUMBER_HASH_FACTOR) as u32
        }
        _ => {
            let value = number_as_f64(object).abs();
            let rounded = (value + 0.5).floor();
            let fraction = ((value - rounded) * CF_NUMBER_HASH_MODULUS) as i64 as i32;
            let whole = (rounded % CF_NUMBER_HASH_MODULUS) as i64 as i32;
            whole.wrapping_mul(CF_NUMBER_HASH_FACTOR).wrapping_add(fraction) as u32
        }
    }
}

pub(super) fn register_methods(number_class: Class, decimal_class: Class) {
    class_methods(
        decimal_class,
        &[
            ("zero", decimal_zero as usize),
            ("one", decimal_one as usize),
            ("notANumber", decimal_not_number as usize),
            (
                "decimalNumberWithMantissa:exponent:isNegative:",
                decimal_with_mantissa as usize,
            ),
            ("decimalNumberWithString:", decimal_with_string as usize),
        ],
    );
    class_methods(
        number_class,
        &[
            ("numberWithInt:", number_with_int as usize),
            ("numberWithUnsignedInt:", number_with_unsigned_int as usize),
            ("numberWithInteger:", number_with_long as usize),
            ("numberWithLong:", number_with_long as usize),
            ("numberWithLongLong:", number_with_long as usize),
            ("numberWithUnsignedLongLong:", number_with_unsigned_long as usize),
            ("numberWithUnsignedInteger:", number_with_unsigned_long as usize),
            ("numberWithUnsignedLong:", number_with_unsigned_long as usize),
            ("numberWithShort:", number_with_short as usize),
            ("numberWithUnsignedShort:", number_with_unsigned_short as usize),
            ("numberWithChar:", number_with_char as usize),
            ("numberWithUnsignedChar:", number_with_unsigned_char as usize),
            ("numberWithBool:", number_with_bool as usize),
            ("numberWithFloat:", number_with_float as usize),
            ("numberWithDouble:", number_with_double as usize),
        ],
    );
    methods(
        number_class,
        &[
            ("initWithChar:", number_init_char as usize),
            ("initWithUnsignedChar:", number_init_unsigned_char as usize),
            ("initWithShort:", number_init_short as usize),
            ("initWithUnsignedShort:", number_init_unsigned_short as usize),
            ("initWithInt:", number_init_int as usize),
            ("initWithUnsignedInt:", number_init_unsigned_int as usize),
            ("initWithLong:", number_init_long as usize),
            ("initWithLongLong:", number_init_long as usize),
            ("initWithInteger:", number_init_long as usize),
            ("initWithUnsignedLong:", number_init_unsigned_long_long as usize),
            ("initWithUnsignedInteger:", number_init_unsigned_long_long as usize),
            ("initWithUnsignedLongLong:", number_init_unsigned_long_long as usize),
            ("initWithBool:", number_init_bool as usize),
            ("initWithFloat:", number_init_float as usize),
            ("initWithDouble:", number_init_double as usize),
            ("charValue", number_char_value as usize),
            ("unsignedCharValue", number_unsigned_char_value as usize),
            ("shortValue", number_short_value as usize),
            ("unsignedShortValue", number_unsigned_short_value as usize),
            ("intValue", number_int_value as usize),
            ("integerValue", number_int_value as usize),
            ("longValue", number_int_value as usize),
            ("longLongValue", number_int_value as usize),
            ("unsignedIntValue", number_int_value as usize),
            ("unsignedIntegerValue", number_int_value as usize),
            ("unsignedLongLongValue", number_int_value as usize),
            ("unsignedLongValue", number_int_value as usize),
            ("objCType", number_objc_type as usize),
            ("boolValue", number_bool_value as usize),
            ("floatValue", number_float_value as usize),
            ("doubleValue", number_double_value as usize),
            ("isEqual:", number_is_equal as usize),
            ("isEqualToNumber:", number_is_equal as usize),
            ("hash", number_hash as usize),
            ("compare:", number_compare as usize),
            ("stringValue", number_string_value as usize),
            ("description", number_string_value as usize),
            ("descriptionWithLocale:", number_description_locale as usize),
            ("copyWithZone:", return_self_copy as usize),
        ],
    );
}

/// Allocates a number of `kind` remembering its original C Objective-C type byte `code`.
fn typed_number(kind: usize, code: u8, bits: u64) -> Id {
    number(kind | (code as usize) << TYPE_CODE_SHIFT, bits)
}

/// Picks the Objective-C type code for an unsigned 64-bit integer (`'Q'` past `i64::MAX`, else `'q'`).
fn unsigned_code(value: u64) -> u8 {
    if value > i64::MAX as u64 {
        b'Q'
    } else {
        b'q'
    }
}

fn number_parts(object: Id) -> (usize, u64) {
    unsafe {
        (
            *((object + PAYLOAD_OFFSET) as *const usize) & KIND_MASK,
            *((object + SECOND_WORD_OFFSET) as *const u64),
        )
    }
}

/// Returns the original C type encoding character reported by `-objCType`.
fn number_code(object: Id) -> u8 {
    match unsafe { *((object + PAYLOAD_OFFSET) as *const usize) } >> TYPE_CODE_SHIFT & KIND_MASK {
        0 => match number_parts(object).0 {
            KIND_FLOAT => b'd',
            KIND_BOOL => b'c',
            _ => b'q',
        },
        code => code as u8,
    }
}

extern "C" fn number_with_int(_: Class, _: Sel, value: i32) -> Id {
    typed_number(KIND_INT, b'i', value as i64 as u64)
}

extern "C" fn number_with_unsigned_int(_: Class, _: Sel, value: u32) -> Id {
    number_int(value as i64)
}

extern "C" fn number_with_long(_: Class, _: Sel, value: i64) -> Id {
    number_int(value)
}

/// Boxes a signed `short` (`'s'`); unsigned short widens to `'i'` like CoreFoundation.
extern "C" fn number_with_short(_: Class, _: Sel, value: i16) -> Id {
    typed_number(KIND_INT, b's', value as i64 as u64)
}

extern "C" fn number_with_unsigned_short(_: Class, _: Sel, value: u16) -> Id {
    typed_number(KIND_INT, b'i', value as u64)
}

/// Boxes a signed `char` (`'c'`); unsigned char widens to `'s'` like CoreFoundation.
extern "C" fn number_with_char(_: Class, _: Sel, value: i8) -> Id {
    typed_number(KIND_INT, b'c', value as i64 as u64)
}

extern "C" fn number_with_unsigned_char(_: Class, _: Sel, value: u8) -> Id {
    typed_number(KIND_INT, b's', value as u64)
}

extern "C" fn number_with_bool(_: Class, _: Sel, value: u8) -> Id {
    number_bool(value != 0)
}

extern "C" fn number_with_float(_: Class, _: Sel, value: f32) -> Id {
    typed_number(KIND_FLOAT, b'f', (value as f64).to_bits())
}

extern "C" fn number_with_double(_: Class, _: Sel, value: f64) -> Id {
    number_float(value)
}

extern "C" fn number_with_unsigned_long(_: Class, _: Sel, value: u64) -> Id {
    typed_number(KIND_INT, unsigned_code(value), value)
}

fn store_number(this: Id, kind: usize, code: u8, bits: u64) -> Id {
    unsafe {
        *((this + PAYLOAD_OFFSET) as *mut usize) = kind | (code as usize) << TYPE_CODE_SHIFT;
        *((this + SECOND_WORD_OFFSET) as *mut u64) = bits;
    }
    this
}

extern "C" fn number_init_char(this: Id, _: Sel, value: i8) -> Id {
    store_number(this, KIND_INT, b'c', value as i64 as u64)
}

extern "C" fn number_init_unsigned_char(this: Id, _: Sel, value: u8) -> Id {
    store_number(this, KIND_INT, b's', value as u64)
}

extern "C" fn number_init_short(this: Id, _: Sel, value: i16) -> Id {
    store_number(this, KIND_INT, b's', value as i64 as u64)
}

extern "C" fn number_init_unsigned_short(this: Id, _: Sel, value: u16) -> Id {
    store_number(this, KIND_INT, b'i', value as u64)
}

extern "C" fn number_init_int(this: Id, _: Sel, value: i32) -> Id {
    store_number(this, KIND_INT, b'i', value as i64 as u64)
}

extern "C" fn number_init_unsigned_int(this: Id, _: Sel, value: u32) -> Id {
    store_number(this, KIND_INT, b'q', value as u64)
}

extern "C" fn number_init_long(this: Id, _: Sel, value: i64) -> Id {
    store_number(this, KIND_INT, b'q', value as u64)
}

extern "C" fn number_init_bool(this: Id, _: Sel, value: u8) -> Id {
    unsafe {
        *((this + PAYLOAD_OFFSET) as *mut usize) = KIND_BOOL;
        *((this + SECOND_WORD_OFFSET) as *mut u64) = (value != 0) as u64;
    }
    this
}

extern "C" fn number_init_float(this: Id, _: Sel, value: f32) -> Id {
    store_number(this, KIND_FLOAT, b'f', (value as f64).to_bits())
}

extern "C" fn number_init_double(this: Id, _: Sel, value: f64) -> Id {
    store_number(this, KIND_FLOAT, b'd', value.to_bits())
}

extern "C" fn number_init_unsigned_long_long(this: Id, _: Sel, value: u64) -> Id {
    store_number(this, KIND_INT, unsigned_code(value), value)
}

extern "C" fn number_char_value(this: Id, _: Sel) -> i8 {
    number_as_i64(this) as i8
}

extern "C" fn number_unsigned_char_value(this: Id, _: Sel) -> u8 {
    number_as_i64(this) as u8
}

extern "C" fn number_short_value(this: Id, _: Sel) -> i16 {
    number_as_i64(this) as i16
}

extern "C" fn number_description_locale(this: Id, selector: Sel, _locale: Id) -> Id {
    number_string_value(this, selector)
}

extern "C" fn number_int_value(this: Id, _: Sel) -> i64 {
    number_as_i64(this)
}

extern "C" fn number_unsigned_short_value(this: Id, _: Sel) -> u16 {
    number_as_i64(this) as u16
}

extern "C" fn number_bool_value(this: Id, _: Sel) -> bool {
    number_as_f64(this) != 0.0
}

extern "C" fn number_float_value(this: Id, _: Sel) -> f32 {
    number_as_f64(this) as f32
}

extern "C" fn number_double_value(this: Id, _: Sel) -> f64 {
    number_as_f64(this)
}

extern "C" fn number_is_equal(this: Id, _: Sel, other: Id) -> bool {
    is_number(other) && number_as_f64(this) == number_as_f64(other)
}

extern "C" fn number_hash(this: Id, _: Sel) -> usize {
    cf_number_hash(this) as usize
}

extern "C" fn number_compare(this: Id, _: Sel, other: Id) -> isize {
    let (first, second) = (number_as_f64(this), number_as_f64(other));
    if first < second {
        -1
    } else if first > second {
        1
    } else {
        0
    }
}

/// Formats an `NSNumber` matching `CFNumber` (`%.17g` for floats, unsigned text past `i64::MAX`).
extern "C" fn number_string_value(this: Id, _: Sel) -> Id {
    let (kind, bits) = number_parts(this);
    let text = match kind {
        KIND_FLOAT => float_text(f64::from_bits(bits)),
        _ if number_code(this) == b'Q' => bits.to_string(),
        _ => format!("{}", bits as i64),
    };
    string::make(&text)
}

fn float_text(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "+infinity" } else { "-infinity" }.into();
    }
    let mut buffer = [0u8; FLOAT_FORMAT_BUFFER_SIZE];
    let written = unsafe {
        libc::snprintf(
            buffer.as_mut_ptr() as *mut libc::c_char,
            buffer.len(),
            c"%.17g".as_ptr(),
            value,
        )
    };
    String::from_utf8_lossy(&buffer[..(written.max(0) as usize).min(buffer.len() - 1)]).into_owned()
}

/// Reports the C Objective-C type encoding string (`"f"`, `"d"`, `"c"`, `"s"`, `"i"`, `"Q"`, `"q"`).
extern "C" fn number_objc_type(this: Id, _: Sel) -> *const c_char {
    match number_code(this) {
        b'f' => c"f".as_ptr(),
        b'd' => c"d".as_ptr(),
        b'c' => c"c".as_ptr(),
        b's' => c"s".as_ptr(),
        b'i' => c"i".as_ptr(),
        b'Q' => c"Q".as_ptr(),
        _ => c"q".as_ptr(),
    }
}

fn decimal_from(value: f64) -> Id {
    if value.fract() == 0.0 && value.abs() < DECIMAL_EXACT_INT_LIMIT {
        return decimal_number(value as i64);
    }
    let object = runtime::alloc_instance(runtime::class_named("NSDecimalNumber"));
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_FLOAT;
        *((object + SECOND_WORD_OFFSET) as *mut u64) = value.to_bits();
    }
    object
}

extern "C" fn decimal_zero(_: Class, _: Sel) -> Id {
    decimal_number(0)
}

extern "C" fn decimal_one(_: Class, _: Sel) -> Id {
    decimal_number(1)
}

extern "C" fn decimal_not_number(_: Class, _: Sel) -> Id {
    decimal_from(f64::NAN)
}

extern "C" fn decimal_with_mantissa(_: Class, _: Sel, mantissa: u64, exponent: i16, negative: u8) -> Id {
    if exponent >= 0 {
        if let Some(whole) = 10i64
            .checked_pow(exponent as u32)
            .and_then(|power| i64::try_from(mantissa).ok()?.checked_mul(power))
        {
            return decimal_number(if negative != 0 { -whole } else { whole });
        }
    }
    let value = mantissa as f64 * 10f64.powi(exponent as i32);
    decimal_from(if negative != 0 { -value } else { value })
}

/// Parses the leading decimal number from `text` after whitespace, returning `NaN` if none starts it.
extern "C" fn decimal_with_string(class: Class, selector: Sel, text: Id) -> Id {
    let raw = string::get(text);
    let trimmed = raw.trim_start();
    let digits = trimmed.trim_start_matches(['-', '+']);
    if !digits.starts_with(|character: char| character.is_ascii_digit() || character == '.')
        || !digits
            .trim_start_matches('.')
            .starts_with(|character: char| character.is_ascii_digit())
    {
        return decimal_not_number(class, selector);
    }
    let number_text = string::make(trimmed);
    let double: extern "C" fn(Id, Sel) -> f64 = unsafe {
        std::mem::transmute(runtime::imp_for(number_text, runtime::sel("doubleValue")).expect("NSString doubleValue"))
    };
    decimal_from(double(number_text, 0))
}
