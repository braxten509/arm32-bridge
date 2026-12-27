//! CoreFoundation `CFNumberFormatter` bridge over `NSNumberFormatter`.
//!
//! Used by `super::register` at startup to expose all 13 `CFNumberFormatter*` functions.
//!
//! Uses `super::collections_bridge`, `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{collections, numbers, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: option constants and extra-property cache, `register`, and all 13
//! `CFNumberFormatter*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::collections_bridge::number_get_value;
use super::strings_extras::{clamp_range, utf16_units};
use super::CFRange;
use crate::apple::core_data::{collections, numbers, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const NUMBER_PARSE_INTEGERS_ONLY: usize = 1;

static NUMBER_FORMATTER_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn number_formatter_properties() -> &'static Mutex<HashMap<Id, HashMap<String, Id>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HashMap<String, Id>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 13 `CFNumberFormatter*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let class = runtime::class_named("NSNumberFormatter");
    if class != 0 {
        NUMBER_FORMATTER_TYPE_ID.set(type_ids::register(class)).ok();
    }

    registry.function(
        "CFNumberFormatterCopyProperty",
        cf_number_formatter_copy_property as usize,
    );
    registry.function("CFNumberFormatterCreate", cf_number_formatter_create as usize);
    registry.function(
        "CFNumberFormatterCreateNumberFromString",
        cf_number_formatter_create_number_from_string as usize,
    );
    registry.function(
        "CFNumberFormatterCreateStringWithNumber",
        cf_number_formatter_create_string_with_number as usize,
    );
    registry.function(
        "CFNumberFormatterCreateStringWithValue",
        cf_number_formatter_create_string_with_value as usize,
    );
    registry.function(
        "CFNumberFormatterGetDecimalInfoForCurrencyCode",
        cf_number_formatter_get_currency_info as usize,
    );
    registry.function("CFNumberFormatterGetFormat", cf_number_formatter_get_format as usize);
    registry.function("CFNumberFormatterGetLocale", cf_number_formatter_get_locale as usize);
    registry.function("CFNumberFormatterGetStyle", cf_number_formatter_get_style as usize);
    registry.function("CFNumberFormatterGetTypeID", cf_number_formatter_get_type_id as usize);
    registry.function(
        "CFNumberFormatterGetValueFromString",
        cf_number_formatter_get_value_from_string as usize,
    );
    registry.function("CFNumberFormatterSetFormat", cf_number_formatter_set_format as usize);
    registry.function(
        "CFNumberFormatterSetProperty",
        cf_number_formatter_set_property as usize,
    );
}

extern "C" fn cf_number_formatter_get_type_id() -> usize {
    *NUMBER_FORMATTER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_number_formatter_create(_allocator: usize, locale: Id, style: isize) -> Id {
    let instance = runtime::send(runtime::class_named("NSNumberFormatter"), "alloc", &[]);
    let formatter = runtime::send(instance, "init", &[]);
    if locale != 0 {
        runtime::send(formatter, "setLocale:", &[locale]);
    }
    runtime::send(formatter, "setNumberStyle:", &[style as usize]);
    formatter
}

extern "C" fn cf_number_formatter_create_string_with_number(_allocator: usize, formatter: Id, number: Id) -> Id {
    if formatter == 0 || number == 0 {
        return 0;
    }
    let formatted = runtime::send(formatter, "stringFromNumber:", &[number]);
    if formatted == 0 {
        0
    } else {
        string::make(&string::get(formatted))
    }
}

extern "C" fn cf_number_formatter_create_string_with_value(
    _allocator: usize,
    formatter: Id,
    number_type: isize,
    value_pointer: *const u8,
) -> Id {
    if formatter == 0 || value_pointer.is_null() {
        return 0;
    }
    let number = unsafe {
        match number_type {
            1 | 7 => collections::number_int((value_pointer as *const i8).read_unaligned() as i64),
            2 | 8 => collections::number_int((value_pointer as *const i16).read_unaligned() as i64),
            3 | 9 => collections::number_int((value_pointer as *const i32).read_unaligned() as i64),
            4 | 10 | 11 | 14 | 15 => collections::number_int((value_pointer as *const i64).read_unaligned()),
            5 | 12 => collections::number_float((value_pointer as *const f32).read_unaligned() as f64),
            6 | 13 | 16 => collections::number_float((value_pointer as *const f64).read_unaligned()),
            _ => return 0,
        }
    };
    cf_number_formatter_create_string_with_number(0, formatter, number)
}

extern "C" fn cf_number_formatter_create_number_from_string(
    _allocator: usize,
    formatter: Id,
    text: Id,
    range_pointer: *mut CFRange,
    options: usize,
) -> Id {
    if formatter == 0 || text == 0 {
        return 0;
    }
    let units = utf16_units(text);
    let (start, end) = if range_pointer.is_null() {
        (0, units.len())
    } else {
        clamp_range(units.len(), unsafe { *range_pointer })
    };
    let slice = string::make(&String::from_utf16_lossy(&units[start..end]));
    let parsed = runtime::send(formatter, "numberFromString:", &[slice]);
    if parsed == 0 {
        return 0;
    }
    if options & NUMBER_PARSE_INTEGERS_ONLY != 0 && collections::number_is_float(parsed) {
        let value = collections::number_as_f64(parsed);
        if value.fract() != 0.0 {
            return 0;
        }
    }
    if !range_pointer.is_null() {
        unsafe {
            *range_pointer = CFRange {
                location: start as isize,
                length: (end - start) as isize,
            };
        }
    }
    parsed
}

extern "C" fn cf_number_formatter_get_value_from_string(
    formatter: Id,
    text: Id,
    range_pointer: *mut CFRange,
    number_type: isize,
    value_pointer: *mut u8,
) -> bool {
    if value_pointer.is_null() {
        return false;
    }
    let number = cf_number_formatter_create_number_from_string(0, formatter, text, range_pointer, 0);
    if number == 0 {
        return false;
    }
    let is_float = collections::number_is_float(number);
    let integer = (!is_float).then(|| collections::number_as_i64(number));
    let float = collections::number_as_f64(number);
    unsafe { number_get_value(integer, float, number_type, value_pointer) }
}

extern "C" fn cf_number_formatter_get_currency_info(
    currency_code: Id,
    default_fraction_digits: *mut i32,
    rounding_increment: *mut f64,
) -> bool {
    if currency_code == 0 {
        return false;
    }
    let code = string::get(currency_code);
    let digits = numbers::currency_digits(&code) as i32;
    unsafe {
        if !default_fraction_digits.is_null() {
            *default_fraction_digits = digits;
        }
        if !rounding_increment.is_null() {
            *rounding_increment = 0.0;
        }
    }
    true
}

extern "C" fn cf_number_formatter_get_format(formatter: Id) -> Id {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "positiveFormat", &[])
    }
}

extern "C" fn cf_number_formatter_set_format(formatter: Id, format: Id) {
    if formatter != 0 {
        runtime::send(formatter, "setPositiveFormat:", &[format]);
    }
}

extern "C" fn cf_number_formatter_get_locale(formatter: Id) -> Id {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "locale", &[])
    }
}

extern "C" fn cf_number_formatter_get_style(formatter: Id) -> isize {
    if formatter == 0 {
        0
    } else {
        runtime::send(formatter, "numberStyle", &[]) as isize
    }
}

extern "C" fn cf_number_formatter_copy_property(formatter: Id, key: Id) -> Id {
    if formatter == 0 || key == 0 {
        return 0;
    }
    let key_name = string::get(key);
    let value = match key_name.as_str() {
        "kCFNumberFormatterCurrencyCodeKey" => runtime::send(formatter, "currencyCode", &[]),
        "kCFNumberFormatterCurrencySymbolKey" => runtime::send(formatter, "currencySymbol", &[]),
        "kCFNumberFormatterInternationalCurrencySymbolKey" => {
            runtime::send(formatter, "internationalCurrencySymbol", &[])
        }
        "kCFNumberFormatterDecimalSeparatorKey" => runtime::send(formatter, "decimalSeparator", &[]),
        "kCFNumberFormatterCurrencyDecimalSeparatorKey" => runtime::send(formatter, "currencyDecimalSeparator", &[]),
        "kCFNumberFormatterGroupingSeparatorKey" => runtime::send(formatter, "groupingSeparator", &[]),
        "kCFNumberFormatterCurrencyGroupingSeparatorKey" => runtime::send(formatter, "currencyGroupingSeparator", &[]),
        "kCFNumberFormatterPercentSymbolKey" => runtime::send(formatter, "percentSymbol", &[]),
        "kCFNumberFormatterPerMillSymbolKey" => runtime::send(formatter, "perMillSymbol", &[]),
        "kCFNumberFormatterMinusSignKey" => runtime::send(formatter, "minusSign", &[]),
        "kCFNumberFormatterPlusSignKey" => runtime::send(formatter, "plusSign", &[]),
        "kCFNumberFormatterExponentSymbolKey" => runtime::send(formatter, "exponentSymbol", &[]),
        "kCFNumberFormatterZeroSymbolKey" => runtime::send(formatter, "zeroSymbol", &[]),
        "kCFNumberFormatterNaNSymbolKey" => runtime::send(formatter, "notANumberSymbol", &[]),
        "kCFNumberFormatterInfinitySymbolKey" => runtime::send(formatter, "positiveInfinitySymbol", &[]),
        "kCFNumberFormatterPositivePrefixKey" => runtime::send(formatter, "positivePrefix", &[]),
        "kCFNumberFormatterPositiveSuffixKey" => runtime::send(formatter, "positiveSuffix", &[]),
        "kCFNumberFormatterNegativePrefixKey" => runtime::send(formatter, "negativePrefix", &[]),
        "kCFNumberFormatterNegativeSuffixKey" => runtime::send(formatter, "negativeSuffix", &[]),
        "kCFNumberFormatterMinIntegerDigitsKey" => {
            collections::number_int(runtime::send(formatter, "minimumIntegerDigits", &[]) as i64)
        }
        "kCFNumberFormatterMaxIntegerDigitsKey" => {
            collections::number_int(runtime::send(formatter, "maximumIntegerDigits", &[]) as i64)
        }
        "kCFNumberFormatterMinFractionDigitsKey" => {
            collections::number_int(runtime::send(formatter, "minimumFractionDigits", &[]) as i64)
        }
        "kCFNumberFormatterMaxFractionDigitsKey" => {
            collections::number_int(runtime::send(formatter, "maximumFractionDigits", &[]) as i64)
        }
        "kCFNumberFormatterGroupingSizeKey" => {
            collections::number_int(runtime::send(formatter, "groupingSize", &[]) as i64)
        }
        "kCFNumberFormatterSecondaryGroupingSizeKey" => {
            collections::number_int(runtime::send(formatter, "secondaryGroupingSize", &[]) as i64)
        }
        "kCFNumberFormatterUseGroupingSeparatorKey" => {
            collections::number_bool(runtime::send(formatter, "usesGroupingSeparator", &[]) as u8 != 0)
        }
        _ => number_formatter_properties()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&formatter)
            .and_then(|map| map.get(&key_name).copied())
            .unwrap_or(0),
    };
    if value != 0 {
        counted::retain(value);
    }
    value
}

extern "C" fn cf_number_formatter_set_property(formatter: Id, key: Id, value: Id) {
    if formatter == 0 || key == 0 {
        return;
    }
    let key_name = string::get(key);
    let as_usize = || collections::number_as_i64(value).max(0) as usize;
    match key_name.as_str() {
        "kCFNumberFormatterCurrencyCodeKey" => {
            runtime::send(formatter, "setCurrencyCode:", &[value]);
        }
        "kCFNumberFormatterCurrencySymbolKey" => {
            runtime::send(formatter, "setCurrencySymbol:", &[value]);
        }
        "kCFNumberFormatterInternationalCurrencySymbolKey" => {
            runtime::send(formatter, "setInternationalCurrencySymbol:", &[value]);
        }
        "kCFNumberFormatterDecimalSeparatorKey" => {
            runtime::send(formatter, "setDecimalSeparator:", &[value]);
        }
        "kCFNumberFormatterCurrencyDecimalSeparatorKey" => {
            runtime::send(formatter, "setCurrencyDecimalSeparator:", &[value]);
        }
        "kCFNumberFormatterGroupingSeparatorKey" => {
            runtime::send(formatter, "setGroupingSeparator:", &[value]);
        }
        "kCFNumberFormatterCurrencyGroupingSeparatorKey" => {
            runtime::send(formatter, "setCurrencyGroupingSeparator:", &[value]);
        }
        "kCFNumberFormatterPercentSymbolKey" => {
            runtime::send(formatter, "setPercentSymbol:", &[value]);
        }
        "kCFNumberFormatterPerMillSymbolKey" => {
            runtime::send(formatter, "setPerMillSymbol:", &[value]);
        }
        "kCFNumberFormatterMinusSignKey" => {
            runtime::send(formatter, "setMinusSign:", &[value]);
        }
        "kCFNumberFormatterPlusSignKey" => {
            runtime::send(formatter, "setPlusSign:", &[value]);
        }
        "kCFNumberFormatterExponentSymbolKey" => {
            runtime::send(formatter, "setExponentSymbol:", &[value]);
        }
        "kCFNumberFormatterZeroSymbolKey" => {
            runtime::send(formatter, "setZeroSymbol:", &[value]);
        }
        "kCFNumberFormatterNaNSymbolKey" => {
            runtime::send(formatter, "setNotANumberSymbol:", &[value]);
        }
        "kCFNumberFormatterInfinitySymbolKey" => {
            runtime::send(formatter, "setPositiveInfinitySymbol:", &[value]);
        }
        "kCFNumberFormatterPositivePrefixKey" => {
            runtime::send(formatter, "setPositivePrefix:", &[value]);
        }
        "kCFNumberFormatterPositiveSuffixKey" => {
            runtime::send(formatter, "setPositiveSuffix:", &[value]);
        }
        "kCFNumberFormatterNegativePrefixKey" => {
            runtime::send(formatter, "setNegativePrefix:", &[value]);
        }
        "kCFNumberFormatterNegativeSuffixKey" => {
            runtime::send(formatter, "setNegativeSuffix:", &[value]);
        }
        "kCFNumberFormatterMinIntegerDigitsKey" if value != 0 => {
            runtime::send(formatter, "setMinimumIntegerDigits:", &[as_usize()]);
        }
        "kCFNumberFormatterMaxIntegerDigitsKey" if value != 0 => {
            runtime::send(formatter, "setMaximumIntegerDigits:", &[as_usize()]);
        }
        "kCFNumberFormatterMinFractionDigitsKey" if value != 0 => {
            runtime::send(formatter, "setMinimumFractionDigits:", &[as_usize()]);
        }
        "kCFNumberFormatterMaxFractionDigitsKey" if value != 0 => {
            runtime::send(formatter, "setMaximumFractionDigits:", &[as_usize()]);
        }
        "kCFNumberFormatterGroupingSizeKey" if value != 0 => {
            runtime::send(formatter, "setGroupingSize:", &[as_usize()]);
        }
        "kCFNumberFormatterSecondaryGroupingSizeKey" if value != 0 => {
            runtime::send(formatter, "setSecondaryGroupingSize:", &[as_usize()]);
        }
        "kCFNumberFormatterUseGroupingSeparatorKey" if value != 0 => {
            let flag = usize::from(collections::number_as_i64(value) != 0);
            runtime::send(formatter, "setUsesGroupingSeparator:", &[flag]);
        }
        _ => {
            if value != 0 {
                counted::keep(value);
            }
            number_formatter_properties()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(formatter)
                .or_default()
                .insert(key_name, value);
        }
    }
}
