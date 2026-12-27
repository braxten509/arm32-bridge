//! UTS #35 date skeleton template matching for `NSDateFormatter` (`dateFormatFromTemplate:`).
//!
//! Used by `super::dates` (re-exported as `format_from_template`). Uses `super::dates::calendar_date_data`,
//! `super::supplemental::preferred_hour_cycle`, and `super::split_locale`.
//!
//! Main parts, in order: field-group constants, public `format_from_template`, and private skeleton
//! parsing, distance scoring, and pattern width adjustment helpers.

use std::collections::HashMap;

use super::dates::calendar_date_data;
use super::split_locale;
use super::supplemental::preferred_hour_cycle;

const GROUP_ERA: u8 = 0;
const GROUP_YEAR: u8 = 1;
const GROUP_QUARTER: u8 = 2;
const GROUP_MONTH: u8 = 3;
const GROUP_WEEK_YEAR: u8 = 4;
const GROUP_WEEK_MONTH: u8 = 5;
const GROUP_DAY: u8 = 6;
const GROUP_DAY_OF_YEAR: u8 = 7;
const GROUP_WEEKDAY_ORDINAL: u8 = 8;
const GROUP_MODIFIED_JULIAN: u8 = 9;
const GROUP_WEEKDAY: u8 = 10;
const GROUP_AM_PM: u8 = 11;
const GROUP_HOUR: u8 = 12;
const GROUP_MINUTE: u8 = 13;
const GROUP_SECOND: u8 = 14;
const GROUP_FRACTION: u8 = 15;
const GROUP_MILLIS: u8 = 16;
const GROUP_ZONE: u8 = 17;
const GROUP_FLEXIBLE_PERIOD: u8 = 18;

/// Implements UTS #35 `dateFormatFromTemplate:options:locale:` skeleton matching.
pub fn format_from_template(locale_id: &str, calendar_name: &str, template: &str) -> String {
    if template.is_empty() {
        return String::new();
    }
    let parts = split_locale(locale_id);
    let data = calendar_date_data(locale_id, calendar_name);
    let preferred_hour = preferred_hour_cycle(&parts.language, parts.region.as_deref());
    let requested = parse_skeleton(template, preferred_hour);
    if requested.is_empty() {
        return template.to_string();
    }
    let multi_field = requested.len() > 1;
    let islamic_era_key = if calendar_name.starts_with("islamic") && template.contains('y') && !template.contains('G') {
        Some(format!("G{template}"))
    } else {
        None
    };
    if let Some(era_key) = &islamic_era_key {
        if let Some(exact_pattern) = data.available_formats.get(era_key) {
            return adjust_pattern_widths(exact_pattern, &requested, true, multi_field);
        }
    }
    if let Some(exact_pattern) = data.available_formats.get(template) {
        return adjust_pattern_widths(exact_pattern, &requested, true, multi_field);
    }

    let mut candidates: Vec<(HashMap<u8, (char, usize)>, &str, bool)> = Vec::new();
    for pattern in &data.date_formats {
        if !pattern.is_empty() {
            candidates.push((parse_skeleton(pattern, preferred_hour), pattern.as_str(), false));
        }
    }
    for pattern in &data.time_formats {
        if !pattern.is_empty() {
            candidates.push((parse_skeleton(pattern, preferred_hour), pattern.as_str(), false));
        }
    }
    for (skeleton, pattern) in &data.available_formats {
        candidates.push((parse_skeleton(skeleton, preferred_hour), pattern.as_str(), true));
    }

    let date_requested: HashMap<u8, (char, usize)> = requested
        .iter()
        .filter(|&(&group, _)| is_date_group(group))
        .map(|(&group, &field)| (group, field))
        .collect();
    let time_requested: HashMap<u8, (char, usize)> = requested
        .iter()
        .filter(|&(&group, _)| !is_date_group(group))
        .map(|(&group, &field)| (group, field))
        .collect();

    if !date_requested.is_empty() && !time_requested.is_empty() {
        let (direct_distance, direct_pattern) = best_candidate(&candidates, &requested, true);
        if direct_distance < 500 {
            return direct_pattern;
        }
        let (_, date_pattern) = best_candidate(&candidates, &date_requested, true);
        let (_, time_pattern) = best_candidate(&candidates, &time_requested, true);
        let month_width = date_requested.get(&GROUP_MONTH).map_or(0, |&(_, width)| width);
        let joiner = if month_width >= 4 {
            super::ios_defaults::ios_date_time_joiner(
                &parts.language,
                3,
                &data.date_time_at_formats,
                &data.date_time_formats,
            )
        } else if month_width == 3 {
            &data.date_time_formats[1]
        } else if date_requested.len() == 1 && date_requested.contains_key(&GROUP_WEEKDAY) {
            "{1} {0}"
        } else {
            &data.date_time_formats[0]
        };
        return joiner.replace("{1}", &date_pattern).replace("{0}", &time_pattern);
    }

    best_candidate(&candidates, &requested, multi_field).1
}

fn field_group(letter: char) -> Option<u8> {
    Some(match letter {
        'G' => GROUP_ERA,
        'y' | 'Y' | 'u' | 'U' | 'r' => GROUP_YEAR,
        'Q' | 'q' => GROUP_QUARTER,
        'M' | 'L' => GROUP_MONTH,
        'w' => GROUP_WEEK_YEAR,
        'W' => GROUP_WEEK_MONTH,
        'd' => GROUP_DAY,
        'D' => GROUP_DAY_OF_YEAR,
        'F' => GROUP_WEEKDAY_ORDINAL,
        'g' => GROUP_MODIFIED_JULIAN,
        'E' | 'e' | 'c' => GROUP_WEEKDAY,
        'a' => GROUP_AM_PM,
        'b' | 'B' => GROUP_FLEXIBLE_PERIOD,
        'h' | 'H' | 'K' | 'k' => GROUP_HOUR,
        'm' => GROUP_MINUTE,
        's' => GROUP_SECOND,
        'S' => GROUP_FRACTION,
        'A' => GROUP_MILLIS,
        'z' | 'Z' | 'O' | 'v' | 'V' | 'X' | 'x' => GROUP_ZONE,
        _ => return None,
    })
}

fn is_date_group(group: u8) -> bool {
    group <= GROUP_WEEKDAY
}

fn width_class(letter: char, width: usize) -> u8 {
    match letter {
        'M' | 'L' | 'Q' | 'q' => match width {
            0..=2 => 0,
            3 => 1,
            4 => 2,
            _ => 3,
        },
        'E' | 'e' | 'c' => {
            if matches!(letter, 'e' | 'c') && width <= 2 {
                0
            } else if width <= 3 {
                1
            } else if width == 4 {
                2
            } else {
                3
            }
        }
        _ => 0,
    }
}

fn tokenize_raw(pattern: &str) -> Vec<(bool, String)> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let character = chars[i];
        if character == '\'' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            tokens.push((false, chars[start..i].iter().collect()));
        } else if character.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i] == character {
                i += 1;
            }
            tokens.push((true, chars[start..i].iter().collect()));
        } else {
            tokens.push((false, character.to_string()));
            i += 1;
        }
    }
    tokens
}

fn parse_skeleton(skeleton: &str, preferred_hour: &str) -> HashMap<u8, (char, usize)> {
    let mut fields = HashMap::new();
    for (is_field, token) in tokenize_raw(skeleton) {
        if !is_field {
            continue;
        }
        let letter = token.chars().next().unwrap_or(' ');
        let width = token.len();
        if matches!(letter, 'j' | 'J' | 'C') {
            let hour_letter = preferred_hour.chars().next().unwrap_or('H');
            let hour_width = if letter == 'j' && width == 2 { 1 } else { width };
            fields.insert(GROUP_HOUR, (hour_letter, hour_width));
            if letter != 'J' && matches!(hour_letter, 'h' | 'K') {
                let am_pm_width = if letter == 'j' && width == 2 { 4 } else { 1 };
                fields.entry(GROUP_AM_PM).or_insert(('a', am_pm_width));
            }
            continue;
        }
        if let Some(group) = field_group(letter) {
            fields.insert(group, (letter, width));
        }
    }
    fields
}

fn skeleton_distance(requested: &HashMap<u8, (char, usize)>, candidate: &HashMap<u8, (char, usize)>) -> usize {
    let mut distance = 0usize;
    let has_twelve_hours = matches!(candidate.get(&GROUP_HOUR), Some(('h' | 'K', _)));
    for (&group, &(requested_letter, requested_width)) in requested {
        match candidate.get(&group) {
            // Twelve-hour patterns bring their own morning or afternoon.
            None if group == GROUP_AM_PM && requested_letter == 'a' && has_twelve_hours => {}
            None => distance += 2000,
            Some(&(candidate_letter, candidate_width)) => {
                let requested_class = width_class(requested_letter, requested_width);
                let candidate_class = width_class(candidate_letter, candidate_width);
                if requested_class != candidate_class {
                    distance += if (requested_class == 0) != (candidate_class == 0) {
                        200
                    } else {
                        20
                    };
                }
                distance += requested_width.abs_diff(candidate_width);
                if requested_letter != candidate_letter {
                    let twelve_hour_mismatch = group == GROUP_HOUR
                        && matches!(requested_letter, 'h' | 'K') != matches!(candidate_letter, 'h' | 'K');
                    distance += if twelve_hour_mismatch { 500 } else { 1 };
                }
            }
        }
    }
    for group in candidate.keys() {
        if !requested.contains_key(group) {
            distance += 1000;
        }
    }
    distance
}

fn adjust_pattern_widths(
    pattern: &str,
    requested: &HashMap<u8, (char, usize)>,
    exact_skeleton: bool,
    format_context: bool,
) -> String {
    let mut output = String::new();
    for (is_field, token) in tokenize_raw(pattern) {
        if !is_field {
            output.push_str(&token);
            continue;
        }
        let letter = token.chars().next().unwrap_or(' ');
        let width = token.len();
        let Some(group) = field_group(letter) else {
            output.push_str(&token);
            continue;
        };
        if exact_skeleton {
            if group == GROUP_WEEKDAY && letter == 'E' && width == 1 {
                output.push_str("EEE");
            } else if let (GROUP_AM_PM, Some(&(_, asked))) = (group, requested.get(&group)) {
                output.push_str(&letter.to_string().repeat(asked));
            } else {
                output.push_str(&token);
            }
            continue;
        }
        let Some(&(requested_letter, requested_width)) = requested.get(&group) else {
            output.push_str(&token);
            continue;
        };
        match group {
            GROUP_MONTH => {
                let candidate_text = width_class(letter, width) > 0;
                let requested_text = width_class(requested_letter, requested_width) > 0;
                if candidate_text && requested_text {
                    output.push_str(&letter.to_string().repeat(requested_width));
                } else if !candidate_text && !requested_text {
                    output.push_str(&letter.to_string().repeat(width.max(requested_width)));
                } else {
                    output.push_str(&token);
                }
            }
            GROUP_WEEKDAY => {
                let effective = if format_context && letter == 'c' && requested_letter == 'E' && requested_width < 4 {
                    'E'
                } else {
                    letter
                };
                if requested_width == 1 && effective == 'E' {
                    output.push_str("EEE");
                } else if requested_width >= 4 {
                    output.push_str(&effective.to_string().repeat(requested_width));
                } else if effective == 'c' && requested_width <= 3 {
                    output.push_str(&"c".repeat(width.max(3)));
                } else {
                    output.push_str(&effective.to_string().repeat(width.max(requested_width)));
                }
            }
            GROUP_AM_PM => output.push_str(&letter.to_string().repeat(requested_width)),
            GROUP_YEAR => output.push_str(&letter.to_string().repeat(requested_width)),
            GROUP_HOUR | GROUP_DAY => output.push_str(&letter.to_string().repeat(width.max(requested_width))),
            _ => output.push_str(&token),
        }
    }
    output
}

fn best_candidate(
    candidates: &[(HashMap<u8, (char, usize)>, &str, bool)],
    requested: &HashMap<u8, (char, usize)>,
    format_context: bool,
) -> (usize, String) {
    let mut best_distance = usize::MAX;
    let mut best_pattern = "";
    let mut best_exact = false;
    for (skeleton, pattern, from_available) in candidates {
        let distance = skeleton_distance(requested, skeleton);
        let exact = distance == 0 && *from_available;
        if distance < best_distance || (distance == best_distance && exact && !best_exact) {
            best_distance = distance;
            best_pattern = pattern;
            best_exact = exact;
        }
    }
    let weekday_needs_context =
        format_context && requested.get(&GROUP_WEEKDAY).is_some_and(|&(letter, _)| letter == 'E');
    let adjusted = adjust_pattern_widths(
        best_pattern,
        requested,
        best_exact && !weekday_needs_context,
        format_context,
    );
    (best_distance, adjusted)
}

/// Finds the best CLDR interval pattern for `(skeleton, greatest_diff)` and splits it into
/// `(first_half, second_half)` at the first repeated calendar field group (UTS #35 §2.6.2).
pub fn interval_pattern_parts(
    locale_id: &str,
    calendar_name: &str,
    skeleton: &str,
    greatest_diff: char,
) -> Option<(String, String)> {
    if skeleton.is_empty() {
        return None;
    }
    let parts = split_locale(locale_id);
    let data = calendar_date_data(locale_id, calendar_name);
    let preferred_hour = preferred_hour_cycle(&parts.language, parts.region.as_deref());
    let requested = parse_skeleton(skeleton, preferred_hour);
    if requested.is_empty() {
        return None;
    }
    let diff_candidates: &[char] = match greatest_diff {
        'h' => &['h', 'H', 'K', 'k'],
        'H' => &['H', 'h', 'k', 'K'],
        'a' => &['a', 'h', 'H'],
        other => &[other],
    };
    let mut best_distance = usize::MAX;
    let mut best_pattern: Option<&str> = None;
    for ((entry_skeleton, entry_diff), pattern) in &data.interval_formats {
        if !diff_candidates.contains(entry_diff) {
            continue;
        }
        let parsed = parse_skeleton(entry_skeleton, preferred_hour);
        let distance = skeleton_distance(&requested, &parsed);
        if distance < best_distance {
            best_distance = distance;
            best_pattern = Some(pattern.as_str());
        }
    }
    let chosen = best_pattern.filter(|_| best_distance < 500)?;
    split_interval_pattern(chosen)
}

fn split_interval_pattern(pattern: &str) -> Option<(String, String)> {
    let tokens = tokenize_raw(pattern);
    let mut seen_groups = Vec::new();
    let mut split_index = None;
    for (index, (is_field, token)) in tokens.iter().enumerate() {
        if !*is_field {
            continue;
        }
        let letter = token.chars().next().unwrap_or(' ');
        let Some(group) = field_group(letter) else {
            continue;
        };
        if seen_groups.contains(&group) {
            split_index = Some(index);
            break;
        }
        seen_groups.push(group);
    }
    let cut = split_index?;
    let first: String = tokens[..cut].iter().map(|(_, token)| token.as_str()).collect();
    let second: String = tokens[cut..].iter().map(|(_, token)| token.as_str()).collect();
    Some((first, second))
}
