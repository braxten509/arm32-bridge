//! Localized CLDR display names (languages, countries, scripts, calendars) and time-zone names.
//!
//! Used by `core_data::files::locale` (`NSLocale` display names) and `core_data::dates`
//! (`NSDateFormatter` `z`/`zzzz` and `NSTimeZone` localized names).
//!
//! Uses `super::reader` for lazy decoding of `names.bin` and `timezones.bin`, `super::numbers`
//! for currency names and native digits, and `super::supplemental` for metazone lookup.
//!
//! Main parts, in order: embedded tables, `LocaleNamesData` and `TimeZoneLocaleData` structs,
//! public display-name and time-zone formatting functions, and private decoders.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::numbers::{currency_info_for, number_locale_data, to_locale_digits};
use super::reader::{BinaryReader, BlockStore};
use super::supplemental::supplemental;
use super::{locale_chain, split_locale};

const NAMES_BYTES: &[u8] = include_bytes!("names.bin");
const TIMEZONES_BYTES: &[u8] = include_bytes!("timezones.bin");
const SUPPRESSED_SENTINEL: &str = "\u{0001}";

#[derive(Default)]
struct RawLocaleNames {
    locale_pattern: Option<String>,
    locale_separator: Option<String>,
    locale_key_type_pattern: Option<String>,
    languages: HashMap<String, String>,
    territories: HashMap<String, String>,
    scripts: HashMap<String, String>,
    calendars: HashMap<String, String>,
    territory_variants: HashMap<String, String>,
    territory_shorts: HashMap<String, String>,
    language_menus: HashMap<String, String>,
}

#[derive(Default)]
struct RawTimeZoneLocale {
    gmt_format: Option<String>,
    gmt_zero_format: Option<String>,
    hour_format: Option<String>,
    region_format: Option<String>,
    region_standard: Option<String>,
    region_daylight: Option<String>,
    fallback_format: Option<String>,
    metazones: HashMap<String, [Option<String>; 6]>,
    exemplar_cities: HashMap<String, String>,
    zone_overrides: HashMap<String, [Option<String>; 6]>,
}

/// Resolved time-zone formatting strings, metazone names, and exemplar city names for one locale.
#[derive(Clone, Debug)]
pub struct TimeZoneLocaleData {
    pub gmt_format: String,
    pub gmt_zero_format: String,
    pub hour_format: String,
    pub region_format: String,
    pub region_standard: String,
    pub region_daylight: String,
    pub fallback_format: String,
    pub metazones: HashMap<String, [Option<String>; 6]>,
    pub exemplar_cities: HashMap<String, String>,
    pub zone_overrides: HashMap<String, [Option<String>; 6]>,
}

/// Returns the localized display name for an `NSLocale` key (`kCFLocaleLanguageCodeKey`, etc.).
pub fn display_name_for(viewer_locale: &str, key: &str, value: &str) -> Option<String> {
    match key {
        "kCFLocaleLanguageCodeKey" => {
            let base = split_locale(value).language;
            lookup_section(viewer_locale, Section::Languages, &base)
        }
        "kCFLocaleCountryCodeKey" => {
            let code = value.to_ascii_uppercase();
            let viewer = split_locale(viewer_locale);
            if let Some(ios_country) = super::ios_names::country_name(
                &viewer.language,
                viewer.script.as_deref(),
                viewer.region.as_deref(),
                &code,
            ) {
                return Some(ios_country.to_string());
            }
            if matches!(code.as_str(), "HK" | "MO" | "PS") {
                lookup_section(viewer_locale, Section::TerritoryShorts, &code)
                    .or_else(|| lookup_section(viewer_locale, Section::Territories, &code))
            } else {
                lookup_section(viewer_locale, Section::Territories, &code)
                    .or_else(|| lookup_section(viewer_locale, Section::TerritoryVariants, &code))
            }
        }
        "kCFLocaleScriptCodeKey" => {
            let code = titlecase_script(value);
            lookup_section(viewer_locale, Section::Scripts, &code)
        }
        "currency" | "kCFLocaleCurrencyCodeKey" => {
            let code = value.to_ascii_uppercase();
            let info = currency_info_for(viewer_locale, &code);
            (info.display_name != code).then_some(info.display_name)
        }
        "kCFLocaleCurrencySymbolKey" => {
            let code = value.to_ascii_uppercase();
            Some(currency_info_for(viewer_locale, &code).symbol)
        }
        "kCFLocaleCalendarKey" | "calendar" => {
            lookup_section(viewer_locale, Section::Calendars, &value.to_ascii_lowercase())
        }
        "kCFLocaleIdentifierKey" => format_identifier_display_name(viewer_locale, value),
        _ => None,
    }
}

/// Returns a sorted list of all known ISO language codes from the English CLDR name table.
pub fn iso_language_codes() -> Vec<String> {
    let Some(english) = raw_locale_names("en") else {
        return Vec::new();
    };
    let mut codes: Vec<String> = english
        .languages
        .keys()
        .filter(|code| !code.contains('-') && !code.contains('_'))
        .cloned()
        .collect();
    codes.sort();
    codes
}

/// Returns a sorted list of all 2-letter ISO country codes from the English CLDR territory table.
pub fn iso_country_codes() -> Vec<String> {
    let Some(english) = raw_locale_names("en") else {
        return Vec::new();
    };
    let mut codes: Vec<String> = english
        .territories
        .keys()
        .filter(|code| code.len() == 2 && code.chars().all(|character| character.is_ascii_alphabetic()))
        .cloned()
        .collect();
    codes.sort();
    codes
}

/// Returns a sorted list of all active ISO currency codes from supplemental data.
pub fn iso_currency_codes() -> Vec<String> {
    let mut codes: Vec<String> = supplemental().currency_regions.values().cloned().collect();
    for code in supplemental().currency_fractions.keys() {
        codes.push(code.clone());
    }
    codes.sort();
    codes.dedup();
    codes
}

/// Formats a time-zone name in `locale_id` for IANA `zone_name` (`short_width`: `z` vs `zzzz`).
pub fn localized_zone_text(
    locale_id: &str,
    zone_name: &str,
    offset_seconds: i64,
    is_daylight: bool,
    generic: bool,
    short_width: bool,
) -> String {
    let tz_data = time_zone_locale_data(locale_id);
    let slot_index = match (short_width, generic, is_daylight) {
        (false, true, _) => 2,
        (false, false, true) => 1,
        (false, false, false) => 0,
        (true, true, _) => 5,
        (true, false, true) => 4,
        (true, false, false) => 3,
    };
    let linked = super::supplemental::zone_link_target(zone_name);
    if let Some(name) = tz_data
        .zone_overrides
        .get(zone_name)
        .and_then(|slots| slots[slot_index].as_deref())
        .or_else(|| {
            linked.and_then(|target| {
                tz_data
                    .zone_overrides
                    .get(target)
                    .and_then(|slots| slots[slot_index].as_deref())
            })
        })
    {
        return name.to_string();
    }
    if let Some(metazone) = super::supplemental::metazone_for_zone(zone_name) {
        if let Some(slots) = tz_data.metazones.get(metazone) {
            if let Some(name) = &slots[slot_index] {
                return name.clone();
            }
            if !short_width && !generic {
                if let Some(fallback_generic) = &slots[2] {
                    return fallback_generic.clone();
                }
            }
        }
    }
    format_localized_gmt_offset(locale_id, &tz_data, offset_seconds, short_width)
}

/// Returns the localized CLDR `exemplarCity` name for IANA `zone_name` (`VVV` field).
pub fn localized_exemplar_city(locale_id: &str, zone_name: &str) -> String {
    let tz_data = time_zone_locale_data(locale_id);
    if let Some(city) = tz_data.exemplar_cities.get(zone_name).or_else(|| {
        super::supplemental::zone_link_target(zone_name).and_then(|target| tz_data.exemplar_cities.get(target))
    }) {
        return city.clone();
    }
    let resolved = super::supplemental::zone_link_target(zone_name).unwrap_or(zone_name);
    if let Some((_, city)) = resolved.rsplit_once('/') {
        return city.replace('_', " ");
    }
    tz_data
        .exemplar_cities
        .get("Etc/Unknown")
        .cloned()
        .unwrap_or_else(|| "Unknown City".into())
}

/// Multi-zone territories whose generic location names use the city instead of the country.
const MULTI_ZONE_TERRITORIES: &[&str] = &[
    "US", "CA", "BR", "RU", "AU", "MX", "ID", "AR", "KZ", "MN", "CD", "CL", "EC", "GL", "FM", "KI", "PF", "PG", "UM",
    "AQ",
];

/// Minor island/exclave zones that use their city name even when their country's main zone uses the country name.
const SECONDARY_CITY_ZONES: &[&str] = &[
    "Atlantic/Azores",
    "Atlantic/Madeira",
    "Atlantic/Canary",
    "Africa/Ceuta",
    "Pacific/Chatham",
    "Asia/Urumqi",
    "Europe/Busingen",
];

/// Formats the localized generic location name (`VVVV` field) using CLDR `regionFormat`,
/// `fallbackFormat`, and `exemplarCity`.
pub fn localized_location_zone(locale_id: &str, zone_name: &str, offset_seconds: i64) -> String {
    let tz_data = time_zone_locale_data(locale_id);
    let canonical = super::supplemental::zone_link_target(zone_name).unwrap_or(zone_name);
    if let Some(territory) = super::supplemental::zone_territory(canonical) {
        let use_city_name = MULTI_ZONE_TERRITORIES.contains(&territory) || SECONDARY_CITY_ZONES.contains(&canonical);
        if use_city_name {
            let city = localized_exemplar_city(locale_id, canonical);
            return tz_data.region_format.replace("{0}", &city);
        }
        if let Some(country_name) = display_name_for(locale_id, "kCFLocaleCountryCodeKey", territory) {
            return tz_data.region_format.replace("{0}", &country_name);
        }
    }
    if canonical.contains('/') {
        let city = localized_exemplar_city(locale_id, canonical);
        return tz_data.region_format.replace("{0}", &city);
    }
    format_localized_gmt_offset(locale_id, &tz_data, offset_seconds, false)
}

/// Formats `GMT+5` / `UTC−5` / `غرينتش-٥` according to the locale's CLDR `gmtFormat` and digits.
pub fn format_localized_gmt_offset(
    locale_id: &str,
    tz_data: &TimeZoneLocaleData,
    offset_seconds: i64,
    short_width: bool,
) -> String {
    if offset_seconds == 0 {
        return tz_data.gmt_zero_format.clone();
    }
    let digits = number_locale_data(locale_id).digits;
    let (positive_pattern, negative_pattern) = tz_data
        .hour_format
        .split_once(';')
        .unwrap_or((&tz_data.hour_format, ""));
    let active_pattern = if offset_seconds < 0 && !negative_pattern.is_empty() {
        negative_pattern
    } else {
        positive_pattern
    };
    let total_minutes = (offset_seconds.abs() + 30) / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    let sign_prefix = active_pattern
        .split('H')
        .next()
        .unwrap_or(if offset_seconds < 0 { "-" } else { "+" });
    let body = if short_width && minutes == 0 {
        format!("{sign_prefix}{}", to_locale_digits(&hours.to_string(), &digits))
    } else {
        let separator = if active_pattern.contains('.') { "." } else { ":" };
        let hour_text = if active_pattern.contains("HH") && !short_width {
            format!("{hours:02}")
        } else {
            hours.to_string()
        };
        let minute_text = format!("{minutes:02}");
        format!(
            "{sign_prefix}{}{separator}{}",
            to_locale_digits(&hour_text, &digits),
            to_locale_digits(&minute_text, &digits)
        )
    };
    tz_data.gmt_format.replace("{0}", &body)
}

const MAX_RESOLVED_CACHE: usize = 128;

/// Returns the lazily resolved `TimeZoneLocaleData` for `locale_id`.
pub fn time_zone_locale_data(locale_id: &str) -> Arc<TimeZoneLocaleData> {
    static RESOLVED_CACHE: OnceLock<Mutex<HashMap<String, Arc<TimeZoneLocaleData>>>> = OnceLock::new();
    let store = timezones_store();
    let mut chain = locale_chain(locale_id);
    let cache_key = chain
        .iter()
        .find(|tag| store.has_locale(tag))
        .cloned()
        .unwrap_or_else(|| "und".to_string());
    let cache = RESOLVED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&cache_key)
    {
        return Arc::clone(found);
    }

    let mut data = TimeZoneLocaleData {
        gmt_format: "GMT{0}".into(),
        gmt_zero_format: "GMT".into(),
        hour_format: "+HH:mm;-HH:mm".into(),
        region_format: "{0} Time".into(),
        region_standard: "{0} Standard Time".into(),
        region_daylight: "{0} Daylight Time".into(),
        fallback_format: "{1} ({0})".into(),
        metazones: HashMap::new(),
        exemplar_cities: HashMap::new(),
        zone_overrides: HashMap::new(),
    };
    chain.reverse();
    for tag in &chain {
        if let Some(raw) = raw_locale_timezones(tag) {
            if let Some(value) = &raw.gmt_format {
                data.gmt_format = value.clone();
            }
            if let Some(value) = &raw.gmt_zero_format {
                data.gmt_zero_format = value.clone();
            }
            if let Some(value) = &raw.hour_format {
                data.hour_format = value.clone();
            }
            if let Some(value) = &raw.region_format {
                data.region_format = value.clone();
            }
            if let Some(value) = &raw.region_standard {
                data.region_standard = value.clone();
            }
            if let Some(value) = &raw.region_daylight {
                data.region_daylight = value.clone();
            }
            if let Some(value) = &raw.fallback_format {
                data.fallback_format = value.clone();
            }
            for (metazone, slots) in &raw.metazones {
                let target = data.metazones.entry(metazone.clone()).or_default();
                for (index, slot) in slots.iter().enumerate() {
                    if let Some(text) = slot {
                        target[index] = if text == SUPPRESSED_SENTINEL {
                            None
                        } else {
                            Some(text.clone())
                        };
                    }
                }
            }
            for (zone_id, city) in &raw.exemplar_cities {
                data.exemplar_cities.insert(zone_id.clone(), city.clone());
            }
            for (zone_id, slots) in &raw.zone_overrides {
                let target = data.zone_overrides.entry(zone_id.clone()).or_default();
                for (index, slot) in slots.iter().enumerate() {
                    if let Some(text) = slot {
                        target[index] = if text == SUPPRESSED_SENTINEL {
                            None
                        } else {
                            Some(text.clone())
                        };
                    }
                }
            }
        }
    }

    let shared = Arc::new(data);
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= MAX_RESOLVED_CACHE {
        guard.clear();
    }
    guard.insert(cache_key, Arc::clone(&shared));
    shared
}

#[derive(Clone, Copy)]
enum Section {
    Languages,
    Territories,
    Scripts,
    Calendars,
    TerritoryVariants,
    TerritoryShorts,
    LanguageMenus,
}

fn names_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(NAMES_BYTES))
}

fn timezones_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(TIMEZONES_BYTES))
}

fn raw_locale_names(locale_tag: &str) -> Option<Arc<RawLocaleNames>> {
    let store = names_store();
    if !store.has_locale(locale_tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<RawLocaleNames>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(locale_tag)
    {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(locale_tag, decode_locale_names)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(locale_tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn raw_locale_timezones(locale_tag: &str) -> Option<Arc<RawTimeZoneLocale>> {
    let store = timezones_store();
    if !store.has_locale(locale_tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<RawTimeZoneLocale>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(locale_tag)
    {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(locale_tag, decode_locale_timezones)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(locale_tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn decode_locale_names(payload: &[u8]) -> RawLocaleNames {
    let mut reader = BinaryReader::new(payload);
    let mut data = RawLocaleNames::default();
    loop {
        match reader.read_u8() {
            0 => break,
            1 => data.locale_pattern = Some(reader.read_text()),
            2 => data.locale_separator = Some(reader.read_text()),
            3 => data.locale_key_type_pattern = Some(reader.read_text()),
            4 => data.languages = reader.read_string_map(),
            5 => data.territories = reader.read_string_map(),
            6 => data.scripts = reader.read_string_map(),
            7 => data.calendars = reader.read_string_map(),
            8 => data.territory_variants = reader.read_string_map(),
            9 => data.territory_shorts = reader.read_string_map(),
            10 => data.language_menus = reader.read_string_map(),
            _ => break,
        }
    }
    data
}

fn decode_locale_timezones(payload: &[u8]) -> RawTimeZoneLocale {
    let mut reader = BinaryReader::new(payload);
    let mut data = RawTimeZoneLocale::default();
    loop {
        match reader.read_u8() {
            0 => break,
            1 => data.gmt_format = Some(reader.read_text()),
            2 => data.gmt_zero_format = Some(reader.read_text()),
            3 => data.hour_format = Some(reader.read_text()),
            4 => data.region_format = Some(reader.read_text()),
            5 => data.region_standard = Some(reader.read_text()),
            6 => data.region_daylight = Some(reader.read_text()),
            7 => data.fallback_format = Some(reader.read_text()),
            8 => {
                let count = reader.read_varint();
                for _ in 0..count {
                    let metazone = reader.read_text();
                    let mask = reader.read_u8();
                    let mut slots: [Option<String>; 6] = Default::default();
                    for (index, slot) in slots.iter_mut().enumerate() {
                        if mask & (1 << index) != 0 {
                            *slot = Some(reader.read_text());
                        }
                    }
                    data.metazones.insert(metazone, slots);
                }
            }
            9 => data.exemplar_cities = reader.read_string_map(),
            10 => {
                let count = reader.read_varint();
                for _ in 0..count {
                    let zone_id = reader.read_text();
                    let mask = reader.read_u8();
                    let mut slots: [Option<String>; 6] = Default::default();
                    for (index, slot) in slots.iter_mut().enumerate() {
                        if mask & (1 << index) != 0 {
                            *slot = Some(reader.read_text());
                        }
                    }
                    data.zone_overrides.insert(zone_id, slots);
                }
            }
            _ => break,
        }
    }
    data
}

fn lookup_section(viewer_locale: &str, section: Section, key: &str) -> Option<String> {
    for tag in locale_chain(viewer_locale) {
        if let Some(raw) = raw_locale_names(&tag) {
            let table = match section {
                Section::Languages => &raw.languages,
                Section::Territories => &raw.territories,
                Section::Scripts => &raw.scripts,
                Section::Calendars => &raw.calendars,
                Section::TerritoryVariants => &raw.territory_variants,
                Section::TerritoryShorts => &raw.territory_shorts,
                Section::LanguageMenus => &raw.language_menus,
            };
            if let Some(found) = table.get(key) {
                return Some(found.clone());
            }
        }
    }
    None
}

fn locale_display_patterns(viewer_locale: &str) -> (String, String) {
    let viewer_language = split_locale(viewer_locale).language;
    let mut pattern: Option<String> =
        super::ios_names::locale_display_pattern(&viewer_language).map(ToString::to_string);
    let mut separator: Option<String> = None;
    for tag in locale_chain(viewer_locale) {
        if let Some(raw) = raw_locale_names(&tag) {
            if pattern.is_none() {
                pattern = raw.locale_pattern.clone();
            }
            if separator.is_none() {
                separator = raw.locale_separator.clone();
            }
            if pattern.is_some() && separator.is_some() {
                break;
            }
        }
    }
    (
        pattern.unwrap_or_else(|| "{0} ({1})".into()),
        separator.unwrap_or_else(|| "{0}, {1}".into()),
    )
}

fn format_identifier_display_name(viewer_locale: &str, identifier: &str) -> Option<String> {
    let parts = split_locale(identifier);
    if parts.language.is_empty() {
        return None;
    }
    let viewer_language = split_locale(viewer_locale).language;
    let mut base_name: Option<String> = None;
    let mut used_script = false;
    if let Some(script) = &parts.script {
        let compound_key = format!("{}-{script}", parts.language);
        let compound = super::ios_names::compound_language_name(&viewer_language, &compound_key)
            .map(ToString::to_string)
            .or_else(|| lookup_section(viewer_locale, Section::LanguageMenus, &compound_key))
            .or_else(|| lookup_section(viewer_locale, Section::Languages, &compound_key));
        if let Some(found) = compound {
            base_name = Some(found);
            used_script = true;
        }
    }
    let language_name = match base_name {
        Some(name) => name,
        None => lookup_section(viewer_locale, Section::Languages, &parts.language)?,
    };
    let mut qualifiers = Vec::new();
    if !used_script {
        if let Some(script) = &parts.script {
            qualifiers.push(lookup_section(viewer_locale, Section::Scripts, script).unwrap_or_else(|| script.clone()));
        }
    }
    if let Some(region) = &parts.region {
        qualifiers
            .push(display_name_for(viewer_locale, "kCFLocaleCountryCodeKey", region).unwrap_or_else(|| region.clone()));
    }
    if qualifiers.is_empty() {
        return Some(language_name);
    }
    let (pattern, separator) = locale_display_patterns(viewer_locale);
    let mut joined = qualifiers[0].clone();
    for item in &qualifiers[1..] {
        joined = separator.replace("{0}", &joined).replace("{1}", item);
    }
    if let Some((prefix, suffix)) = pattern.split_once("{1}") {
        if let Some((_, open)) = prefix.split_once("{0}") {
            if !open.is_empty() && !suffix.is_empty() && language_name.contains(open) && language_name.ends_with(suffix)
            {
                let without_close = &language_name[..language_name.len() - suffix.len()];
                let merged = separator.replace("{0}", without_close).replace("{1}", &joined);
                return Some(format!("{merged}{suffix}"));
            }
        }
    }
    Some(pattern.replace("{0}", &language_name).replace("{1}", &joined))
}

fn titlecase_script(script: &str) -> String {
    let mut chars = script.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str().to_ascii_lowercase()),
        None => String::new(),
    }
}
