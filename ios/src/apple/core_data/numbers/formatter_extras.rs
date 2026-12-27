//! Extended `NSNumberFormatter` symbols, bounds, padding, significant digits, and range parsing.
//!
//! Companion module called by `super::formatter::register` so `formatter.rs` stays under the
//! file-size limit while exposing Apple's full iOS 6.1 `NSNumberFormatter` selector surface.
//!
//! Uses `super::super::string`, `crate::apple::services::extras`, `crate::apple::shared::{object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default behavior atomic, `register` and setter helper, property macros,
//! and Objective-C getters, setters, and range parser.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::string;
use super::formatter::locale_info_for;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_copy, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_FORMATTER_BEHAVIOR: usize = 1040;
const DEFAULT_MIN_SIGNIFICANT_DIGITS: usize = 1;
const DEFAULT_MAX_SIGNIFICANT_DIGITS: usize = 6;
const PARSE_ERROR_CODE: isize = 2048;

static DEFAULT_BEHAVIOR: AtomicUsize = AtomicUsize::new(DEFAULT_FORMATTER_BEHAVIOR);

/// Stores the process-wide default formatter behavior set via `+setDefaultFormatterBehavior:`.
pub(super) fn set_default_behavior(behavior: usize) {
    DEFAULT_BEHAVIOR.store(behavior, Ordering::Relaxed);
}

/// Attaches extended `NSNumberFormatter` class and instance methods.
pub(super) fn register(class: Class) {
    class_methods(
        class,
        &[("defaultFormatterBehavior", default_formatter_behavior as usize)],
    );
    methods(
        class,
        &[
            ("alwaysShowsDecimalSeparator", get_always_decimal as usize),
            ("setAlwaysShowsDecimalSeparator:", set_always_decimal as usize),
            ("usesSignificantDigits", get_uses_significant as usize),
            ("setUsesSignificantDigits:", set_uses_significant as usize),
            ("isPartialStringValidationEnabled", get_partial_validation as usize),
            ("setPartialStringValidationEnabled:", set_partial_validation as usize),
            ("formatWidth", get_format_width as usize),
            ("setFormatWidth:", set_format_width as usize),
            ("paddingPosition", get_padding_position as usize),
            ("setPaddingPosition:", set_padding_position as usize),
            ("secondaryGroupingSize", get_secondary_grouping as usize),
            ("setSecondaryGroupingSize:", set_secondary_grouping as usize),
            ("minimumSignificantDigits", get_min_significant as usize),
            ("setMinimumSignificantDigits:", set_min_significant as usize),
            ("maximumSignificantDigits", get_max_significant as usize),
            ("setMaximumSignificantDigits:", set_max_significant as usize),
            ("plusSign", get_plus_sign as usize),
            ("setPlusSign:", set_plus_sign as usize),
            ("perMillSymbol", get_per_mill as usize),
            ("setPerMillSymbol:", set_per_mill as usize),
            ("exponentSymbol", get_exponent as usize),
            ("setExponentSymbol:", set_exponent as usize),
            ("notANumberSymbol", get_not_a_number as usize),
            ("setNotANumberSymbol:", set_not_a_number as usize),
            ("positiveInfinitySymbol", get_positive_infinity as usize),
            ("setPositiveInfinitySymbol:", set_positive_infinity as usize),
            ("negativeInfinitySymbol", get_negative_infinity as usize),
            ("setNegativeInfinitySymbol:", set_negative_infinity as usize),
            ("paddingCharacter", get_padding_character as usize),
            ("setPaddingCharacter:", set_padding_character as usize),
            ("minimum", get_minimum as usize),
            ("setMinimum:", set_minimum as usize),
            ("maximum", get_maximum as usize),
            ("setMaximum:", set_maximum as usize),
            ("roundingIncrement", get_rounding_increment as usize),
            ("setRoundingIncrement:", set_rounding_increment as usize),
            ("textAttributesForNegativeValues", get_attributes_negative as usize),
            ("setTextAttributesForNegativeValues:", set_attributes_negative as usize),
            ("textAttributesForPositiveValues", get_attributes_positive as usize),
            ("setTextAttributesForPositiveValues:", set_attributes_positive as usize),
            ("textAttributesForNil", get_attributes_nil as usize),
            ("setTextAttributesForNil:", set_attributes_nil as usize),
            ("textAttributesForNotANumber", get_attributes_nan as usize),
            ("setTextAttributesForNotANumber:", set_attributes_nan as usize),
            (
                "textAttributesForPositiveInfinity",
                get_attributes_positive_infinity as usize,
            ),
            (
                "setTextAttributesForPositiveInfinity:",
                set_attributes_positive_infinity as usize,
            ),
            (
                "textAttributesForNegativeInfinity",
                get_attributes_negative_infinity as usize,
            ),
            (
                "setTextAttributesForNegativeInfinity:",
                set_attributes_negative_infinity as usize,
            ),
            ("textAttributesForZero", get_attributes_zero as usize),
            ("setTextAttributesForZero:", set_attributes_zero as usize),
            (
                "getObjectValue:forString:range:error:",
                get_object_value_range_error as usize,
            ),
        ],
    );
}

fn store_copy(this: Id, key: &'static str, value: Id) {
    let copied = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_copy(this, key, value, copied);
}

macro_rules! bool_property {
    ($getter:ident, $setter:ident, $key:literal) => {
        extern "C" fn $getter(this: Id, _: Sel) -> bool {
            property_get(this, $key).unwrap_or(0) != 0
        }
        extern "C" fn $setter(this: Id, _: Sel, value: u8) {
            property_set(this, $key, u64::from(value != 0));
        }
    };
}

macro_rules! usize_property {
    ($getter:ident, $setter:ident, $key:literal, $default:expr) => {
        extern "C" fn $getter(this: Id, _: Sel) -> usize {
            property_get(this, $key).map_or($default, |value| value as usize)
        }
        extern "C" fn $setter(this: Id, _: Sel, value: usize) {
            property_set_held(this, $key, value);
        }
    };
}

macro_rules! locale_text_property {
    ($getter:ident, $setter:ident, $key:literal, $default:expr) => {
        extern "C" fn $getter(this: Id, _: Sel) -> Id {
            match property_get(this, $key) {
                Some(value) if value != 0 => value as Id,
                _ => string::make(&($default)(this)),
            }
        }
        extern "C" fn $setter(this: Id, _: Sel, value: Id) {
            store_copy(this, $key, value);
        }
    };
}

macro_rules! object_property {
    ($getter:ident, $setter:ident, $key:literal) => {
        extern "C" fn $getter(this: Id, _: Sel) -> Id {
            property_get(this, $key).unwrap_or(0) as Id
        }
        extern "C" fn $setter(this: Id, _: Sel, value: Id) {
            store_copy(this, $key, value);
        }
    };
}

bool_property!(get_always_decimal, set_always_decimal, "nf.alwaysDecimal");
bool_property!(get_uses_significant, set_uses_significant, "nf.usesSignificant");
bool_property!(get_partial_validation, set_partial_validation, "nf.partialValidation");

usize_property!(get_format_width, set_format_width, "nf.formatWidth", 0);
usize_property!(get_padding_position, set_padding_position, "nf.paddingPosition", 0);

extern "C" fn get_secondary_grouping(this: Id, _: Sel) -> usize {
    match property_get(this, "nf.secondaryGrouping") {
        Some(value) => value as usize,
        None => {
            let info = locale_info_for(this);
            if info.second_group == 3 {
                0
            } else {
                info.second_group
            }
        }
    }
}

extern "C" fn set_secondary_grouping(this: Id, _: Sel, value: usize) {
    property_set_held(this, "nf.secondaryGrouping", value);
}

usize_property!(
    get_min_significant,
    set_min_significant,
    "nf.minSignificant",
    DEFAULT_MIN_SIGNIFICANT_DIGITS
);
usize_property!(
    get_max_significant,
    set_max_significant,
    "nf.maxSignificant",
    DEFAULT_MAX_SIGNIFICANT_DIGITS
);

locale_text_property!(get_plus_sign, set_plus_sign, "nf.plusSign", |this| {
    locale_info_for(this).plus_sign
});
locale_text_property!(get_per_mill, set_per_mill, "nf.perMill", |this| {
    locale_info_for(this).per_mille
});
locale_text_property!(get_exponent, set_exponent, "nf.exponent", |this| {
    locale_info_for(this).exponential
});
locale_text_property!(get_not_a_number, set_not_a_number, "nf.notANumber", |this| {
    locale_info_for(this).not_a_number
});
locale_text_property!(get_positive_infinity, set_positive_infinity, "nf.posInfinity", |this| {
    let info = locale_info_for(this);
    format!("{}{}", info.plus_sign, info.infinity)
});
locale_text_property!(get_negative_infinity, set_negative_infinity, "nf.negInfinity", |this| {
    let info = locale_info_for(this);
    format!("{}{}", info.minus_sign, info.infinity)
});
locale_text_property!(get_padding_character, set_padding_character, "nf.paddingChar", |_| " "
    .to_string());

object_property!(get_minimum, set_minimum, "nf.minimum");
object_property!(get_maximum, set_maximum, "nf.maximum");
object_property!(get_rounding_increment, set_rounding_increment, "nf.roundingIncrement");
object_property!(get_attributes_negative, set_attributes_negative, "nf.attrNegative");
object_property!(get_attributes_positive, set_attributes_positive, "nf.attrPositive");
object_property!(get_attributes_nil, set_attributes_nil, "nf.attrNil");
object_property!(get_attributes_nan, set_attributes_nan, "nf.attrNan");
object_property!(
    get_attributes_positive_infinity,
    set_attributes_positive_infinity,
    "nf.attrPosInf"
);
object_property!(
    get_attributes_negative_infinity,
    set_attributes_negative_infinity,
    "nf.attrNegInf"
);
object_property!(get_attributes_zero, set_attributes_zero, "nf.attrZero");

extern "C" fn default_formatter_behavior(_class: Class, _: Sel) -> usize {
    DEFAULT_BEHAVIOR.load(Ordering::Relaxed)
}

extern "C" fn get_object_value_range_error(
    this: Id,
    _: Sel,
    object_out: *mut Id,
    text: Id,
    range_inout: *mut string::Range,
    error_out: *mut Id,
) -> bool {
    if text == 0 {
        return false;
    }
    let slice = if !range_inout.is_null() {
        let requested = unsafe { *range_inout };
        let units: Vec<u16> = string::get(text).encode_utf16().collect();
        let start = requested.location.min(units.len());
        let end = requested.location.saturating_add(requested.length).min(units.len());
        string::make(&String::from_utf16_lossy(&units[start..end]))
    } else {
        text
    };
    let parsed = runtime::send(this, "numberFromString:", &[slice]);
    if parsed != 0 {
        if !object_out.is_null() {
            unsafe { *object_out = parsed };
        }
        return true;
    }
    if !error_out.is_null() {
        unsafe {
            *error_out = extras::error_autoreleased("NSCocoaErrorDomain", PARSE_ERROR_CODE, "invalid number format");
        }
    }
    false
}
