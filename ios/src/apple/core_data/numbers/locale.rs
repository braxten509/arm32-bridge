//! Locale number conventions: decimal/group separators, digits, patterns, and currencies.
//!
//! Used by `super::formatter`, `super::formatting`, `core_data::scanner`,
//! `core_data::string::formatting`, and `loader::varargs`. Uses sibling `language_data` and
//! `string`, plus `apple_objects::runtime`.
//!
//! Main parts, in order: `LocaleInfo` struct, public currency and locale lookups
//! (`currency_symbol`, `currency_digits`, `locale_info`), and private identifier helpers.

use super::super::{language_data, string};
use crate::apple_objects::runtime::{self, Id};

const USUAL_GROUP: usize = 3;

/// How numbers and currencies are punctuated in one locale.
#[derive(Clone, Debug, PartialEq)]
pub struct LocaleInfo {
    pub identifier: String,
    pub language: String,
    pub decimal: String,
    pub group: String,
    pub currency_decimal: String,
    pub currency_group: String,
    pub currency_code: String,
    /// `"1,99 €"` rather than `"€1.99"`.
    pub symbol_after: bool,
    /// A space between the sign and the number (`"€ 1,99"`, `"1,99 €"`).
    pub symbol_space: bool,
    /// A space before the percent sign.
    pub percent_space: bool,
    /// Digits in each group after the first one from the right.
    pub second_group: usize,
    pub minimum_grouping_digits: usize,
    pub digits: [char; 10],
    pub minus_sign: String,
    pub plus_sign: String,
    pub percent_sign: String,
    pub per_mille: String,
    pub exponential: String,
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

/// Returns the currency sign `info`'s locale uses for `code` in `country_code`.
pub fn currency_symbol(info: &LocaleInfo, code: &str, _country_code: &str) -> String {
    language_data::numbers::currency_info_for(&info.identifier, code).symbol
}

/// Returns the default number of fractional digits for currency `code`.
pub fn currency_digits(code: &str) -> usize {
    language_data::supplemental::currency_fraction_digits(code)
}

/// Resolves decimal, grouping, digit, pattern, and currency metadata for a locale identifier.
pub fn locale_info(identifier: &str) -> LocaleInfo {
    let effective = if identifier.is_empty() { "en_US" } else { identifier };
    let (language, _, currency_override) = split_identifier(effective);
    let data = language_data::numbers::number_locale_data(effective);
    let decimal_parsed = language_data::numbers::parse_number_pattern(&data.decimal_pattern);
    let currency_parsed = language_data::numbers::parse_number_pattern(&data.currency_pattern);
    let percent_parsed = language_data::numbers::parse_number_pattern(&data.percent_pattern);
    let symbol_after = currency_parsed.positive_suffix.contains('¤');
    let symbol_space = currency_parsed.positive_prefix.contains(['\u{00A0}', '\u{202F}', ' '])
        || currency_parsed.positive_suffix.contains(['\u{00A0}', '\u{202F}', ' ']);
    let percent_space = percent_parsed.positive_prefix.contains(['\u{00A0}', '\u{202F}', ' '])
        || percent_parsed.positive_suffix.contains(['\u{00A0}', '\u{202F}', ' ']);
    let currency_code = currency_override
        .or_else(|| language_data::numbers::locale_currency_code(effective))
        .unwrap_or_else(|| "XXX".to_string());
    let second_group = if decimal_parsed.secondary_group > 0 {
        decimal_parsed.secondary_group
    } else {
        USUAL_GROUP
    };
    LocaleInfo {
        identifier: effective.to_string(),
        language,
        decimal: data.decimal.clone(),
        group: data.group.clone(),
        currency_decimal: data.currency_decimal.clone(),
        currency_group: data.currency_group.clone(),
        currency_code,
        symbol_after,
        symbol_space,
        percent_space,
        second_group,
        minimum_grouping_digits: data.minimum_grouping_digits.max(1),
        digits: data.digits,
        minus_sign: data.minus_sign.clone(),
        plus_sign: data.plus_sign.clone(),
        percent_sign: data.percent_sign.clone(),
        per_mille: data.per_mille.clone(),
        exponential: data.exponential.clone(),
        not_a_number: data.not_a_number.clone(),
        infinity: data.infinity.clone(),
        decimal_pattern: data.decimal_pattern.clone(),
        percent_pattern: data.percent_pattern.clone(),
        scientific_pattern: data.scientific_pattern.clone(),
        currency_pattern: data.currency_pattern.clone(),
        accounting_pattern: data.accounting_pattern.clone(),
        spacing_before: data.spacing_before.clone(),
        spacing_after: data.spacing_after.clone(),
    }
}

/// Splits `"de_DE@currency=EUR"` or `"en-US"` into `(language, country, currency_keyword)`.
pub(super) fn split_identifier(identifier: &str) -> (String, String, Option<String>) {
    let (base, keywords) = identifier.split_once('@').unwrap_or((identifier, ""));
    let currency = keywords
        .split(';')
        .find_map(|keyword| keyword.strip_prefix("currency="))
        .map(|code| code.to_ascii_uppercase());
    let mut parts = base.split(['_', '-']);
    let language = parts.next().unwrap_or("").to_ascii_lowercase();
    let country = parts
        .find(|part| part.len() == 2 && part.chars().all(|character| character.is_ascii_alphabetic()))
        .unwrap_or("")
        .to_ascii_uppercase();
    (language, country, currency)
}

pub(crate) fn locale_identifier(locale: Id) -> String {
    let locale = if locale == 0 {
        runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
    } else {
        locale
    };
    let identifier = string::get(runtime::send(locale, "localeIdentifier", &[]));
    if identifier.is_empty() {
        "en_US".into()
    } else {
        identifier
    }
}
