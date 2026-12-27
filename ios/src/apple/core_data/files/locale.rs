//! `NSLocale` identifiers, locale property keys, currencies, and display-name tables.
//!
//! Used by `super::register` at startup and by `core_foundation` (`CFLocaleGetSystem`). Uses
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: language/country/currency lookup tables and singleton storage, `register`,
//! locale parsing and display-name helpers, and `NSLocale` Objective-C methods.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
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

pub(super) const COUNTRY_NAMES: &[(&str, &str)] = &[
    ("AE", "United Arab Emirates"),
    ("AR", "Argentina"),
    ("AT", "Austria"),
    ("AU", "Australia"),
    ("BE", "Belgium"),
    ("BR", "Brazil"),
    ("CA", "Canada"),
    ("CH", "Switzerland"),
    ("CL", "Chile"),
    ("CN", "China"),
    ("CO", "Colombia"),
    ("CZ", "Czech Republic"),
    ("DE", "Germany"),
    ("DK", "Denmark"),
    ("EG", "Egypt"),
    ("ES", "Spain"),
    ("FI", "Finland"),
    ("FR", "France"),
    ("GB", "United Kingdom"),
    ("GR", "Greece"),
    ("HK", "Hong Kong SAR China"),
    ("HU", "Hungary"),
    ("ID", "Indonesia"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IN", "India"),
    ("IT", "Italy"),
    ("JP", "Japan"),
    ("KR", "South Korea"),
    ("MX", "Mexico"),
    ("MY", "Malaysia"),
    ("NL", "Netherlands"),
    ("NO", "Norway"),
    ("NZ", "New Zealand"),
    ("PH", "Philippines"),
    ("PL", "Poland"),
    ("PT", "Portugal"),
    ("RO", "Romania"),
    ("RU", "Russia"),
    ("SA", "Saudi Arabia"),
    ("SE", "Sweden"),
    ("SG", "Singapore"),
    ("TH", "Thailand"),
    ("TR", "Turkey"),
    ("TW", "Taiwan"),
    ("UA", "Ukraine"),
    ("US", "United States"),
    ("VN", "Vietnam"),
    ("ZA", "South Africa"),
];

/// Currency display table: `(ISO code, English name, symbol in an English locale)`.
pub(super) const CURRENCY_NAMES: &[(&str, &str, &str)] = &[
    ("AUD", "Australian Dollar", "A$"),
    ("BRL", "Brazilian Real", "R$"),
    ("CAD", "Canadian Dollar", "CA$"),
    ("CHF", "Swiss Franc", "CHF"),
    ("CNY", "Chinese Yuan", "CN¥"),
    ("DKK", "Danish Krone", "DKK"),
    ("EUR", "Euro", "€"),
    ("GBP", "British Pound", "£"),
    ("INR", "Indian Rupee", "₹"),
    ("JPY", "Japanese Yen", "¥"),
    ("KRW", "South Korean Won", "₩"),
    ("MXN", "Mexican Peso", "MX$"),
    ("NOK", "Norwegian Krone", "NOK"),
    ("RUB", "Russian Ruble", "RUB"),
    ("SEK", "Swedish Krona", "SEK"),
    ("USD", "US Dollar", "$"),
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

static LOCALE: OnceLock<Id> = OnceLock::new();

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

/// Returns the stored identifier of a locale, defaulting to `"en_US"`.
fn identifier_of(locale: Id) -> String {
    match property_get(locale, "localeIdentifier") {
        Some(text) => string::get(text as Id),
        None => "en_US".into(),
    }
}

/// Splits identifiers such as `"de_DE"`, `"en-GB"`, or `"zh_Hans_CN"` into `(language, script, country)`.
pub(super) fn locale_parts(identifier: &str) -> (String, Option<String>, Option<String>) {
    let base = identifier.split('@').next().unwrap_or("");
    let mut parts = base.split(['_', '-']).filter(|part| !part.is_empty());
    let language = parts.next().unwrap_or("").to_lowercase();
    let mut country = None;
    let mut script = None;
    for part in parts {
        if part.len() == 4
            && part.chars().all(|character| character.is_ascii_alphabetic())
            && script.is_none()
            && country.is_none()
        {
            script = Some(part.to_string());
        } else if country.is_none() {
            country = Some(part.to_uppercase());
        }
    }
    (language, script, country)
}

/// Returns the usual `(currency_code, currency_symbol)` for a country code, defaulting to USD.
fn currency_of(country: Option<&str>) -> (&'static str, &'static str) {
    match country.unwrap_or("US") {
        "GB" => ("GBP", "£"),
        "JP" => ("JPY", "¥"),
        "CN" => ("CNY", "¥"),
        "KR" => ("KRW", "₩"),
        "IN" => ("INR", "₹"),
        "RU" => ("RUB", "₽"),
        "BR" => ("BRL", "R$"),
        "CA" => ("CAD", "$"),
        "AU" => ("AUD", "$"),
        "MX" => ("MXN", "$"),
        "CH" => ("CHF", "CHF"),
        "SE" => ("SEK", "kr"),
        "NO" => ("NOK", "kr"),
        "DK" => ("DKK", "kr."),
        "DE" | "FR" | "ES" | "IT" | "NL" | "BE" | "AT" | "PT" | "FI" | "IE" | "GR" | "SK" | "SI" | "EE" | "LV"
        | "LT" | "LU" | "MT" | "CY" => ("EUR", "€"),
        _ => ("USD", "$"),
    }
}

/// Returns a language's own name when viewed in that same language, otherwise its English name.
fn language_name(code: &str, viewer_language: &str) -> Option<String> {
    let &(_, english, own) = LANGUAGE_NAMES.iter().find(|(entry_code, _, _)| *entry_code == code)?;
    Some(if code == viewer_language { own } else { english }.to_string())
}

fn locale_display_name(viewer: &str, key: &str, value: &str) -> Option<String> {
    let (viewer_language, _, _) = locale_parts(viewer);
    let currency = || {
        CURRENCY_NAMES
            .iter()
            .find(|(entry_code, _, _)| *entry_code == value.to_uppercase())
    };
    match key {
        "kCFLocaleLanguageCodeKey" => language_name(&value.to_lowercase(), &viewer_language),
        "kCFLocaleCountryCodeKey" => COUNTRY_NAMES
            .iter()
            .find(|(entry_code, _)| *entry_code == value.to_uppercase())
            .map(|(_, name)| name.to_string()),
        "currency" | "kCFLocaleCurrencyCodeKey" => currency().map(|(_, name, _)| name.to_string()),
        "kCFLocaleCurrencySymbolKey" => currency().map(|(_, _, symbol)| symbol.to_string()),
        "kCFLocaleScriptCodeKey" => match value {
            "Hans" => Some("Simplified".into()),
            "Hant" => Some("Traditional".into()),
            _ => None,
        },
        // Formats composite identifiers like "French (France)" or "Chinese (Simplified, China)".
        "kCFLocaleIdentifierKey" => {
            let (language, script, country) = locale_parts(value);
            let mut name = language_name(&language, &viewer_language)?;
            let extras: Vec<String> = [
                script.map(|script_code| {
                    locale_display_name(viewer, "kCFLocaleScriptCodeKey", &script_code).unwrap_or(script_code)
                }),
                country.map(|country_code| {
                    locale_display_name(viewer, "kCFLocaleCountryCodeKey", &country_code).unwrap_or(country_code)
                }),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !extras.is_empty() {
                name += &format!(" ({})", extras.join(", "));
            }
            Some(name)
        }
        _ => None,
    }
}

extern "C" fn current_locale(_class: Class, _selector: Sel) -> Id {
    *LOCALE.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSLocale")))
}

/// The process-wide ordered language preferences, shared by locale and bundles.
pub(crate) fn language_preferences() -> &'static [String] {
    static PREFERENCES: OnceLock<Vec<String>> = OnceLock::new();
    PREFERENCES.get_or_init(|| {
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
        if found.is_empty() {
            found.push("en".into());
        }
        found
    })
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

extern "C" fn preferred_languages(_class: Class, _selector: Sel) -> Id {
    collections::array_from(
        &language_preferences()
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
    let (language, script, country) = locale_parts(&identifier);
    let value = match key.as_str() {
        "kCFLocaleCountryCodeKey" => match country {
            Some(country) => country,
            None => return 0,
        },
        "kCFLocaleLanguageCodeKey" => language,
        "kCFLocaleScriptCodeKey" => match script {
            Some(script) => script,
            None => return 0,
        },
        "currency" | "kCFLocaleCurrencyCodeKey" => currency_of(country.as_deref()).0.to_string(),
        "kCFLocaleCurrencySymbolKey" => currency_of(country.as_deref()).1.to_string(),
        "kCFLocaleIdentifierKey" => identifier,
        "kCFLocaleUsesMetricSystemKey" => {
            return collections::number_bool(!matches!(country.as_deref(), Some("US" | "LR" | "MM")))
        }
        "kCFLocaleDecimalSeparatorKey" => {
            if matches!(
                language.as_str(),
                "de" | "fr" | "es" | "it" | "pt" | "ru" | "nl" | "sv" | "da" | "fi" | "nb" | "pl" | "tr"
            ) {
                ",".into()
            } else {
                ".".into()
            }
        }
        "kCFLocaleGroupingSeparatorKey" => {
            if matches!(language.as_str(), "de" | "es" | "it" | "pt" | "nl" | "da" | "tr") {
                ".".into()
            } else if matches!(language.as_str(), "fr" | "ru" | "sv" | "fi" | "nb" | "pl") {
                "\u{00A0}".into()
            } else {
                ",".into()
            }
        }
        "kCFLocaleMeasurementSystemKey" => {
            if matches!(country.as_deref(), Some("US" | "LR" | "MM")) {
                "U.S.".into()
            } else {
                "Metric".into()
            }
        }
        "kCFLocaleVariantCodeKey" => return 0,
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
        runtime::send(identifier, "copy", &[])
    };
    property_set_copy(this, "localeIdentifier", original, identifier);
    this
}

extern "C" fn locale_with_identifier(class: Class, selector: Sel, identifier: Id) -> Id {
    locale_init_with_identifier(runtime::alloc_instance(class), selector, identifier)
}
