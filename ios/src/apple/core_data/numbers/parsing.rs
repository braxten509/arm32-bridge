//! Number string parsing and ICU pattern (`#,##0.00`) application for `NSNumberFormatter`.
//!
//! Used by `super` (re-exporting `parse_number` and `parse_amount`), `super::formatter`, and
//! unit tests. Uses `super::formatting`.
//!
//! Main parts, in order: public `parse_number` and `parse_amount`, and internal `apply_pattern`.

use super::formatting::{Amount, Settings, STYLE_PERCENT};

/// Parses localized numeric `text` according to `settings`, returning `None` if invalid.
pub fn parse_number(text: &str, settings: &Settings, lenient: bool) -> Option<f64> {
    parse_amount(text, settings, lenient).map(Amount::float)
}

/// Parses localized numeric `text` into an exact integer when whole, or a float otherwise.
pub fn parse_amount(text: &str, settings: &Settings, lenient: bool) -> Option<Amount> {
    let mut trimmed = text.trim().replace('\u{202f}', "\u{a0}");
    let mut negative = false;
    if trimmed.starts_with('(') && trimmed.ends_with(')') {
        negative = true;
        trimmed = trimmed[1..trimmed.len() - 1].to_string();
    }
    for affix in [
        settings.currency_symbol.as_str(),
        settings.currency_code.as_str(),
        settings.percent.as_str(),
    ] {
        if !affix.is_empty() {
            trimmed = trimmed.replace(affix, "");
        }
    }
    for affix in [&settings.positive_prefix, &settings.positive_suffix] {
        if let Some(affix) = affix.as_deref().filter(|text| !text.is_empty()) {
            trimmed = trimmed.replace(affix, "");
        }
    }
    let mut trimmed = trimmed
        .trim_matches(|character: char| character.is_whitespace() || character == '\u{a0}')
        .to_string();
    if let Some(rest) = trimmed
        .strip_prefix(settings.minus.as_str())
        .or_else(|| trimmed.strip_prefix('-'))
    {
        negative = !negative;
        trimmed = rest.trim_start().to_string();
    } else if let Some(rest) = trimmed.strip_prefix(settings.plus.as_str()) {
        trimmed = rest.to_string();
    }
    if trimmed.is_empty() {
        return None;
    }
    let mut plain = String::new();
    let decimal: Vec<char> = settings.decimal.chars().collect();
    let group: Vec<char> = settings.group.chars().collect();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    let mut seen_decimal = false;
    let mut seen_exponent = false;
    while i < chars.len() {
        let character = chars[i];
        if character.is_ascii_digit() {
            plain.push(character);
        } else if !seen_decimal && !seen_exponent && chars[i..].starts_with(&decimal) {
            plain.push('.');
            seen_decimal = true;
            i += decimal.len();
            continue;
        } else if !seen_decimal
            && !seen_exponent
            && !group.is_empty()
            && chars[i..].starts_with(&group)
            && (settings.grouping || lenient)
        {
            i += group.len();
            continue;
        } else if (character == 'E' || character == 'e') && !seen_exponent && !plain.is_empty() {
            plain.push('e');
            seen_exponent = true;
            if matches!(chars.get(i + 1), Some('-') | Some('+')) {
                plain.push(chars[i + 1]);
                i += 1;
            }
        } else {
            return None;
        }
        i += 1;
    }
    let divide = settings
        .multiplier
        .unwrap_or(if settings.style == STYLE_PERCENT { 100.0 } else { 1.0 });
    if !seen_decimal && !seen_exponent && divide == 1.0 {
        if let Ok(whole) = plain.parse::<i128>() {
            return Some(Amount::Integer(if negative { -whole } else { whole }));
        }
    }
    let mut value: f64 = plain.parse().ok()?;
    if negative {
        value = -value;
    }
    Some(Amount::Float(value / divide))
}

/// Applies an ICU format pattern (such as `"#,##0.00"`) onto `settings` for positive or negative values.
pub(super) fn apply_pattern(pattern: &str, settings: &mut Settings, negative: bool) {
    let pattern = pattern.split(';').next().unwrap_or("");
    let is_number_char = |character: char| matches!(character, '#' | '0' | ',' | '.' | '@');
    let start = pattern.find(is_number_char).unwrap_or(pattern.len());
    let end = pattern.rfind(is_number_char).map(|i| i + 1).unwrap_or(start);
    let prefix = pattern[..start]
        .replace('¤', &settings.currency_symbol)
        .replace('\'', "");
    let suffix = pattern[end..].replace('¤', &settings.currency_symbol).replace('\'', "");
    if negative {
        settings.negative_prefix = Some(prefix);
        settings.negative_suffix = Some(suffix);
        return;
    }
    settings.positive_prefix = Some(prefix);
    settings.positive_suffix = Some(suffix);
    let body = &pattern[start..end];
    let (integer, fraction) = body.split_once('.').unwrap_or((body, ""));
    settings.grouping = integer.contains(',');
    if let Some(last) = integer.rfind(',') {
        settings.group_size = integer.len() - last - 1;
    }
    settings.min_integer = integer.chars().filter(|&character| character == '0').count();
    settings.min_fraction = fraction.chars().filter(|&character| character == '0').count();
    settings.max_fraction = fraction
        .chars()
        .filter(|&character| character == '0' || character == '#')
        .count();
}
