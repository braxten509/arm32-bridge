//! Locale number conventions: decimal/group separators, country currencies, and currency symbols.
//!
//! Used by `super::formatter`, `super::formatting`, and sibling `core_data::scanner`. Uses
//! sibling `string` and `apple_objects::runtime`.
//!
//! Main parts, in order: Eurozone constant table, `LocaleInfo`, public currency and locale lookups
//! (`currency_symbol`, `currency_digits`, `locale_info`), and private identifier/table helpers.

use super::super::string;
use crate::apple_objects::runtime::{self, Id};

const NON_BREAKING_SPACE: &str = "\u{a0}";
const NARROW_SPACE: &str = "\u{202f}";
/// Languages that write `50 %`; the others write `50%`.
const SPACED_PERCENT: [&str; 16] = [
    "de", "es", "fr", "ru", "sv", "nb", "nn", "no", "da", "fi", "cs", "sk", "ro", "lt", "hr", "sl",
];
const USUAL_GROUP: usize = 3;
/// India groups by three once, then by two: `12,34,567`.
const INDIAN_GROUP: usize = 2;

const EURO_COUNTRIES: [&str; 20] = [
    "AT", "BE", "CY", "DE", "EE", "ES", "FI", "FR", "GR", "IE", "IT", "LT", "LU", "LV", "MT", "NL", "PT", "SI", "SK",
    "HR",
];

/// How numbers and currencies are punctuated in one locale.
#[derive(Clone, Debug, PartialEq)]
pub struct LocaleInfo {
    pub language: String,
    pub decimal: String,
    pub group: String,
    pub currency_code: String,
    /// `"1,99 €"` rather than `"€1.99"`.
    pub symbol_after: bool,
    /// A space between the sign and the number (`"€ 1,99"`, `"1,99 €"`).
    pub symbol_space: bool,
    /// A space before the percent sign.
    pub percent_space: bool,
    /// Digits in each group after the first one from the right.
    pub second_group: usize,
}

/// Returns the currency sign `info`'s locale uses for `code` in `country_code`.
pub fn currency_symbol(info: &LocaleInfo, code: &str, country_code: &str) -> String {
    let local = match (info.language.as_str(), code) {
        ("sv", "SEK") | ("nb", "NOK") | ("nn", "NOK") | ("no", "NOK") => Some("kr"),
        ("da", "DKK") => Some("kr."),
        ("ja", "JPY") | ("zh", "CNY") => Some("¥"),
        ("pl", "PLN") => Some("zł"),
        ("ru", "RUB") => Some("₽"),
        ("cs", "CZK") => Some("Kč"),
        ("hu", "HUF") => Some("Ft"),
        ("tr", "TRY") => Some("₺"),
        ("th", "THB") => Some("฿"),
        ("uk", "UAH") => Some("₴"),
        ("id", "IDR") => Some("Rp"),
        _ => None,
    };
    if let Some(local) = local {
        return local.to_string();
    }
    let (symbol, _) = currency_facts(code);
    if symbol.is_empty() {
        return code.to_string();
    }
    // A country's own dollar is plain "$" there (en_CA: "$", elsewhere "CA$").
    if symbol.ends_with('$') && code != "BRL" && country_currency(country_code) == code {
        return "$".into();
    }
    symbol.to_string()
}

/// Returns the default number of fractional digits for currency `code`.
pub fn currency_digits(code: &str) -> usize {
    currency_facts(code).1
}

/// Resolves decimal, grouping, and currency formatting metadata for a locale identifier.
pub fn locale_info(identifier: &str) -> LocaleInfo {
    let (language, country, currency) = split_identifier(identifier);
    let (decimal, group, symbol_after, symbol_space) = match language.as_str() {
        "de" if country == "CH" || country == "LI" => (".", "'", false, true),
        "de" | "es" | "it" | "da" | "tr" | "id" | "el" | "ro" | "hr" | "sl" | "sr" | "vi" => (",", ".", true, true),
        "nl" => (",", ".", false, true),
        "pt" if country == "PT" => (",", NON_BREAKING_SPACE, true, true),
        "pt" => (",", ".", false, true),
        "fr" if country != "CA" => (",", NARROW_SPACE, true, true),
        "fr" | "ru" | "sv" | "nb" | "nn" | "no" | "fi" | "pl" | "cs" | "sk" | "uk" | "hu" | "bg" | "lt" | "lv"
        | "et" => (",", NON_BREAKING_SPACE, true, true),
        _ => (".", ",", false, false),
    };
    let currency_code = currency.unwrap_or_else(|| country_currency(&country).to_string());
    let percent_space = SPACED_PERCENT.contains(&language.as_str()) && country != "CH" && country != "LI";
    LocaleInfo {
        language,
        decimal: decimal.into(),
        group: group.into(),
        currency_code,
        symbol_after,
        symbol_space,
        percent_space,
        second_group: if country == "IN" { INDIAN_GROUP } else { USUAL_GROUP },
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

pub(super) fn locale_identifier(locale: Id) -> String {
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

fn country_currency(country: &str) -> &'static str {
    if EURO_COUNTRIES.contains(&country) {
        return "EUR";
    }
    match country {
        "US" | "EC" | "SV" | "PR" => "USD",
        "GB" => "GBP",
        "JP" => "JPY",
        "CN" => "CNY",
        "CA" => "CAD",
        "AU" => "AUD",
        "NZ" => "NZD",
        "HK" => "HKD",
        "SG" => "SGD",
        "IN" => "INR",
        "KR" => "KRW",
        "BR" => "BRL",
        "MX" => "MXN",
        "CH" | "LI" => "CHF",
        "SE" => "SEK",
        "NO" => "NOK",
        "DK" => "DKK",
        "RU" => "RUB",
        "PL" => "PLN",
        "CZ" => "CZK",
        "HU" => "HUF",
        "TR" => "TRY",
        "TW" => "TWD",
        "IL" => "ILS",
        "VN" => "VND",
        "TH" => "THB",
        "ID" => "IDR",
        "MY" => "MYR",
        "PH" => "PHP",
        "ZA" => "ZAR",
        "AR" => "ARS",
        "CL" => "CLP",
        "CO" => "COP",
        "SA" => "SAR",
        "AE" => "AED",
        "UA" => "UAH",
        _ => "XXX",
    }
}

/// Returns the English symbol and default fraction digit count for a currency code.
fn currency_facts(code: &str) -> (&'static str, usize) {
    match code {
        "USD" => ("$", 2),
        "EUR" => ("€", 2),
        "GBP" => ("£", 2),
        "JPY" => ("¥", 0),
        "CNY" => ("CN¥", 2),
        "CAD" => ("CA$", 2),
        "AUD" => ("A$", 2),
        "NZD" => ("NZ$", 2),
        "HKD" => ("HK$", 2),
        "SGD" => ("SGD", 2),
        "INR" => ("₹", 2),
        "KRW" => ("₩", 0),
        "BRL" => ("R$", 2),
        "MXN" => ("MX$", 2),
        "TWD" => ("NT$", 2),
        "ILS" => ("₪", 2),
        "VND" => ("₫", 0),
        "THB" => ("THB", 2),
        "PHP" => ("₱", 2),
        "CLP" => ("CLP", 0),
        "IDR" => ("IDR", 2),
        "HUF" => ("HUF", 2),
        "XXX" => ("¤", 2),
        _ => ("", 2),
    }
}
