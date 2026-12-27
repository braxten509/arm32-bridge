//! Localized candidate lists and time-zone token parsing for `NSDateFormatter`.
//!
//! Used by `super::parse_pattern`. Uses `super::{calendar_math, format_pattern}`,
//! `crate::apple::core_data::language_data`, and `crate::apple::services::system::time_zone`.
//!
//! Main parts, in order: zone abbreviation table, `ZoneMatch`, month/weekday/AM-PM/day-period/era/
//! quarter candidate builders, and IANA/localized time-zone and offset parsers.

use super::calendar_math::{Kind, JAPANESE_ERAS, SECONDS_PER_HOUR, SECONDS_PER_MINUTE};
use super::format_pattern::{era_name, month_name, weekday_name};
use super::parse_pattern::{is_bidi_mark, read_digits, read_labeled_name, skip_bidi_marks};
use crate::apple::core_data::language_data;
use crate::apple::services::system::time_zone as zones;

const ZONE_ABBREVIATIONS: [(&str, i64); 14] = [
    ("UTC", 0),
    ("GMT", 0),
    ("UT", 0),
    ("Z", 0),
    ("EST", -5),
    ("EDT", -4),
    ("CST", -6),
    ("CDT", -5),
    ("MST", -7),
    ("MDT", -6),
    ("PST", -8),
    ("PDT", -7),
    ("BST", 1),
    ("CET", 1),
];

pub(super) enum ZoneMatch {
    FixedOffset(i64),
    IanaZone(String),
    GenericMetazone(String),
}

pub(super) fn month_candidates(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    kind: Kind,
) -> Vec<(String, i64)> {
    let mut pairs = Vec::new();
    if let Some(data) = cal_data {
        for group in &data.months {
            for (&month, name) in group {
                if !name.is_empty() {
                    pairs.push((name.clone(), i64::from(month)));
                }
            }
        }
    }
    for month in 1..=12 {
        pairs.push((month_name(kind, month, 4), month));
        pairs.push((month_name(kind, month, 3), month));
    }
    pairs
}

pub(super) fn weekday_candidates(cal_data: Option<&language_data::dates::CalendarDateData>) -> Vec<(String, i64)> {
    let mut pairs = Vec::new();
    if let Some(data) = cal_data {
        for group in &data.days {
            for (index, name) in group.iter().enumerate() {
                if !name.is_empty() {
                    pairs.push((name.clone(), index as i64 + 1));
                }
            }
        }
    }
    for weekday in 1..=7 {
        pairs.push((weekday_name(weekday, 4), weekday));
        pairs.push((weekday_name(weekday, 3), weekday));
    }
    pairs
}

pub(super) fn am_pm_candidates(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    am: &str,
    pm: &str,
) -> Vec<(String, i64)> {
    let mut pairs = vec![
        (am.to_string(), 0),
        (pm.to_string(), 1),
        ("AM".into(), 0),
        ("PM".into(), 1),
        ("a.m.".into(), 0),
        ("p.m.".into(), 1),
    ];
    if let Some(data) = cal_data {
        for group in &data.day_periods {
            if let Some(name) = group.get(&0) {
                pairs.push((name.clone(), 0));
            }
            if let Some(name) = group.get(&1) {
                pairs.push((name.clone(), 1));
            }
        }
    }
    pairs
}

pub(super) fn day_period_candidates(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    am: &str,
    pm: &str,
) -> Vec<(String, i64)> {
    let mut pairs = am_pm_candidates(cal_data, am, pm);
    pairs.push(("midnight".into(), 2));
    pairs.push(("noon".into(), 3));
    if let Some(data) = cal_data {
        for group in &data.day_periods {
            for (&period_id, name) in group {
                if !name.is_empty() {
                    pairs.push((name.clone(), i64::from(period_id)));
                }
            }
        }
    }
    pairs
}

pub(super) fn era_candidates(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    kind: Kind,
) -> Vec<(String, i64)> {
    let mut pairs = Vec::new();
    if let Some(data) = cal_data {
        for group in &data.eras {
            for (&era, name) in group {
                if !name.is_empty() {
                    pairs.push((name.clone(), i64::from(era)));
                }
            }
        }
    }
    let eras: Vec<i64> = match kind {
        Kind::Japanese => JAPANESE_ERAS.iter().map(|entry| entry.3).collect(),
        _ => vec![0, 1],
    };
    for era in eras {
        pairs.push((era_name(kind, era, 4), era));
        pairs.push((era_name(kind, era, 3), era));
    }
    pairs
}

pub(super) fn quarter_candidates(cal_data: Option<&language_data::dates::CalendarDateData>) -> Vec<(String, i64)> {
    let mut pairs = Vec::new();
    if let Some(data) = cal_data {
        for group in &data.quarters {
            for (index, name) in group.iter().enumerate() {
                if !name.is_empty() {
                    pairs.push((name.clone(), index as i64 + 1));
                }
            }
        }
    }
    for quarter in 1..=4 {
        pairs.push((format!("Q{quarter}"), quarter));
    }
    pairs
}

/// Reads an IANA time-zone identifier such as `America/New_York`, `UTC`, or `Etc/GMT+5`.
fn read_iana_zone_id(input: &[char], position: &mut usize) -> Option<String> {
    let start = *position;
    let mut end = start;
    while end < input.len() {
        let character = input[end];
        if character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '+' | '.') {
            end += 1;
        } else {
            break;
        }
    }
    while end > start {
        let candidate: String = input[start..end].iter().collect();
        if (candidate.contains('/') || matches!(candidate.as_str(), "GMT" | "UTC"))
            && zones::find_known(&candidate) != 0
        {
            *position = end;
            return Some(candidate);
        }
        end -= 1;
    }
    None
}

/// Parses an IANA zone ID, offset, localized GMT pattern, metazone name, or exemplar city.
pub(super) fn read_zone_localized(
    input: &[char],
    position: &mut usize,
    letter: char,
    width: usize,
    tz_data: Option<&language_data::names::TimeZoneLocaleData>,
) -> Option<ZoneMatch> {
    skip_bidi_marks(input, position);
    if letter == 'V' && width <= 2 {
        if let Some(zone_id) = read_iana_zone_id(input, position) {
            return Some(ZoneMatch::IanaZone(zone_id));
        }
    }
    if let Some(data) = tz_data {
        // Match localized `gmtFormat` such as `غرينتش-٥` or `‎−۵ گرینویچ`.
        if let Some((prefix, suffix)) = data.gmt_format.split_once("{0}") {
            let saved = *position;
            if consume_literal(input, position, prefix) {
                while *position < input.len() && (input[*position].is_whitespace() || is_bidi_mark(input[*position])) {
                    *position += 1;
                }
                if let Some(offset) = read_signed_offset(input, position) {
                    skip_bidi_marks(input, position);
                    if consume_literal(input, position, suffix) {
                        skip_bidi_marks(input, position);
                        return Some(ZoneMatch::FixedOffset(offset));
                    }
                }
            }
            *position = saved;
        }
        // Match localized metazone long/short names and distinguish generic from standard/daylight.
        let mut best_match: Option<(usize, &str, usize)> = None;
        for (metazone_name, slots) in &data.metazones {
            for (slot_index, slot) in slots.iter().enumerate() {
                let Some(name) = slot.as_deref() else {
                    continue;
                };
                let chars: Vec<char> = name.chars().collect();
                if best_match.is_none_or(|(best_len, _, _)| chars.len() > best_len)
                    && *position + chars.len() <= input.len()
                    && input[*position..*position + chars.len()]
                        .iter()
                        .zip(&chars)
                        .all(|(left, right)| left.to_lowercase().eq(right.to_lowercase()))
                {
                    best_match = Some((chars.len(), metazone_name.as_str(), slot_index));
                }
            }
        }
        if let Some((best_len, metazone_name, slot_index)) = best_match {
            *position += best_len;
            if matches!(slot_index, 2 | 5) {
                return Some(ZoneMatch::GenericMetazone(metazone_name.to_string()));
            }
            if let Some((standard, daylight)) = language_data::supplemental::metazone_offsets_for(metazone_name) {
                return Some(ZoneMatch::FixedOffset(if matches!(slot_index, 1 | 4) {
                    daylight
                } else {
                    standard
                }));
            }
            return Some(ZoneMatch::GenericMetazone(metazone_name.to_string()));
        }
        // Match localized exemplar city names (`VVV`) and keep their IANA zone ID.
        let mut best_city: Option<(usize, &str)> = None;
        for (zone_id, city_name) in &data.exemplar_cities {
            let chars: Vec<char> = city_name.chars().collect();
            if best_city.is_none_or(|(best_len, _)| chars.len() > best_len)
                && *position + chars.len() <= input.len()
                && input[*position..*position + chars.len()]
                    .iter()
                    .zip(&chars)
                    .all(|(left, right)| left.to_lowercase().eq(right.to_lowercase()))
            {
                best_city = Some((chars.len(), zone_id.as_str()));
            }
        }
        if let Some((best_city_len, zone_id)) = best_city {
            *position += best_city_len;
            return Some(ZoneMatch::IanaZone(zone_id.to_string()));
        }
        let zero_chars: Vec<char> = data.gmt_zero_format.chars().collect();
        if !zero_chars.is_empty()
            && *position + zero_chars.len() <= input.len()
            && input[*position..*position + zero_chars.len()]
                .iter()
                .zip(&zero_chars)
                .all(|(left, right)| left.to_lowercase().eq(right.to_lowercase()))
        {
            *position += zero_chars.len();
            return Some(ZoneMatch::FixedOffset(0));
        }
    }
    if let Some(zone_id) = read_iana_zone_id(input, position) {
        return Some(ZoneMatch::IanaZone(zone_id));
    }
    read_zone(input, position).map(ZoneMatch::FixedOffset)
}

fn consume_literal(input: &[char], position: &mut usize, literal: &str) -> bool {
    for wanted in literal.chars() {
        if is_bidi_mark(wanted) {
            if input.get(*position) == Some(&wanted) {
                *position += 1;
            }
            continue;
        }
        skip_bidi_marks(input, position);
        if wanted.is_whitespace() {
            if *position >= input.len() || !input[*position].is_whitespace() {
                return false;
            }
            while *position < input.len() && input[*position].is_whitespace() {
                *position += 1;
            }
        } else {
            let Some(&got) = input.get(*position) else {
                return false;
            };
            if !got.to_lowercase().eq(wanted.to_lowercase()) {
                return false;
            }
            *position += 1;
        }
    }
    true
}

/// Parses an offset or zone abbreviation (`+05:30`, `+0530`, `Z`, `GMT+5`, `UTC-08:00`, `PST`).
fn read_zone(input: &[char], position: &mut usize) -> Option<i64> {
    let rest: String = input[*position..].iter().collect();
    for prefix in ["GMT", "UTC", "UT"] {
        if rest.starts_with(prefix) {
            *position += prefix.len();
            let after_prefix = *position;
            while *position < input.len() && (input[*position].is_whitespace() || is_bidi_mark(input[*position])) {
                *position += 1;
            }
            if *position < input.len() && matches!(input[*position], '+' | '-' | '\u{2212}') {
                return read_signed_offset(input, position);
            }
            *position = after_prefix;
            return Some(0);
        }
    }
    if *position < input.len() && matches!(input[*position], '+' | '-' | '\u{2212}') {
        return read_signed_offset(input, position);
    }
    let pairs: Vec<(String, i64)> = ZONE_ABBREVIATIONS
        .iter()
        .map(|(name, hours)| ((*name).to_string(), *hours * SECONDS_PER_HOUR))
        .collect();
    read_labeled_name(input, position, &pairs)
}

fn read_signed_offset(input: &[char], position: &mut usize) -> Option<i64> {
    let sign = match *input.get(*position)? {
        '-' | '\u{2212}' => -1,
        '+' => 1,
        _ => return None,
    };
    *position += 1;
    let (first, digits) = read_digits(input, position, 4)?;
    let (hours, mut minutes) = match digits {
        1 | 2 => (first, 0),
        _ => (first / 100, first % 100),
    };
    if digits <= 2 && *position < input.len() && matches!(input[*position], ':' | '.') {
        *position += 1;
        minutes = read_digits(input, position, 2)?.0;
    }
    if hours > 24 || minutes >= 60 {
        return None;
    }
    Some(sign * (hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE))
}
