//! CoreFoundation `CFLocale` bridge over `NSLocale` with ISO code and LCID tables.
//!
//! Used by `super::register` at startup to expose all 22 `CFLocale*` functions.
//!
//! Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: ISO language/country/currency and Windows LCID tables, `register`,
//! helpers, and all 22 `CFLocale*` C entry points.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const DIRECTION_LEFT_TO_RIGHT: isize = 1;
const DIRECTION_RIGHT_TO_LEFT: isize = 2;
const DIRECTION_TOP_TO_BOTTOM: isize = 3;

const ISO_LANGUAGES: &[&str] = &[
    "ar", "ca", "cs", "da", "de", "el", "en", "es", "fi", "fr", "he", "hi", "hr", "hu", "id", "it", "ja", "ko", "ms",
    "nb", "nl", "no", "pl", "pt", "ro", "ru", "sk", "sv", "th", "tr", "uk", "vi", "zh",
];

const ISO_COUNTRIES: &[&str] = &[
    "AE", "AR", "AT", "AU", "BE", "BR", "CA", "CH", "CL", "CN", "CO", "CZ", "DE", "DK", "EG", "ES", "FI", "FR", "GB",
    "GR", "HK", "HU", "ID", "IE", "IL", "IN", "IT", "JP", "KR", "MX", "MY", "NL", "NO", "NZ", "PH", "PL", "PT", "RO",
    "RU", "SA", "SE", "SG", "TH", "TR", "TW", "UA", "US", "VN", "ZA",
];

const ISO_CURRENCIES: &[&str] = &[
    "AUD", "BRL", "CAD", "CHF", "CNY", "DKK", "EUR", "GBP", "INR", "JPY", "KRW", "MXN", "NOK", "RUB", "SEK", "USD",
];

const AVAILABLE_LOCALES: &[&str] = &[
    "en_US", "en_GB", "fr_FR", "de_DE", "es_ES", "it_IT", "ja_JP", "ko_KR", "zh_CN", "zh_TW", "pt_BR", "ru_RU",
];

const WINDOWS_LOCALE_CODES: &[(u32, &str)] = &[
    (0x0409, "en_US"),
    (0x0809, "en_GB"),
    (0x040C, "fr_FR"),
    (0x0407, "de_DE"),
    (0x0C0A, "es_ES"),
    (0x0410, "it_IT"),
    (0x0411, "ja_JP"),
    (0x0412, "ko_KR"),
    (0x0804, "zh_CN"),
    (0x0404, "zh_TW"),
    (0x0416, "pt_BR"),
    (0x0419, "ru_RU"),
];

static LOCALE_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers all 22 `CFLocale*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let class = runtime::class_named("NSLocale");
    if class != 0 {
        LOCALE_TYPE_ID.set(type_ids::register(class)).ok();
    }

    registry.function(
        "CFLocaleCopyAvailableLocaleIdentifiers",
        cf_locale_copy_available_identifiers as usize,
    );
    registry.function(
        "CFLocaleCopyCommonISOCurrencyCodes",
        cf_locale_copy_common_currency_codes as usize,
    );
    registry.function("CFLocaleCopyCurrent", cf_locale_copy_current as usize);
    registry.function(
        "CFLocaleCopyDisplayNameForPropertyValue",
        cf_locale_copy_display_name as usize,
    );
    registry.function("CFLocaleCopyISOCountryCodes", cf_locale_copy_country_codes as usize);
    registry.function("CFLocaleCopyISOCurrencyCodes", cf_locale_copy_currency_codes as usize);
    registry.function("CFLocaleCopyISOLanguageCodes", cf_locale_copy_language_codes as usize);
    registry.function(
        "CFLocaleCopyPreferredLanguages",
        cf_locale_copy_preferred_languages as usize,
    );
    registry.function("CFLocaleCreate", cf_locale_create as usize);
    registry.function(
        "CFLocaleCreateCanonicalLanguageIdentifierFromString",
        cf_locale_create_canonical_language as usize,
    );
    registry.function(
        "CFLocaleCreateCanonicalLocaleIdentifierFromScriptManagerCodes",
        cf_locale_create_from_script_codes as usize,
    );
    registry.function(
        "CFLocaleCreateCanonicalLocaleIdentifierFromString",
        cf_locale_create_canonical_locale as usize,
    );
    registry.function(
        "CFLocaleCreateComponentsFromLocaleIdentifier",
        cf_locale_create_components as usize,
    );
    registry.function("CFLocaleCreateCopy", cf_locale_create_copy as usize);
    registry.function(
        "CFLocaleCreateLocaleIdentifierFromComponents",
        cf_locale_create_identifier_from_components as usize,
    );
    registry.function(
        "CFLocaleCreateLocaleIdentifierFromWindowsLocaleCode",
        cf_locale_create_from_windows_code as usize,
    );
    registry.function("CFLocaleGetIdentifier", cf_locale_get_identifier as usize);
    registry.function(
        "CFLocaleGetLanguageCharacterDirection",
        cf_locale_get_character_direction as usize,
    );
    registry.function(
        "CFLocaleGetLanguageLineDirection",
        cf_locale_get_line_direction as usize,
    );
    registry.function("CFLocaleGetTypeID", cf_locale_get_type_id as usize);
    registry.function("CFLocaleGetValue", cf_locale_get_value as usize);
    registry.function(
        "CFLocaleGetWindowsLocaleCodeFromLocaleIdentifier",
        cf_locale_get_windows_code as usize,
    );
}

fn string_array(items: &[&str]) -> Id {
    let list: Vec<Id> = items.iter().map(|&entry| string::hand_out(entry)).collect();
    collections::array_from(&list)
}

extern "C" fn cf_locale_get_type_id() -> usize {
    *LOCALE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_locale_copy_available_identifiers() -> Id {
    string_array(AVAILABLE_LOCALES)
}

extern "C" fn cf_locale_copy_common_currency_codes() -> Id {
    string_array(ISO_CURRENCIES)
}

extern "C" fn cf_locale_copy_currency_codes() -> Id {
    string_array(ISO_CURRENCIES)
}

extern "C" fn cf_locale_copy_country_codes() -> Id {
    string_array(ISO_COUNTRIES)
}

extern "C" fn cf_locale_copy_language_codes() -> Id {
    string_array(ISO_LANGUAGES)
}

extern "C" fn cf_locale_copy_current() -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    if locale != 0 {
        counted::retain(locale);
    }
    locale
}

extern "C" fn cf_locale_copy_preferred_languages() -> Id {
    let languages = runtime::send(runtime::class_named("NSLocale"), "preferredLanguages", &[]);
    collections::array_from(&collections::array_items(languages))
}

extern "C" fn cf_locale_copy_display_name(locale: Id, key: Id, value: Id) -> Id {
    if locale == 0 || key == 0 || value == 0 {
        return 0;
    }
    let result = runtime::send(locale, "displayNameForKey:value:", &[key, value]);
    if result == 0 {
        0
    } else {
        string::make(&string::get(result))
    }
}

extern "C" fn cf_locale_create(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return cf_locale_copy_current();
    }
    runtime::send(
        runtime::class_named("NSLocale"),
        "localeWithLocaleIdentifier:",
        &[identifier],
    )
}

extern "C" fn cf_locale_create_copy(_allocator: usize, locale: Id) -> Id {
    if locale == 0 {
        return cf_locale_copy_current();
    }
    let identifier = cf_locale_get_identifier(locale);
    cf_locale_create(0, identifier)
}

extern "C" fn cf_locale_create_canonical_language(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let text = string::get(identifier).replace('_', "-");
    string::make(&text)
}

extern "C" fn cf_locale_create_canonical_locale(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let text = string::get(identifier).replace('-', "_");
    string::make(&text)
}

extern "C" fn cf_locale_create_from_script_codes(_allocator: usize, _language_code: i16, _region_code: i16) -> Id {
    string::make("en_US")
}

extern "C" fn cf_locale_create_components(_allocator: usize, identifier: Id) -> Id {
    if identifier == 0 {
        return collections::dictionary_from(&[]);
    }
    let raw = string::get(identifier);
    let main = raw.split('@').next().unwrap_or(&raw);
    let parts: Vec<&str> = main.split(['_', '-']).filter(|part| !part.is_empty()).collect();
    let mut pairs = Vec::new();
    if let Some(&language) = parts.first() {
        pairs.push((
            string::hand_out("kCFLocaleLanguageCodeKey"),
            string::hand_out(&language.to_lowercase()),
        ));
    }
    if parts.len() == 2 {
        if parts[1].len() == 4 {
            pairs.push((string::hand_out("kCFLocaleScriptCodeKey"), string::hand_out(parts[1])));
        } else {
            pairs.push((
                string::hand_out("kCFLocaleCountryCodeKey"),
                string::hand_out(&parts[1].to_uppercase()),
            ));
        }
    } else if parts.len() >= 3 {
        pairs.push((string::hand_out("kCFLocaleScriptCodeKey"), string::hand_out(parts[1])));
        pairs.push((
            string::hand_out("kCFLocaleCountryCodeKey"),
            string::hand_out(&parts[2].to_uppercase()),
        ));
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_locale_create_identifier_from_components(_allocator: usize, dictionary: Id) -> Id {
    if dictionary == 0 {
        return string::make("");
    }
    let language = collections::dictionary_named(dictionary, "kCFLocaleLanguageCodeKey");
    let script = collections::dictionary_named(dictionary, "kCFLocaleScriptCodeKey");
    let country = collections::dictionary_named(dictionary, "kCFLocaleCountryCodeKey");
    let mut parts = Vec::new();
    if language != 0 {
        parts.push(string::get(language));
    }
    if script != 0 {
        parts.push(string::get(script));
    }
    if country != 0 {
        parts.push(string::get(country));
    }
    string::make(&parts.join("_"))
}

extern "C" fn cf_locale_create_from_windows_code(_allocator: usize, lcid: u32) -> Id {
    let identifier = WINDOWS_LOCALE_CODES
        .iter()
        .find(|&&(code, _)| code == lcid)
        .map_or("en_US", |&(_, name)| name);
    string::make(identifier)
}

extern "C" fn cf_locale_get_windows_code(identifier: Id) -> u32 {
    if identifier == 0 {
        return 0;
    }
    let normalized = string::get(identifier).replace('-', "_");
    WINDOWS_LOCALE_CODES
        .iter()
        .find(|&&(_, name)| name.eq_ignore_ascii_case(&normalized))
        .map_or(0x0409, |&(code, _)| code)
}

extern "C" fn cf_locale_get_identifier(locale: Id) -> Id {
    if locale == 0 {
        0
    } else {
        runtime::send(locale, "localeIdentifier", &[])
    }
}

extern "C" fn cf_locale_get_value(locale: Id, key: Id) -> Id {
    if locale == 0 || key == 0 {
        0
    } else {
        runtime::send(locale, "objectForKey:", &[key])
    }
}

extern "C" fn cf_locale_get_character_direction(iso_language: Id) -> isize {
    if iso_language == 0 {
        return DIRECTION_LEFT_TO_RIGHT;
    }
    let code = string::get(iso_language).to_lowercase();
    if matches!(code.as_str(), "ar" | "he" | "fa" | "ur" | "yi") {
        DIRECTION_RIGHT_TO_LEFT
    } else {
        DIRECTION_LEFT_TO_RIGHT
    }
}

extern "C" fn cf_locale_get_line_direction(_iso_language: Id) -> isize {
    DIRECTION_TOP_TO_BOTTOM
}
