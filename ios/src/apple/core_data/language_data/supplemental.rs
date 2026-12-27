//! Supplemental CLDR/ICU metadata shared across locales.
//!
//! Covers inheritance, weeks, currencies, duration units, list patterns, metazone offsets,
//! and Umm al-Qura / lunisolar calendar tables.
//!
//! Used by sibling modules in `core_data::language_data`, `core_data::files::locale`,
//! `core_data::dates`, `core_data::numbers`, `core_data::newer::durations`, and
//! `services::everyday::friendly_texts`.
//!
//! Uses `super::reader` to unpack `supplemental.bin` lazily on first access.
//!
//! Main parts, in order: embedded data and public constants, `SupplementalData` and calendar table
//! types, public `supplemental` accessor and lookup helpers, and binary decoding.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::reader::{decompress_brotli, BinaryReader};

const SUPPLEMENTAL_BYTES: &[u8] = include_bytes!("supplemental.bin");
const DEFAULT_UNCOMPRESSED_HINT: usize = 512 * 1024;

/// Measurement system codes matching `generate_language_tables.py`.
pub const MEASUREMENT_METRIC: u8 = 0;
pub const MEASUREMENT_US: u8 = 1;
pub const MEASUREMENT_UK: u8 = 2;

/// List pattern style codes matching `icu_language_extractors.py`.
pub const LIST_STYLE_STANDARD: u8 = 0;
pub const LIST_STYLE_UNIT: u8 = 1;
pub const LIST_STYLE_UNIT_SHORT: u8 = 2;
pub const LIST_STYLE_UNIT_NARROW: u8 = 3;

/// One CLDR day-period rule: `(period_id, start_minute, end_minute)`.
#[derive(Clone, Copy, Debug)]
pub struct DayPeriodRule {
    pub period_id: u8,
    pub start_minute: u16,
    pub end_minute: u16,
}

/// Compact ICU Umm al-Qura month-length table (1300..=1600 AH, Unicode-3.0).
#[derive(Clone, Debug)]
pub struct UmmAlQuraTable {
    pub epoch_days: i64,
    pub start_year: i64,
    pub month_masks: Vec<u16>,
}

/// One year entry in a Meeus astronomical lunisolar calendar table (Chinese / Dangi).
#[derive(Clone, Copy, Debug)]
pub struct LunisolarYear {
    pub new_year_days: i64,
    /// Bit `i` is set when month index `i` (0..12) has 30 days, else 29 days.
    pub month_mask: u16,
    /// `0` for common year, or `1..=12` for the duplicated leap month number.
    pub leap_month: u8,
}

/// Compact lunisolar calendar table covering consecutive years from `start_year`.
#[derive(Clone, Debug)]
pub struct LunisolarTable {
    pub start_year: i64,
    pub years: Vec<LunisolarYear>,
}

/// Decoded contents of `supplemental.bin`.
pub struct SupplementalData {
    pub parent_locales: HashMap<String, String>,
    pub likely_subtags: HashMap<String, String>,
    pub language_aliases: HashMap<String, String>,
    pub region_aliases: HashMap<String, String>,
    pub numbering_systems: HashMap<String, String>,
    pub first_day: HashMap<String, u8>,
    pub min_days: HashMap<String, u8>,
    pub weekends: HashMap<String, (u8, u8)>,
    pub time_data: HashMap<String, (String, String)>,
    pub measurement: HashMap<String, u8>,
    pub calendar_preference: HashMap<String, String>,
    pub currency_regions: HashMap<String, String>,
    pub currency_fractions: HashMap<String, (u8, u8)>,
    pub metazone_map: HashMap<String, String>,
    pub day_period_rules: HashMap<String, Vec<DayPeriodRule>>,
    pub quotes: HashMap<String, [String; 4]>,
    pub list_patterns: HashMap<String, HashMap<u8, [String; 4]>>,
    pub available_locales: Vec<String>,
    pub duration_units: HashMap<String, HashMap<u8, HashMap<u8, String>>>,
    pub metazone_offsets: HashMap<String, (i64, i64)>,
    pub metazone_golden: HashMap<String, String>,
    pub zone_links: HashMap<String, String>,
    pub zone_territories: HashMap<String, String>,
    pub umm_al_qura: UmmAlQuraTable,
    pub chinese_table: LunisolarTable,
    pub dangi_table: LunisolarTable,
}

/// Returns the lazily decoded `SupplementalData` singleton.
pub fn supplemental() -> &'static SupplementalData {
    static DATA: OnceLock<SupplementalData> = OnceLock::new();
    DATA.get_or_init(decode_supplemental)
}

/// Returns `(first_weekday, minimum_days_in_first_week)` for `locale_id`.
pub fn week_rules_for_locale(locale_id: &str) -> (i64, i64) {
    let parts = super::split_locale(locale_id);
    week_rules_for(parts.region.as_deref())
}

/// Returns `(first_weekday, minimum_days_in_first_week)` for `region` (1 = Sunday .. 7 = Saturday).
pub fn week_rules_for(region: Option<&str>) -> (i64, i64) {
    if let Some(rules) = super::ios_defaults::ios_week_rules(region) {
        return rules;
    }
    let data = supplemental();
    let code = region.unwrap_or("001");
    let first = i64::from(
        data.first_day
            .get(code)
            .or_else(|| data.first_day.get("001"))
            .copied()
            .unwrap_or(1),
    );
    let minimum = i64::from(
        data.min_days
            .get(code)
            .or_else(|| data.min_days.get("001"))
            .copied()
            .unwrap_or(1),
    );
    (first, minimum)
}

/// Returns `(weekend_start, weekend_end)` weekday numbers (1 = Sunday .. 7 = Saturday) for `region`.
pub fn weekend_for(region: Option<&str>) -> (i64, i64) {
    let data = supplemental();
    let code = region.unwrap_or("001");
    let (start, end) = data
        .weekends
        .get(code)
        .or_else(|| data.weekends.get("001"))
        .copied()
        .unwrap_or((7, 1));
    (i64::from(start), i64::from(end))
}

/// Returns `(uses_metric, measurement_system_label)` for `region`.
pub fn measurement_for(region: Option<&str>) -> (bool, &'static str) {
    let data = supplemental();
    let code = region.unwrap_or("001");
    match data.measurement.get(code).copied().unwrap_or(MEASUREMENT_METRIC) {
        MEASUREMENT_US => (false, "U.S."),
        MEASUREMENT_UK => (true, "U.K."),
        _ => (true, "Metric"),
    }
}

/// Returns the default Apple calendar identifier for `locale_id` (honoring `@calendar=`).
pub fn preferred_calendar_for_locale(locale_id: &str) -> String {
    let parts = super::split_locale(locale_id);
    if let Some(explicit) = parts.keyword("calendar") {
        if !explicit.is_empty() {
            return explicit.to_ascii_lowercase();
        }
    }
    if let Some(ios_calendar) = super::ios_defaults::ios_default_calendar(&parts.language, parts.region.as_deref()) {
        return ios_calendar.to_string();
    }
    preferred_calendar_for(parts.region.as_deref())
}

/// Returns the CLDR `001` golden IANA zone ID (e.g. `"America/New_York"`) for `metazone`, if any.
pub fn metazone_golden_zone(metazone: &str) -> Option<&'static str> {
    supplemental().metazone_golden.get(metazone).map(String::as_str)
}

/// Returns the canonical IANA target zone for an IANA link alias (e.g. `"CET"` -> `"Europe/Brussels"`).
pub fn zone_link_target(zone_id: &str) -> Option<&'static str> {
    supplemental().zone_links.get(zone_id).map(String::as_str)
}

/// Returns the CLDR metazone ID (e.g. `"America_Eastern"`) for canonical IANA `zone_id`, if any.
pub fn metazone_for_zone(zone_id: &str) -> Option<&'static str> {
    let data = supplemental();
    data.metazone_map
        .get(zone_id)
        .or_else(|| {
            data.zone_links
                .get(zone_id)
                .and_then(|target| data.metazone_map.get(target))
        })
        .map(String::as_str)
}

/// Returns the default calendar identifier for `region` from CLDR `calendarPreferenceData`.
pub fn preferred_calendar_for(region: Option<&str>) -> String {
    let data = supplemental();
    let code = region.unwrap_or("001");
    data.calendar_preference
        .get(code)
        .cloned()
        .unwrap_or_else(|| "gregorian".to_string())
}

/// Returns the preferred hour-cycle symbol (`"h"`, `"H"`, `"K"`, or `"k"`) for a locale.
pub fn preferred_hour_cycle(language: &str, region: Option<&str>) -> &'static str {
    let data = supplemental();
    let lookup = |key: &str| data.time_data.get(key).map(|(preferred, _)| preferred.as_str());
    let chosen = region
        .and_then(|code| {
            let underscore = format!("{language}_{code}");
            let hyphen = format!("{language}-{code}");
            lookup(&underscore).or_else(|| lookup(&hyphen)).or_else(|| lookup(code))
        })
        .or_else(|| lookup(language))
        .or_else(|| lookup("001"))
        .unwrap_or("H");
    match chosen.chars().next() {
        Some('h') => "h",
        Some('K') => "K",
        Some('k') => "k",
        _ => "H",
    }
}

/// Returns the primary active ISO currency code for `region`, if any.
pub fn currency_for_region(region: Option<&str>) -> Option<&'static str> {
    let code = region?;
    supplemental().currency_regions.get(code).map(String::as_str)
}

/// Returns the default decimal fraction digit count for ISO currency `code`.
pub fn currency_fraction_digits(code: &str) -> usize {
    let upper = code.to_ascii_uppercase();
    if let Some(digits) = super::ios_defaults::ios_currency_fraction_digits(&upper) {
        return digits;
    }
    let (standard, _) = supplemental().currency_fractions.get(&upper).copied().unwrap_or((2, 2));
    usize::from(standard)
}

/// Returns the 10-digit string for numbering system `system_name`, defaulting to ASCII `"0123456789"`.
pub fn numbering_digits(system_name: &str) -> &'static str {
    supplemental()
        .numbering_systems
        .get(system_name)
        .map(String::as_str)
        .unwrap_or("0123456789")
}

/// Resolves the quotation marks `[begin, end, alternate_begin, alternate_end]` for `locale_id`.
pub fn quotation_marks_for(locale_id: &str) -> [String; 4] {
    let parts = super::split_locale(locale_id);
    if let Some(marks) = super::ios_defaults::ios_quotation_marks(&parts.language) {
        return marks.map(ToString::to_string);
    }
    let data = supplemental();
    for tag in super::locale_chain(locale_id) {
        if let Some(marks) = data.quotes.get(&tag) {
            return marks.clone();
        }
    }
    data.quotes.get("und").expect("und quotation marks").clone()
}

/// Resolves standard list-joining templates `[pair, start, middle, end]` for `locale_id`.
pub fn list_patterns_for(locale_id: &str) -> [String; 4] {
    let parts = super::split_locale(locale_id);
    if let Some(patterns) = super::ios_defaults::ios_standard_list_patterns(&parts.language, parts.region.as_deref()) {
        return patterns.map(ToString::to_string);
    }
    list_patterns_styled(locale_id, LIST_STYLE_STANDARD).clone()
}

/// Resolves list-joining templates `[pair, start, middle, end]` for `locale_id` and `style`.
pub fn list_patterns_styled(locale_id: &str, style: u8) -> &'static [String; 4] {
    let data = supplemental();
    for tag in super::locale_chain(locale_id) {
        if let Some(styles) = data.list_patterns.get(&tag) {
            if let Some(patterns) = styles.get(&style) {
                return patterns;
            }
        }
    }
    if style != LIST_STYLE_STANDARD {
        return list_patterns_styled(locale_id, LIST_STYLE_STANDARD);
    }
    data.list_patterns
        .get("und")
        .and_then(|styles| styles.get(&LIST_STYLE_STANDARD))
        .expect("und standard list patterns")
}

/// Looks up a pluralized CLDR/ICU duration unit template (`unit_index`: 0=year..6=second,
/// `width_index`: 0=long, 1=short, 2=narrow, `plural_category`: 0=zero..5=other).
pub fn duration_unit_template(
    locale_id: &str,
    unit_index: usize,
    width_index: usize,
    plural_category: u8,
) -> Option<String> {
    let slot = (unit_index * 3 + width_index) as u8;
    let data = supplemental();
    for tag in super::locale_chain(locale_id) {
        if let Some(plurals) = data.duration_units.get(&tag).and_then(|table| table.get(&slot)) {
            if let Some(template) = plurals.get(&plural_category).or_else(|| plurals.get(&5)) {
                return Some(template.clone());
            }
        }
    }
    None
}

/// Returns `(standard_offset_seconds, daylight_offset_seconds)` for CLDR `metazone`.
pub fn metazone_offsets_for(metazone: &str) -> Option<(i64, i64)> {
    supplemental().metazone_offsets.get(metazone).copied()
}

/// Returns the 2-letter ISO territory code for an IANA time-zone identifier, if known.
pub fn zone_territory(zone_name: &str) -> Option<&'static str> {
    let data = supplemental();
    data.zone_territories
        .get(zone_name)
        .or_else(|| {
            data.zone_links
                .get(zone_name)
                .and_then(|target| data.zone_territories.get(target))
        })
        .map(String::as_str)
}

/// Returns the CLDR day-period ID (`2=midnight`, `3=noon`, `4..11=morning1..night2`) for a clock time.
pub fn day_period_id_for(language: &str, hour: i64, minute: i64, second: i64) -> Option<u8> {
    let data = supplemental();
    let rules = data
        .day_period_rules
        .get(language)
        .or_else(|| data.day_period_rules.get("en"))?;
    let total_minutes = (hour.rem_euclid(24) * 60 + minute.rem_euclid(60)) as u16;
    if second == 0 {
        for rule in rules {
            if rule.start_minute == rule.end_minute && rule.start_minute == total_minutes {
                return Some(rule.period_id);
            }
        }
    }
    for rule in rules {
        if rule.start_minute == rule.end_minute {
            continue;
        }
        let matches = if rule.start_minute < rule.end_minute {
            total_minutes >= rule.start_minute && total_minutes < rule.end_minute
        } else {
            total_minutes >= rule.start_minute || total_minutes < rule.end_minute
        };
        if matches {
            return Some(rule.period_id);
        }
    }
    None
}

fn decode_supplemental() -> SupplementalData {
    let unpacked = decompress_brotli(SUPPLEMENTAL_BYTES, DEFAULT_UNCOMPRESSED_HINT);
    let mut reader = BinaryReader::new(&unpacked);
    let parent_locales = reader.read_string_map();
    let likely_subtags = reader.read_string_map();
    let language_aliases = reader.read_string_map();
    let region_aliases = reader.read_string_map();
    let numbering_systems = reader.read_string_map();

    let first_day = read_byte_map(&mut reader);
    let min_days = read_byte_map(&mut reader);

    let weekend_count = reader.read_varint();
    let mut weekends = HashMap::with_capacity(weekend_count);
    for _ in 0..weekend_count {
        let region = reader.read_text();
        let start = reader.read_u8();
        let end = reader.read_u8();
        weekends.insert(region, (start, end));
    }

    let time_count = reader.read_varint();
    let mut time_data = HashMap::with_capacity(time_count);
    for _ in 0..time_count {
        let region = reader.read_text();
        let preferred = reader.read_text();
        let allowed = reader.read_text();
        time_data.insert(region, (preferred, allowed));
    }

    let measurement = read_byte_map(&mut reader);
    let calendar_preference = reader.read_string_map();
    let currency_regions = reader.read_string_map();

    let fraction_count = reader.read_varint();
    let mut currency_fractions = HashMap::with_capacity(fraction_count);
    for _ in 0..fraction_count {
        let code = reader.read_text();
        let digits = reader.read_u8();
        let cash_digits = reader.read_u8();
        currency_fractions.insert(code, (digits, cash_digits));
    }

    let metazone_map = reader.read_string_map();

    let period_count = reader.read_varint();
    let mut day_period_rules = HashMap::with_capacity(period_count);
    for _ in 0..period_count {
        let language = reader.read_text();
        let rule_count = reader.read_varint();
        let mut rules = Vec::with_capacity(rule_count);
        for _ in 0..rule_count {
            let period_id = reader.read_u8();
            let start_minute = reader.read_u16();
            let end_minute = reader.read_u16();
            rules.push(DayPeriodRule {
                period_id,
                start_minute,
                end_minute,
            });
        }
        day_period_rules.insert(language, rules);
    }

    let quotes = read_quad_map(&mut reader);
    let list_patterns = read_styled_list_map(&mut reader);

    let available_count = reader.read_varint();
    let mut available_locales = Vec::with_capacity(available_count);
    for _ in 0..available_count {
        available_locales.push(reader.read_text());
    }

    let duration_count = reader.read_varint();
    let mut duration_units = HashMap::with_capacity(duration_count);
    for _ in 0..duration_count {
        let locale = reader.read_text();
        let slot_count = reader.read_varint();
        let mut slots = HashMap::with_capacity(slot_count);
        for _ in 0..slot_count {
            let slot_index = reader.read_u8();
            let plural_count = reader.read_varint();
            let mut plurals = HashMap::with_capacity(plural_count);
            for _ in 0..plural_count {
                let category_id = reader.read_u8();
                let template = reader.read_text();
                plurals.insert(category_id, template);
            }
            slots.insert(slot_index, plurals);
        }
        duration_units.insert(locale, slots);
    }

    let offset_count = reader.read_varint();
    let mut metazone_offsets = HashMap::with_capacity(offset_count);
    for _ in 0..offset_count {
        let metazone = reader.read_text();
        let standard_offset = i64::from(reader.read_i32());
        let daylight_offset = i64::from(reader.read_i32());
        metazone_offsets.insert(metazone, (standard_offset, daylight_offset));
    }
    let zone_territories = reader.read_string_map();

    let umm_epoch = i64::from(reader.read_i32());
    let umm_start = i64::from(reader.read_u16());
    let umm_count = usize::from(reader.read_u16());
    let mut umm_masks = Vec::with_capacity(umm_count);
    for _ in 0..umm_count {
        umm_masks.push(reader.read_u16());
    }
    let umm_al_qura = UmmAlQuraTable {
        epoch_days: umm_epoch,
        start_year: umm_start,
        month_masks: umm_masks,
    };

    let chinese_table = read_lunisolar_table(&mut reader);
    let dangi_table = read_lunisolar_table(&mut reader);
    let metazone_golden = reader.read_string_map();
    let zone_links = reader.read_string_map();

    SupplementalData {
        parent_locales,
        likely_subtags,
        language_aliases,
        region_aliases,
        numbering_systems,
        first_day,
        min_days,
        weekends,
        time_data,
        measurement,
        calendar_preference,
        currency_regions,
        currency_fractions,
        metazone_map,
        day_period_rules,
        quotes,
        list_patterns,
        available_locales,
        duration_units,
        metazone_offsets,
        metazone_golden,
        zone_links,
        zone_territories,
        umm_al_qura,
        chinese_table,
        dangi_table,
    }
}

fn read_lunisolar_table(reader: &mut BinaryReader) -> LunisolarTable {
    let start_year = i64::from(reader.read_i16());
    let count = usize::from(reader.read_u16());
    let mut years = Vec::with_capacity(count);
    for _ in 0..count {
        let new_year_days = i64::from(reader.read_i32());
        let month_mask = reader.read_u16();
        let leap_month = reader.read_u8();
        years.push(LunisolarYear {
            new_year_days,
            month_mask,
            leap_month,
        });
    }
    LunisolarTable { start_year, years }
}

fn read_byte_map(reader: &mut BinaryReader) -> HashMap<String, u8> {
    let count = reader.read_varint();
    let mut table = HashMap::with_capacity(count);
    for _ in 0..count {
        let key = reader.read_text();
        let value = reader.read_u8();
        table.insert(key, value);
    }
    table
}

fn read_quad_map(reader: &mut BinaryReader) -> HashMap<String, [String; 4]> {
    let count = reader.read_varint();
    let mut table = HashMap::with_capacity(count);
    for _ in 0..count {
        let key = reader.read_text();
        let quad = [
            reader.read_text(),
            reader.read_text(),
            reader.read_text(),
            reader.read_text(),
        ];
        table.insert(key, quad);
    }
    table
}

fn read_styled_list_map(reader: &mut BinaryReader) -> HashMap<String, HashMap<u8, [String; 4]>> {
    let count = reader.read_varint();
    let mut table = HashMap::with_capacity(count);
    for _ in 0..count {
        let locale = reader.read_text();
        let style_count = reader.read_varint();
        let mut styles = HashMap::with_capacity(style_count);
        for _ in 0..style_count {
            let style_id = reader.read_u8();
            let quad = [
                reader.read_text(),
                reader.read_text(),
                reader.read_text(),
                reader.read_text(),
            ];
            styles.insert(style_id, quad);
        }
        table.insert(locale, styles);
    }
    table
}
