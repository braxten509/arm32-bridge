//! Pure number formatting, ICU-style decimal rounding, grouping, spelling out, and ordinals.
//!
//! Used by `super::formatter`, `super::parsing`, and unit tests. Uses `super::locale`.
//!
//! Main parts, in order: `NSNumberFormatterStyle` and rounding constants, `Settings` and `Amount`
//! types, public `format_number` and `format_amount`, and private decimal-rounding, grouping,
//! spell-out, and affix helpers.

use super::super::language_data;
use super::locale::{currency_digits, LocaleInfo};

pub const STYLE_NONE: i64 = 0;
pub const STYLE_DECIMAL: i64 = 1;
pub const STYLE_CURRENCY: i64 = 2;
pub const STYLE_PERCENT: i64 = 3;
pub const STYLE_SCIENTIFIC: i64 = 4;
pub const STYLE_SPELL_OUT: i64 = 5;
pub const STYLE_ORDINAL: i64 = 6;
pub const STYLE_CURRENCY_ISO: i64 = 8;
pub const STYLE_CURRENCY_PLURAL: i64 = 9;
pub const STYLE_CURRENCY_ACCOUNTING: i64 = 10;

const DEFAULT_MAX_INTEGER_DIGITS: usize = 42;
const DEFAULT_GROUP_SIZE: usize = 3;
/// Fraction digits a double has beyond its first digit; scientific style shows all of them.
const SCIENTIFIC_FRACTION_DIGITS: usize = 14;
const ROUNDING_CEILING: i64 = 0;
const ROUNDING_FLOOR: i64 = 1;
const ROUNDING_DOWN: i64 = 2;
const ROUNDING_UP: i64 = 3;
const ROUNDING_HALF_EVEN: i64 = 4;
const ROUNDING_HALF_DOWN: i64 = 5;
const MAX_EXACT_MULTIPLIER: f64 = 1e18;

/// Combined formatter configuration and locale rules used by formatting and parsing.
#[derive(Clone, Debug)]
pub struct Settings {
    pub style: i64,
    pub locale_id: String,
    pub language: String,
    pub min_integer: usize,
    pub max_integer: usize,
    pub min_fraction: usize,
    pub max_fraction: usize,
    pub grouping: bool,
    pub group_size: usize,
    /// Digits in each group after the first one from the right.
    pub second_group: usize,
    pub minimum_grouping_digits: usize,
    pub digits: [char; 10],
    pub decimal: String,
    pub group: String,
    pub currency_symbol: String,
    pub currency_code: String,
    pub symbol_after: bool,
    pub symbol_space: bool,
    pub percent_space: bool,
    pub percent: String,
    pub per_mille: String,
    pub exponential: String,
    pub minus: String,
    pub plus: String,
    /// `NSNumberFormatterRoundingMode`: ceiling, floor, down, up, half even, half down, half up.
    pub rounding: i64,
    pub multiplier: Option<f64>,
    pub positive_prefix: Option<String>,
    pub positive_suffix: Option<String>,
    pub negative_prefix: Option<String>,
    pub negative_suffix: Option<String>,
    pub zero_symbol: Option<String>,
    pub not_a_number: String,
    pub infinity: String,
    pub decimal_pattern: String,
    pub percent_pattern: String,
    pub scientific_pattern: String,
    pub currency_pattern: String,
    pub accounting_pattern: String,
    pub spacing_before: String,
    pub spacing_after: String,
}

impl Settings {
    /// Builds default formatter settings for `style` using `info`'s separators and currency sign.
    pub fn for_style(style: i64, info: &LocaleInfo, currency_code: &str, symbol: &str) -> Settings {
        let digits = currency_digits(currency_code);
        let currency_like = matches!(
            style,
            STYLE_CURRENCY | STYLE_CURRENCY_ISO | STYLE_CURRENCY_PLURAL | STYLE_CURRENCY_ACCOUNTING
        );
        let (min_fraction, max_fraction, grouping) = match style {
            STYLE_DECIMAL => (0, 3, true),
            STYLE_PERCENT => (0, 0, true),
            STYLE_SCIENTIFIC => (0, SCIENTIFIC_FRACTION_DIGITS, false),
            _ if currency_like => (digits, digits, true),
            _ => (0, 0, false),
        };
        let pattern_source = match style {
            STYLE_CURRENCY | STYLE_CURRENCY_ISO => &info.currency_pattern,
            STYLE_CURRENCY_ACCOUNTING => &info.accounting_pattern,
            STYLE_PERCENT => &info.percent_pattern,
            _ => &info.decimal_pattern,
        };
        let parsed = language_data::numbers::parse_number_pattern(pattern_source);
        let group_size = if parsed.primary_group > 0 {
            parsed.primary_group
        } else {
            DEFAULT_GROUP_SIZE
        };
        let second_group = if parsed.secondary_group > 0 {
            parsed.secondary_group
        } else {
            info.second_group
        };
        let decimal = if currency_like {
            info.currency_decimal.clone()
        } else {
            info.decimal.clone()
        };
        let group = if currency_like {
            info.currency_group.clone()
        } else {
            info.group.clone()
        };
        Settings {
            style,
            locale_id: info.identifier.clone(),
            language: info.language.clone(),
            min_integer: 1,
            max_integer: DEFAULT_MAX_INTEGER_DIGITS,
            min_fraction,
            max_fraction,
            grouping,
            group_size,
            second_group,
            minimum_grouping_digits: info.minimum_grouping_digits.max(1),
            digits: info.digits,
            decimal,
            group,
            currency_symbol: symbol.to_string(),
            currency_code: currency_code.to_string(),
            symbol_after: info.symbol_after,
            symbol_space: info.symbol_space,
            percent_space: info.percent_space,
            percent: info.percent_sign.clone(),
            per_mille: info.per_mille.clone(),
            exponential: info.exponential.clone(),
            minus: info.minus_sign.clone(),
            plus: info.plus_sign.clone(),
            rounding: ROUNDING_HALF_EVEN,
            multiplier: None,
            positive_prefix: None,
            positive_suffix: None,
            negative_prefix: None,
            negative_suffix: None,
            zero_symbol: None,
            not_a_number: info.not_a_number.clone(),
            infinity: info.infinity.clone(),
            decimal_pattern: info.decimal_pattern.clone(),
            percent_pattern: info.percent_pattern.clone(),
            scientific_pattern: info.scientific_pattern.clone(),
            currency_pattern: info.currency_pattern.clone(),
            accounting_pattern: info.accounting_pattern.clone(),
            spacing_before: info.spacing_before.clone(),
            spacing_after: info.spacing_after.clone(),
        }
    }
}

/// Number value kept as an exact integer when whole so values above `2^53` do not lose precision.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Amount {
    Integer(i128),
    Float(f64),
}

impl Amount {
    pub(super) fn float(self) -> f64 {
        match self {
            Amount::Integer(whole) => whole as f64,
            Amount::Float(float_value) => float_value,
        }
    }

    fn negative(self) -> bool {
        match self {
            Amount::Integer(whole) => whole < 0,
            Amount::Float(float_value) => float_value.is_sign_negative(),
        }
    }

    /// Multiplies by `multiplier`, staying an exact integer whenever both operands are whole.
    fn times(self, multiplier: f64) -> Amount {
        match self {
            Amount::Integer(whole) if multiplier.fract() == 0.0 && multiplier.abs() < MAX_EXACT_MULTIPLIER => whole
                .checked_mul(multiplier as i128)
                .map(Amount::Integer)
                .unwrap_or(Amount::Float(whole as f64 * multiplier)),
            other => Amount::Float(other.float() * multiplier),
        }
    }
}

/// Formats floating-point `value` according to `settings`.
pub fn format_number(value: f64, settings: &Settings) -> String {
    format_amount(Amount::Float(value), settings)
}

/// Formats exact integer or floating-point `amount` according to `settings`.
pub fn format_amount(amount: Amount, settings: &Settings) -> String {
    if amount.float().is_nan() {
        return match settings.style {
            STYLE_SPELL_OUT => "not a number".into(),
            _ => settings.not_a_number.clone(),
        };
    }
    let amount = amount.times(
        settings
            .multiplier
            .unwrap_or(if settings.style == STYLE_PERCENT { 100.0 } else { 1.0 }),
    );
    let value = amount.float();
    if value.is_infinite() {
        return if value < 0.0 {
            format!("{}{}", settings.minus, settings.infinity)
        } else {
            format!("{}{}", settings.plus, settings.infinity)
        };
    }
    match settings.style {
        STYLE_SPELL_OUT => {
            let exact = match amount {
                Amount::Integer(integer) => Some(integer),
                Amount::Float(_) => None,
            };
            if let Some(spelled) = language_data::rbnf::format_spellout(&settings.locale_id, value, exact) {
                return spelled;
            }
            return amount_text(amount, 0, settings.rounding);
        }
        STYLE_ORDINAL => {
            let exact = match amount {
                Amount::Integer(integer) => Some(integer),
                Amount::Float(_) => None,
            };
            if let Some(ordinal) = language_data::rbnf::format_ordinal_rbnf(&settings.locale_id, value, exact) {
                return ordinal;
            }
            let number = match amount {
                Amount::Integer(integer) => integer,
                Amount::Float(float_value) => float_value.round() as i128,
            };
            let grouped = group_digits_min(
                &number.unsigned_abs().to_string(),
                &settings.group,
                settings.group_size,
                settings.second_group,
                settings.minimum_grouping_digits,
            );
            let localized_digits = language_data::numbers::to_locale_digits(&grouped, &settings.digits);
            return if number < 0 {
                format!("{}{localized_digits}", settings.minus)
            } else {
                localized_digits
            };
        }
        STYLE_SCIENTIFIC => {
            let parsed = language_data::numbers::parse_number_pattern(&settings.scientific_pattern);
            let (raw_prefix, raw_suffix) = if amount.negative() {
                (parsed.negative_prefix, parsed.negative_suffix)
            } else {
                (parsed.positive_prefix, parsed.positive_suffix)
            };
            let prefix = raw_prefix.replace('-', &settings.minus).replace('+', &settings.plus);
            let suffix = raw_suffix.replace('-', &settings.minus).replace('+', &settings.plus);
            if !parsed.has_exponent {
                let mut plain = settings.clone();
                plain.max_fraction = 0;
                plain.min_fraction = 0;
                plain.grouping = false;
                let (body, _) = number_body(amount, &plain);
                let localized = language_data::numbers::to_locale_digits(&body, &settings.digits);
                return format!("{prefix}{localized}{suffix}");
            }
            let written = format!("{:.*e}", SCIENTIFIC_FRACTION_DIGITS, value.abs());
            let (mantissa, exponent) = written.split_once('e').unwrap_or((&written, "0"));
            let (mut body, _) = number_body(Amount::Float(mantissa.parse().unwrap_or(0.0)), settings);
            let mut exponent: i32 = exponent.parse().unwrap_or(0);
            if body.starts_with("10") {
                // Rounding reached the next power of ten.
                body = number_body(Amount::Integer(1), settings).0;
                exponent += 1;
            }
            let exponent_text = if exponent < 0 {
                format!(
                    "{}{}",
                    settings.minus,
                    language_data::numbers::to_locale_digits(&(-exponent).to_string(), &settings.digits)
                )
            } else {
                language_data::numbers::to_locale_digits(&exponent.to_string(), &settings.digits)
            };
            let localized_body = language_data::numbers::to_locale_digits(&body, &settings.digits);
            return format!(
                "{prefix}{localized_body}{}{exponent_text}{suffix}",
                settings.exponential
            );
        }
        _ => {}
    }
    let (body, is_zero) = number_body(amount, settings);
    if is_zero {
        if let Some(zero) = &settings.zero_symbol {
            return zero.clone();
        }
    }
    let localized_body = language_data::numbers::to_locale_digits(&body, &settings.digits);
    let negative = amount.negative();
    if negative && (settings.negative_prefix.is_some() || settings.negative_suffix.is_some()) {
        let prefix = settings.negative_prefix.clone().unwrap_or_default();
        let suffix = settings.negative_suffix.clone().unwrap_or_default();
        return format!("{prefix}{localized_body}{suffix}");
    }
    if !negative && (settings.positive_prefix.is_some() || settings.positive_suffix.is_some()) {
        let prefix = settings.positive_prefix.clone().unwrap_or_default();
        let suffix = settings.positive_suffix.clone().unwrap_or_default();
        return format!("{prefix}{localized_body}{suffix}");
    }
    if settings.style == STYLE_CURRENCY_PLURAL {
        return format_plural_currency(value, negative, &localized_body, settings);
    }
    let (prefix, suffix) = default_affixes(settings, negative);
    format!("{prefix}{localized_body}{suffix}")
}

/// Optional integer digits in the pattern of a formatter without a style.
const MAX_INTEGER_PLACES: usize = 41;

/// Returns the locale's `(positive_format, negative_format)` pattern pair, or `None` for RBNF/plural.
pub(super) fn default_format_pair_for(
    style: i64,
    info: &LocaleInfo,
    explicit_currency: Option<&str>,
) -> Option<(String, String)> {
    let currency_code = explicit_currency.unwrap_or(info.currency_code.as_str());
    let places = currency_digits(currency_code);
    let adjust = |pattern: &str| -> String {
        if places == 2 || !pattern.contains(".00") {
            return pattern.to_string();
        }
        let replacement = if places == 0 {
            String::new()
        } else {
            format!(".{}", "0".repeat(places))
        };
        pattern.replace(".00", &replacement)
    };
    let raw = match style {
        STYLE_NONE => {
            let pattern = format!("{}0", "#".repeat(MAX_INTEGER_PLACES));
            return Some((pattern.clone(), pattern));
        }
        STYLE_DECIMAL => info.decimal_pattern.clone(),
        STYLE_CURRENCY => adjust(&info.currency_pattern),
        STYLE_CURRENCY_ISO => adjust(&info.currency_pattern.replace('¤', "¤¤")),
        STYLE_CURRENCY_ACCOUNTING => adjust(&info.accounting_pattern),
        STYLE_PERCENT => info.percent_pattern.clone(),
        STYLE_SCIENTIFIC => info.scientific_pattern.clone(),
        STYLE_SPELL_OUT | STYLE_ORDINAL | STYLE_CURRENCY_PLURAL => return None,
        _ => info.decimal_pattern.clone(),
    };
    let (positive, negative) = super::parsing::split_unquoted(&raw, ';');
    let negative = negative.unwrap_or_else(|| positive.clone());
    Some((positive, negative))
}

/// Computes the default localized `(prefix, suffix)` for `settings` and sign.
pub(super) fn default_affixes(settings: &Settings, negative: bool) -> (String, String) {
    let raw_pattern = match settings.style {
        STYLE_NONE => {
            return (
                if negative {
                    settings.minus.clone()
                } else {
                    String::new()
                },
                String::new(),
            )
        }
        STYLE_DECIMAL => &settings.decimal_pattern,
        STYLE_PERCENT => &settings.percent_pattern,
        STYLE_CURRENCY | STYLE_CURRENCY_ISO => &settings.currency_pattern,
        STYLE_CURRENCY_ACCOUNTING => &settings.accounting_pattern,
        _ => &settings.decimal_pattern,
    };
    let parsed = language_data::numbers::parse_number_pattern(raw_pattern);
    let (mut raw_prefix, mut raw_suffix) = if negative {
        (parsed.negative_prefix, parsed.negative_suffix)
    } else {
        (parsed.positive_prefix, parsed.positive_suffix)
    };
    let display_currency = if settings.style == STYLE_CURRENCY_ISO {
        settings.currency_code.as_str()
    } else {
        settings.currency_symbol.as_str()
    };
    if matches!(
        settings.style,
        STYLE_CURRENCY | STYLE_CURRENCY_ISO | STYLE_CURRENCY_ACCOUNTING
    ) {
        let allow_spacing =
            settings.language != "ms" && !(settings.language == "id" && display_currency != settings.currency_code);
        let triggers = |letter: Option<char>| letter.is_some_and(language_data::numbers::triggers_currency_spacing);
        if allow_spacing && raw_prefix.ends_with('¤') && triggers(display_currency.chars().last()) {
            raw_prefix.push_str(&settings.spacing_before);
        }
        if allow_spacing && raw_suffix.starts_with('¤') && triggers(display_currency.chars().next()) {
            raw_suffix.insert_str(0, &settings.spacing_after);
        }
    }
    let replace_tokens = |text: String| -> String {
        text.replace('¤', display_currency)
            .replace('-', &settings.minus)
            .replace('+', &settings.plus)
            .replace('%', &settings.percent)
            .replace('‰', &settings.per_mille)
    };
    (replace_tokens(raw_prefix), replace_tokens(raw_suffix))
}

fn format_plural_currency(value: f64, negative: bool, localized_body: &str, settings: &Settings) -> String {
    let visible_fraction = localized_body
        .split_once(&settings.decimal)
        .map_or(0, |(_, fraction)| fraction.chars().count());
    let category = language_data::numbers::plural_category_for(&settings.locale_id, value, visible_fraction);
    let info = language_data::numbers::currency_info_for(&settings.locale_id, &settings.currency_code);
    let name = info
        .plural_names
        .get(&category)
        .or_else(|| info.plural_names.get(&5))
        .unwrap_or(&info.display_name);
    let data = language_data::numbers::number_locale_data(&settings.locale_id);
    let unit_pattern = data
        .currency_unit_patterns
        .get(&category)
        .or_else(|| data.currency_unit_patterns.get(&5))
        .map(String::as_str)
        .unwrap_or("{0} {1}");
    let effective_pattern =
        if matches!(unit_pattern, "{0}{1}" | "{0} {1}") && matches!(settings.language.as_str(), "ja" | "zh") {
            "{0}\u{00A0}{1}"
        } else {
            unit_pattern
        };
    if negative && effective_pattern.starts_with("{1}") {
        format!(
            "{}{}",
            settings.minus,
            effective_pattern.replace("{0}", localized_body).replace("{1}", name)
        )
    } else {
        let signed_body = if negative {
            format!("{}{localized_body}", settings.minus)
        } else {
            localized_body.to_string()
        };
        effective_pattern.replace("{0}", &signed_body).replace("{1}", name)
    }
}

/// Rounds `|value|` to `places` decimal places using its 15-significant-digit decimal form.
///
/// Working from the 15-digit decimal form matches ICU on iOS (for example, `2.675` rounds
/// half-even to `2.68` despite its binary representation being slightly below `2.675`).
pub(super) fn rounded_text(value: f64, places: usize, mode: i64) -> String {
    let scientific = format!("{:.14e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    // The digits at or above the last fraction place kept; the rest drop.
    let kept_length = exponent + 1 + places as i64;
    let (mut kept, dropped): (Vec<u8>, &[u8]) = match usize::try_from(kept_length) {
        Ok(length) if length >= digits.len() => {
            let mut all = digits.clone();
            all.resize(length, 0);
            (all, &[])
        }
        Ok(length) => (digits[..length].to_vec(), &digits[length..]),
        // Everything drops, below a tenth of the last place.
        Err(_) => (Vec::new(), &[]),
    };
    let below_tenth = kept_length < 0 && digits.iter().any(|&digit| digit != 0);
    let any_dropped = below_tenth || dropped.iter().any(|&digit| digit != 0);
    let first = dropped.first().copied().unwrap_or(0);
    let past_half = first > 5 || (first == 5 && dropped[1..].iter().any(|&digit| digit != 0));
    let half = first == 5 && !past_half;
    let odd = kept.last().is_some_and(|digit| digit % 2 == 1);
    let round_up = match mode {
        ROUNDING_CEILING | ROUNDING_UP => any_dropped,
        ROUNDING_FLOOR | ROUNDING_DOWN => false,
        ROUNDING_HALF_EVEN => past_half || (half && odd),
        ROUNDING_HALF_DOWN => past_half,
        _ => past_half || half,
    };
    if round_up {
        let mut carry = true;
        for digit in kept.iter_mut().rev() {
            *digit += 1;
            carry = *digit == 10;
            if !carry {
                break;
            }
            *digit = 0;
        }
        if carry {
            kept.insert(0, 1);
        }
    }
    let mut text: String = kept.iter().map(|digit| (b'0' + digit) as char).collect();
    while text.len() < places + 1 {
        text.insert(0, '0');
    }
    let whole = text.len() - places;
    let whole_part = text[..whole].trim_start_matches('0');
    let whole_part = if whole_part.is_empty() { "0" } else { whole_part };
    if places == 0 {
        whole_part.to_string()
    } else {
        format!("{whole_part}.{}", &text[whole..])
    }
}

/// Formats `|amount|` rounded to `places` fractional digits as plain ASCII decimal text.
fn amount_text(amount: Amount, places: usize, mode: i64) -> String {
    match amount {
        Amount::Integer(whole) if places == 0 => whole.unsigned_abs().to_string(),
        Amount::Integer(whole) => format!("{}.{}", whole.unsigned_abs(), "0".repeat(places)),
        Amount::Float(float_value) => rounded_text(float_value, places, mode),
    }
}

/// Groups `digits` only when at least `size + minimum_grouping` digits are present.
pub(crate) fn group_digits_min(
    digits: &str,
    separator: &str,
    size: usize,
    second: usize,
    minimum_grouping: usize,
) -> String {
    let threshold = size.saturating_add(minimum_grouping.max(1));
    if size == 0 || digits.len() < threshold {
        return digits.to_string();
    }
    // A size the game chose itself applies to every group.
    let second = if size == DEFAULT_GROUP_SIZE {
        second.max(1)
    } else {
        size
    };
    let (left, last) = digits.split_at(digits.len() - size);
    let mut output = String::new();
    for (index, character) in left.chars().enumerate() {
        if index > 0 && (left.len() - index).is_multiple_of(second) {
            output.push_str(separator);
        }
        output.push(character);
    }
    format!("{output}{separator}{last}")
}

/// Formats the unsigned digit body (integer + grouped separators + fraction) of `value`.
fn number_body(value: Amount, settings: &Settings) -> (String, bool) {
    // Ceiling rounds negative numbers toward zero and floor away from it.
    let mode = match (settings.rounding, value.negative()) {
        (ROUNDING_CEILING, true) => ROUNDING_DOWN,
        (ROUNDING_FLOOR, true) => ROUNDING_UP,
        (mode, _) => mode,
    };
    let text = amount_text(value, settings.max_fraction, mode);
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut fraction = fraction.to_string();
    while fraction.len() > settings.min_fraction && fraction.ends_with('0') {
        fraction.pop();
    }
    let mut integer = integer.trim_start_matches('0').to_string();
    if integer.len() > settings.max_integer {
        integer = integer[integer.len() - settings.max_integer..].to_string();
    }
    while integer.len() < settings.min_integer {
        integer.insert(0, '0');
    }
    let is_zero =
        integer.chars().all(|character| character == '0') && fraction.chars().all(|character| character == '0');
    let integer = if settings.grouping {
        group_digits_min(
            &integer,
            &settings.group,
            settings.group_size,
            settings.second_group,
            settings.minimum_grouping_digits,
        )
    } else {
        integer
    };
    let body = if fraction.is_empty() {
        integer
    } else {
        format!("{integer}{}{fraction}", settings.decimal)
    };
    (body, is_zero)
}
