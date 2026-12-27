//! Text normalization, literal pre-checks, span bounding, and decimal matching for RBNF parsing.
//!
//! Used by `super::rbnf_parse` to prune non-matching rules before recursion and shrink
//! recursive spans around fixed literals.
//!
//! Uses `super::numbers` for digit normalization and pattern parsing, and `super::rbnf::RulePart`.
//!
//! Main parts, in order: `ParseMatch` type, input/literal normalization, required-literal pruning
//! and literal-guided span splitting, lenient literal matching, and decimal-pattern prefix parsing.

use std::collections::HashMap;

use super::numbers::{parse_number_pattern, unicode_digit_to_ascii, NumberLocaleData};
use super::rbnf::RulePart;

const MAX_MATCHES_PER_SPAN: usize = 8;

#[derive(Clone, Debug)]
pub(super) struct ParseMatch {
    pub(super) consumed: usize,
    pub(super) is_exact: bool,
    pub(super) float_value: f64,
    pub(super) int_value: i128,
}

pub(super) fn normalize_rbnf_input(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut previous_space = false;
    for character in text.trim().chars() {
        if matches!(character, '\u{00AD}' | '\u{200E}' | '\u{200F}' | '\u{061C}') {
            continue;
        }
        if character.is_whitespace() {
            if !previous_space && !output.is_empty() {
                output.push(' ');
                previous_space = true;
            }
            continue;
        }
        previous_space = false;
        for lower in character.to_lowercase() {
            output.push(lower);
        }
    }
    output.trim().to_string()
}

pub(super) fn normalize_rbnf_literal(literal: &str) -> String {
    let mut output = String::with_capacity(literal.len());
    for character in literal.chars() {
        if matches!(character, '\u{00AD}' | '\u{200E}' | '\u{200F}' | '\u{061C}') {
            continue;
        }
        if character.is_whitespace() {
            if !output.ends_with(' ') {
                output.push(' ');
            }
            continue;
        }
        for lower in character.to_lowercase() {
            output.push(lower);
        }
    }
    output
}

pub(super) fn trim_span(input: &str, mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && input.as_bytes()[start] == b' ' {
        start += 1;
    }
    while end > start && input.as_bytes()[end - 1] == b' ' {
        end -= 1;
    }
    (start, end)
}

/// Checks that every non-optional fixed literal in `parts` appears in `slice` in order.
pub(super) fn required_literals_present(parts: &[RulePart], slice: &str) -> bool {
    let mut cursor = 0usize;
    for part in parts {
        match part {
            RulePart::Literal(literal) => {
                let cleaned = normalize_rbnf_literal(literal);
                let core = cleaned.trim_matches([' ', '-']);
                if core.is_empty() {
                    continue;
                }
                let Some(found) = find_lenient(slice, cursor, core) else {
                    return false;
                };
                cursor = found.1;
            }
            RulePart::Plural { forms, .. } => {
                let mut matched_end = None;
                for (_, form_text) in forms {
                    let cleaned = normalize_rbnf_literal(form_text);
                    let core = cleaned.trim_matches([' ', '-']);
                    if core.is_empty() {
                        matched_end = Some(cursor);
                        break;
                    }
                    if let Some((_, after)) = find_lenient(slice, cursor, core) {
                        matched_end = Some(matched_end.map_or(after, |best: usize| best.min(after)));
                    }
                }
                let Some(next_cursor) = matched_end else {
                    return false;
                };
                cursor = next_cursor;
            }
            _ => {}
        }
    }
    true
}

/// Computes bounded span end offsets before a following required literal so recursive calls shrink.
pub(super) fn bounded_ends(input: &str, start: usize, end: usize, next_literal: Option<&str>) -> Vec<usize> {
    let Some(literal) = next_literal else {
        return vec![end];
    };
    let slice = &input[..end];
    let mut ends = Vec::new();
    let mut search = start;
    while search < end {
        let Some((literal_start, literal_end)) = find_lenient(slice, search, literal) else {
            break;
        };
        let mut trimmed_end = literal_start;
        while trimmed_end > start && matches!(slice.as_bytes()[trimmed_end - 1], b' ' | b'-') {
            trimmed_end -= 1;
        }
        if trimmed_end > start && !ends.contains(&trimmed_end) {
            ends.push(trimmed_end);
        }
        search = literal_end.max(search + 1);
    }
    ends
}

/// Finds the first lenient occurrence of `needle` inside `input[from..]`, returning `(start, end)`.
pub(super) fn find_lenient(input: &str, from: usize, needle: &str) -> Option<(usize, usize)> {
    let first_char = needle.chars().next()?;
    for (relative_index, character) in input[from..].char_indices() {
        let matches_start =
            character == first_char || (matches!(first_char, ' ' | '-') && matches!(character, ' ' | '-'));
        if !matches_start {
            continue;
        }
        let candidate_start = from + relative_index;
        if let Some(candidate_end) = consume_lenient(input, candidate_start, needle) {
            return Some((candidate_start, candidate_end));
        }
    }
    None
}

pub(super) fn consume_lenient(input: &str, start: usize, expected: &str) -> Option<usize> {
    let mut input_position = start;
    let mut expected_chars = expected.chars().peekable();
    while let Some(wanted) = expected_chars.next() {
        if wanted == ' ' {
            let mut skipped = false;
            while let Some(character) = input[input_position..].chars().next() {
                if character == ' ' || character == '-' {
                    input_position += character.len_utf8();
                    skipped = true;
                } else {
                    break;
                }
            }
            if !skipped && expected_chars.peek().is_none() {
                continue;
            }
            continue;
        }
        if wanted == '-' {
            if let Some(character) = input[input_position..].chars().next() {
                if character == '-' || character == ' ' {
                    input_position += character.len_utf8();
                }
            }
            continue;
        }
        let got = input[input_position..].chars().next()?;
        if got != wanted {
            return None;
        }
        input_position += got.len_utf8();
    }
    Some(input_position)
}

pub(super) fn parse_decimal_prefix(pattern: &str, number_data: &NumberLocaleData, slice: &str) -> Vec<ParseMatch> {
    let parsed = parse_number_pattern(pattern);
    let prefix = normalize_rbnf_literal(&parsed.positive_prefix);
    let suffix = normalize_rbnf_literal(&parsed.positive_suffix);
    let mut offset = 0;
    if !prefix.is_empty() {
        let Some(next) = consume_lenient(slice, 0, &prefix) else {
            return Vec::new();
        };
        offset = next;
    }
    let group_char = number_data.group.replace(['\u{202F}', '\u{00A0}'], " ");
    let decimal_text = number_data.decimal.as_str();
    let mut plain = String::new();
    let mut seen_decimal = false;
    let mut raw_bytes = 0usize;
    let slice_chars: Vec<(usize, char)> = slice[offset..].char_indices().collect();
    let mut i = 0;
    while i < slice_chars.len() {
        let (byte_position, character) = slice_chars[i];
        if let Some(ascii) = unicode_digit_to_ascii(character) {
            plain.push(ascii);
            raw_bytes = byte_position + character.len_utf8();
            i += 1;
            continue;
        }
        if !seen_decimal && !decimal_text.is_empty() && slice[offset + byte_position..].starts_with(decimal_text) {
            plain.push('.');
            seen_decimal = true;
            raw_bytes = byte_position + decimal_text.len();
            i += decimal_text.chars().count();
            continue;
        }
        if !seen_decimal
            && !plain.is_empty()
            && !group_char.is_empty()
            && (slice[offset + byte_position..].starts_with(number_data.group.as_str())
                || (group_char == " " && character == ' '))
        {
            let step_len = if slice[offset + byte_position..].starts_with(number_data.group.as_str()) {
                number_data.group.len()
            } else {
                1
            };
            raw_bytes = byte_position + step_len;
            i += slice[offset + byte_position..offset + byte_position + step_len]
                .chars()
                .count();
            continue;
        }
        break;
    }
    if plain.is_empty() {
        return Vec::new();
    }
    let mut end = offset + raw_bytes;
    if !suffix.is_empty() {
        let Some(after_suffix) = consume_lenient(slice, end, &suffix) else {
            return Vec::new();
        };
        end = after_suffix;
    }
    if !seen_decimal {
        if let Ok(whole) = plain.parse::<i128>() {
            return vec![ParseMatch {
                consumed: end,
                is_exact: true,
                float_value: whole as f64,
                int_value: whole,
            }];
        }
    }
    plain
        .parse::<f64>()
        .ok()
        .map(|float_value| {
            vec![ParseMatch {
                consumed: end,
                is_exact: false,
                float_value,
                int_value: float_value.round() as i128,
            }]
        })
        .unwrap_or_default()
}

pub(super) fn deduplicate_matches(matches: Vec<ParseMatch>) -> Vec<ParseMatch> {
    let mut by_length: HashMap<usize, ParseMatch> = HashMap::new();
    for found in matches {
        by_length.entry(found.consumed).or_insert(found);
    }
    let mut list: Vec<ParseMatch> = by_length.into_values().collect();
    list.sort_by(|left, right| right.consumed.cmp(&left.consumed));
    list.truncate(MAX_MATCHES_PER_SPAN);
    list
}
