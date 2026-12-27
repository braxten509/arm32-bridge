//! Single-word `NSLocale` / `CFLocale` display-name answers where iOS differs from CLDR 46.
//!
//! Composed locale names (`Chinese, Simplified (China mainland)`, `Chinesisch (vereinfacht, China,
//! Festland)`, `簡体中国語（中国本土）`, etc.) are built by rule in `super::names` from Unicode
//! CLDR 46 tables; this module holds only the individual base names that differ on iOS.
//!
//! Used by `super::names`.
//!
//! Main parts, in order: `country_name`, `compound_language_name`, and `locale_display_pattern`.

/// Single-name country overrides holding public-API answers where iOS differs from CLDR 46.
pub(crate) fn country_name(
    viewer_language: &str,
    viewer_script: Option<&str>,
    viewer_region: Option<&str>,
    region_code: &str,
) -> Option<&'static str> {
    if region_code == "US" {
        return match viewer_language {
            "ru" => Some("Соединенные Штаты Америки"),
            "hi" => Some("संयुक्त राज्य अमेरिका"),
            _ => None,
        };
    }
    if region_code != "CN" {
        return None;
    }
    if viewer_language == "zh" {
        let traditional = viewer_script == Some("Hant") || matches!(viewer_region, Some("TW" | "HK" | "MO"));
        return Some(if traditional { "中國大陸" } else { "中国大陆" });
    }
    Some(match viewer_language {
        "en" => "China mainland",
        "fr" => "Chine continentale",
        "de" => "China, Festland",
        "es" | "pt" => "China continental",
        "it" => "Cina continentale",
        "nl" => "China, vasteland",
        "sv" | "nb" | "da" => "Kina, fastlandet",
        "fi" => "Kiina, Manner-",
        "pl" => "Chiny kontynentalne",
        "cs" => "Čína – kontinentální",
        "sk" => "Čína – kontinentálna",
        "hu" => "Kína - kontinentális",
        "ro" => "China continentală",
        "hr" => "Kina, kontinentalna",
        "uk" => "Китай материковий",
        "ru" => "Китай континентальный",
        "el" => "Κίνα ηπειρωτική",
        "tr" => "Çin ana karası",
        "he" => "סין היבשתית",
        "ar" => "بر الصين الرئيسي",
        "hi" => "चीन मुख्यभूमि",
        "th" => "จีนแผ่นดินใหญ่",
        "vi" => "Trung Quốc đại lục",
        "id" => "Tiongkok daratan",
        "ms" => "China, Tanah Besar",
        "ja" => "中国本土",
        "ko" => "중국 본토",
        "ca" => "Xina continental",
        _ => return None,
    })
}

/// Single-name compound language overrides holding public-API answers where iOS differs from CLDR 46.
pub(crate) fn compound_language_name(viewer_language: &str, compound_key: &str) -> Option<&'static str> {
    match (viewer_language, compound_key) {
        ("en", "zh-Hans") => Some("Chinese, Simplified"),
        ("en", "zh-Hant") => Some("Chinese, Traditional"),
        ("ru", "zh-Hans") => Some("китайский (упрощенный)"),
        ("ru", "zh-Hant") => Some("китайский (традиционный)"),
        _ => None,
    }
}

/// Locale display-name wrapping pattern when iOS differs from CLDR 46 (`ja` full-width parentheses).
pub(crate) fn locale_display_pattern(viewer_language: &str) -> Option<&'static str> {
    match viewer_language {
        "ja" => Some("{0}（{1}）"),
        _ => None,
    }
}
