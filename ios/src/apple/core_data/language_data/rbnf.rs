//! Rule-Based Number Format (RBNF) loader and rule parser backed by ICU 78 (`rbnf.bin`).
//!
//! Used by `core_data::numbers::{formatting, parsing}` for `NSNumberFormatterSpellOutStyle`
//! (style 5) and `NSNumberFormatterOrdinalStyle` (style 6), and by `NSDateComponentsFormatter`
//! for spelled-out duration units.
//!
//! Uses `super::reader` to decode `rbnf.bin` lazily per locale, `super::rbnf_format` to evaluate
//! formatting rules, and `super::rbnf_parse` to parse spelled-out and ordinal strings back into
//! numbers.
//!
//! Main parts, in order: embedded store and rule AST types, public format/parse entry points,
//! lazy store decoding, and rule syntax parser.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::numbers::number_locale_data;
use super::rbnf_format::format_in_set;
use super::rbnf_parse::parse_with_ruleset;
use super::reader::{BinaryReader, BlockStore};
use super::{locale_chain, split_locale};

const RBNF_BYTES: &[u8] = include_bytes!("rbnf.bin");

#[derive(Clone, Debug)]
pub(super) enum SubstitutionTarget {
    SameSet,
    RuleSet(String),
    DecimalPattern(String),
}

#[derive(Clone, Debug)]
pub(super) enum RulePart {
    Literal(String),
    Optional(Vec<RulePart>),
    Quotient(SubstitutionTarget),
    Remainder(SubstitutionTarget),
    Modulus(SubstitutionTarget),
    SameValue(SubstitutionTarget),
    Plural {
        ordinal: bool,
        forms: Vec<(String, String)>,
    },
}

#[derive(Clone, Debug)]
pub(super) struct NumericRule {
    pub(super) base: u64,
    pub(super) divisor: u64,
    pub(super) parts: Vec<RulePart>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct RuleSet {
    pub(super) is_fraction_set: bool,
    pub(super) negative: Option<Vec<RulePart>>,
    pub(super) improper_fraction: Option<Vec<RulePart>>,
    pub(super) proper_fraction: Option<Vec<RulePart>>,
    pub(super) master_fraction: Option<Vec<RulePart>>,
    pub(super) infinity: Option<Vec<RulePart>>,
    pub(super) not_a_number: Option<Vec<RulePart>>,
    pub(super) rules: Vec<NumericRule>,
}

#[derive(Default)]
struct RbnfLocaleData {
    spellout_default: String,
    spellout_sets: HashMap<String, RuleSet>,
    ordinal_default: String,
    ordinal_sets: HashMap<String, RuleSet>,
}

/// Formats `value` as spelled-out words in `locale_id` using ICU RBNF `SpelloutRules`.
pub fn format_spellout(locale_id: &str, value: f64, exact_integer: Option<i128>) -> Option<String> {
    let data = resolve_rbnf(locale_id, true)?;
    let number_data = number_locale_data(locale_id);
    format_in_set(
        &data.spellout_sets,
        &data.spellout_default,
        locale_id,
        &number_data,
        value,
        exact_integer,
        0,
    )
}

/// Formats `value` as a localized ordinal in `locale_id` using ICU RBNF `OrdinalRules`.
pub fn format_ordinal_rbnf(locale_id: &str, value: f64, exact_integer: Option<i128>) -> Option<String> {
    let data = resolve_rbnf(locale_id, false)?;
    let number_data = number_locale_data(locale_id);
    format_in_set(
        &data.ordinal_sets,
        &data.ordinal_default,
        locale_id,
        &number_data,
        value,
        exact_integer,
        0,
    )
}

/// Parses a localized spelled-out number string in `locale_id` back into `(is_exact_int, f64, i128)`.
pub fn parse_spellout(locale_id: &str, text: &str) -> Option<(bool, f64, i128)> {
    let data = resolve_rbnf(locale_id, true)?;
    let number_data = number_locale_data(locale_id);
    parse_with_ruleset(&data.spellout_sets, &data.spellout_default, &number_data, text)
}

/// Parses a localized ordinal string in `locale_id` back into `(is_exact_int, f64, i128)`.
pub fn parse_ordinal_rbnf(locale_id: &str, text: &str) -> Option<(bool, f64, i128)> {
    let data = resolve_rbnf(locale_id, false)?;
    let number_data = number_locale_data(locale_id);
    parse_with_ruleset(&data.ordinal_sets, &data.ordinal_default, &number_data, text)
}

fn rbnf_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(RBNF_BYTES))
}

fn raw_rbnf_locale(tag: &str) -> Option<Arc<RbnfLocaleData>> {
    let store = rbnf_store();
    if !store.has_locale(tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<RbnfLocaleData>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(tag) {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(tag, decode_rbnf_locale)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn resolve_rbnf(locale_id: &str, want_spellout: bool) -> Option<Arc<RbnfLocaleData>> {
    for tag in locale_chain(locale_id) {
        if tag == "und" {
            continue;
        }
        if let Some(data) = raw_rbnf_locale(&tag) {
            let has_category = if want_spellout {
                !data.spellout_default.is_empty()
            } else {
                !data.ordinal_default.is_empty()
            };
            if has_category {
                return Some(data);
            }
        }
    }
    let language = split_locale(locale_id).language;
    if !language.is_empty() {
        if let Some(data) = raw_rbnf_locale(&language) {
            let has_category = if want_spellout {
                !data.spellout_default.is_empty()
            } else {
                !data.ordinal_default.is_empty()
            };
            if has_category {
                return Some(data);
            }
        }
    }
    raw_rbnf_locale("en")
}

fn decode_rbnf_locale(payload: &[u8]) -> RbnfLocaleData {
    let mut reader = BinaryReader::new(payload);
    let mut data = RbnfLocaleData::default();
    loop {
        match reader.read_u8() {
            0 => break,
            1 => {
                let (default_name, sets) = decode_category(&mut reader, "%spellout-numbering", "%spellout-cardinal");
                data.spellout_default = default_name;
                data.spellout_sets = sets;
            }
            2 => {
                let (default_name, sets) = decode_category(&mut reader, "%digits-ordinal", "%digits-ordinal");
                data.ordinal_default = default_name;
                data.ordinal_sets = sets;
            }
            _ => break,
        }
    }
    data
}

fn decode_category(reader: &mut BinaryReader, preferred: &str, secondary: &str) -> (String, HashMap<String, RuleSet>) {
    let set_count = reader.read_varint();
    let mut sets = HashMap::with_capacity(set_count);
    let mut first_public = String::new();
    for _ in 0..set_count {
        let name = reader.read_text();
        let rule_count = reader.read_varint();
        let mut lines = Vec::with_capacity(rule_count);
        for _ in 0..rule_count {
            lines.push(reader.read_text());
        }
        if name == "%%lenient-parse" {
            continue;
        }
        if first_public.is_empty() && name.starts_with('%') && !name.starts_with("%%") {
            first_public = name.clone();
        }
        sets.insert(name, parse_rule_set(&lines));
    }
    let default_name = if sets.contains_key(preferred) {
        preferred.to_string()
    } else if sets.contains_key(secondary) {
        secondary.to_string()
    } else {
        first_public
    };
    (default_name, sets)
}

fn parse_rule_set(lines: &[String]) -> RuleSet {
    let mut set = RuleSet::default();
    let mut next_base: u64 = 0;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let without_semi = trimmed.strip_suffix(';').unwrap_or(trimmed);
        let (header, raw_body) = match without_semi.split_once(':') {
            Some((left, right)) => (Some(left.trim()), right),
            None => (None, without_semi),
        };
        let mut body = raw_body.trim_start();
        if let Some(after_quote) = body.strip_prefix('\'') {
            body = after_quote;
        }
        let parts = parse_body_parts(body);
        match header {
            Some("-x") => set.negative = Some(parts),
            Some("x.x" | "x,x") => set.improper_fraction = Some(parts),
            Some("0.x" | "0,x") => set.proper_fraction = Some(parts),
            Some("x.0" | "x,0") => set.master_fraction = Some(parts),
            Some("Inf") => set.infinity = Some(parts),
            Some("NaN") => set.not_a_number = Some(parts),
            Some(numeric_header) => {
                let (base_part, radix_part) = numeric_header.split_once('/').unwrap_or((numeric_header, ""));
                let cleaned_base: String = base_part
                    .chars()
                    .filter(|character| character.is_ascii_digit())
                    .collect();
                let Ok(base) = cleaned_base.parse::<u64>() else {
                    continue;
                };
                let radix = if radix_part.is_empty() {
                    10u64
                } else {
                    let cleaned_radix: String = radix_part
                        .chars()
                        .filter(|character| character.is_ascii_digit())
                        .collect();
                    cleaned_radix.parse::<u64>().unwrap_or(10).max(2)
                };
                let divisor = compute_divisor(base, radix);
                next_base = base.saturating_add(1);
                set.rules.push(NumericRule { base, divisor, parts });
            }
            None => {
                let base = next_base;
                next_base = base.saturating_add(1);
                let divisor = compute_divisor(base, 10);
                set.rules.push(NumericRule { base, divisor, parts });
            }
        }
    }
    set.rules.sort_by_key(|rule| rule.base);
    set.is_fraction_set =
        !set.rules.is_empty() && set.rules[0].base >= 10 && set.rules.iter().all(|rule| is_power_of_ten(rule.base));
    set
}

fn is_power_of_ten(mut value: u64) -> bool {
    if value < 10 {
        return false;
    }
    while value.is_multiple_of(10) {
        value /= 10;
    }
    value == 1
}

fn compute_divisor(base: u64, radix: u64) -> u64 {
    if base == 0 || radix <= 1 {
        return 1;
    }
    let mut divisor = 1u64;
    while let Some(next) = divisor.checked_mul(radix) {
        if next <= base {
            divisor = next;
        } else {
            break;
        }
    }
    divisor
}

fn parse_body_parts(text: &str) -> Vec<RulePart> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    parse_segment(&chars, &mut index, false)
}

fn parse_segment(chars: &[char], index: &mut usize, stop_at_bracket: bool) -> Vec<RulePart> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let flush_literal = |literal: &mut String, parts: &mut Vec<RulePart>| {
        if !literal.is_empty() {
            parts.push(RulePart::Literal(std::mem::take(literal)));
        }
    };
    while *index < chars.len() {
        let character = chars[*index];
        if stop_at_bracket && character == ']' {
            *index += 1;
            break;
        }
        if character == '[' {
            flush_literal(&mut literal, &mut parts);
            *index += 1;
            let inner = parse_segment(chars, index, true);
            parts.push(RulePart::Optional(inner));
            continue;
        }
        if character == '$' && chars.get(*index + 1) == Some(&'(') {
            if let Some((plural_part, end_index)) = parse_plural_token(chars, *index) {
                flush_literal(&mut literal, &mut parts);
                parts.push(plural_part);
                *index = end_index;
                continue;
            }
        }
        if matches!(character, '<' | '>' | '=') {
            if character == '>' && chars.get(*index + 1) == Some(&'>') && chars.get(*index + 2) == Some(&'>') {
                flush_literal(&mut literal, &mut parts);
                parts.push(RulePart::Modulus(SubstitutionTarget::SameSet));
                *index += 3;
                continue;
            }
            if let Some(close_offset) = chars[*index + 1..].iter().position(|&item| item == character) {
                flush_literal(&mut literal, &mut parts);
                let inside: String = chars[*index + 1..*index + 1 + close_offset].iter().collect();
                let has_inner = !inside.is_empty();
                let target = if inside.is_empty() {
                    SubstitutionTarget::SameSet
                } else if inside.starts_with('%') {
                    SubstitutionTarget::RuleSet(inside)
                } else {
                    SubstitutionTarget::DecimalPattern(inside)
                };
                parts.push(match character {
                    '<' => RulePart::Quotient(target),
                    '>' => RulePart::Remainder(target),
                    _ => RulePart::SameValue(target),
                });
                *index += close_offset + 2;
                if has_inner && character == '>' && chars.get(*index) == Some(&'>') {
                    *index += 1;
                }
                continue;
            }
        }
        literal.push(character);
        *index += 1;
    }
    flush_literal(&mut literal, &mut parts);
    parts
}

fn parse_plural_token(chars: &[char], start: usize) -> Option<(RulePart, usize)> {
    let mut cursor = start + 2;
    let mut end = None;
    while cursor + 1 < chars.len() {
        if chars[cursor] == ')' && chars[cursor + 1] == '$' {
            end = Some(cursor);
            break;
        }
        cursor += 1;
    }
    let close = end?;
    let inside: String = chars[start + 2..close].iter().collect();
    let (kind, rest) = inside.split_once(',')?;
    let ordinal = kind.trim() == "ordinal";
    let mut forms = Vec::new();
    let mut rest_chars = rest.chars().peekable();
    while rest_chars.peek().is_some() {
        while rest_chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            rest_chars.next();
        }
        let mut category = String::new();
        while let Some(&ch) = rest_chars.peek() {
            if ch == '{' {
                rest_chars.next();
                break;
            }
            category.push(ch);
            rest_chars.next();
        }
        let mut text = String::new();
        for ch in rest_chars.by_ref() {
            if ch == '}' {
                break;
            }
            text.push(ch);
        }
        let category = category.trim().to_string();
        if !category.is_empty() {
            forms.push((category, text));
        }
    }
    Some((RulePart::Plural { ordinal, forms }, close + 2))
}
