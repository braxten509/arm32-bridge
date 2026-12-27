//! Localized CLDR date/time symbols, style patterns, skeleton template matching, and intervals.
//!
//! Used by `core_data::dates` (`NSDateFormatter`, `NSCalendar` symbol lists) and
//! `services::everyday::friendly_texts` (`NSDateIntervalFormatter`).
//!
//! Uses `super::reader` for lazy decoding of `dates.bin` and `super::supplemental` for hour
//! cycles and day-period rules.
//!
//! Main parts, in order: embedded table, `CalendarDateData` types, public lookup and UTS #35
//! skeleton/interval matchers, and private decoding helpers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::locale_chain;
use super::reader::{BinaryReader, BlockStore};

pub use super::date_templates::{format_from_template, interval_pattern_parts};

const DATES_BYTES: &[u8] = include_bytes!("dates.bin");

/// Resolved date formatting tables for one `(locale, calendar)` pair.
#[derive(Clone, Debug)]
pub struct CalendarDateData {
    pub date_formats: [String; 4],
    pub time_formats: [String; 4],
    pub date_time_formats: [String; 4],
    pub date_time_at_formats: [Option<String>; 4],
    /// Indexed by `context (0=format, 1=standalone) * 3 + width (0=wide, 1=abbr, 2=narrow)`.
    pub months: [HashMap<u8, String>; 6],
    /// Indexed by `context (0=format, 1=standalone) * 4 + width (0=wide, 1=abbr, 2=short, 3=narrow)`.
    pub days: [[String; 7]; 8],
    /// Indexed by `context (0=format, 1=standalone) * 2 + width (0=wide, 1=abbr)`.
    pub quarters: [[String; 4]; 4],
    /// Indexed by `width (0=abbr, 1=wide, 2=narrow)`.
    pub eras: [HashMap<u32, String>; 3],
    /// Indexed by `context (0=format, 1=standalone) * 3 + width (0=abbr, 1=wide, 2=narrow)`.
    pub day_periods: [HashMap<u8, String>; 6],
    pub available_formats: HashMap<String, String>,
    pub interval_fallback: String,
    pub interval_formats: HashMap<(String, char), String>,
}

impl Default for CalendarDateData {
    fn default() -> CalendarDateData {
        CalendarDateData {
            date_formats: Default::default(),
            time_formats: Default::default(),
            date_time_formats: [
                "{1}, {0}".into(),
                "{1}, {0}".into(),
                "{1}, {0}".into(),
                "{1}, {0}".into(),
            ],
            date_time_at_formats: [None, None, None, None],
            months: Default::default(),
            days: Default::default(),
            quarters: Default::default(),
            eras: Default::default(),
            day_periods: Default::default(),
            available_formats: HashMap::new(),
            interval_fallback: "{0} \u{2013} {1}".into(),
            interval_formats: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct RawCalendarDiff {
    date_formats: [Option<String>; 4],
    time_formats: [Option<String>; 4],
    date_time_formats: [Option<String>; 4],
    date_time_at_formats: [Option<String>; 4],
    months: Vec<(usize, HashMap<u8, String>)>,
    days: Vec<(usize, [String; 7])>,
    quarters: Vec<(usize, [String; 4])>,
    eras: Vec<(usize, HashMap<u32, String>)>,
    day_periods: Vec<(usize, HashMap<u8, String>)>,
    available_formats: HashMap<String, String>,
    interval_fallback: Option<String>,
    interval_formats: HashMap<(String, char), String>,
}

/// Maps an Apple calendar identifier to its compact table ID (`0 = gregorian`).
pub fn calendar_id_of(calendar_name: &str) -> u8 {
    match calendar_name {
        "buddhist" => 1,
        "japanese" => 2,
        "hebrew" => 3,
        "islamic" => 4,
        "islamic-civil" => 5,
        "islamic-tbla" => 6,
        "islamic-umalqura" => 7,
        "persian" => 8,
        "chinese" => 9,
        "indian" => 10,
        "coptic" => 11,
        "ethiopic" | "ethiopic-amete-alem" => 12,
        "dangi" => 13,
        _ => 0,
    }
}

const MAX_RESOLVED_CACHE: usize = 128;

/// Returns the lazily resolved and cached `CalendarDateData` for `(locale_id, calendar_name)`.
pub fn calendar_date_data(locale_id: &str, calendar_name: &str) -> Arc<CalendarDateData> {
    static RESOLVED_CACHE: OnceLock<Mutex<HashMap<(String, u8), Arc<CalendarDateData>>>> = OnceLock::new();
    let calendar_id = calendar_id_of(calendar_name);
    let store = dates_store();
    let mut chain = locale_chain(locale_id);
    let effective_tag = chain
        .iter()
        .find(|tag| store.has_locale(tag))
        .cloned()
        .unwrap_or_else(|| "und".to_string());
    let parts = super::split_locale(locale_id);
    let has_override = has_ios_calendar_override(&parts.language, parts.region.as_deref(), calendar_name);
    let cache_tag = if has_override {
        match parts.region.as_deref() {
            Some(region) => format!("{}-{region}", parts.language),
            None => parts.language.clone(),
        }
    } else {
        effective_tag
    };
    let cache_key = (cache_tag, calendar_id);
    let cache = RESOLVED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&cache_key)
    {
        return Arc::clone(found);
    }

    let mut merged = CalendarDateData::default();
    chain.reverse();
    for tag in &chain {
        if let Some(raw_map) = raw_locale_calendars(tag) {
            if let Some(gregorian) = raw_map.get(&0) {
                apply_calendar_diff(&mut merged, gregorian);
            }
            if matches!(calendar_id, 5..=7) {
                if let Some(islamic) = raw_map.get(&4) {
                    apply_calendar_diff(&mut merged, islamic);
                }
            }
            if calendar_id != 0 {
                if let Some(specific) = raw_map.get(&calendar_id) {
                    apply_calendar_diff(&mut merged, specific);
                }
            }
        }
    }

    apply_ios_calendar_overrides(&mut merged, &parts.language, parts.region.as_deref(), calendar_name);

    let shared = Arc::new(merged);
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= MAX_RESOLVED_CACHE {
        guard.clear();
    }
    guard.insert(cache_key, Arc::clone(&shared));
    shared
}

/// Resolves the UTS #35 pattern for `NSDateFormatter` date and time styles (`0..=4`).
pub fn style_pattern_for(locale_id: &str, calendar_name: &str, date_style: i64, time_style: i64) -> String {
    if super::is_posix_locale(locale_id) {
        return english_posix_style_pattern(date_style, time_style);
    }
    let parts = super::split_locale(locale_id);
    let data = calendar_date_data(locale_id, calendar_name);
    let date_pattern = usize::try_from(date_style - 1)
        .ok()
        .and_then(|index| data.date_formats.get(index))
        .map(String::as_str)
        .unwrap_or("");
    let time_pattern = usize::try_from(time_style - 1)
        .ok()
        .and_then(|index| data.time_formats.get(index))
        .map(String::as_str)
        .unwrap_or("");
    match (date_pattern.is_empty(), time_pattern.is_empty()) {
        (false, false) => {
            let joiner = super::ios_defaults::ios_date_time_joiner(
                &parts.language,
                date_style,
                &data.date_time_at_formats,
                &data.date_time_formats,
            );
            joiner.replace("{1}", date_pattern).replace("{0}", time_pattern)
        }
        (false, true) => date_pattern.to_string(),
        (true, false) => time_pattern.to_string(),
        (true, true) => String::new(),
    }
}

fn has_ios_calendar_override(language: &str, region: Option<&str>, calendar_name: &str) -> bool {
    (1..=4).any(|style| {
        super::ios_defaults::ios_date_pattern(language, region, calendar_name, style).is_some()
            || super::ios_defaults::ios_time_pattern(language, region, style).is_some()
    }) || super::ios_defaults::ios_am_pm(language, region).is_some()
        || super::ios_defaults::ios_short_months(language, region, calendar_name, false).is_some()
        || super::ios_defaults::ios_short_months(language, region, calendar_name, true).is_some()
        || super::ios_defaults::ios_weekdays(language, region, 1).is_some()
        || super::ios_defaults::ios_weekdays(language, region, 3).is_some()
        || super::ios_defaults::ios_quarters(language, region, 0).is_some()
        || super::ios_defaults::ios_quarters(language, region, 1).is_some()
        || matches!(language, "th" | "de" | "cs" | "sk" | "hr" | "da" | "es")
}

fn apply_ios_calendar_overrides(
    merged: &mut CalendarDateData,
    language: &str,
    region: Option<&str>,
    calendar_name: &str,
) {
    for style in 1..=4 {
        let index = (style - 1) as usize;
        if let Some(pattern) = super::ios_defaults::ios_date_pattern(language, region, calendar_name, style) {
            merged.date_formats[index] = pattern.to_string();
        }
        if let Some(pattern) = super::ios_defaults::ios_time_pattern(language, region, style) {
            merged.time_formats[index] = pattern.to_string();
        }
    }
    if let Some((am, pm)) = super::ios_defaults::ios_am_pm(language, region) {
        for group in [0usize, 3] {
            merged.day_periods[group].insert(0, am.to_string());
            merged.day_periods[group].insert(1, pm.to_string());
        }
    }
    for (standalone, group) in [(false, 1usize), (true, 4usize)] {
        if let Some(months) = super::ios_defaults::ios_short_months(language, region, calendar_name, standalone) {
            for (index, name) in months.iter().enumerate() {
                merged.months[group].insert((index + 1) as u8, (*name).to_string());
            }
        }
    }
    for width_index in [1usize, 3] {
        if let Some(days) = super::ios_defaults::ios_weekdays(language, region, width_index) {
            let owned = days.map(ToString::to_string);
            merged.days[width_index] = owned.clone();
            merged.days[4 + width_index] = owned;
        }
    }
    for width_index in [0usize, 1] {
        if let Some(quarters) = super::ios_defaults::ios_quarters(language, region, width_index) {
            let owned = quarters.map(ToString::to_string);
            merged.quarters[width_index] = owned.clone();
            merged.quarters[2 + width_index] = owned;
        }
    }
    apply_ios_available_format_overrides(merged, language, region, calendar_name);
}

fn apply_ios_available_format_overrides(
    merged: &mut CalendarDateData,
    language: &str,
    region: Option<&str>,
    calendar_name: &str,
) {
    if language == "fr" && region == Some("CA") {
        for value in merged.available_formats.values_mut() {
            if value.contains(" 'h' ") {
                *value = value.replace(" 'h' ", ":").replace(" 'min' ", ":").replace(" 's'", "");
            }
        }
    }
    if language == "bg" {
        for value in merged.available_formats.values_mut() {
            if value.contains(" 'ч'.") {
                *value = value.replace(" 'ч'.", "");
            }
        }
        merged.available_formats.insert("Hm".into(), "H:mm".into());
        merged.available_formats.insert("Hms".into(), "H:mm:ss".into());
    }
    if language == "th" {
        for value in merged.available_formats.values_mut() {
            if value.ends_with(" 'น'.") {
                *value = value.trim_end_matches(" 'น'.").to_string();
            } else if value.ends_with(" น.") {
                *value = value.trim_end_matches(" น.").to_string();
            }
        }
    }
    if language == "ar" {
        for value in merged.available_formats.values_mut() {
            if value.contains(" a") && !value.contains("\u{00A0}a") {
                *value = value.replace(" a", "\u{00A0}a");
            }
        }
    }
    let mut set = |key: &str, value: &str| {
        merged.available_formats.insert(key.to_string(), value.to_string());
    };
    if language == "ar" && calendar_name == "islamic-umalqura" {
        set("GyMMMd", "d MMM، y G");
        set("GyMd", "d MMM، y G");
        set("GyMMMMEEEEd", "EEEE، d MMMM، y G");
        set("GyM", "MMM، y G");
        set("GyMMMM", "MMMM، y G");
        set("GyQQQ", "QQQ y G");
        set("Md", "d MMM");
    }
    match (language, region) {
        ("en", Some("AU")) => {
            set("yM", "M/y");
            set("yMd", "d/M/y");
        }
        ("de", _) => {
            set("yM", "M.y");
            set("EHm", "EEE HH:mm");
        }
        ("es", Some("MX")) => set("Hm", "H:mm"),
        ("da", _) => set("E", "EEE"),
        ("cs", _) => {
            set("yMMMd", "d.\u{202F}M.\u{202F}y");
            set("MMMd", "d.\u{202F}M.");
            set("Md", "d.\u{202F}M.");
            set("yMd", "d.\u{202F}M.\u{202F}y");
        }
        ("sk", _) => {
            set("yMMMd", "d.\u{202F}M.\u{202F}y");
            set("MMMd", "d.\u{202F}M.");
            set("Md", "d.\u{202F}M.");
            set("yMd", "d.\u{202F}M.\u{202F}y");
            set("yM", "M. y");
            set("yMMMMEEEEd", "EEEE, d. MMMM y");
        }
        ("hr", _) => {
            set("Md", "dd.MM.");
            set("yM", "MM.y.");
        }
        ("ja", _) => {
            set("yMMMMEEEEd", "y年M月d日 EEEE");
            set("MMMMEEEEd", "M月d日 EEEE");
            set("MMMEEEEd", "M月d日 EEEE");
            set("EHm", "EEE H:mm");
        }
        ("zh", Some("TW")) => {
            set("hm", "ah:mm");
            set("hms", "ah:mm:ss");
            set("Ehm", "EEE ah:mm");
            set("yMMMMEEEEd", "y年M月d日 EEEE");
        }
        ("zh", _) => {
            set("yMMMMEEEEd", "y年M月d日 EEEE");
            set("MMMMEEEEd", "M月d日 EEEE");
            set("MMMEEEEd", "M月d日 EEEE");
        }
        _ => {}
    }
}

fn dates_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(DATES_BYTES))
}

fn raw_locale_calendars(locale_tag: &str) -> Option<Arc<HashMap<u8, RawCalendarDiff>>> {
    let store = dates_store();
    if !store.has_locale(locale_tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<HashMap<u8, RawCalendarDiff>>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(locale_tag)
    {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(locale_tag, decode_locale_calendars)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(locale_tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn decode_locale_calendars(payload: &[u8]) -> HashMap<u8, RawCalendarDiff> {
    let mut reader = BinaryReader::new(payload);
    let count = reader.read_varint();
    let mut calendars = HashMap::with_capacity(count);
    for _ in 0..count {
        let calendar_id = reader.read_u8();
        let mut diff = RawCalendarDiff::default();
        loop {
            let field_tag = reader.read_u8();
            match field_tag {
                0 => break,
                1..=4 => {
                    let mask = reader.read_u8();
                    let target = match field_tag {
                        1 => &mut diff.date_formats,
                        2 => &mut diff.time_formats,
                        3 => &mut diff.date_time_formats,
                        _ => &mut diff.date_time_at_formats,
                    };
                    for (index, slot) in target.iter_mut().enumerate() {
                        if mask & (1 << index) != 0 {
                            *slot = Some(reader.read_text());
                        }
                    }
                }
                5 => {
                    let group_id = reader.read_u8() as usize;
                    let entry_count = reader.read_varint();
                    let mut map = HashMap::with_capacity(entry_count);
                    for _ in 0..entry_count {
                        let month_number = reader.read_u8();
                        let name = reader.read_text();
                        map.insert(month_number, name);
                    }
                    diff.months.push((group_id, map));
                }
                6 => {
                    let group_id = reader.read_u8() as usize;
                    let names = [
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                    ];
                    diff.days.push((group_id, names));
                }
                7 => {
                    let group_id = reader.read_u8() as usize;
                    let names = [
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                        reader.read_text(),
                    ];
                    diff.quarters.push((group_id, names));
                }
                8 => {
                    let width_id = reader.read_u8() as usize;
                    let entry_count = reader.read_varint();
                    let mut map = HashMap::with_capacity(entry_count);
                    for _ in 0..entry_count {
                        let era_number = reader.read_varint() as u32;
                        let name = reader.read_text();
                        map.insert(era_number, name);
                    }
                    diff.eras.push((width_id, map));
                }
                9 => {
                    let group_id = reader.read_u8() as usize;
                    let entry_count = reader.read_varint();
                    let mut map = HashMap::with_capacity(entry_count);
                    for _ in 0..entry_count {
                        let period_id = reader.read_u8();
                        let name = reader.read_text();
                        map.insert(period_id, name);
                    }
                    diff.day_periods.push((group_id, map));
                }
                10 => {
                    diff.available_formats = reader.read_string_map();
                }
                11 => {
                    diff.interval_fallback = Some(reader.read_text());
                }
                12 => {
                    let entry_count = reader.read_varint();
                    for _ in 0..entry_count {
                        let skeleton = reader.read_text();
                        let letter = reader.read_u8() as char;
                        let pattern = reader.read_text();
                        diff.interval_formats.insert((skeleton, letter), pattern);
                    }
                }
                _ => break,
            }
        }
        calendars.insert(calendar_id, diff);
    }
    calendars
}

fn apply_calendar_diff(target: &mut CalendarDateData, diff: &RawCalendarDiff) {
    for index in 0..4 {
        if let Some(value) = &diff.date_formats[index] {
            target.date_formats[index] = value.clone();
        }
        if let Some(value) = &diff.time_formats[index] {
            target.time_formats[index] = value.clone();
        }
        if let Some(value) = &diff.date_time_formats[index] {
            target.date_time_formats[index] = value.clone();
        }
        if let Some(value) = &diff.date_time_at_formats[index] {
            target.date_time_at_formats[index] = Some(value.clone());
        }
    }
    for (group_id, map) in &diff.months {
        if let Some(slot) = target.months.get_mut(*group_id) {
            slot.extend(map.iter().map(|(&month, name)| (month, name.clone())));
        }
    }
    for (group_id, names) in &diff.days {
        if let Some(slot) = target.days.get_mut(*group_id) {
            *slot = names.clone();
        }
    }
    for (group_id, names) in &diff.quarters {
        if let Some(slot) = target.quarters.get_mut(*group_id) {
            *slot = names.clone();
        }
    }
    for (width_id, map) in &diff.eras {
        if let Some(slot) = target.eras.get_mut(*width_id) {
            slot.extend(map.iter().map(|(&era, name)| (era, name.clone())));
        }
    }
    for (group_id, map) in &diff.day_periods {
        if let Some(slot) = target.day_periods.get_mut(*group_id) {
            slot.extend(map.iter().map(|(&period, name)| (period, name.clone())));
        }
    }
    for (skeleton, pattern) in &diff.available_formats {
        target.available_formats.insert(skeleton.clone(), pattern.clone());
    }
    if let Some(fallback) = &diff.interval_fallback {
        target.interval_fallback = fallback.clone();
    }
    for (key, pattern) in &diff.interval_formats {
        target.interval_formats.insert(key.clone(), pattern.clone());
    }
}

fn english_posix_style_pattern(date_style: i64, time_style: i64) -> String {
    let dates = ["", "M/d/yy", "MMM d, y", "MMMM d, y", "EEEE, MMMM d, y"];
    let times = ["", "h:mm a", "h:mm:ss a", "h:mm:ss a z", "h:mm:ss a zzzz"];
    let date_text = dates.get(date_style as usize).copied().unwrap_or("");
    let time_text = times.get(time_style as usize).copied().unwrap_or("");
    match (date_text.is_empty(), time_text.is_empty()) {
        (false, false) if date_style >= 2 => format!("{date_text} 'at' {time_text}"),
        (false, false) => format!("{date_text}, {time_text}"),
        (false, true) => date_text.to_string(),
        _ => time_text.to_string(),
    }
}
