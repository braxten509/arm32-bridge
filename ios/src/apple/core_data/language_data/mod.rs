//! Compact Unicode CLDR 46 tables and locale resolution for Game Bridge's iPhone layer.
//!
//! Used by `core_data::{files, dates, numbers, scanner, string, collections, newer}` and
//! `services::everyday::friendly_texts` to format dates, numbers, currencies, display names,
//! lists, and durations in every Apple-shipped locale.
//!
//! Data is generated from Unicode CLDR 46 JSON (Unicode-3.0, see `docs/licenses/unicode_cldr.txt`)
//! by `ios/tools/generate_language_tables.py` and decoded lazily per locale on first request.
//!
//! Main parts, in order: submodules and public re-exports, `LocaleParts` parsing, `locale_chain`
//! (CLDR `likelySubtags` + `parentLocales`), and POSIX / RTL helpers.

pub mod date_templates;
pub mod dates;
pub(crate) mod ios_defaults;
pub(crate) mod ios_names;
pub mod names;
mod number_rules;
pub mod numbers;
pub mod rbnf;
mod rbnf_format;
mod rbnf_parse;
mod rbnf_parse_text;
mod reader;
pub mod supplemental;

/// Structured components of an Apple or BCP-47 locale identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleParts {
    pub language: String,
    pub script: Option<String>,
    pub region: Option<String>,
    pub variant: Option<String>,
    pub keywords: Vec<(String, String)>,
}

impl LocaleParts {
    /// Looks up a keyword such as `"calendar"`, `"currency"`, or `"numbers"` case-insensitively.
    pub fn keyword(&self, wanted: &str) -> Option<&str> {
        self.keywords
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.as_str())
    }
}

/// Splits `"zh_Hans_CN@calendar=chinese;numbers=latn"` or `"en-GB"` into structured components.
pub fn split_locale(identifier: &str) -> LocaleParts {
    let (base, keyword_slice) = identifier.split_once('@').unwrap_or((identifier, ""));
    let mut keywords = Vec::new();
    if !keyword_slice.is_empty() {
        for entry in keyword_slice.split(';') {
            if let Some((raw_key, raw_value)) = entry.split_once('=') {
                let key = raw_key.trim().to_ascii_lowercase();
                let value = raw_value.trim().to_string();
                if !key.is_empty() && !value.is_empty() {
                    keywords.push((key, value));
                }
            }
        }
    }
    let mut tokens = base.split(['_', '-']).filter(|piece| !piece.is_empty());
    let raw_language = tokens.next().unwrap_or("").to_ascii_lowercase();
    let language = supplemental::supplemental()
        .language_aliases
        .get(&raw_language)
        .cloned()
        .unwrap_or(raw_language);
    let mut script = None;
    let mut region = None;
    let mut variant = None;
    for token in tokens {
        if token.len() == 4
            && token.chars().all(|character| character.is_ascii_alphabetic())
            && script.is_none()
            && region.is_none()
        {
            let mut chars = token.chars();
            if let Some(first) = chars.next() {
                script = Some(format!(
                    "{}{}",
                    first.to_ascii_uppercase(),
                    chars.as_str().to_ascii_lowercase()
                ));
            }
        } else if region.is_none()
            && ((token.len() == 2 && token.chars().all(|character| character.is_ascii_alphabetic()))
                || (token.len() == 3 && token.chars().all(|character| character.is_ascii_digit())))
        {
            let upper = token.to_ascii_uppercase();
            region = Some(
                supplemental::supplemental()
                    .region_aliases
                    .get(&upper)
                    .cloned()
                    .unwrap_or(upper),
            );
        } else if variant.is_none() {
            variant = Some(token.to_ascii_uppercase());
        }
    }
    LocaleParts {
        language,
        script,
        region,
        variant,
        keywords,
    }
}

/// Builds the CLDR fallback chain from most-specific locale tag up to `"und"`.
pub fn locale_chain(identifier: &str) -> Vec<String> {
    let parts = split_locale(identifier);
    let data = supplemental::supplemental();
    let language = if parts.language.is_empty() {
        "en".to_string()
    } else {
        parts.language
    };
    let mut script = parts.script;
    if script.is_none() {
        if let Some(region) = &parts.region {
            let pair = format!("{language}-{region}");
            if let Some(maximized) = data.likely_subtags.get(&pair) {
                let full_parts: Vec<&str> = maximized.split('-').collect();
                let default_parts: Vec<&str> = data
                    .likely_subtags
                    .get(&language)
                    .map(|text| text.split('-').collect())
                    .unwrap_or_default();
                if full_parts.len() == 3 && default_parts.len() >= 2 && full_parts[1] != default_parts[1] {
                    script = Some(full_parts[1].to_string());
                }
            }
        }
    }
    let mut tag_parts = vec![language];
    if let Some(script_code) = script {
        tag_parts.push(script_code);
    }
    if let Some(region_code) = parts.region {
        tag_parts.push(region_code);
    }
    let mut cursor = tag_parts.join("-");
    let mut chain = Vec::new();
    while !cursor.is_empty() {
        chain.push(cursor.clone());
        if cursor == "und" {
            break;
        }
        if let Some(parent) = data.parent_locales.get(&cursor) {
            cursor = parent.clone();
        } else if let Some((prefix, _)) = cursor.rsplit_once('-') {
            cursor = prefix.to_string();
        } else {
            cursor = "und".to_string();
        }
    }
    chain
}

/// Returns whether `identifier` names the fixed `en_US_POSIX` / `C` locale.
pub fn is_posix_locale(identifier: &str) -> bool {
    let base = identifier.split('@').next().unwrap_or("");
    base.eq_ignore_ascii_case("en_US_POSIX")
        || base.eq_ignore_ascii_case("en-US-POSIX")
        || base.eq_ignore_ascii_case("POSIX")
        || base == "C"
}

/// Returns whether `language` is written right-to-left.
pub fn is_rtl_language(language: &str) -> bool {
    matches!(
        language,
        "ar" | "he" | "iw" | "fa" | "ur" | "yi" | "ps" | "sd" | "ug" | "dv" | "ckb" | "ks"
    )
}
