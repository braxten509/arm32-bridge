//! `NSNumberFormatter` Objective-C class state, property accessors, and method registration.
//!
//! Used by `super::register` (re-exported to `crate::apple::register`) and unit tests. Uses
//! `super::{formatting, locale, parsing}`, sibling `collections`, `dates`, and `string`,
//! `apple::shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: class layout constants, `Formatter` state struct, `register`, state
//! resolution and value extraction helpers, property-accessor macros, and Objective-C methods.

use super::super::dates::call_f64;
use super::super::{collections, string};
use super::formatting::{
    default_affixes, default_format_pair_for, format_amount, Amount, Settings, STYLE_CURRENCY,
    STYLE_CURRENCY_ACCOUNTING, STYLE_CURRENCY_ISO, STYLE_CURRENCY_PLURAL, STYLE_NONE,
};
use super::locale::{currency_symbol, locale_identifier, locale_info, split_identifier, LocaleInfo};
use super::parsing::{apply_pattern, parse_amount};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const FORMATTER_BASE_SIZE: usize = 8;
const NUMBER_FORMATTER_SIZE: usize = 16;
const FORMATTER_SLOT_OFFSET: usize = 8;
const DEFAULT_FORMATTER_BEHAVIOR: i64 = 1040;
const MAX_EXACT_FLOAT_INT: f64 = 9.0e15;

#[derive(Default)]
struct Formatter {
    style: i64,
    behavior: i64,
    locale: Id,
    lenient: bool,
    allows_floats: Option<bool>,
    currency_code: Option<String>,
    currency_symbol: Option<String>,
    min_integer: Option<usize>,
    max_integer: Option<usize>,
    min_fraction: Option<usize>,
    max_fraction: Option<usize>,
    grouping: Option<bool>,
    group_size: Option<usize>,
    decimal: Option<String>,
    currency_decimal: Option<String>,
    group: Option<String>,
    currency_group: Option<String>,
    percent: Option<String>,
    minus: Option<String>,
    rounding: Option<i64>,
    multiplier: Option<f64>,
    positive_format: Option<String>,
    negative_format: Option<String>,
    positive_prefix: Option<String>,
    positive_suffix: Option<String>,
    negative_prefix: Option<String>,
    negative_suffix: Option<String>,
    zero_symbol: Option<String>,
    nil_symbol: Option<String>,
    generates_decimals: bool,
}

/// Registers `NSFormatter` and `NSNumberFormatter` classes and all number-formatter methods.
pub fn register(_registry: &mut Registry) {
    define_class("NSFormatter", "NSObject", FORMATTER_BASE_SIZE);
    let class = define_class("NSNumberFormatter", "NSFormatter", NUMBER_FORMATTER_SIZE);
    class_methods(
        class,
        &[
            (
                "localizedStringFromNumber:numberStyle:",
                formatter_localized_string as usize,
            ),
            ("setDefaultFormatterBehavior:", formatter_set_default_behavior as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", formatter_init as usize),
            ("stringFromNumber:", formatter_string_from_number as usize),
            ("stringForObjectValue:", formatter_string_for_object as usize),
            ("numberFromString:", formatter_number_from_string as usize),
            (
                "getObjectValue:forString:errorDescription:",
                formatter_get_object_value as usize,
            ),
            ("numberStyle", formatter_style as usize),
            ("setNumberStyle:", formatter_set_style as usize),
            ("formatterBehavior", formatter_behavior as usize),
            ("setFormatterBehavior:", formatter_set_behavior as usize),
            ("locale", formatter_locale as usize),
            ("setLocale:", formatter_set_locale as usize),
            ("currencyCode", formatter_currency_code as usize),
            ("setCurrencyCode:", formatter_set_currency_code as usize),
            ("currencySymbol", formatter_currency_symbol as usize),
            ("setCurrencySymbol:", formatter_set_currency_symbol as usize),
            ("internationalCurrencySymbol", formatter_currency_code as usize),
            ("setInternationalCurrencySymbol:", formatter_set_currency_code as usize),
            ("minimumIntegerDigits", formatter_min_integer as usize),
            ("setMinimumIntegerDigits:", formatter_set_min_integer as usize),
            ("maximumIntegerDigits", formatter_max_integer as usize),
            ("setMaximumIntegerDigits:", formatter_set_max_integer as usize),
            ("minimumFractionDigits", formatter_min_fraction as usize),
            ("setMinimumFractionDigits:", formatter_set_min_fraction as usize),
            ("maximumFractionDigits", formatter_max_fraction as usize),
            ("setMaximumFractionDigits:", formatter_set_max_fraction as usize),
            ("usesGroupingSeparator", formatter_grouping as usize),
            ("setUsesGroupingSeparator:", formatter_set_grouping as usize),
            ("groupingSize", formatter_group_size as usize),
            ("setGroupingSize:", formatter_set_group_size as usize),
            ("groupingSeparator", formatter_group as usize),
            ("setGroupingSeparator:", formatter_set_group as usize),
            ("currencyGroupingSeparator", formatter_currency_group as usize),
            ("setCurrencyGroupingSeparator:", formatter_set_currency_group as usize),
            ("decimalSeparator", formatter_decimal as usize),
            ("setDecimalSeparator:", formatter_set_decimal as usize),
            ("currencyDecimalSeparator", formatter_currency_decimal as usize),
            ("setCurrencyDecimalSeparator:", formatter_set_currency_decimal as usize),
            ("percentSymbol", formatter_percent as usize),
            ("setPercentSymbol:", formatter_set_percent as usize),
            ("minusSign", formatter_minus as usize),
            ("setMinusSign:", formatter_set_minus as usize),
            ("roundingMode", formatter_rounding as usize),
            ("setRoundingMode:", formatter_set_rounding as usize),
            ("multiplier", formatter_multiplier as usize),
            ("setMultiplier:", formatter_set_multiplier as usize),
            ("positiveFormat", formatter_positive_format as usize),
            ("setPositiveFormat:", formatter_set_positive_format as usize),
            ("negativeFormat", formatter_negative_format as usize),
            ("setNegativeFormat:", formatter_set_negative_format as usize),
            ("positivePrefix", formatter_positive_prefix as usize),
            ("setPositivePrefix:", formatter_set_positive_prefix as usize),
            ("positiveSuffix", formatter_positive_suffix as usize),
            ("setPositiveSuffix:", formatter_set_positive_suffix as usize),
            ("negativePrefix", formatter_negative_prefix as usize),
            ("setNegativePrefix:", formatter_set_negative_prefix as usize),
            ("negativeSuffix", formatter_negative_suffix as usize),
            ("setNegativeSuffix:", formatter_set_negative_suffix as usize),
            ("zeroSymbol", formatter_zero_symbol as usize),
            ("setZeroSymbol:", formatter_set_zero_symbol as usize),
            ("nilSymbol", formatter_nil_symbol as usize),
            ("setNilSymbol:", formatter_set_nil_symbol as usize),
            ("isLenient", formatter_lenient as usize),
            ("setLenient:", formatter_set_lenient as usize),
            ("allowsFloats", formatter_allows_floats as usize),
            ("setAllowsFloats:", formatter_set_allows_floats as usize),
            ("generatesDecimalNumbers", formatter_generates_decimals as usize),
            ("setGeneratesDecimalNumbers:", formatter_set_generates_decimals as usize),
        ],
    );
    super::formatter_extras::register(class);
}

/// Extracts the exact numeric value of an `NSNumber` or `-doubleValue`-capable object.
pub(super) fn number_value(number: Id) -> Amount {
    if collections::is_number(number) {
        if collections::number_is_float(number) {
            Amount::Float(collections::number_as_f64(number))
        } else {
            Amount::Integer(collections::number_as_i64(number) as i128)
        }
    } else {
        Amount::Float(call_f64(number, "doubleValue"))
    }
}

fn formatter(this: Id) -> &'static mut Formatter {
    unsafe {
        let slot = (this + FORMATTER_SLOT_OFFSET) as *mut *mut Formatter;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Formatter {
                behavior: DEFAULT_FORMATTER_BEHAVIOR,
                ..Default::default()
            }));
        }
        &mut **slot
    }
}

/// Returns the resolved locale metadata for `formatter_object`.
pub(super) fn locale_info_for(this: Id) -> LocaleInfo {
    locale_info(&locale_identifier(formatter(this).locale))
}

fn resolve_settings(state: &Formatter) -> Settings {
    let identifier = locale_identifier(state.locale);
    let info = locale_info(&identifier);
    let country = split_identifier(&identifier).1;
    let code = if state.style == STYLE_CURRENCY_PLURAL {
        info.currency_code.clone()
    } else {
        state
            .currency_code
            .clone()
            .unwrap_or_else(|| info.currency_code.clone())
    };
    let currency_like = matches!(
        state.style,
        STYLE_CURRENCY | STYLE_CURRENCY_ISO | STYLE_CURRENCY_PLURAL | STYLE_CURRENCY_ACCOUNTING
    ) || state
        .positive_format
        .as_deref()
        .is_some_and(|format| format.contains('¤'))
        || state
            .negative_format
            .as_deref()
            .is_some_and(|format| format.contains('¤'));
    let symbol = if let Some(explicit) = &state.currency_symbol {
        explicit.clone()
    } else if currency_like {
        currency_symbol(&info, &code, &country)
    } else {
        String::new()
    };
    let mut resolved = Settings::for_style(state.style, &info, &code, &symbol);
    // A pattern's negative form is written with the minus sign.
    if let Some(minus) = &state.minus {
        resolved.minus = minus.clone();
    }
    if let Some(format) = &state.positive_format {
        apply_pattern(format, &mut resolved, false);
    }
    if let Some(format) = &state.negative_format {
        apply_pattern(format, &mut resolved, true);
    }
    if let Some(value) = state.min_integer {
        resolved.min_integer = value;
    }
    if let Some(value) = state.max_integer {
        resolved.max_integer = value;
    }
    if let Some(value) = state.min_fraction {
        resolved.min_fraction = value;
        resolved.max_fraction = resolved.max_fraction.max(value);
    }
    if let Some(value) = state.max_fraction {
        resolved.max_fraction = value;
        resolved.min_fraction = resolved.min_fraction.min(value);
    }
    if let Some(value) = state.grouping {
        resolved.grouping = value;
    }
    if let Some(value) = state.group_size {
        resolved.group_size = value;
    }
    if currency_like {
        if let Some(value) = &state.currency_decimal {
            resolved.decimal = value.clone();
        } else if let Some(value) = &state.decimal {
            resolved.decimal = value.clone();
        }
        if let Some(value) = &state.currency_group {
            resolved.group = value.clone();
        } else if let Some(value) = &state.group {
            resolved.group = value.clone();
        }
    } else {
        if let Some(value) = &state.decimal {
            resolved.decimal = value.clone();
        }
        if let Some(value) = &state.group {
            resolved.group = value.clone();
        }
    }
    if let Some(value) = &state.percent {
        resolved.percent = value.clone();
    }
    for (target, value) in [
        (&mut resolved.positive_prefix, &state.positive_prefix),
        (&mut resolved.positive_suffix, &state.positive_suffix),
        (&mut resolved.negative_prefix, &state.negative_prefix),
        (&mut resolved.negative_suffix, &state.negative_suffix),
        (&mut resolved.zero_symbol, &state.zero_symbol),
    ] {
        if value.is_some() {
            *target = value.clone();
        }
    }
    if let Some(value) = state.rounding {
        resolved.rounding = value;
    }
    if state.multiplier.is_some() {
        resolved.multiplier = state.multiplier;
    }
    resolved
}

/// Returns the locale's `(positive_format, negative_format)` pattern pair, or `None` for RBNF/plural.
fn default_format_pair(state: &Formatter) -> Option<(String, String)> {
    let info = locale_info(&locale_identifier(state.locale));
    default_format_pair_for(state.style, &info, state.currency_code.as_deref())
}

extern "C" fn formatter_init(this: Id, _: Sel) -> Id {
    formatter(this);
    this
}

/// Forwards `-stringFromNumber:` through `-stringForObjectValue:` so subclasses can override text.
extern "C" fn formatter_string_from_number(this: Id, _: Sel, number: Id) -> Id {
    if number == 0 {
        return 0;
    }
    runtime::send(this, "stringForObjectValue:", &[number])
}

fn formatted(this: Id, number: Id) -> Id {
    string::make(&format_amount(number_value(number), &resolve_settings(formatter(this))))
}

extern "C" fn formatter_string_for_object(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 {
        return match &formatter(this).nil_symbol {
            Some(text) => string::make(text),
            None => 0,
        };
    }
    if !collections::is_number(object) && !runtime::responds(object, "doubleValue") {
        return 0;
    }
    formatted(this, object)
}

extern "C" fn formatter_number_from_string(this: Id, _: Sel, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    let state = formatter(this);
    let Some(amount) = parse_amount(&string::get(text), &resolve_settings(state), state.lenient) else {
        return 0;
    };
    // allowsFloats only limits reading: text with a fraction is rejected.
    match amount {
        Amount::Integer(integer) => match i64::try_from(integer) {
            Ok(whole) => collections::number_int(whole),
            Err(_) => collections::number_float(integer as f64),
        },
        Amount::Float(value) if state.allows_floats == Some(false) && value.fract() != 0.0 => 0,
        Amount::Float(value) if value.fract() == 0.0 && value.abs() < MAX_EXACT_FLOAT_INT => {
            collections::number_int(value as i64)
        }
        Amount::Float(value) => collections::number_float(value),
    }
}

extern "C" fn formatter_get_object_value(this: Id, selector: Sel, result: *mut Id, text: Id, error: *mut Id) -> bool {
    let number = formatter_number_from_string(this, selector, text);
    if number == 0 {
        if !error.is_null() {
            unsafe { *error = string::make("Invalid number") };
        }
        return false;
    }
    if !result.is_null() {
        unsafe { *result = number };
    }
    true
}

macro_rules! integer_property {
    ($get:ident, $set:ident, $field:ident, $default:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> usize {
            let state = formatter(this);
            state
                .$field
                .map(|value| value as usize)
                .unwrap_or_else(|| $default(state))
        }
        extern "C" fn $set(this: Id, _: Sel, value: usize) {
            formatter(this).$field = Some(value as _);
        }
    };
}

macro_rules! text_property {
    ($get:ident, $set:ident, $field:ident, $default:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            let state = formatter(this);
            match &state.$field {
                Some(text) => string::make(text),
                None => string::make(&$default(state)),
            }
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            formatter(this).$field = if value == 0 {
                None
            } else {
                Some(string::get(value))
            };
        }
    };
}

integer_property!(
    formatter_min_integer,
    formatter_set_min_integer,
    min_integer,
    |state: &Formatter| resolve_settings(state).min_integer
);
integer_property!(
    formatter_max_integer,
    formatter_set_max_integer,
    max_integer,
    |state: &Formatter| resolve_settings(state).max_integer
);
integer_property!(
    formatter_min_fraction,
    formatter_set_min_fraction,
    min_fraction,
    |state: &Formatter| resolve_settings(state).min_fraction
);
integer_property!(
    formatter_max_fraction,
    formatter_set_max_fraction,
    max_fraction,
    |state: &Formatter| resolve_settings(state).max_fraction
);
integer_property!(
    formatter_group_size,
    formatter_set_group_size,
    group_size,
    |state: &Formatter| resolve_settings(state).group_size
);
integer_property!(
    formatter_rounding,
    formatter_set_rounding,
    rounding,
    |state: &Formatter| resolve_settings(state).rounding as usize
);
text_property!(
    formatter_currency_code,
    formatter_set_currency_code,
    currency_code,
    |state: &Formatter| resolve_settings(state).currency_code
);
extern "C" fn formatter_currency_symbol(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    if let Some(text) = &state.currency_symbol {
        return string::make(text);
    }
    if state.style == STYLE_CURRENCY_PLURAL {
        return 0;
    }
    string::make(&resolve_settings(state).currency_symbol)
}

extern "C" fn formatter_set_currency_symbol(this: Id, _: Sel, value: Id) {
    formatter(this).currency_symbol = if value == 0 { None } else { Some(string::get(value)) };
}
text_property!(
    formatter_decimal,
    formatter_set_decimal,
    decimal,
    |state: &Formatter| locale_info(&locale_identifier(state.locale)).decimal
);
text_property!(
    formatter_currency_decimal,
    formatter_set_currency_decimal,
    currency_decimal,
    |state: &Formatter| locale_info(&locale_identifier(state.locale)).currency_decimal
);
text_property!(formatter_group, formatter_set_group, group, |state: &Formatter| {
    locale_info(&locale_identifier(state.locale)).group
});
text_property!(
    formatter_currency_group,
    formatter_set_currency_group,
    currency_group,
    |state: &Formatter| locale_info(&locale_identifier(state.locale)).currency_group
);
text_property!(
    formatter_percent,
    formatter_set_percent,
    percent,
    |state: &Formatter| { resolve_settings(state).percent }
);
text_property!(formatter_minus, formatter_set_minus, minus, |state: &Formatter| {
    resolve_settings(state).minus
});

extern "C" fn formatter_positive_format(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    if let Some(text) = &state.positive_format {
        return string::make(text);
    }
    match default_format_pair(state) {
        Some((positive, _)) => string::make(&positive),
        None => 0,
    }
}

extern "C" fn formatter_set_positive_format(this: Id, _: Sel, value: Id) {
    formatter(this).positive_format = if value == 0 { None } else { Some(string::get(value)) };
}

extern "C" fn formatter_negative_format(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    if let Some(text) = &state.negative_format {
        return string::make(text);
    }
    match default_format_pair(state) {
        Some((_, negative)) => string::make(&negative),
        None => 0,
    }
}

extern "C" fn formatter_set_negative_format(this: Id, _: Sel, value: Id) {
    formatter(this).negative_format = if value == 0 { None } else { Some(string::get(value)) };
}

text_property!(
    formatter_positive_prefix,
    formatter_set_positive_prefix,
    positive_prefix,
    |state: &Formatter| default_affixes(&resolve_settings(state), false).0
);
text_property!(
    formatter_positive_suffix,
    formatter_set_positive_suffix,
    positive_suffix,
    |state: &Formatter| default_affixes(&resolve_settings(state), false).1
);
text_property!(
    formatter_negative_prefix,
    formatter_set_negative_prefix,
    negative_prefix,
    |state: &Formatter| default_affixes(&resolve_settings(state), true).0
);
text_property!(
    formatter_negative_suffix,
    formatter_set_negative_suffix,
    negative_suffix,
    |state: &Formatter| default_affixes(&resolve_settings(state), true).1
);

extern "C" fn formatter_zero_symbol(this: Id, _: Sel) -> Id {
    match &formatter(this).zero_symbol {
        Some(text) => string::make(text),
        None => 0,
    }
}

extern "C" fn formatter_set_zero_symbol(this: Id, _: Sel, value: Id) {
    formatter(this).zero_symbol = if value == 0 { None } else { Some(string::get(value)) };
}

text_property!(
    formatter_nil_symbol,
    formatter_set_nil_symbol,
    nil_symbol,
    |_: &Formatter| String::new()
);

extern "C" fn formatter_style(this: Id, _: Sel) -> usize {
    formatter(this).style as usize
}

extern "C" fn formatter_set_style(this: Id, _: Sel, style: usize) {
    let state = formatter(this);
    state.style = style as i64;
    // A new style brings its own digits, as on iOS.
    state.min_fraction = None;
    state.max_fraction = None;
    state.grouping = None;
    if !matches!(state.style, 0..=6 | 8..=10) {
        crate::log!("NSNumberFormatter style {style}: not known; numbers shown plain");
        state.style = STYLE_NONE;
    }
}

extern "C" fn formatter_behavior(this: Id, _: Sel) -> usize {
    formatter(this).behavior as usize
}

extern "C" fn formatter_set_behavior(this: Id, _: Sel, value: usize) {
    formatter(this).behavior = value as i64;
}

extern "C" fn formatter_locale(this: Id, _: Sel) -> Id {
    match formatter(this).locale {
        0 => runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]),
        locale => locale,
    }
}

extern "C" fn formatter_set_locale(this: Id, _: Sel, locale: Id) {
    formatter(this).locale = locale;
}

extern "C" fn formatter_grouping(this: Id, _: Sel) -> bool {
    let state = formatter(this);
    state.grouping.unwrap_or_else(|| resolve_settings(state).grouping)
}

extern "C" fn formatter_set_grouping(this: Id, _: Sel, value: u8) {
    formatter(this).grouping = Some(value != 0);
}

extern "C" fn formatter_lenient(this: Id, _: Sel) -> bool {
    formatter(this).lenient
}

extern "C" fn formatter_set_lenient(this: Id, _: Sel, value: u8) {
    formatter(this).lenient = value != 0;
}

extern "C" fn formatter_allows_floats(this: Id, _: Sel) -> bool {
    formatter(this).allows_floats.unwrap_or(true)
}

extern "C" fn formatter_set_allows_floats(this: Id, _: Sel, value: u8) {
    formatter(this).allows_floats = Some(value != 0);
}

extern "C" fn formatter_generates_decimals(this: Id, _: Sel) -> bool {
    formatter(this).generates_decimals
}

extern "C" fn formatter_set_generates_decimals(this: Id, _: Sel, value: u8) {
    formatter(this).generates_decimals = value != 0;
}

extern "C" fn formatter_multiplier(this: Id, _: Sel) -> Id {
    match formatter(this).multiplier {
        Some(value) => collections::number_float(value),
        None => 0,
    }
}

extern "C" fn formatter_set_multiplier(this: Id, _: Sel, value: Id) {
    formatter(this).multiplier = if value == 0 {
        None
    } else {
        Some(number_value(value).float())
    };
}

extern "C" fn formatter_localized_string(class: Class, _: Sel, number: Id, style: usize) -> Id {
    let object = runtime::alloc_instance(class);
    formatter_set_style(object, 0, style);
    formatter_string_from_number(object, 0, number)
}

extern "C" fn formatter_set_default_behavior(_: Class, _: Sel, behavior: usize) {
    super::formatter_extras::set_default_behavior(behavior);
}
