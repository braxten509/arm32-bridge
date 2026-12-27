//! Number string parsing and ICU pattern (`#,##0.00`) application for `NSNumberFormatter`.
//!
//! Used by `super` (re-exporting `parse_number` and `parse_amount`), `super::formatter`, and
//! unit tests. Uses `super::formatting`.
//!
//! Main parts, in order: public `parse_number` and `parse_amount`, `fits_style`, and internal
//! `apply_pattern` with the helpers that read a pattern's pieces.

use super::super::language_data;
use super::formatting::{
    Amount, Settings, STYLE_CURRENCY, STYLE_CURRENCY_ACCOUNTING, STYLE_CURRENCY_ISO, STYLE_CURRENCY_PLURAL,
    STYLE_ORDINAL, STYLE_PERCENT, STYLE_SCIENTIFIC, STYLE_SPELL_OUT,
};

const PERCENT_MULTIPLIER: f64 = 100.0;
const PER_THOUSAND_MULTIPLIER: f64 = 1000.0;

/// Parses localized numeric `text` according to `settings`, returning `None` if invalid.
pub fn parse_number(text: &str, settings: &Settings, lenient: bool) -> Option<f64> {
    parse_amount(text, settings, lenient).map(Amount::float)
}

fn strip_bidi(text: &str) -> String {
    text.chars()
        .filter(|character| !matches!(character, '\u{200E}' | '\u{200F}' | '\u{061C}'))
        .collect()
}

/// Parses localized numeric `text` into an exact integer when whole, or a float otherwise.
pub fn parse_amount(text: &str, settings: &Settings, lenient: bool) -> Option<Amount> {
    let normalized = language_data::numbers::normalize_digits(&strip_bidi(text));
    let mut trimmed = normalized.trim().replace('\u{202f}', "\u{a0}");
    let mut negative = false;
    if settings.style == STYLE_SPELL_OUT {
        let (is_exact, float_value, int_value) = language_data::rbnf::parse_spellout(&settings.locale_id, text)?;
        return Some(if is_exact {
            Amount::Integer(int_value)
        } else {
            Amount::Float(float_value)
        });
    }
    if settings.style == STYLE_ORDINAL {
        let (is_exact, float_value, int_value) = language_data::rbnf::parse_ordinal_rbnf(&settings.locale_id, text)?;
        return Some(if is_exact {
            Amount::Integer(int_value)
        } else {
            Amount::Float(float_value)
        });
    }
    let clean_percent = strip_bidi(&settings.percent);
    let clean_minus = strip_bidi(&settings.minus);
    let clean_plus = strip_bidi(&settings.plus);
    let clean_exp = strip_bidi(&settings.exponential);
    let plural_names = plural_currency_names(settings);
    if !lenient && !fits_style(&trimmed, settings, &clean_percent, &plural_names) {
        return None;
    }
    if trimmed.starts_with('(') && trimmed.ends_with(')') {
        negative = true;
        trimmed = trimmed[1..trimmed.len() - 1].to_string();
    }
    for currency_name in &plural_names {
        if let Some(stripped) = strip_case_insensitive_once(&trimmed, currency_name) {
            trimmed = stripped;
            break;
        }
    }
    for affix in [
        settings.currency_symbol.as_str(),
        settings.currency_code.as_str(),
        clean_percent.as_str(),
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
    if let Some(rest) = (!clean_minus.is_empty())
        .then(|| trimmed.strip_prefix(clean_minus.as_str()))
        .flatten()
        .or_else(|| trimmed.strip_prefix('-'))
        .or_else(|| trimmed.strip_prefix('\u{2212}'))
    {
        negative = !negative;
        trimmed = rest.trim_start().to_string();
    } else if let Some(rest) = (!clean_plus.is_empty())
        .then(|| trimmed.strip_prefix(clean_plus.as_str()))
        .flatten()
        .or_else(|| trimmed.strip_prefix('+'))
    {
        trimmed = rest.to_string();
    }
    if trimmed.is_empty() {
        return None;
    }
    let mut plain = String::new();
    let decimal: Vec<char> = settings.decimal.chars().collect();
    let group: Vec<char> = settings.group.replace('\u{202f}', "\u{a0}").chars().collect();
    let exp_chars: Vec<char> = clean_exp.chars().collect();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    let mut seen_decimal = false;
    let mut seen_exponent = false;
    while i < chars.len() {
        let character = chars[i];
        if character.is_ascii_digit() {
            plain.push(character);
        } else if !seen_decimal && !seen_exponent && !decimal.is_empty() && chars[i..].starts_with(&decimal) {
            plain.push('.');
            seen_decimal = true;
            i += decimal.len();
            continue;
        } else if !seen_decimal
            && !seen_exponent
            && !group.is_empty()
            && (chars[i..].starts_with(&group) || (group == ['\u{a0}'] && character == ' '))
            && (settings.grouping || lenient)
        {
            i += group.len();
            continue;
        } else if !seen_exponent
            && !plain.is_empty()
            && (character == 'E' || character == 'e' || (!exp_chars.is_empty() && chars[i..].starts_with(&exp_chars)))
        {
            plain.push('e');
            seen_exponent = true;
            i += if !exp_chars.is_empty() && chars[i..].starts_with(&exp_chars) {
                exp_chars.len()
            } else {
                1
            };
            if let Some(&sign_char) = chars.get(i) {
                if sign_char == '-' || sign_char == '\u{2212}' {
                    plain.push('-');
                    i += 1;
                } else if sign_char == '+' {
                    plain.push('+');
                    i += 1;
                }
            }
            continue;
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

fn plural_currency_names(settings: &Settings) -> Vec<String> {
    if settings.style != STYLE_CURRENCY_PLURAL {
        return Vec::new();
    }
    let info = language_data::numbers::currency_info_for(&settings.locale_id, &settings.currency_code);
    let mut names: Vec<String> = info
        .plural_names
        .values()
        .chain(std::iter::once(&info.display_name))
        .map(|name| strip_bidi(name).replace('\u{202f}', "\u{a0}"))
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
    names.dedup();
    names
}

fn strip_case_insensitive_once(text: &str, needle: &str) -> Option<String> {
    if needle.is_empty() {
        return None;
    }
    if let Some(position) = text.find(needle) {
        let mut combined = String::with_capacity(text.len() - needle.len());
        combined.push_str(&text[..position]);
        combined.push_str(&text[position + needle.len()..]);
        return Some(combined);
    }
    let text_chars: Vec<char> = text.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.len() > text_chars.len() {
        return None;
    }
    for start in 0..=(text_chars.len() - needle_chars.len()) {
        if text_chars[start..start + needle_chars.len()]
            .iter()
            .zip(&needle_chars)
            .all(|(left, right)| left.to_lowercase().eq(right.to_lowercase()))
        {
            let mut combined = String::with_capacity(text.len());
            for &character in &text_chars[..start] {
                combined.push(character);
            }
            for &character in &text_chars[start + needle_chars.len()..] {
                combined.push(character);
            }
            return Some(combined);
        }
    }
    None
}

/// Whether text carries exactly the signs its format writes: `$` for money, `%` for percentages,
/// neither for plain numbers. Other words around a number may be left out.
fn fits_style(text: &str, settings: &Settings, clean_percent: &str, plural_names: &[String]) -> bool {
    let shows = |text: &str, sign: &str| !sign.is_empty() && text.contains(sign);
    let has_plural_name = |text: &str| {
        plural_names
            .iter()
            .any(|name| strip_case_insensitive_once(text, name).is_some())
    };
    let has_money = |text: &str| {
        shows(text, &settings.currency_symbol) || shows(text, &settings.currency_code) || has_plural_name(text)
    };
    let has_percent = |text: &str| shows(text, clean_percent) || shows(text, "%");
    let (money, percent) = if settings.positive_prefix.is_some() || settings.positive_suffix.is_some() {
        let around = [&settings.positive_prefix, &settings.positive_suffix]
            .map(|part| part.as_deref().unwrap_or(""))
            .concat();
        (has_money(&around), has_percent(&around))
    } else {
        match settings.style {
            STYLE_CURRENCY | STYLE_CURRENCY_ISO | STYLE_CURRENCY_PLURAL | STYLE_CURRENCY_ACCOUNTING => (true, false),
            STYLE_PERCENT => (false, true),
            _ => (false, false),
        }
    };
    let brackets = settings.style == STYLE_CURRENCY_ACCOUNTING
        || [&settings.negative_prefix, &settings.positive_prefix]
            .iter()
            .any(|prefix| prefix.as_deref().is_some_and(|prefix| prefix.contains('(')));
    has_money(text) == money && has_percent(text) == percent && (brackets || !text.starts_with('('))
}

/// Applies an ICU format pattern (such as `"#,##0.00"`) onto `settings`.
///
/// A part after `;` says how negative numbers look. `negative` marks a pattern given for negative
/// numbers alone.
pub(super) fn apply_pattern(pattern: &str, settings: &mut Settings, negative: bool) {
    let (positive, below_zero) = split_unquoted(pattern, ';');
    let (prefix, body, suffix) = pattern_parts(&positive, settings);
    if negative {
        settings.negative_prefix = Some(prefix);
        settings.negative_suffix = Some(suffix);
        return;
    }
    match below_zero {
        Some(below_zero) => {
            let (prefix, _, suffix) = pattern_parts(&below_zero, settings);
            settings.negative_prefix = Some(prefix);
            settings.negative_suffix = Some(suffix);
        }
        None => {
            settings.negative_prefix = Some(format!("{}{prefix}", settings.minus));
            settings.negative_suffix = Some(suffix.clone());
        }
    }
    settings.multiplier = if suffix.contains('%') || prefix.contains('%') {
        Some(PERCENT_MULTIPLIER)
    } else if suffix.contains('‰') || prefix.contains('‰') {
        Some(PER_THOUSAND_MULTIPLIER)
    } else {
        settings.multiplier
    };
    settings.positive_prefix = Some(prefix);
    settings.positive_suffix = Some(suffix);
    let (digits, exponent) = match body.split_once('E') {
        Some((digits, _)) => (digits, true),
        None => (body.as_str(), false),
    };
    if exponent {
        settings.style = STYLE_SCIENTIFIC;
    }
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    settings.grouping = integer.contains(',');
    if let Some(last) = integer.rfind(',') {
        settings.group_size = integer.len() - last - 1;
    }
    let count = |text: &str, wanted: char| text.chars().filter(|&character| character == wanted).count();
    settings.min_integer = count(integer, '0');
    settings.min_fraction = count(fraction, '0');
    settings.max_fraction = settings.min_fraction + count(fraction, '#');
    if settings.min_integer == 0 && settings.min_fraction == 0 {
        // A pattern of only `#` still writes a zero, as a whole digit where it has room for one.
        if integer.is_empty() && settings.max_fraction > 0 {
            settings.min_fraction = 1;
        } else {
            settings.min_integer = 1;
        }
    }
}

/// Splits a pattern into the text before its digits, the digits, and the text after them.
fn pattern_parts(pattern: &str, settings: &Settings) -> (String, String, String) {
    let (mut prefix, mut body, mut suffix) = (String::new(), String::new(), String::new());
    let mut characters = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(character) = characters.next() {
        if character == '\'' {
            // Two quote marks in a row are one written quote mark.
            if characters.peek() != Some(&'\'') {
                quoted = !quoted;
                continue;
            }
            characters.next();
        }
        let in_number = matches!(character, '#' | '0' | ',' | '.' | '@') || (character == 'E' && !body.is_empty());
        if !quoted && suffix.is_empty() && in_number {
            body.push(character);
            continue;
        }
        let around = if body.is_empty() { &mut prefix } else { &mut suffix };
        match character {
            '¤' if !quoted => around.push_str(&settings.currency_symbol),
            '-' if !quoted => around.push_str(&settings.minus),
            _ => around.push(character),
        }
    }
    (prefix, body, suffix)
}

/// Splits at the first `mark` outside quote marks.
pub(super) fn split_unquoted(pattern: &str, mark: char) -> (String, Option<String>) {
    let mut quoted = false;
    for (index, character) in pattern.char_indices() {
        if character == '\'' {
            quoted = !quoted;
        } else if character == mark && !quoted {
            return (pattern[..index].into(), Some(pattern[index + mark.len_utf8()..].into()));
        }
    }
    (pattern.into(), None)
}
