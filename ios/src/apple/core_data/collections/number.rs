//! `NSNumber` and `NSDecimalNumber` stand-in storage, formatting, and Apple `CFNumber` hashing.
//!
//! Used by `super::register`, `super::hash_order`, and callers across Apple frameworks (plists,
//! JSON, CoreFoundation, KVC, StoreKit) to box and inspect integers, booleans, floats, and
//! decimals. Instances lay out `{ isa, kind | c_type << 8, value_bits }`; decimals add an
//! `NSDecimal` after it.
//!
//! Uses `super::{classes, return_self_copy}`, `crate::apple::core_data::{numbers, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `libc::snprintf`.
//!
//! Main parts, in order: kind and hash constants, public number constructors and accessors,
//! sibling `cf_number_hash` and `register_methods`, and `NSNumber` methods. `NSDecimalNumber`'s
//! own methods are in `core_data::numbers`.

use std::cmp::Ordering;
use std::ffi::c_char;
use std::sync::OnceLock;

use super::{classes, isa, literals, return_self_copy, PAYLOAD_OFFSET, SECOND_WORD_OFFSET};
use crate::apple::core_data::numbers::decimal::NsDecimal;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const KIND_INT: usize = 0;
const KIND_FLOAT: usize = 1;
const KIND_BOOL: usize = 2;
/// An `NSDecimalNumber` holding an exact `NSDecimal` (3 and 4 are `NSValue`'s kinds).
const KIND_DECIMAL: usize = 5;
/// The kind words of a `float` and a `double`.
pub(super) const FLOAT_WORD: usize = KIND_FLOAT | (b'f' as usize) << TYPE_CODE_SHIFT;
pub(super) const DOUBLE_WORD: usize = KIND_FLOAT | (b'd' as usize) << TYPE_CODE_SHIFT;
const KIND_MASK: usize = 0xFF;
const TYPE_CODE_SHIFT: usize = 8;
const CF_NUMBER_HASH_FACTOR: u64 = 2_654_435_761;
const CF_NUMBER_HASH_MODULUS: f64 = (1u128 << 64) as f64;
/// Where an `NSDecimalNumber` keeps its `NSDecimal`, after the two `NSNumber` words.
const DECIMAL_OFFSET: usize = 24;
const FLOAT_FORMAT_BUFFER_SIZE: usize = 64;
const DOUBLE_DIGITS: i32 = 16;
const FLOAT_DIGITS: i32 = 7;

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

/// Boxes an unsigned 64-bit value without narrowing it through a signed integer.
pub fn number_unsigned(value: u64) -> Id {
    typed_number(KIND_INT, unsigned_code(value), value)
}

/// Returns the unsigned representation used for integers past `i64::MAX`.
pub fn number_unsigned_value(object: Id) -> Option<u64> {
    if raw_kind(object) == KIND_DECIMAL {
        let value = u64::try_from(decimal_of(object).whole_wide()?).ok()?;
        return (value > i64::MAX as u64).then_some(value);
    }
    (number_code(object) == b'Q').then(|| number_parts(object).1)
}

/// The one boolean `NSNumber` for yes, or the one for no: `kCFBooleanTrue` and `kCFBooleanFalse`.
///
/// Uses the distinct `__NSCFBoolean` subclass of `NSNumber`, matching Apple's toll-free bridge
/// so class-based dispatch (such as Kotlin/Native's `CFBoolean` interop) distinguishes booleans
/// from signed-char `NSNumber` values while preserving singleton pointer identity.
pub fn number_bool(value: bool) -> Id {
    static BOTH: OnceLock<[Id; 2]> = OnceLock::new();
    BOTH.get_or_init(|| {
        let make = |flag: u64| {
            let object = runtime::alloc_instance(classes().boolean);
            unsafe {
                *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_BOOL | (b'c' as usize) << TYPE_CODE_SHIFT;
                *((object + SECOND_WORD_OFFSET) as *mut u64) = flag;
            }
            object
        };
        [make(0), make(1)]
    })[usize::from(value)]
}

/// Allocates a double-precision floating-point `NSNumber`.
pub fn number_float(value: f64) -> Id {
    number(KIND_FLOAT, value.to_bits())
}

/// Allocates an `NSDecimalNumber` holding a whole integer value.
pub fn decimal_number(value: i64) -> Id {
    decimal_object(NsDecimal::from_signed(value))
}

/// Allocates an `NSDecimalNumber` holding `value` exactly.
pub fn decimal_object(value: NsDecimal) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSDecimalNumber"));
    store_decimal(object, value)
}

/// Makes the `NSDecimalNumber` at `object` hold `value`, and returns it.
pub fn store_decimal(object: Id, value: NsDecimal) -> Id {
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_DECIMAL | (b'd' as usize) << TYPE_CODE_SHIFT;
        *((object + DECIMAL_OFFSET) as *mut NsDecimal) = value;
    }
    object
}

/// The exact decimal value of any `NSNumber`.
pub fn decimal_of(object: Id) -> NsDecimal {
    if raw_kind(object) == KIND_DECIMAL {
        return unsafe { *((object + DECIMAL_OFFSET) as *const NsDecimal) };
    }
    let (kind, bits) = number_parts(object);
    match kind {
        KIND_FLOAT => NsDecimal::parse(&float_text(f64::from_bits(bits), number_code(object)), "."),
        _ if number_code(object) == b'Q' => NsDecimal::from_unsigned(bits),
        _ => NsDecimal::from_signed(bits as i64),
    }
}

/// Reports whether `object` is an instance of `NSNumber` or any subclass.
pub fn is_number(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let class = isa(object);
    if class == classes().number || class == classes().boolean || literals::is_constant_number(object) {
        return true;
    }
    let runtime_state = lock();
    runtime_state.is_subclass(class, classes().number)
}

/// Reports whether `object` is an exact instance of our own `NSNumber` or constant literal classes.
#[inline]
pub(super) fn is_plain_number(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let class = isa(object);
    class == classes().number || class == classes().boolean || literals::is_constant_number(object)
}

/// Direct numeric equality for two exact instances of our own `NSNumber` classes.
#[inline]
pub(super) fn plain_numbers_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    number_order(first, second) == Some(Ordering::Equal)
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

/// Hashes equivalent integer, boolean and floating-point values alike using 64-bit `CFHash`.
pub(super) fn cf_number_hash(object: Id) -> u64 {
    let whole_hash = |magnitude: u128| ((magnitude % u64::MAX as u128) as u64).wrapping_mul(CF_NUMBER_HASH_FACTOR);
    if let Some(integer) = exact_integer(object) {
        return whole_hash(integer.unsigned_abs());
    }
    let value = number_as_f64(object).abs();
    if !value.is_finite() {
        return 0;
    }
    let rounded = (value + 0.5).floor();
    let fraction = ((value - rounded) * CF_NUMBER_HASH_MODULUS) as i64 as u64;
    let whole = (rounded % CF_NUMBER_HASH_MODULUS) as u64;
    whole.wrapping_mul(CF_NUMBER_HASH_FACTOR).wrapping_add(fraction)
}

fn exact_integer(object: Id) -> Option<i128> {
    if raw_kind(object) == KIND_DECIMAL {
        return decimal_of(object).whole_wide();
    }
    let (kind, bits) = number_parts(object);
    (kind != KIND_FLOAT).then(|| match number_code(object) {
        b'Q' => bits as i128,
        _ => bits as i64 as i128,
    })
}

pub(super) fn register_methods(number_class: Class) {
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

/// The kind word of a whole number of the C type `code`.
pub(super) fn whole_word(code: u8) -> usize {
    KIND_INT | (code as usize) << TYPE_CODE_SHIFT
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

fn raw_kind(object: Id) -> usize {
    words(object).0 & KIND_MASK
}

/// A number's two words: its kind with its type code, and its value's bits.
fn words(object: Id) -> (usize, u64) {
    let own = || unsafe {
        let words = (object + PAYLOAD_OFFSET) as *const usize;
        (*words, *(words.add(1) as *const u64))
    };
    let class = isa(object);
    if class == classes().number || class == classes().boolean || class == classes().decimal {
        return own();
    }
    if let Some(constant) = literals::number_words(object) {
        return constant;
    }
    subclass_words(object).unwrap_or_else(own)
}

/// Reads an external `NSNumber` subclass (such as Kotlin/Native's boxed numbers) via Foundation's
/// class-cluster primitives `-objCType` and `-getValue:`.
fn subclass_words(object: Id) -> Option<(usize, u64)> {
    static OBJC_TYPE_SEL: OnceLock<Sel> = OnceLock::new();
    static GET_VALUE_SEL: OnceLock<Sel> = OnceLock::new();
    let objc_type_sel = *OBJC_TYPE_SEL.get_or_init(|| runtime::sel("objCType"));
    let get_value_sel = *GET_VALUE_SEL.get_or_init(|| runtime::sel("getValue:"));
    let objc_type_imp = runtime::imp_for(object, objc_type_sel)?;
    let get_value_imp = runtime::imp_for(object, get_value_sel)?;
    if objc_type_imp == number_objc_type as usize || get_value_imp == super::value::get_value_imp() {
        return None;
    }
    let read_type: extern "C" fn(Id, Sel) -> *const u8 = unsafe { std::mem::transmute(objc_type_imp) };
    let type_pointer = read_type(object, objc_type_sel);
    if type_pointer.is_null() {
        return None;
    }
    let code = unsafe { *type_pointer };
    let mut buffer = [0u8; 16];
    let read_value: extern "C" fn(Id, Sel, *mut u8) = unsafe { std::mem::transmute(get_value_imp) };
    read_value(object, get_value_sel, buffer.as_mut_ptr());
    let (kind, bits) = match code {
        b'B' => (KIND_BOOL, u64::from(buffer[0] != 0)),
        b'c' => (KIND_INT, i64::from(buffer[0] as i8) as u64),
        b'C' => (KIND_INT, u64::from(buffer[0])),
        b's' => (KIND_INT, i64::from(i16::from_ne_bytes([buffer[0], buffer[1]])) as u64),
        b'S' => (KIND_INT, u64::from(u16::from_ne_bytes([buffer[0], buffer[1]]))),
        b'i' => (
            KIND_INT,
            i64::from(i32::from_ne_bytes(buffer[..4].try_into().ok()?)) as u64,
        ),
        b'I' => (KIND_INT, u64::from(u32::from_ne_bytes(buffer[..4].try_into().ok()?))),
        b'l' | b'q' => (KIND_INT, i64::from_ne_bytes(buffer[..8].try_into().ok()?) as u64),
        b'L' | b'Q' => (KIND_INT, u64::from_ne_bytes(buffer[..8].try_into().ok()?)),
        b'f' => (
            KIND_FLOAT,
            f64::from(f32::from_ne_bytes(buffer[..4].try_into().ok()?)).to_bits(),
        ),
        b'd' => (KIND_FLOAT, f64::from_ne_bytes(buffer[..8].try_into().ok()?).to_bits()),
        _ => return None,
    };
    Some((kind | (code as usize) << TYPE_CODE_SHIFT, bits))
}

/// The kind and bits a number reads as; a decimal reads as an integer when it is one exactly.
fn number_parts(object: Id) -> (usize, u64) {
    let kind = raw_kind(object);
    if kind == KIND_DECIMAL {
        let value = decimal_of(object);
        return match value.whole() {
            Some(whole) => (KIND_INT, whole as u64),
            None => (KIND_FLOAT, value.to_f64().to_bits()),
        };
    }
    (kind, words(object).1)
}

/// Returns the original C type encoding character reported by `-objCType`.
fn number_code(object: Id) -> u8 {
    match words(object).0 >> TYPE_CODE_SHIFT & KIND_MASK {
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
    number_unsigned(value)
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
    let class = isa(this);
    if class == classes().number || class == classes().boolean {
        return number_bool(value != 0);
    }
    store_number(this, KIND_BOOL, b'c', (value != 0) as u64)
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

/// The narrow readers answer widened: Apple's callers use the whole 32-bit register.
extern "C" fn number_char_value(this: Id, _: Sel) -> i32 {
    number_as_i64(this) as i8 as i32
}

extern "C" fn number_unsigned_char_value(this: Id, _: Sel) -> u32 {
    number_as_i64(this) as u8 as u32
}

extern "C" fn number_short_value(this: Id, _: Sel) -> i32 {
    number_as_i64(this) as i16 as i32
}

extern "C" fn number_description_locale(this: Id, _: Sel, locale: Id) -> Id {
    let plain = plain_number_text(this);
    if locale == 0 {
        return string::hand_out(&plain);
    }
    let (decimal, group, second_group, minimum_grouping, digits) = if super::is_dictionary(locale) {
        let lookup = |first: &str, second: &str, fallback: &str| {
            let found = match super::dictionary_named(locale, first) {
                0 => super::dictionary_named(locale, second),
                value => value,
            };
            if found == 0 {
                fallback.to_string()
            } else {
                string::get(found)
            }
        };
        (
            lookup("NSDecimalSeparator", "kCFLocaleDecimalSeparatorKey", "."),
            lookup("NSGroupingSeparator", "kCFLocaleGroupingSeparatorKey", ","),
            3usize,
            1usize,
            ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'],
        )
    } else {
        let identifier = crate::apple::core_data::numbers::locale_identifier(locale);
        let info = crate::apple::core_data::numbers::locale_info(&identifier);
        (
            info.decimal,
            info.group,
            info.second_group,
            info.minimum_grouping_digits,
            info.digits,
        )
    };
    let (sign, rest) = match plain.strip_prefix('-') {
        Some(tail) => ("-", tail),
        None => ("", plain.as_str()),
    };
    let whole_length = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (whole, tail) = rest.split_at(whole_length);
    let grouped = crate::apple::core_data::numbers::group_digits_min(whole, &group, 3, second_group, minimum_grouping);
    let suffix = match tail.strip_prefix('.') {
        Some(fraction) => format!("{decimal}{fraction}"),
        None => tail.to_string(),
    };
    let localized =
        crate::apple::core_data::language_data::numbers::to_locale_digits(&format!("{sign}{grouped}{suffix}"), &digits);
    string::hand_out(&localized)
}

extern "C" fn number_int_value(this: Id, _: Sel) -> i64 {
    number_as_i64(this)
}

extern "C" fn number_unsigned_short_value(this: Id, _: Sel) -> u32 {
    number_as_i64(this) as u16 as u32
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

/// Whether two numbers must be compared digit by digit rather than as doubles.
fn either_decimal(first: Id, second: Id) -> bool {
    raw_kind(first) == KIND_DECIMAL || raw_kind(second) == KIND_DECIMAL
}

extern "C" fn number_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if !is_number(other) {
        return false;
    }
    if either_decimal(this, other) {
        return decimal_of(this).compare(&decimal_of(other)).is_eq();
    }
    number_order(this, other) == Some(Ordering::Equal)
}

extern "C" fn number_hash(this: Id, _: Sel) -> usize {
    cf_number_hash(this) as usize
}

/// Orders two numbers. As on Apple, "not a number" stands between the negative numbers and zero.
extern "C" fn number_compare(this: Id, _: Sel, other: Id) -> isize {
    if !is_number(other) {
        return Ordering::Greater as isize;
    }
    if either_decimal(this, other) {
        return decimal_of(this).compare(&decimal_of(other)) as isize;
    }
    let (first, second) = (number_as_f64(this), number_as_f64(other));
    let below_nothing = |value: f64| {
        if value.is_sign_negative() {
            Ordering::Less
        } else {
            Ordering::Greater
        }
    };
    let order = match (first.is_nan(), second.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => below_nothing(second).reverse(),
        (false, true) => below_nothing(first),
        (false, false) => number_order(this, other).unwrap_or(Ordering::Equal),
    };
    order as isize
}

/// Compare with the truncated double first so a rounded integer cannot compare equal.
fn number_order(first: Id, second: Id) -> Option<Ordering> {
    let mixed = |integer: i128, real: f64| {
        if real.is_nan() {
            return None;
        }
        Some(integer.cmp(&(real as i128)).then_with(|| {
            if real.fract() > 0.0 {
                Ordering::Less
            } else if real.fract() < 0.0 {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        }))
    };
    match (exact_integer(first), exact_integer(second)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        (Some(a), None) => mixed(a, number_as_f64(second)),
        (None, Some(b)) => mixed(b, number_as_f64(first)).map(Ordering::reverse),
        (None, None) => number_as_f64(first).partial_cmp(&number_as_f64(second)),
    }
}

fn plain_number_text(this: Id) -> String {
    if raw_kind(this) == KIND_DECIMAL {
        return decimal_of(this).text(".");
    }
    let (kind, bits) = number_parts(this);
    match kind {
        KIND_FLOAT => float_text(f64::from_bits(bits), number_code(this)),
        _ if number_code(this) == b'Q' => bits.to_string(),
        _ => format!("{}", bits as i64),
    }
}

/// Writes a number as Apple's `-stringValue` does: unsigned text past `i64::MAX`, floats shortened.
extern "C" fn number_string_value(this: Id, _: Sel) -> Id {
    string::hand_out(&plain_number_text(this))
}

/// Shows as many digits as a `double` or a `float` is good for.
fn float_text(value: f64, code: u8) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    general_text(value, if code == b'f' { FLOAT_DIGITS } else { DOUBLE_DIGITS })
}

/// A number as C's `%.*g` writes it, with at most `digits` significant digits.
pub fn general_text(value: f64, digits: i32) -> String {
    let mut buffer = [0u8; FLOAT_FORMAT_BUFFER_SIZE];
    let written = unsafe {
        libc::snprintf(
            buffer.as_mut_ptr() as *mut libc::c_char,
            buffer.len(),
            c"%.*g".as_ptr(),
            digits,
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
