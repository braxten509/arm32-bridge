//! `NSLocale`'s class questions: known languages, countries and money, and names of locales taken apart.
//!
//! Registered by `super::locale`, whose tables it reads. Uses `crate::apple::core_data::{collections,
//! string}`, `crate::apple::shared::object` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, canonical names, the lists, components, writing directions, and
//! Windows' numbers.

use super::locale::{
    locale_parts, DIRECTION_LEFT_TO_RIGHT, DIRECTION_RIGHT_TO_LEFT, DIRECTION_TOP_TO_BOTTOM, WINDOWS_LOCALE_CODES,
};
use crate::apple::core_data::{collections, language_data, string};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Adds the questions to `NSLocale`.
pub(super) fn register(locale: Class) {
    class_methods(
        locale,
        &[
            ("availableLocaleIdentifiers", available_locale_identifiers as usize),
            ("ISOLanguageCodes", iso_language_codes as usize),
            ("ISOCountryCodes", iso_country_codes as usize),
            ("ISOCurrencyCodes", iso_currency_codes as usize),
            ("commonISOCurrencyCodes", iso_currency_codes as usize),
            (
                "canonicalLanguageIdentifierFromString:",
                canonical_language_identifier as usize,
            ),
            (
                "canonicalLocaleIdentifierFromString:",
                canonical_locale_identifier as usize,
            ),
            (
                "componentsFromLocaleIdentifier:",
                components_from_locale_identifier as usize,
            ),
            (
                "localeIdentifierFromComponents:",
                locale_identifier_from_components as usize,
            ),
            (
                "characterDirectionForLanguage:",
                character_direction_for_language as usize,
            ),
            ("lineDirectionForLanguage:", line_direction_for_language as usize),
            (
                "localeIdentifierFromWindowsLocaleCode:",
                locale_from_windows_code as usize,
            ),
            (
                "windowsLocaleCodeFromLocaleIdentifier:",
                windows_code_from_locale as usize,
            ),
        ],
    );
}

fn titlecase_script(script: &str) -> String {
    let mut characters = script.chars();
    match characters.next() {
        Some(first) => format!(
            "{}{}",
            first.to_ascii_uppercase(),
            characters.as_str().to_ascii_lowercase()
        ),
        None => String::new(),
    }
}

/// Formats a canonical Apple locale identifier, using `-` before script and preserving `-` vs `_` before region.
pub(super) fn canonical_locale_string(raw: &str) -> String {
    let base = raw.split('@').next().unwrap_or(raw);
    let region_separator = if base.contains('-') && !base.contains('_') {
        '-'
    } else {
        '_'
    };
    format_canonical_parts(raw, '-', region_separator, true)
}

fn format_canonical_parts(raw: &str, script_separator: char, region_separator: char, keep_keywords: bool) -> String {
    let parsed = language_data::split_locale(raw);
    let mut joined = parsed.language;
    if let Some(script_code) = parsed.script {
        if !joined.is_empty() {
            joined.push(script_separator);
        }
        joined.push_str(&titlecase_script(&script_code));
    }
    if let Some(country_code) = parsed.region {
        if !joined.is_empty() {
            joined.push(region_separator);
        }
        joined.push_str(&country_code);
    }
    if let Some(variant_code) = parsed.variant {
        if !joined.is_empty() {
            joined.push(region_separator);
        }
        joined.push_str(&variant_code);
    }
    if keep_keywords && !parsed.keywords.is_empty() {
        let mut sorted = parsed.keywords;
        sorted.sort_by(|first, second| first.0.cmp(&second.0));
        let pairs: Vec<String> = sorted
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        joined.push('@');
        joined.push_str(&pairs.join(";"));
    }
    joined
}

fn format_canonical(raw: &str, separator: char, keep_keywords: bool) -> String {
    format_canonical_parts(raw, separator, separator, keep_keywords)
}

extern "C" fn available_locale_identifiers(_class: Class, _selector: Sel) -> Id {
    let items: Vec<Id> = language_data::supplemental::supplemental()
        .available_locales
        .iter()
        .map(|code| string::hand_out(code))
        .collect();
    collections::array_autoreleased(&items)
}

extern "C" fn iso_language_codes(_class: Class, _selector: Sel) -> Id {
    let items: Vec<Id> = language_data::names::iso_language_codes()
        .iter()
        .map(|code| string::hand_out(code))
        .collect();
    collections::array_autoreleased(&items)
}

extern "C" fn iso_country_codes(_class: Class, _selector: Sel) -> Id {
    let items: Vec<Id> = language_data::names::iso_country_codes()
        .iter()
        .map(|code| string::hand_out(code))
        .collect();
    collections::array_autoreleased(&items)
}

extern "C" fn iso_currency_codes(_class: Class, _selector: Sel) -> Id {
    let items: Vec<Id> = language_data::names::iso_currency_codes()
        .iter()
        .map(|code| string::hand_out(code))
        .collect();
    collections::array_autoreleased(&items)
}

extern "C" fn canonical_language_identifier(_class: Class, _selector: Sel, raw: Id) -> Id {
    if raw == 0 {
        return 0;
    }
    string::make(&format_canonical(&string::get(raw), '-', true))
}

extern "C" fn canonical_locale_identifier(_class: Class, _selector: Sel, raw: Id) -> Id {
    if raw == 0 {
        return 0;
    }
    string::make(&canonical_locale_string(&string::get(raw)))
}

extern "C" fn components_from_locale_identifier(_class: Class, _selector: Sel, raw: Id) -> Id {
    if raw == 0 {
        return 0;
    }
    let text = string::get(raw);
    let (language, script, country) = locale_parts(&text);
    let mut pairs = Vec::new();
    if !language.is_empty() {
        pairs.push((
            string::hand_out("kCFLocaleLanguageCodeKey"),
            string::hand_out(&language),
        ));
    }
    if let Some(script_code) = script {
        pairs.push((
            string::hand_out("kCFLocaleScriptCodeKey"),
            string::hand_out(&titlecase_script(&script_code)),
        ));
    }
    if let Some(country_code) = country {
        pairs.push((
            string::hand_out("kCFLocaleCountryCodeKey"),
            string::hand_out(&country_code),
        ));
    }
    if let Some((_, keywords)) = text.split_once('@') {
        for entry in keywords.split(';') {
            if let Some((key, value)) = entry.split_once('=') {
                let mapped = match key.trim() {
                    "calendar" => "kCFLocaleCalendarKey",
                    "currency" => "currency",
                    "collation" => "collation",
                    other => other,
                };
                if !mapped.is_empty() && !value.trim().is_empty() {
                    pairs.push((string::hand_out(mapped), string::hand_out(value.trim())));
                }
            }
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn locale_identifier_from_components(_class: Class, _selector: Sel, dictionary: Id) -> Id {
    if dictionary == 0 {
        return 0;
    }
    let read = |key: &str| -> Option<String> {
        let value = collections::dictionary_named(dictionary, key);
        (value != 0).then(|| string::get(value)).filter(|text| !text.is_empty())
    };
    let mut parts = Vec::new();
    if let Some(language) = read("kCFLocaleLanguageCodeKey") {
        parts.push(language.to_lowercase());
    }
    if let Some(script) = read("kCFLocaleScriptCodeKey") {
        parts.push(titlecase_script(&script));
    }
    if let Some(country) = read("kCFLocaleCountryCodeKey") {
        parts.push(country.to_uppercase());
    }
    if let Some(variant) = read("kCFLocaleVariantCodeKey") {
        parts.push(variant.to_uppercase());
    }
    let mut output = parts.join("_");
    let mut keywords = Vec::new();
    if let Some(calendar_name) = read("kCFLocaleCalendarKey") {
        keywords.push(format!("calendar={calendar_name}"));
    }
    if let Some(collation) = read("collation") {
        keywords.push(format!("collation={collation}"));
    }
    if let Some(currency) = read("currency") {
        keywords.push(format!("currency={currency}"));
    }
    if !keywords.is_empty() {
        output.push('@');
        output.push_str(&keywords.join(";"));
    }
    string::make(&output)
}

extern "C" fn character_direction_for_language(_class: Class, _selector: Sel, language: Id) -> usize {
    let code = locale_parts(&string::get(language)).0;
    if language_data::is_rtl_language(&code) {
        DIRECTION_RIGHT_TO_LEFT
    } else {
        DIRECTION_LEFT_TO_RIGHT
    }
}

extern "C" fn line_direction_for_language(_class: Class, _selector: Sel, _language: Id) -> usize {
    DIRECTION_TOP_TO_BOTTOM
}

extern "C" fn locale_from_windows_code(_class: Class, _selector: Sel, code: u32) -> Id {
    WINDOWS_LOCALE_CODES
        .iter()
        .find(|&&(windows_code, _)| windows_code == code)
        .map_or(0, |&(_, identifier)| string::make(identifier))
}

extern "C" fn windows_code_from_locale(_class: Class, _selector: Sel, identifier: Id) -> u32 {
    if identifier == 0 {
        return 0;
    }
    let canonical = format_canonical(&string::get(identifier), '_', false);
    if let Some(&(windows_code, _)) = WINDOWS_LOCALE_CODES
        .iter()
        .find(|&&(_, candidate)| candidate == canonical)
    {
        return windows_code;
    }
    let language = locale_parts(&canonical).0;
    WINDOWS_LOCALE_CODES
        .iter()
        .find(|&&(_, candidate)| locale_parts(candidate).0 == language)
        .map_or(0, |&(windows_code, _)| windows_code)
}
