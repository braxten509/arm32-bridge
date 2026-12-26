//! Pure number formatting, ICU-style decimal rounding, grouping, spelling out, and ordinals.
//!
//! Used by `super::formatter`, `super::parsing`, and unit tests. Uses `super::locale`.
//!
//! Main parts, in order: `NSNumberFormatterStyle` and rounding constants, `Settings` and `Amount`
//! types, public `format_number` and `format_amount`, and private decimal-rounding, grouping,
//! spell-out, and affix helpers.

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
/// The true minus sign, which only ordinals use.
const MINUS_SIGN: &str = "\u{2212}";

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// Combined formatter configuration and locale rules used by formatting and parsing.
#[derive(Clone, Debug)]
pub struct Settings {
    pub style: i64,
    pub min_integer: usize,
    pub max_integer: usize,
    pub min_fraction: usize,
    pub max_fraction: usize,
    pub grouping: bool,
    pub group_size: usize,
    /// Digits in each group after the first one from the right.
    pub second_group: usize,
    pub decimal: String,
    pub group: String,
    pub currency_symbol: String,
    pub currency_code: String,
    pub symbol_after: bool,
    pub symbol_space: bool,
    pub percent_space: bool,
    pub percent: String,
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
        Settings {
            style,
            min_integer: 1,
            max_integer: DEFAULT_MAX_INTEGER_DIGITS,
            min_fraction,
            max_fraction,
            grouping,
            group_size: DEFAULT_GROUP_SIZE,
            second_group: info.second_group,
            decimal: info.decimal.clone(),
            group: info.group.clone(),
            currency_symbol: symbol.to_string(),
            currency_code: currency_code.to_string(),
            symbol_after: info.symbol_after,
            symbol_space: info.symbol_space,
            percent_space: info.percent_space,
            percent: "%".into(),
            minus: "-".into(),
            plus: "+".into(),
            rounding: ROUNDING_HALF_EVEN,
            multiplier: None,
            positive_prefix: None,
            positive_suffix: None,
            negative_prefix: None,
            negative_suffix: None,
            zero_symbol: None,
            not_a_number: "NaN".into(),
            infinity: "∞".into(),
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
            let whole = value.abs().trunc();
            let mut text = match amount {
                Amount::Integer(integer) => spell_integer(u64::try_from(integer.unsigned_abs()).unwrap_or(u64::MAX)),
                Amount::Float(_) => spell_integer(whole as u64),
            };
            let fraction = rounded_text(value.abs() - whole, 6, ROUNDING_HALF_EVEN);
            let digits = fraction
                .split_once('.')
                .map(|(_, fraction_part)| fraction_part.trim_end_matches('0'))
                .unwrap_or("");
            if !digits.is_empty() {
                text.push_str(" point");
                for digit in digits.chars() {
                    text.push(' ');
                    text.push_str(ONES[digit.to_digit(10).unwrap_or(0) as usize]);
                }
            }
            return if value < 0.0 { format!("minus {text}") } else { text };
        }
        STYLE_ORDINAL => {
            let number = match amount {
                Amount::Integer(integer) => integer,
                Amount::Float(float_value) => float_value.round() as i128,
            };
            let digits = group_digits(
                &number.unsigned_abs().to_string(),
                ",",
                DEFAULT_GROUP_SIZE,
                DEFAULT_GROUP_SIZE,
            );
            let sign = if number < 0 { MINUS_SIGN } else { "" };
            return format!("{sign}{digits}{}", ordinal_suffix((number % 100) as i64));
        }
        STYLE_SCIENTIFIC => {
            let written = format!("{:.*e}", SCIENTIFIC_FRACTION_DIGITS, value.abs());
            let (mantissa, exponent) = written.split_once('e').unwrap_or((&written, "0"));
            let (mut body, _) = number_body(Amount::Float(mantissa.parse().unwrap_or(0.0)), settings);
            let mut exponent: i32 = exponent.parse().unwrap_or(0);
            if body.starts_with("10") {
                // Rounding reached the next power of ten.
                body = number_body(Amount::Integer(1), settings).0;
                exponent += 1;
            }
            let sign = if amount.negative() { settings.minus.as_str() } else { "" };
            return format!("{sign}{body}E{exponent}");
        }
        _ => {}
    }
    let (body, is_zero) = number_body(amount, settings);
    if is_zero {
        if let Some(zero) = &settings.zero_symbol {
            return zero.clone();
        }
    }
    let negative = amount.negative();
    let space = if settings.symbol_space { "\u{a0}" } else { "" };
    let decorated = match settings.style {
        STYLE_CURRENCY | STYLE_CURRENCY_ACCOUNTING => {
            if settings.symbol_after {
                format!("{body}{space}{}", settings.currency_symbol)
            } else {
                format!("{}{space}{body}", settings.currency_symbol)
            }
        }
        STYLE_CURRENCY_ISO => {
            if settings.symbol_after {
                format!("{body}\u{a0}{}", settings.currency_code)
            } else {
                format!("{}\u{a0}{body}", settings.currency_code)
            }
        }
        STYLE_CURRENCY_PLURAL => format!("{body} {}", settings.currency_code),
        STYLE_PERCENT => {
            let space = if settings.percent_space { "\u{a0}" } else { "" };
            format!("{body}{space}{}", settings.percent)
        }
        _ => body,
    };
    if negative {
        if settings.negative_prefix.is_some() || settings.negative_suffix.is_some() {
            let (prefix, suffix) = (
                settings.negative_prefix.clone().unwrap_or_default(),
                settings.negative_suffix.clone().unwrap_or_default(),
            );
            return format!("{prefix}{}{suffix}", strip_affixes(&decorated, settings));
        }
        if settings.style == STYLE_CURRENCY_ACCOUNTING {
            return format!("({decorated})");
        }
        return format!("{}{decorated}", settings.minus);
    }
    if settings.positive_prefix.is_some() || settings.positive_suffix.is_some() {
        let (prefix, suffix) = (
            settings.positive_prefix.clone().unwrap_or_default(),
            settings.positive_suffix.clone().unwrap_or_default(),
        );
        return format!("{prefix}{}{suffix}", strip_affixes(&decorated, settings));
    }
    decorated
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

/// Puts `separator` before the last `size` digits, then before every `second` digits to their left.
pub(crate) fn group_digits(digits: &str, separator: &str, size: usize, second: usize) -> String {
    if size == 0 || digits.len() <= size {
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
        group_digits(&integer, &settings.group, settings.group_size, settings.second_group)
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

fn spell_integer(number: u64) -> String {
    if number < 20 {
        return ONES[number as usize].into();
    }
    if number < 100 {
        let tens = TENS[(number / 10) as usize];
        return if number.is_multiple_of(10) {
            tens.into()
        } else {
            format!("{tens}-{}", ONES[(number % 10) as usize])
        };
    }
    if number < 1000 {
        let rest = if number.is_multiple_of(100) {
            String::new()
        } else {
            format!(" {}", spell_integer(number % 100))
        };
        return format!("{} hundred{rest}", ONES[(number / 100) as usize]);
    }
    for (size, name) in [
        (1_000_000_000_000_000u64, "quadrillion"),
        (1_000_000_000_000, "trillion"),
        (1_000_000_000, "billion"),
        (1_000_000, "million"),
        (1000, "thousand"),
    ] {
        if number >= size {
            let rest = if number.is_multiple_of(size) {
                String::new()
            } else {
                format!(" {}", spell_integer(number % size))
            };
            return format!("{} {name}{rest}", spell_integer(number / size));
        }
    }
    unreachable!()
}

fn ordinal_suffix(number: i64) -> &'static str {
    match (number.abs() % 10, number.abs() % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

/// Strips default currency or percent affixes so custom prefixes/suffixes wrap the raw digits.
fn strip_affixes(decorated: &str, settings: &Settings) -> String {
    let mut text = decorated.to_string();
    for affix in [
        settings.currency_symbol.as_str(),
        settings.currency_code.as_str(),
        settings.percent.as_str(),
    ] {
        if !affix.is_empty() && settings.style != STYLE_DECIMAL && settings.style != STYLE_NONE {
            text = text.replace(affix, "");
        }
    }
    text.trim_matches(|character: char| character == '\u{a0}' || character == ' ')
        .to_string()
}
