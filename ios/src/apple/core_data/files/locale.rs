//! `NSLocale` identifiers, locale property keys, currencies, and display-name tables.
//!
//! Used by `super::register` at startup and by `core_foundation` (`CFLocaleGetSystem`). Uses
//! `crate::apple::core_data::{collections, string, system_version}`, `crate::apple::shared::{object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: language/country/currency lookup tables and singleton storage, `register`,
//! locale parsing and display-name helpers, and `NSLocale` Objective-C methods.

use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, language_data, string, system_version::parsed_version};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_copy};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Language display-name table: `(code, English name, endonym)` for common game languages.
pub(super) const LANGUAGE_NAMES: &[(&str, &str, &str)] = &[
    ("ar", "Arabic", "العربية"),
    ("ca", "Catalan", "català"),
    ("cs", "Czech", "čeština"),
    ("da", "Danish", "dansk"),
    ("de", "German", "Deutsch"),
    ("el", "Greek", "Ελληνικά"),
    ("en", "English", "English"),
    ("es", "Spanish", "español"),
    ("fi", "Finnish", "suomi"),
    ("fr", "French", "français"),
    ("he", "Hebrew", "עברית"),
    ("hi", "Hindi", "हिन्दी"),
    ("hr", "Croatian", "hrvatski"),
    ("hu", "Hungarian", "magyar"),
    ("id", "Indonesian", "Bahasa Indonesia"),
    ("it", "Italian", "italiano"),
    ("ja", "Japanese", "日本語"),
    ("ko", "Korean", "한국어"),
    ("ms", "Malay", "Bahasa Melayu"),
    ("nb", "Norwegian Bokmål", "norsk bokmål"),
    ("nl", "Dutch", "Nederlands"),
    ("no", "Norwegian", "norsk"),
    ("pl", "Polish", "polski"),
    ("pt", "Portuguese", "português"),
    ("ro", "Romanian", "română"),
    ("ru", "Russian", "русский"),
    ("sk", "Slovak", "slovenčina"),
    ("sv", "Swedish", "svenska"),
    ("th", "Thai", "ไทย"),
    ("tr", "Turkish", "Türkçe"),
    ("uk", "Ukrainian", "українська"),
    ("vi", "Vietnamese", "Tiếng Việt"),
    ("zh", "Chinese", "中文"),
];

/// Common Windows LCID codes mapped to canonical locale identifiers.
pub(super) const WINDOWS_LOCALE_CODES: &[(u32, &str)] = &[
    (0x0401, "ar_SA"),
    (0x0404, "zh_TW"),
    (0x0405, "cs_CZ"),
    (0x0406, "da_DK"),
    (0x0407, "de_DE"),
    (0x0408, "el_GR"),
    (0x0409, "en_US"),
    (0x040A, "es_ES"),
    (0x040B, "fi_FI"),
    (0x040C, "fr_FR"),
    (0x040D, "he_IL"),
    (0x040E, "hu_HU"),
    (0x0410, "it_IT"),
    (0x0411, "ja_JP"),
    (0x0412, "ko_KR"),
    (0x0413, "nl_NL"),
    (0x0414, "nb_NO"),
    (0x0415, "pl_PL"),
    (0x0416, "pt_BR"),
    (0x0419, "ru_RU"),
    (0x041D, "sv_SE"),
    (0x041E, "th_TH"),
    (0x041F, "tr_TR"),
    (0x0422, "uk_UA"),
    (0x042A, "vi_VN"),
    (0x0804, "zh_CN"),
    (0x0809, "en_GB"),
    (0x0816, "pt_PT"),
    (0x0C09, "en_AU"),
    (0x1009, "en_CA"),
];

pub(super) const DIRECTION_LEFT_TO_RIGHT: usize = 1;
pub(super) const DIRECTION_RIGHT_TO_LEFT: usize = 2;
pub(super) const DIRECTION_TOP_TO_BOTTOM: usize = 3;

/// The first iOS whose language names hold the region.
const FIRST_IOS_WITH_REGIONS: isize = 9;

static LOCALE: OnceLock<Id> = OnceLock::new();
static PREFERENCES: Mutex<Option<Vec<String>>> = Mutex::new(None);
static DEVICE_LOCALE_ID: Mutex<Option<String>> = Mutex::new(None);

/// Registers the `NSLocale` class and its class and instance methods.
pub(super) fn register() {
    let locale = define_class("NSLocale", "NSObject", 8);
    class_methods(
        locale,
        &[
            ("currentLocale", current_locale as usize),
            (
                "supportsSecureCoding",
                crate::apple::shared::stubs::return_true as usize,
            ),
            ("autoupdatingCurrentLocale", current_locale as usize),
            ("systemLocale", current_locale as usize),
            ("preferredLanguages", preferred_languages as usize),
            ("localeWithLocaleIdentifier:", locale_with_identifier as usize),
        ],
    );
    methods(
        locale,
        &[
            ("localeIdentifier", locale_identifier as usize),
            ("objectForKey:", locale_object_for_key as usize),
            ("displayNameForKey:value:", locale_display_name_for_key as usize),
            ("initWithLocaleIdentifier:", locale_init_with_identifier as usize),
            ("encodeWithCoder:", locale_encode as usize),
            ("initWithCoder:", locale_decode as usize),
        ],
    );
    super::locale_identifiers::register(locale);
    super::locale_properties::register(locale);
}

extern "C" fn locale_encode(this: Id, selector: Sel, coder: Id) {
    let value = locale_identifier(this, selector);
    runtime::send(coder, "encodeObject:forKey:", &[value, string::make("NS.identifier")]);
}

extern "C" fn locale_decode(this: Id, selector: Sel, coder: Id) -> Id {
    let value = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSString"), string::make("NS.identifier")],
    );
    if string::is_string(value) {
        locale_init_with_identifier(this, selector, value)
    } else {
        0
    }
}

/// Returns the stored identifier of a locale, defaulting to the device locale or `"en_US"`.
fn identifier_of(locale: Id) -> String {
    match property_get(locale, "localeIdentifier") {
        Some(text) => string::get(text as Id),
        None => DEVICE_LOCALE_ID
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .unwrap_or_else(|| "en_US".into()),
    }
}

/// Splits identifiers such as `"de_DE"`, `"en-GB"`, or `"zh_Hans_CN"` into `(language, script, country)`.
pub(super) fn locale_parts(identifier: &str) -> (String, Option<String>, Option<String>) {
    let parts = language_data::split_locale(identifier);
    (parts.language, parts.script, parts.region)
}

fn locale_display_name(viewer: &str, key: &str, value: &str) -> Option<String> {
    language_data::names::display_name_for(viewer, key, value)
}

extern "C" fn current_locale(_class: Class, _selector: Sel) -> Id {
    *LOCALE.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSLocale")))
}

fn env_languages() -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(setting) = std::env::var("IOS_LANGUAGES") {
        for language in setting
            .split(',')
            .map(str::trim)
            .filter(|language| !language.is_empty())
        {
            if !found.iter().any(|prior: &String| prior.eq_ignore_ascii_case(language)) {
                found.push(language.to_string());
            }
        }
    }
    found
}

/// The process-wide ordered language preferences, shared by locale and bundles.
pub fn language_preferences() -> Vec<String> {
    let mut guard = PREFERENCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(list) = guard.as_ref() {
        return list.clone();
    }
    let mut found = env_languages();
    if found.is_empty() {
        found.push("en".into());
    }
    *guard = Some(found.clone());
    found
}

/// Updates the device's ordered language preferences and current locale identifier.
///
/// Returns whether either the language list or the locale identifier changed. Explicit
/// `IOS_LANGUAGES` environment overrides remain in force for tests and desktop runs.
pub fn set_device_languages(languages: &[String], locale_id: &str) -> bool {
    let mut changed = false;
    if env_languages().is_empty() {
        let mut next = Vec::new();
        for language in languages.iter().map(|tag| tag.trim()).filter(|tag| !tag.is_empty()) {
            if !next.iter().any(|prior: &String| prior.eq_ignore_ascii_case(language)) {
                next.push(language.to_string());
            }
        }
        if next.is_empty() {
            next.push("en".into());
        }
        let mut guard = PREFERENCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.as_ref() != Some(&next) {
            *guard = Some(next);
            changed = true;
        }
    }
    let canonical = if locale_id.trim().is_empty() {
        None
    } else {
        Some(super::canonical_codes::canonical_locale(locale_id.trim()))
    };
    if let Some(canonical) = canonical {
        let mut guard = DEVICE_LOCALE_ID.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.as_deref() != Some(canonical.as_str()) {
            *guard = Some(canonical);
            changed = true;
        }
    }
    changed
}

/// Normalizes tags and legacy Apple localization names for comparisons.
pub(crate) fn localization_tag(name: &str) -> String {
    if let Some((code, _, _)) = LANGUAGE_NAMES
        .iter()
        .find(|(_, english, _)| english.eq_ignore_ascii_case(name))
    {
        return (*code).into();
    }
    name.replace('_', "-").to_ascii_lowercase()
}

/// The short name iPhones before iOS 9 had for a language: `en-US` is `en`, `zh-Hant-TW` is `zh-Hant`.
fn short_language_name(tag: &str) -> String {
    let parts = language_data::split_locale(tag);
    let traditional = match parts.script.as_deref() {
        Some(script) => script == "Hant",
        None => matches!(parts.region.as_deref(), Some("TW" | "HK" | "MO")),
    };
    match (parts.language.as_str(), traditional) {
        ("zh", true) => "zh-Hant".into(),
        ("zh", false) => "zh-Hans".into(),
        (language, _) => language.into(),
    }
}

/// The player's languages as the app is told them. Since iOS 9 the names hold the region (`en-US`). An app that is
/// told it runs on an older iOS gets the short names, as it may look up its texts under exactly `en`.
fn languages_told() -> Vec<String> {
    let languages = language_preferences();
    if parsed_version().0 >= FIRST_IOS_WITH_REGIONS {
        return languages;
    }
    let mut short: Vec<String> = Vec::new();
    for name in languages.iter().map(|tag| short_language_name(tag)) {
        if !short.contains(&name) {
            short.push(name);
        }
    }
    short
}

extern "C" fn preferred_languages(_class: Class, _selector: Sel) -> Id {
    collections::array_from(
        &languages_told()
            .iter()
            .map(|name| string::hand_out(name))
            .collect::<Vec<_>>(),
    )
}

extern "C" fn locale_identifier(this: Id, _selector: Sel) -> Id {
    string::make(&identifier_of(this))
}

extern "C" fn locale_object_for_key(this: Id, _selector: Sel, key: Id) -> Id {
    let key = string::get(key);
    let identifier = identifier_of(this);
    let parts = language_data::split_locale(&identifier);
    let calendar_name = || language_data::supplemental::preferred_calendar_for_locale(&identifier);
    let value = match key.as_str() {
        "kCFLocaleCountryCodeKey" => match parts.region {
            Some(country) => country,
            None => return 0,
        },
        "kCFLocaleLanguageCodeKey" => parts.language,
        "kCFLocaleScriptCodeKey" => match parts.script {
            Some(script) => script,
            None => return 0,
        },
        "kCFLocaleVariantCodeKey" => match parts.variant {
            Some(variant) => variant,
            None => return 0,
        },
        "currency" | "kCFLocaleCurrencyCodeKey" => match language_data::numbers::locale_currency_code(&identifier) {
            Some(code) => code,
            None => return 0,
        },
        "kCFLocaleCurrencySymbolKey" => match language_data::numbers::locale_currency_code(&identifier) {
            Some(code) => language_data::numbers::currency_info_for(&identifier, &code).symbol,
            None => "\u{00A4}".into(),
        },
        "kCFLocaleIdentifierKey" | "kCFLocaleCollatorIdentifierKey" => identifier,
        "kCFLocaleUsesMetricSystemKey" => {
            let (uses_metric, _) = language_data::supplemental::measurement_for(parts.region.as_deref());
            return collections::number_bool(uses_metric);
        }
        "kCFLocaleMeasurementSystemKey" => language_data::supplemental::measurement_for(parts.region.as_deref())
            .1
            .to_string(),
        "kCFLocaleDecimalSeparatorKey" => language_data::numbers::number_locale_data(&identifier).decimal.clone(),
        "kCFLocaleGroupingSeparatorKey" => language_data::numbers::number_locale_data(&identifier).group.clone(),
        "kCFLocaleQuotationBeginDelimiterKey" => {
            language_data::supplemental::quotation_marks_for(&identifier)[0].clone()
        }
        "kCFLocaleQuotationEndDelimiterKey" => language_data::supplemental::quotation_marks_for(&identifier)[1].clone(),
        "kCFLocaleAlternateQuotationBeginDelimiterKey" => {
            language_data::supplemental::quotation_marks_for(&identifier)[2].clone()
        }
        "kCFLocaleAlternateQuotationEndDelimiterKey" => {
            language_data::supplemental::quotation_marks_for(&identifier)[3].clone()
        }
        "calendar" => calendar_name(),
        "kCFLocaleCalendarKey" => {
            let calendar_id = calendar_name();
            let calendar_object = runtime::send(
                runtime::class_named("NSCalendar"),
                "calendarWithIdentifier:",
                &[string::make(&calendar_id)],
            );
            if calendar_object != 0 {
                runtime::send(calendar_object, "setLocale:", &[this]);
            }
            return calendar_object;
        }
        "collation" => match parts.keyword("collation") {
            Some(collation) => collation.to_string(),
            None => return 0,
        },
        _ => {
            crate::log!("NSLocale objectForKey {key}: not known");
            return 0;
        }
    };
    string::make(&value)
}

extern "C" fn locale_display_name_for_key(this: Id, _selector: Sel, key: Id, value: Id) -> Id {
    if key == 0 || value == 0 {
        return 0;
    }
    match locale_display_name(&identifier_of(this), &string::get(key), &string::get(value)) {
        Some(name) => string::make(&name),
        None => 0,
    }
}

extern "C" fn locale_init_with_identifier(this: Id, _selector: Sel, identifier: Id) -> Id {
    let original = identifier;
    let identifier = if identifier == 0 {
        string::make("")
    } else {
        let raw = string::get(identifier);
        if raw.is_empty() {
            string::make("")
        } else {
            string::make(&super::canonical_codes::canonical_locale(&raw))
        }
    };
    property_set_copy(this, "localeIdentifier", original, identifier);
    this
}

extern "C" fn locale_with_identifier(class: Class, selector: Sel, identifier: Id) -> Id {
    locale_init_with_identifier(runtime::alloc_instance(class), selector, identifier)
}
