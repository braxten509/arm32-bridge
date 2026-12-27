//! Rule-Based Number Format (RBNF) parser for localized spelled-out and ordinal strings.
//!
//! Converts spelled-out and ordinal text back into exact integers or floating-point values
//! using memoization per `(rule_set, start, end)`, required-literal pruning, and a hard work cap.
//!
//! Used by `super::rbnf` (`parse_spellout` and `parse_ordinal_rbnf`). Uses `super::rbnf` rule
//! AST types and `super::rbnf_parse_text` for text normalization, pruning, and decimal matching.
//!
//! Main parts, in order: limits and `ParseContext`, public `parse_with_ruleset`, memoized ruleset
//! matching, rule-part evaluation, and negative/fraction helpers.

use std::collections::{HashMap, HashSet};

use super::numbers::NumberLocaleData;
use super::rbnf::{RulePart, RuleSet, SubstitutionTarget};
use super::rbnf_parse_text::{
    bounded_ends, consume_lenient, deduplicate_matches, find_lenient, normalize_rbnf_input, normalize_rbnf_literal,
    parse_decimal_prefix, required_literals_present, trim_span, ParseMatch,
};

const MAX_PARSE_DEPTH: usize = 24;
const MAX_PARSE_STEPS: usize = 8_000;
const MAX_ACTIVE_STATES: usize = 24;

/// Parses `text` with `start_set` in `sets`, returning `(is_exact_int, float_value, int_value)`.
pub(super) fn parse_with_ruleset(
    sets: &HashMap<String, RuleSet>,
    start_set: &str,
    number_data: &NumberLocaleData,
    text: &str,
) -> Option<(bool, f64, i128)> {
    let cleaned = normalize_rbnf_input(text);
    if cleaned.is_empty() {
        return None;
    }
    let mut set_ids = HashMap::with_capacity(sets.len());
    for (index, name) in sets.keys().enumerate() {
        set_ids.insert(name.as_str(), index);
    }
    let mut context = ParseContext {
        sets,
        set_ids,
        number_data,
        input: &cleaned,
        memo: HashMap::new(),
        active: HashSet::new(),
        steps: 0,
    };
    if let Some(found) = parse_span_full(&mut context, start_set, 0, cleaned.len(), 0) {
        return Some(found);
    }
    let mut public_names: Vec<&str> = sets
        .keys()
        .map(String::as_str)
        .filter(|name| *name != start_set && name.starts_with('%') && !name.starts_with("%%"))
        .collect();
    public_names.sort_unstable();
    for name in public_names {
        if context.exhausted() {
            break;
        }
        if let Some(found) = parse_span_full(&mut context, name, 0, cleaned.len(), 0) {
            return Some(found);
        }
    }
    None
}

struct ParseContext<'a> {
    sets: &'a HashMap<String, RuleSet>,
    set_ids: HashMap<&'a str, usize>,
    number_data: &'a NumberLocaleData,
    input: &'a str,
    memo: HashMap<(usize, usize, usize), Vec<ParseMatch>>,
    active: HashSet<(usize, usize, usize)>,
    steps: usize,
}

impl<'a> ParseContext<'a> {
    fn exhausted(&self) -> bool {
        self.steps >= MAX_PARSE_STEPS
    }

    fn tick(&mut self) -> bool {
        if self.steps >= MAX_PARSE_STEPS {
            return false;
        }
        self.steps += 1;
        true
    }
}

#[derive(Clone, Debug)]
struct RuleState {
    offset: usize,
    quotient: Option<i128>,
    remainder: Option<i128>,
    same_value: Option<(bool, f64, i128)>,
}

fn parse_span_full(
    context: &mut ParseContext<'_>,
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> Option<(bool, f64, i128)> {
    let (start, end) = trim_span(context.input, start, end);
    if start >= end {
        return None;
    }
    let wanted_length = end - start;
    let (matches, _) = parse_set_span(context, set_name, start, end, depth);
    matches
        .into_iter()
        .find(|candidate| candidate.consumed == wanted_length)
        .map(|candidate| (candidate.is_exact, candidate.float_value, candidate.int_value))
}

/// Parses prefixes of `context.input[start..end]` with `set_name`, memoizing both hits and misses.
///
/// Returns `(matches, incomplete)` where `incomplete` is true if an active left-recursion guard or
/// step-budget cutoff prevented a complete result (so incomplete entries are not cached).
fn parse_set_span(
    context: &mut ParseContext<'_>,
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Vec<ParseMatch>, bool) {
    if start >= end || depth > MAX_PARSE_DEPTH {
        return (Vec::new(), false);
    }
    if context.exhausted() {
        return (Vec::new(), true);
    }
    let Some(&set_id) = context.set_ids.get(set_name) else {
        return (Vec::new(), false);
    };
    let key = (set_id, start, end);
    if let Some(cached) = context.memo.get(&key) {
        return (cached.clone(), false);
    }
    if !context.active.insert(key) {
        return (Vec::new(), true);
    }

    let Some(set) = context.sets.get(set_name) else {
        context.active.remove(&key);
        return (Vec::new(), false);
    };
    let mut results = Vec::new();
    let mut incomplete = false;

    if let Some(parts) = &set.negative {
        if required_literals_present(parts, &context.input[start..end]) {
            let (found, partial) = match_negative_rule(context, parts, set_name, start, end, depth);
            incomplete |= partial;
            results.extend(found);
        }
    }
    if !context.exhausted() {
        if let Some(parts) = &set.improper_fraction {
            if required_literals_present(parts, &context.input[start..end]) {
                let (found, partial) = match_fraction_rule(context, parts, set_name, start, end, depth);
                incomplete |= partial;
                results.extend(found);
            }
        }
    }
    if !context.exhausted() {
        if let Some(parts) = &set.proper_fraction {
            if required_literals_present(parts, &context.input[start..end]) {
                let (found, partial) = match_fraction_rule(context, parts, set_name, start, end, depth);
                incomplete |= partial;
                results.extend(found);
            }
        }
    }

    if set.is_fraction_set {
        for rule in &set.rules {
            if !context.tick() {
                incomplete = true;
                break;
            }
            if !required_literals_present(&rule.parts, &context.input[start..end]) {
                continue;
            }
            let (candidate, partial) =
                match_fraction_entry(context, rule.base, &rule.parts, set_name, start, end, depth);
            incomplete |= partial;
            if let Some(found) = candidate {
                results.push(found);
            }
        }
    } else {
        for rule in set.rules.iter().rev() {
            if !context.tick() {
                incomplete = true;
                break;
            }
            if !required_literals_present(&rule.parts, &context.input[start..end]) {
                continue;
            }
            let (states, partial) = evaluate_parts(
                context,
                &rule.parts,
                vec![RuleState {
                    offset: start,
                    quotient: None,
                    remainder: None,
                    same_value: None,
                }],
                set_name,
                end,
                rule.divisor > 1,
                depth,
            );
            incomplete |= partial;
            for state in states {
                let consumed = state.offset.saturating_sub(start);
                if consumed == 0 {
                    continue;
                }
                if let Some((is_exact, float_value, int_value)) = state.same_value {
                    results.push(ParseMatch {
                        consumed,
                        is_exact,
                        float_value,
                        int_value,
                    });
                } else {
                    let base_total = if rule.divisor > 1 {
                        let quotient = state.quotient.unwrap_or(i128::from(rule.base / rule.divisor));
                        quotient
                            .saturating_mul(i128::from(rule.divisor))
                            .saturating_add(state.remainder.unwrap_or(0))
                    } else {
                        i128::from(rule.base).saturating_add(state.remainder.unwrap_or(0))
                    };
                    results.push(ParseMatch {
                        consumed,
                        is_exact: true,
                        float_value: base_total as f64,
                        int_value: base_total,
                    });
                }
            }
        }
    }

    context.active.remove(&key);
    incomplete |= context.exhausted();
    let deduped = deduplicate_matches(results);
    if !incomplete {
        context.memo.insert(key, deduped.clone());
    }
    (deduped, incomplete)
}

fn evaluate_parts(
    context: &mut ParseContext<'_>,
    parts: &[RulePart],
    mut states: Vec<RuleState>,
    set_name: &str,
    end: usize,
    has_divisor: bool,
    depth: usize,
) -> (Vec<RuleState>, bool) {
    let mut incomplete = false;
    for (index, part) in parts.iter().enumerate() {
        let next_literal = parts.get(index + 1).and_then(|next| match next {
            RulePart::Literal(text) => {
                let cleaned = normalize_rbnf_literal(text);
                let core = cleaned.trim_matches([' ', '-']);
                (!core.is_empty()).then(|| core.to_string())
            }
            _ => None,
        });
        let (next_states, partial) = advance_part(
            context,
            part,
            next_literal.as_deref(),
            states,
            set_name,
            end,
            has_divisor,
            depth,
        );
        incomplete |= partial;
        states = next_states;
        if states.is_empty() || context.exhausted() {
            break;
        }
    }
    (states, incomplete)
}

#[allow(clippy::too_many_arguments)]
fn advance_part(
    context: &mut ParseContext<'_>,
    part: &RulePart,
    next_literal: Option<&str>,
    states: Vec<RuleState>,
    set_name: &str,
    end: usize,
    has_divisor: bool,
    depth: usize,
) -> (Vec<RuleState>, bool) {
    let mut next_states = Vec::new();
    let mut incomplete = false;
    match part {
        RulePart::Literal(literal) => {
            let expected = normalize_rbnf_literal(literal);
            if expected.is_empty() {
                return (states, false);
            }
            for state in states {
                if let Some(next_offset) = consume_lenient(&context.input[..end], state.offset, &expected) {
                    let mut updated = state;
                    updated.offset = next_offset;
                    next_states.push(updated);
                }
            }
        }
        RulePart::Optional(inner) => {
            for state in states {
                next_states.push(state.clone());
                if !context.exhausted() && required_literals_present(inner, &context.input[state.offset..end]) {
                    let (inner_states, partial) =
                        evaluate_parts(context, inner, vec![state], set_name, end, has_divisor, depth);
                    incomplete |= partial;
                    next_states.extend(inner_states);
                }
            }
        }
        RulePart::Plural { forms, .. } => {
            for state in states {
                for (_, form_text) in forms {
                    let expected = normalize_rbnf_literal(form_text);
                    if expected.is_empty() {
                        next_states.push(state.clone());
                    } else if let Some(next_offset) = consume_lenient(&context.input[..end], state.offset, &expected) {
                        let mut updated = state.clone();
                        updated.offset = next_offset;
                        next_states.push(updated);
                    }
                }
            }
        }
        RulePart::Quotient(target) => {
            for state in states {
                for sub_end in bounded_ends(context.input, state.offset, end, next_literal) {
                    let (matches, partial) = match_target(context, target, set_name, state.offset, sub_end, depth + 1);
                    incomplete |= partial;
                    for found in matches {
                        let mut updated = state.clone();
                        updated.offset += found.consumed;
                        updated.quotient = Some(found.int_value);
                        next_states.push(updated);
                    }
                }
            }
        }
        RulePart::Remainder(target) | RulePart::Modulus(target) => {
            for state in states {
                for sub_end in bounded_ends(context.input, state.offset, end, next_literal) {
                    let (matches, partial) = match_target(context, target, set_name, state.offset, sub_end, depth + 1);
                    incomplete |= partial;
                    for found in matches {
                        let mut updated = state.clone();
                        updated.offset += found.consumed;
                        if has_divisor {
                            updated.remainder = Some(found.int_value);
                        } else {
                            updated.same_value = Some((found.is_exact, found.float_value, found.int_value));
                        }
                        next_states.push(updated);
                    }
                }
            }
        }
        RulePart::SameValue(target) => {
            for state in states {
                for sub_end in bounded_ends(context.input, state.offset, end, next_literal) {
                    let (matches, partial) = match_target(context, target, set_name, state.offset, sub_end, depth + 1);
                    incomplete |= partial;
                    for found in matches {
                        let mut updated = state.clone();
                        updated.offset += found.consumed;
                        updated.same_value = Some((found.is_exact, found.float_value, found.int_value));
                        next_states.push(updated);
                    }
                }
            }
        }
    }
    if next_states.len() > MAX_ACTIVE_STATES {
        next_states.sort_by(|left, right| right.offset.cmp(&left.offset));
        next_states.truncate(MAX_ACTIVE_STATES);
    }
    (next_states, incomplete)
}

fn match_target(
    context: &mut ParseContext<'_>,
    target: &SubstitutionTarget,
    current_set: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Vec<ParseMatch>, bool) {
    if start >= end {
        return (Vec::new(), false);
    }
    match target {
        SubstitutionTarget::SameSet => parse_set_span(context, current_set, start, end, depth),
        SubstitutionTarget::RuleSet(target_name) => parse_set_span(context, target_name, start, end, depth),
        SubstitutionTarget::DecimalPattern(pattern) => (
            parse_decimal_prefix(pattern, context.number_data, &context.input[start..end]),
            false,
        ),
    }
}

fn match_negative_rule(
    context: &mut ParseContext<'_>,
    parts: &[RulePart],
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Vec<ParseMatch>, bool) {
    let initial = vec![RuleState {
        offset: start,
        quotient: None,
        remainder: None,
        same_value: None,
    }];
    let (states, incomplete) = evaluate_parts(context, parts, initial, set_name, end, false, depth);
    let matches = states
        .into_iter()
        .filter_map(|state| {
            let (is_exact, float_value, int_value) = state.same_value?;
            Some(ParseMatch {
                consumed: state.offset.saturating_sub(start),
                is_exact,
                float_value: -float_value,
                int_value: int_value.saturating_neg(),
            })
        })
        .collect();
    (matches, incomplete)
}

fn match_fraction_rule(
    context: &mut ParseContext<'_>,
    parts: &[RulePart],
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Vec<ParseMatch>, bool) {
    let mut results = Vec::new();
    let mut incomplete = false;
    let mut separator_index = None;
    let mut separator_text = String::new();
    for (index, part) in parts.iter().enumerate() {
        if let RulePart::Literal(text) = part {
            let cleaned = normalize_rbnf_literal(text);
            let core = cleaned.trim_matches([' ', '-']);
            if !core.is_empty() {
                separator_index = Some(index);
                separator_text = core.to_string();
                break;
            }
        }
    }
    if let Some(separator_slot) = separator_index {
        let mut search_from = start;
        while search_from < end && !context.exhausted() {
            let Some((separator_start, separator_end)) =
                find_lenient(&context.input[..end], search_from, &separator_text)
            else {
                break;
            };
            search_from = separator_end.max(search_from + 1);
            let (left_start, left_end) = trim_span(context.input, start, separator_start);
            let (right_start, right_end) = trim_span(context.input, separator_end, end);
            if right_start >= right_end {
                continue;
            }
            let whole = if left_start >= left_end {
                0.0
            } else {
                let Some((_, value, _)) = parse_span_full(context, set_name, left_start, left_end, depth + 1) else {
                    continue;
                };
                value
            };
            let after_separator = &parts[separator_slot + 1..];
            let (fraction, partial) =
                parse_fraction_tail(context, after_separator, set_name, right_start, right_end, depth + 1);
            incomplete |= partial;
            if let Some(fraction_value) = fraction {
                let combined = whole + fraction_value;
                results.push(ParseMatch {
                    consumed: end - start,
                    is_exact: false,
                    float_value: combined,
                    int_value: combined.round() as i128,
                });
            }
        }
    }
    (results, incomplete)
}

fn parse_fraction_tail(
    context: &mut ParseContext<'_>,
    tail_parts: &[RulePart],
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Option<f64>, bool) {
    let Some(target_set) = tail_parts.iter().find_map(|part| match part {
        RulePart::Remainder(SubstitutionTarget::RuleSet(name))
        | RulePart::Modulus(SubstitutionTarget::RuleSet(name)) => Some(name.as_str()),
        RulePart::Remainder(SubstitutionTarget::SameSet) | RulePart::Modulus(SubstitutionTarget::SameSet) => {
            Some(set_name)
        }
        _ => None,
    }) else {
        return (None, false);
    };
    if context
        .sets
        .get(target_set)
        .is_some_and(|rule_set| rule_set.is_fraction_set)
    {
        let found = parse_span_full(context, target_set, start, end, depth + 1).map(|(_, value, _)| value);
        return (found, context.exhausted());
    }
    let mut digits = String::new();
    let mut cursor = start;
    let mut incomplete = false;
    while cursor < end && !context.exhausted() {
        while cursor < end && context.input.as_bytes()[cursor] == b' ' {
            cursor += 1;
        }
        if cursor >= end {
            break;
        }
        let (matches, partial) = parse_set_span(context, target_set, cursor, end, depth + 1);
        incomplete |= partial;
        let Some(best_digit) = matches
            .into_iter()
            .filter(|found| found.is_exact && (0..=9).contains(&found.int_value))
            .max_by_key(|found| found.consumed)
        else {
            return (None, incomplete);
        };
        digits.push((b'0' + best_digit.int_value as u8) as char);
        cursor += best_digit.consumed;
    }
    if digits.is_empty() {
        return (None, incomplete);
    }
    (format!("0.{digits}").parse::<f64>().ok(), incomplete)
}

fn match_fraction_entry(
    context: &mut ParseContext<'_>,
    base: u64,
    parts: &[RulePart],
    set_name: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> (Option<ParseMatch>, bool) {
    let initial = vec![RuleState {
        offset: start,
        quotient: None,
        remainder: None,
        same_value: None,
    }];
    let (states, incomplete) = evaluate_parts(context, parts, initial, set_name, end, true, depth);
    let Some(best) = states.into_iter().max_by_key(|state| state.offset) else {
        return (None, incomplete);
    };
    let Some(numerator) = best.quotient else {
        return (None, incomplete);
    };
    let float_value = numerator as f64 / base as f64;
    (
        Some(ParseMatch {
            consumed: best.offset.saturating_sub(start),
            is_exact: false,
            float_value,
            int_value: 0,
        }),
        incomplete,
    )
}
