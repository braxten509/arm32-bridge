//! Pure-Rust ICU `unumf_*`, `ucurr_*`, `uplrules_*`, and `ulistfmt_*` for `libicucore`.
//!
//! Used by `super::unicode` alongside `super::unicode_numbers` so .NET, Hermes, and native iOS
//! code can format skeleton numbers, currencies, plural categories, and lists on both PC and
//! Android. Uses `super::{language_data, numbers, unicode_calendar, unicode_numbers, unicode_resources}`.
//!
//! Main parts, in order: `unumf_*` skeleton formatter, `ucurr_*` currency helpers, `uplrules_*`
//! plural rules, `ulistfmt_*` list formatting, and `register`.

use std::ffi::{c_char, c_void};
use std::ptr;

use super::language_data;
use super::numbers::{format_amount, format_number, Amount, Settings};
use super::unicode_calendar::{read_cstr, read_utf16, status_failed, write_utf16};
use super::unicode_numbers::default_number_settings;
use super::unicode_resources::make_enumeration;
use crate::loader::symbols::Registry;

struct SkeletonFormatter {
    settings: Settings,
}

struct FormattedResult {
    text: String,
}

unsafe extern "C" fn unumf_open_for_skeleton_and_locale(
    skeleton: *const u16,
    skeleton_len: i32,
    locale: *const c_char,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let skeleton_text = read_utf16(skeleton, skeleton_len);
    let mut style = 1;
    let mut currency_override: Option<String> = None;
    let mut min_fraction: Option<usize> = None;
    let mut max_fraction: Option<usize> = None;
    let mut grouping = true;
    for token in skeleton_text.split_whitespace() {
        if token == "percent" {
            style = 3;
        } else if token == "scientific" {
            style = 4;
        } else if token == "group-off" {
            grouping = false;
        } else if let Some(code) = token.strip_prefix("currency/") {
            style = 2;
            currency_override = Some(code.to_string());
        } else if let Some(rest) = token.strip_prefix('.') {
            let zeros = rest.chars().take_while(|&character| character == '0').count();
            let hashes = rest[zeros..].chars().take_while(|&character| character == '#').count();
            min_fraction = Some(zeros);
            max_fraction = Some(zeros + hashes);
        }
    }
    let mut settings = default_number_settings(style, &locale_id);
    settings.grouping = grouping;
    if let Some(code) = currency_override {
        settings.currency_symbol = language_data::numbers::currency_info_for(&locale_id, &code).symbol;
        settings.currency_code = code;
    }
    if let Some(minimum) = min_fraction {
        settings.min_fraction = minimum;
    }
    if let Some(maximum) = max_fraction {
        settings.max_fraction = maximum;
    }
    Box::into_raw(Box::new(SkeletonFormatter { settings })) as *mut c_void
}

unsafe extern "C" fn unumf_open_for_skeleton_with_error(
    skeleton: *const u16,
    skeleton_len: i32,
    locale: *const c_char,
    _parse_error: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    unumf_open_for_skeleton_and_locale(skeleton, skeleton_len, locale, status)
}

unsafe extern "C" fn unumf_open_result(status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(FormattedResult { text: String::new() })) as *mut c_void
}

unsafe extern "C" fn unumf_format_int(formatter: *const c_void, value: i64, result: *mut c_void, status: *mut i32) {
    if status_failed(status) || formatter.is_null() || result.is_null() {
        return;
    }
    (*(result as *mut FormattedResult)).text = format_amount(
        Amount::Integer(i128::from(value)),
        &(*(formatter as *const SkeletonFormatter)).settings,
    );
}

unsafe extern "C" fn unumf_format_double(formatter: *const c_void, value: f64, result: *mut c_void, status: *mut i32) {
    if status_failed(status) || formatter.is_null() || result.is_null() {
        return;
    }
    (*(result as *mut FormattedResult)).text =
        format_number(value, &(*(formatter as *const SkeletonFormatter)).settings);
}

unsafe extern "C" fn unumf_format_decimal(
    formatter: *const c_void,
    value: *const c_char,
    length: i32,
    result: *mut c_void,
    status: *mut i32,
) {
    if status_failed(status) || formatter.is_null() || result.is_null() || value.is_null() {
        return;
    }
    let bytes = if length < 0 {
        std::ffi::CStr::from_ptr(value).to_bytes()
    } else {
        std::slice::from_raw_parts(value as *const u8, length as usize)
    };
    let parsed = String::from_utf8_lossy(bytes).trim().parse::<f64>().unwrap_or(0.0);
    (*(result as *mut FormattedResult)).text =
        format_number(parsed, &(*(formatter as *const SkeletonFormatter)).settings);
}

unsafe extern "C" fn unumf_result_to_string(
    result: *const c_void,
    buffer: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || result.is_null() {
        return 0;
    }
    write_utf16(&(*(result as *const FormattedResult)).text, buffer, capacity, status)
}

unsafe extern "C" fn unumf_close(formatter: *mut c_void) {
    if !formatter.is_null() {
        drop(Box::from_raw(formatter as *mut SkeletonFormatter));
    }
}

unsafe extern "C" fn unumf_close_result(result: *mut c_void) {
    if !result.is_null() {
        drop(Box::from_raw(result as *mut FormattedResult));
    }
}

// ----- Currency (`ucurr_*`), Plural Rules (`uplrules_*`), and Lists (`ulistfmt_*`) -----

unsafe extern "C" fn ucurr_for_locale(locale: *const c_char, buffer: *mut u16, capacity: i32, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let locale_id = read_cstr(locale, "en_US");
    let code = language_data::numbers::locale_currency_code(&locale_id).unwrap_or_else(|| "USD".to_string());
    write_utf16(&code, buffer, capacity, status)
}

unsafe extern "C" fn ucurr_get_name(
    currency: *const u16,
    locale: *const c_char,
    name_style: i32,
    is_choice_format: *mut i8,
    length: *mut i32,
    status: *mut i32,
) -> *const u16 {
    if !is_choice_format.is_null() {
        *is_choice_format = 0;
    }
    if status_failed(status) || currency.is_null() {
        return ptr::null();
    }
    let code = read_utf16(currency, 3);
    let locale_id = read_cstr(locale, "en_US");
    let info = language_data::numbers::currency_info_for(&locale_id, &code);
    let text = if name_style == 1 {
        info.display_name
    } else {
        info.symbol
    };
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let leaked = Box::leak(units.into_boxed_slice());
    if !length.is_null() {
        *length = leaked.len().saturating_sub(1) as i32;
    }
    leaked.as_ptr()
}

unsafe extern "C" fn ucurr_get_plural_name(
    currency: *const u16,
    locale: *const c_char,
    is_choice_format: *mut i8,
    plural_count: *const c_char,
    length: *mut i32,
    status: *mut i32,
) -> *const u16 {
    if !is_choice_format.is_null() {
        *is_choice_format = 0;
    }
    if status_failed(status) || currency.is_null() {
        return ptr::null();
    }
    let code = read_utf16(currency, 3);
    let locale_id = read_cstr(locale, "en_US");
    let info = language_data::numbers::currency_info_for(&locale_id, &code);
    let category = match read_cstr(plural_count, "other").as_str() {
        "zero" => 0,
        "one" => 1,
        "two" => 2,
        "few" => 3,
        "many" => 4,
        _ => 5,
    };
    let text = info
        .plural_names
        .get(&category)
        .or_else(|| info.plural_names.get(&5))
        .cloned()
        .unwrap_or(info.display_name);
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let leaked = Box::leak(units.into_boxed_slice());
    if !length.is_null() {
        *length = leaked.len().saturating_sub(1) as i32;
    }
    leaked.as_ptr()
}

unsafe extern "C" fn ucurr_get_default_fraction_digits(currency: *const u16, status: *mut i32) -> i32 {
    if status_failed(status) || currency.is_null() {
        return 2;
    }
    let code = read_utf16(currency, 3);
    language_data::supplemental::currency_fraction_digits(&code) as i32
}

unsafe extern "C" fn ucurr_get_rounding_increment(_currency: *const u16, _status: *mut i32) -> f64 {
    0.0
}

struct PluralRulesState {
    locale_id: String,
    ordinal: bool,
}

unsafe extern "C" fn uplrules_open(locale: *const c_char, status: *mut i32) -> *mut c_void {
    uplrules_open_for_type(locale, 0, status)
}

unsafe extern "C" fn uplrules_open_for_type(locale: *const c_char, kind: i32, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(PluralRulesState {
        locale_id: read_cstr(locale, "en_US"),
        ordinal: kind == 1,
    })) as *mut c_void
}

unsafe extern "C" fn uplrules_close(rules: *mut c_void) {
    if !rules.is_null() {
        drop(Box::from_raw(rules as *mut PluralRulesState));
    }
}

unsafe extern "C" fn uplrules_select(
    rules: *const c_void,
    number: f64,
    keyword: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || rules.is_null() {
        return 0;
    }
    let state = &*(rules as *const PluralRulesState);
    let category = if state.ordinal {
        language_data::numbers::ordinal_plural_category_for(&state.locale_id, number.abs().trunc() as u64)
    } else {
        language_data::numbers::plural_category_for(&state.locale_id, number, usize::from(number.fract() != 0.0))
    };
    write_utf16(
        language_data::numbers::plural_category_name(category),
        keyword,
        capacity,
        status,
    )
}

unsafe extern "C" fn uplrules_get_keywords(_rules: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    make_enumeration(vec!["one".to_string(), "other".to_string()])
}

struct ListFormatterState {
    locale_id: String,
    style: u8,
}

unsafe extern "C" fn ulistfmt_open(locale: *const c_char, status: *mut i32) -> *mut c_void {
    ulistfmt_open_for_type(locale, 0, 0, status)
}

unsafe extern "C" fn ulistfmt_open_for_type(
    locale: *const c_char,
    kind: i32,
    width: i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let style = match (kind, width) {
        (2, 1) => language_data::supplemental::LIST_STYLE_UNIT_SHORT,
        (2, 2) => language_data::supplemental::LIST_STYLE_UNIT_NARROW,
        (2, _) => language_data::supplemental::LIST_STYLE_UNIT,
        _ => language_data::supplemental::LIST_STYLE_STANDARD,
    };
    Box::into_raw(Box::new(ListFormatterState {
        locale_id: read_cstr(locale, "en_US"),
        style,
    })) as *mut c_void
}

unsafe extern "C" fn ulistfmt_close(formatter: *mut c_void) {
    if !formatter.is_null() {
        drop(Box::from_raw(formatter as *mut ListFormatterState));
    }
}

unsafe extern "C" fn ulistfmt_format(
    formatter: *const c_void,
    strings: *const *const u16,
    lengths: *const i32,
    count: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() || count <= 0 || strings.is_null() {
        return write_utf16("", result, capacity, status);
    }
    let state = &*(formatter as *const ListFormatterState);
    let mut items = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let len = if lengths.is_null() { -1 } else { *lengths.add(index) };
        items.push(read_utf16(*strings.add(index), len));
    }
    let patterns = language_data::supplemental::list_patterns_styled(&state.locale_id, state.style);
    let joined = match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => patterns[0].replace("{0}", &items[0]).replace("{1}", &items[1]),
        _ => {
            let mut combined = patterns[1].replace("{0}", &items[0]).replace("{1}", &items[1]);
            for item in &items[2..items.len() - 1] {
                combined = patterns[2].replace("{0}", &combined).replace("{1}", item);
            }
            patterns[3]
                .replace("{0}", &combined)
                .replace("{1}", &items[items.len() - 1])
        }
    };
    write_utf16(&joined, result, capacity, status)
}

/// Registers `unumf_*`, `ucurr_*`, `uplrules_*`, and `ulistfmt_*`.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "unumf_openForSkeletonAndLocale" => unumf_open_for_skeleton_and_locale,
        "unumf_openForSkeletonAndLocaleWithError" => unumf_open_for_skeleton_with_error,
        "unumf_openResult" => unumf_open_result,
        "unumf_formatInt" => unumf_format_int,
        "unumf_formatDouble" => unumf_format_double,
        "unumf_formatDecimal" => unumf_format_decimal,
        "unumf_resultToString" => unumf_result_to_string,
        "unumf_close" => unumf_close,
        "unumf_closeResult" => unumf_close_result,
        "ucurr_forLocale" => ucurr_for_locale,
        "ucurr_getName" => ucurr_get_name,
        "ucurr_getPluralName" => ucurr_get_plural_name,
        "ucurr_getDefaultFractionDigits" => ucurr_get_default_fraction_digits,
        "ucurr_getRoundingIncrement" => ucurr_get_rounding_increment,
        "uplrules_open" => uplrules_open,
        "uplrules_openForType" => uplrules_open_for_type,
        "uplrules_close" => uplrules_close,
        "uplrules_select" => uplrules_select,
        "uplrules_getKeywords" => uplrules_get_keywords,
        "ulistfmt_open" => ulistfmt_open,
        "ulistfmt_openForType" => ulistfmt_open_for_type,
        "ulistfmt_close" => ulistfmt_close,
        "ulistfmt_format" => ulistfmt_format,
    );
}
