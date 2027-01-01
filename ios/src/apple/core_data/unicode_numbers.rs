//! Pure-Rust ICU `unum_*` number formatting and parsing for `libicucore`.
//!
//! Used by `super::unicode` and `super::unicode_plurals` so .NET, Hermes, and native iOS code can
//! format and parse localized numbers on both PC and Android. Uses `super::numbers`,
//! `super::language_data`, and `super::unicode_calendar` for shared ICU helpers.
//!
//! Main parts, in order: `NumberFormatterState` and `default_number_settings`, `unum_*` format,
//! parse, attribute, symbol, and pattern entry points, and `register`.

use std::ffi::{c_char, c_void, CString};
use std::ptr;

use super::language_data;
use super::numbers::{
    apply_pattern, format_amount, format_number, locale_info, parse_amount_prefix, Amount, Settings, STYLE_CURRENCY,
    STYLE_CURRENCY_ACCOUNTING, STYLE_CURRENCY_ISO, STYLE_CURRENCY_PLURAL, STYLE_DECIMAL, STYLE_ORDINAL, STYLE_PERCENT,
    STYLE_SCIENTIFIC, STYLE_SPELL_OUT,
};
use super::unicode_calendar::{
    read_cstr, read_utf16, read_utf16_slice, set_status, status_failed, write_utf16, ICU_PARSE_ERROR,
};
use crate::loader::symbols::Registry;

#[derive(Clone)]
struct NumberFormatterState {
    locale_cstr: CString,
    settings: Settings,
    pattern: String,
    parse_int_only: bool,
    lenient: bool,
    decimal_always_shown: bool,
    context: i32,
}

/// Builds default `NSNumberFormatter` settings for an ICU `UNumberFormatStyle` and locale.
pub(super) fn default_number_settings(style: i32, locale_id: &str) -> Settings {
    let info = locale_info(locale_id);
    let currency_code = language_data::numbers::locale_currency_code(locale_id).unwrap_or_else(|| "USD".to_string());
    let currency_symbol = language_data::numbers::currency_info_for(locale_id, &currency_code).symbol;
    let apple_style = match style {
        0 | 1 => STYLE_DECIMAL,
        2 => STYLE_CURRENCY,
        3 => STYLE_PERCENT,
        4 => STYLE_SCIENTIFIC,
        5 => STYLE_SPELL_OUT,
        6 => STYLE_ORDINAL,
        10 => STYLE_CURRENCY_ISO,
        11 => STYLE_CURRENCY_PLURAL,
        12 => STYLE_CURRENCY_ACCOUNTING,
        _ => STYLE_DECIMAL,
    };
    Settings::for_style(apple_style, &info, &currency_code, &currency_symbol)
}

impl NumberFormatterState {
    fn from_style(style: i32, locale_id: &str, pattern: Option<&str>) -> NumberFormatterState {
        let info = locale_info(locale_id);
        let mut settings = default_number_settings(style, locale_id);
        let stored_pattern = match pattern {
            Some(text) if !text.is_empty() => {
                apply_pattern(text, &mut settings, false);
                text.to_string()
            }
            _ => match settings.style {
                STYLE_CURRENCY | STYLE_CURRENCY_ISO => info.currency_pattern.clone(),
                STYLE_CURRENCY_ACCOUNTING => info.accounting_pattern.clone(),
                STYLE_PERCENT => info.percent_pattern.clone(),
                STYLE_SCIENTIFIC => info.scientific_pattern.clone(),
                _ => info.decimal_pattern.clone(),
            },
        };
        NumberFormatterState {
            locale_cstr: CString::new(locale_id).unwrap_or_else(|_| CString::new("en_US").unwrap()),
            settings,
            pattern: stored_pattern,
            parse_int_only: false,
            lenient: false,
            decimal_always_shown: false,
            context: 0,
        }
    }
}

unsafe extern "C" fn unum_open(
    style: i32,
    pattern: *const u16,
    pattern_len: i32,
    locale: *const c_char,
    _parse_error: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let pattern_text = (!pattern.is_null() && pattern_len != 0).then(|| read_utf16(pattern, pattern_len));
    Box::into_raw(Box::new(NumberFormatterState::from_style(
        style,
        &locale_id,
        pattern_text.as_deref(),
    ))) as *mut c_void
}

unsafe extern "C" fn unum_close(formatter: *mut c_void) {
    if !formatter.is_null() {
        drop(Box::from_raw(formatter as *mut NumberFormatterState));
    }
}

unsafe extern "C" fn unum_clone(formatter: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) || formatter.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new((*(formatter as *const NumberFormatterState)).clone())) as *mut c_void
}

unsafe extern "C" fn unum_format(
    formatter: *const c_void,
    number: i32,
    result: *mut u16,
    capacity: i32,
    position: *mut c_void,
    status: *mut i32,
) -> i32 {
    unum_format_int64(formatter, i64::from(number), result, capacity, position, status)
}

unsafe extern "C" fn unum_format_int64(
    formatter: *const c_void,
    number: i64,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let text = format_amount(
        Amount::Integer(i128::from(number)),
        &(*(formatter as *const NumberFormatterState)).settings,
    );
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn unum_format_double(
    formatter: *const c_void,
    number: f64,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let text = format_number(number, &(*(formatter as *const NumberFormatterState)).settings);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn unum_format_double_currency(
    formatter: *const c_void,
    number: f64,
    currency: *mut u16,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let mut settings = (*(formatter as *const NumberFormatterState)).settings.clone();
    if !currency.is_null() {
        let code = read_utf16(currency, 3);
        if !code.is_empty() {
            settings.currency_symbol = language_data::numbers::currency_info_for(&settings.locale_id, &code).symbol;
            settings.currency_code = code;
        }
    }
    let text = format_number(number, &settings);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn unum_format_decimal(
    formatter: *const c_void,
    number: *const c_char,
    length: i32,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() || number.is_null() {
        return 0;
    }
    let bytes = if length < 0 {
        std::ffi::CStr::from_ptr(number).to_bytes()
    } else {
        std::slice::from_raw_parts(number as *const u8, length as usize)
    };
    let value = String::from_utf8_lossy(bytes).trim().parse::<f64>().unwrap_or(0.0);
    let text = format_number(value, &(*(formatter as *const NumberFormatterState)).settings);
    write_utf16(&text, result, capacity, status)
}

unsafe fn parse_number_common(
    formatter: *const c_void,
    text: *const u16,
    text_len: i32,
    parse_position: *mut i32,
    status: *mut i32,
) -> Option<Amount> {
    if status_failed(status) || formatter.is_null() {
        return None;
    }
    let state = &*(formatter as *const NumberFormatterState);
    let units = read_utf16_slice(text, text_len);
    let start = if !parse_position.is_null() && *parse_position > 0 {
        *parse_position as usize
    } else {
        0
    };
    let Some(tail_units) = units.get(start..) else {
        set_status(status, ICU_PARSE_ERROR);
        return None;
    };
    let tail = String::from_utf16_lossy(tail_units);
    match parse_amount_prefix(&tail, &state.settings, state.lenient, state.parse_int_only) {
        Some((amount, consumed_utf16)) => {
            if !parse_position.is_null() {
                *parse_position = (start + consumed_utf16) as i32;
            }
            Some(amount)
        }
        None => {
            set_status(status, ICU_PARSE_ERROR);
            None
        }
    }
}

unsafe extern "C" fn unum_parse(
    formatter: *const c_void,
    text: *const u16,
    text_len: i32,
    parse_position: *mut i32,
    status: *mut i32,
) -> i32 {
    unum_parse_int64(formatter, text, text_len, parse_position, status) as i32
}

unsafe extern "C" fn unum_parse_int64(
    formatter: *const c_void,
    text: *const u16,
    text_len: i32,
    parse_position: *mut i32,
    status: *mut i32,
) -> i64 {
    match parse_number_common(formatter, text, text_len, parse_position, status) {
        Some(Amount::Integer(value)) => value as i64,
        Some(Amount::Float(value)) => value as i64,
        None => 0,
    }
}

unsafe extern "C" fn unum_parse_double(
    formatter: *const c_void,
    text: *const u16,
    text_len: i32,
    parse_position: *mut i32,
    status: *mut i32,
) -> f64 {
    match parse_number_common(formatter, text, text_len, parse_position, status) {
        Some(Amount::Integer(value)) => value as f64,
        Some(Amount::Float(value)) => value,
        None => 0.0,
    }
}

unsafe extern "C" fn unum_get_attribute(formatter: *const c_void, attribute: i32) -> i32 {
    if formatter.is_null() {
        return -1;
    }
    let state = &*(formatter as *const NumberFormatterState);
    match attribute {
        0 => i32::from(state.parse_int_only),
        1 => i32::from(state.settings.grouping),
        2 => i32::from(state.decimal_always_shown),
        3 => state.settings.max_integer as i32,
        4 => state.settings.min_integer as i32,
        6 => state.settings.max_fraction as i32,
        7 => state.settings.min_fraction as i32,
        9 => state.settings.multiplier.unwrap_or(1.0) as i32,
        10 => state.settings.group_size as i32,
        11 => state.settings.rounding as i32,
        15 => state.settings.second_group as i32,
        19 => i32::from(state.lenient),
        26 => state.settings.minimum_grouping_digits as i32,
        _ => 0,
    }
}

unsafe extern "C" fn unum_set_attribute(formatter: *mut c_void, attribute: i32, value: i32) {
    if formatter.is_null() {
        return;
    }
    let state = &mut *(formatter as *mut NumberFormatterState);
    let non_negative = value.max(0) as usize;
    match attribute {
        0 => state.parse_int_only = value != 0,
        1 => state.settings.grouping = value != 0,
        2 => state.decimal_always_shown = value != 0,
        3 => state.settings.max_integer = non_negative,
        4 => state.settings.min_integer = non_negative,
        6 => state.settings.max_fraction = non_negative,
        7 => state.settings.min_fraction = non_negative,
        9 => state.settings.multiplier = Some(f64::from(value)),
        10 => state.settings.group_size = non_negative,
        11 => state.settings.rounding = i64::from(value),
        15 => state.settings.second_group = non_negative,
        19 => state.lenient = value != 0,
        26 => state.settings.minimum_grouping_digits = non_negative,
        _ => {}
    }
}

unsafe extern "C" fn unum_get_text_attribute(
    formatter: *const c_void,
    tag: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let state = &*(formatter as *const NumberFormatterState);
    let text = match tag {
        0 => state.settings.positive_prefix.as_deref().unwrap_or(""),
        1 => state.settings.positive_suffix.as_deref().unwrap_or(""),
        2 => state
            .settings
            .negative_prefix
            .as_deref()
            .unwrap_or(&state.settings.minus),
        3 => state.settings.negative_suffix.as_deref().unwrap_or(""),
        5 => &state.settings.currency_code,
        _ => "",
    };
    write_utf16(text, result, capacity, status)
}

unsafe extern "C" fn unum_set_text_attribute(
    formatter: *mut c_void,
    tag: i32,
    new_value: *const u16,
    length: i32,
    status: *mut i32,
) {
    if status_failed(status) || formatter.is_null() {
        return;
    }
    let value = read_utf16(new_value, length);
    let state = &mut *(formatter as *mut NumberFormatterState);
    match tag {
        0 => state.settings.positive_prefix = Some(value),
        1 => state.settings.positive_suffix = Some(value),
        2 => state.settings.negative_prefix = Some(value),
        3 => state.settings.negative_suffix = Some(value),
        5 => {
            state.settings.currency_symbol =
                language_data::numbers::currency_info_for(&state.settings.locale_id, &value).symbol;
            state.settings.currency_code = value;
        }
        _ => {}
    }
}

unsafe extern "C" fn unum_get_symbol(
    formatter: *const c_void,
    symbol: i32,
    buffer: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let settings = &(*(formatter as *const NumberFormatterState)).settings;
    let zero_string = settings.digits[0].to_string();
    let text: &str = match symbol {
        0 | 10 => &settings.decimal,
        1 | 17 => &settings.group,
        2 => ";",
        3 => &settings.percent,
        4 => &zero_string,
        5 => "#",
        6 => &settings.minus,
        7 => &settings.plus,
        8 => &settings.currency_symbol,
        9 => &settings.currency_code,
        11 => &settings.exponential,
        12 => &settings.per_mille,
        14 => &settings.infinity,
        15 => &settings.not_a_number,
        16 => "@",
        _ => "",
    };
    write_utf16(text, buffer, capacity, status)
}

unsafe extern "C" fn unum_set_symbol(
    formatter: *mut c_void,
    symbol: i32,
    value: *const u16,
    length: i32,
    status: *mut i32,
) {
    if status_failed(status) || formatter.is_null() {
        return;
    }
    let text = read_utf16(value, length);
    let settings = &mut (*(formatter as *mut NumberFormatterState)).settings;
    match symbol {
        0 | 10 => settings.decimal = text,
        1 | 17 => settings.group = text,
        3 => settings.percent = text,
        4 => {
            if let Some(zero) = text.chars().next() {
                let base = zero as u32;
                for index in 0..10 {
                    if let Some(digit) = char::from_u32(base + index as u32) {
                        settings.digits[index] = digit;
                    }
                }
            }
        }
        6 => settings.minus = text,
        7 => settings.plus = text,
        8 => settings.currency_symbol = text,
        9 => settings.currency_code = text,
        11 => settings.exponential = text,
        12 => settings.per_mille = text,
        14 => settings.infinity = text,
        15 => settings.not_a_number = text,
        _ => {}
    }
}

unsafe extern "C" fn unum_to_pattern(
    formatter: *const c_void,
    _localized: i8,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    write_utf16(
        &(*(formatter as *const NumberFormatterState)).pattern,
        result,
        capacity,
        status,
    )
}

unsafe extern "C" fn unum_apply_pattern(
    formatter: *mut c_void,
    _localized: i8,
    pattern: *const u16,
    pattern_len: i32,
    _parse_error: *mut c_void,
    status: *mut i32,
) {
    if status_failed(status) || formatter.is_null() {
        return;
    }
    let text = read_utf16(pattern, pattern_len);
    let state = &mut *(formatter as *mut NumberFormatterState);
    apply_pattern(&text, &mut state.settings, false);
    state.pattern = text;
}

unsafe extern "C" fn unum_get_locale_by_type(formatter: *const c_void, _kind: i32, status: *mut i32) -> *const c_char {
    if status_failed(status) || formatter.is_null() {
        return ptr::null();
    }
    (*(formatter as *const NumberFormatterState)).locale_cstr.as_ptr()
}

unsafe extern "C" fn unum_set_context(formatter: *mut c_void, context: i32, status: *mut i32) {
    if !status_failed(status) && !formatter.is_null() {
        (*(formatter as *mut NumberFormatterState)).context = context;
    }
}

unsafe extern "C" fn unum_get_context(formatter: *const c_void, _kind: i32, status: *mut i32) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    (*(formatter as *const NumberFormatterState)).context
}

/// Registers `unum_*` number formatting and parsing functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "unum_open" => unum_open, "unum_close" => unum_close, "unum_clone" => unum_clone,
        "unum_format" => unum_format, "unum_formatInt64" => unum_format_int64,
        "unum_formatDouble" => unum_format_double, "unum_formatDoubleCurrency" => unum_format_double_currency,
        "unum_formatDecimal" => unum_format_decimal, "unum_parse" => unum_parse,
        "unum_parseInt64" => unum_parse_int64, "unum_parseDouble" => unum_parse_double,
        "unum_getAttribute" => unum_get_attribute, "unum_setAttribute" => unum_set_attribute,
        "unum_getTextAttribute" => unum_get_text_attribute, "unum_setTextAttribute" => unum_set_text_attribute,
        "unum_getSymbol" => unum_get_symbol, "unum_setSymbol" => unum_set_symbol,
        "unum_toPattern" => unum_to_pattern, "unum_applyPattern" => unum_apply_pattern,
        "unum_getLocaleByType" => unum_get_locale_by_type, "unum_setContext" => unum_set_context,
        "unum_getContext" => unum_get_context,
    );
}
