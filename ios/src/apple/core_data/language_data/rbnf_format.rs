//! Rule-Based Number Format (RBNF) formatting evaluator for ICU 78 rule sets.
//!
//! Used by `super::rbnf` (`format_spellout` and `format_ordinal_rbnf`). Uses `super::number_rules`
//! for CLDR cardinal and ordinal plurals, `super::numbers` for locale digits and decimal patterns,
//! and `super::rbnf` rule AST types.
//!
//! Main parts, in order: recursion and fraction constants, `format_in_set` entry point, fraction
//! ruleset and rule-part renderers, and decimal-pattern substitution helpers.

use std::collections::HashMap;

use super::number_rules::{ordinal_plural_category_for, plural_category_for, plural_category_name};
use super::numbers::{parse_number_pattern, to_locale_digits, NumberLocaleData};
use super::rbnf::{NumericRule, RulePart, RuleSet, SubstitutionTarget};

const MAX_RECURSION_DEPTH: usize = 32;
const MAX_FRACTION_DIGITS: usize = 9;

/// Evaluates `value` (and optional `exact_integer`) in RBNF rule set `set_name`.
#[allow(clippy::too_many_arguments)]
pub(super) fn format_in_set(
    sets: &HashMap<String, RuleSet>,
    set_name: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    value: f64,
    exact_integer: Option<i128>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_RECURSION_DEPTH {
        return None;
    }
    let set = sets.get(set_name)?;
    let render_special = |parts: &[RulePart], number: f64, exact: Option<i128>| {
        render_parts(
            parts,
            sets,
            set_name,
            locale_id,
            number_data,
            number,
            exact,
            0,
            0,
            false,
            depth + 1,
        )
    };
    if value.is_nan() {
        return Some(set.not_a_number.as_deref().map_or_else(
            || number_data.not_a_number.clone(),
            |parts| render_special(parts, 0.0, None),
        ));
    }
    if value.is_infinite() {
        if value < 0.0 {
            if let Some(negative_parts) = &set.negative {
                return Some(render_special(negative_parts, f64::INFINITY, None));
            }
        }
        return Some(set.infinity.as_deref().map_or_else(
            || number_data.infinity.clone(),
            |parts| render_special(parts, f64::INFINITY, None),
        ));
    }
    let is_negative = match exact_integer {
        Some(whole) => whole < 0,
        None => value < 0.0,
    };
    if is_negative {
        let abs_exact = exact_integer.map(|whole| whole.unsigned_abs() as i128);
        if let Some(negative_parts) = &set.negative {
            return Some(render_special(negative_parts, value.abs(), abs_exact));
        }
        if let Some(target) = redirect_target_for_value(set, value.abs()) {
            return Some(eval_target(
                target,
                sets,
                set_name,
                locale_id,
                number_data,
                value,
                exact_integer,
                depth + 1,
            ));
        }
    }

    let abs_value = value.abs();
    let is_fractional = exact_integer.is_none() && abs_value.fract().abs() > 1e-12;
    if set.is_fraction_set && abs_value > 0.0 && abs_value < 1.0 {
        return format_fraction_ruleset(set, sets, set_name, locale_id, number_data, abs_value, depth);
    }

    if is_fractional {
        let whole_part = abs_value.trunc() as u64;
        let fraction_rule = if whole_part == 0 {
            set.proper_fraction
                .as_ref()
                .or(set.improper_fraction.as_ref())
                .or(set.master_fraction.as_ref())
        } else {
            set.improper_fraction.as_ref().or(set.master_fraction.as_ref())
        };
        if let Some(parts) = fraction_rule {
            return Some(render_fraction_rule(
                parts,
                sets,
                set_name,
                locale_id,
                number_data,
                abs_value,
                depth + 1,
            ));
        }
        if let Some(target) = pure_redirect_target(set) {
            return Some(eval_target(
                target,
                sets,
                set_name,
                locale_id,
                number_data,
                abs_value,
                None,
                depth + 1,
            ));
        }
    }

    let whole = match exact_integer {
        Some(integer) => u64::try_from(integer.unsigned_abs()).unwrap_or(u64::MAX),
        None => round_half_even(abs_value),
    };
    let rule = select_numeric_rule(&set.rules, whole)?;
    let (quotient, remainder) = if rule.divisor > 1 {
        (whole / rule.divisor, whole % rule.divisor)
    } else {
        (whole, 0)
    };
    Some(render_parts(
        &rule.parts,
        sets,
        set_name,
        locale_id,
        number_data,
        whole as f64,
        Some(i128::from(whole)),
        quotient,
        remainder,
        rule.divisor > 1,
        depth + 1,
    ))
}

fn redirect_target_for_value(set: &RuleSet, abs_value: f64) -> Option<&SubstitutionTarget> {
    if let Some(target) = pure_redirect_target(set) {
        return Some(target);
    }
    let whole = abs_value.trunc() as u64;
    let rule = select_numeric_rule(&set.rules, whole)?;
    if rule.parts.len() != 1 {
        return None;
    }
    match &rule.parts[0] {
        RulePart::SameValue(target) => Some(target),
        _ => None,
    }
}

fn pure_redirect_target(set: &RuleSet) -> Option<&SubstitutionTarget> {
    if set.rules.len() != 1 || set.rules[0].base != 0 || set.rules[0].parts.len() != 1 {
        return None;
    }
    match &set.rules[0].parts[0] {
        RulePart::SameValue(target) => Some(target),
        _ => None,
    }
}

fn select_numeric_rule(rules: &[NumericRule], value: u64) -> Option<&NumericRule> {
    let mut chosen: Option<&NumericRule> = None;
    for rule in rules {
        if rule.base <= value {
            chosen = Some(rule);
        } else {
            break;
        }
    }
    chosen.or_else(|| rules.first())
}

fn format_fraction_ruleset(
    set: &RuleSet,
    sets: &HashMap<String, RuleSet>,
    set_name: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    fraction: f64,
    depth: usize,
) -> Option<String> {
    let digits = fraction_digits(fraction);
    if digits.is_empty() {
        return Some(String::new());
    }
    let scale = 10u64.saturating_pow(digits.len() as u32);
    let rule = set
        .rules
        .iter()
        .find(|entry| entry.base >= scale)
        .or_else(|| set.rules.last())?;
    let numerator = (fraction * rule.base as f64).round() as u64;
    Some(render_parts(
        &rule.parts,
        sets,
        set_name,
        locale_id,
        number_data,
        numerator as f64,
        Some(i128::from(numerator)),
        numerator,
        0,
        true,
        depth + 1,
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_fraction_rule(
    parts: &[RulePart],
    sets: &HashMap<String, RuleSet>,
    set_name: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    abs_value: f64,
    depth: usize,
) -> String {
    let whole = abs_value.trunc() as u64;
    let fraction = abs_value - abs_value.trunc();
    let digits = fraction_digits(fraction);
    let mut output = String::new();
    for part in parts {
        match part {
            RulePart::Literal(text) => output.push_str(text),
            RulePart::Optional(inner) => {
                if whole != 0 {
                    output.push_str(&render_fraction_rule(
                        inner,
                        sets,
                        set_name,
                        locale_id,
                        number_data,
                        abs_value,
                        depth,
                    ));
                }
            }
            RulePart::Quotient(target) => {
                output.push_str(&eval_target(
                    target,
                    sets,
                    set_name,
                    locale_id,
                    number_data,
                    whole as f64,
                    Some(i128::from(whole)),
                    depth,
                ));
            }
            RulePart::Remainder(target) => match target {
                SubstitutionTarget::SameSet => {
                    output.push_str(&format_digit_sequence(
                        &digits,
                        sets,
                        set_name,
                        locale_id,
                        number_data,
                        " ",
                        depth,
                    ));
                }
                SubstitutionTarget::RuleSet(target_name) => {
                    if sets.get(target_name).is_some_and(|rule_set| rule_set.is_fraction_set) {
                        if let Some(rendered) =
                            format_in_set(sets, target_name, locale_id, number_data, fraction, None, depth + 1)
                        {
                            output.push_str(&rendered);
                        }
                    } else {
                        output.push_str(&format_digit_sequence(
                            &digits,
                            sets,
                            target_name,
                            locale_id,
                            number_data,
                            " ",
                            depth,
                        ));
                    }
                }
                SubstitutionTarget::DecimalPattern(pattern) => {
                    output.push_str(&format_decimal_target(pattern, number_data, fraction, None));
                }
            },
            RulePart::Modulus(target) => {
                let target_set = match target {
                    SubstitutionTarget::RuleSet(name) => name.as_str(),
                    _ => set_name,
                };
                output.push_str(&format_digit_sequence(
                    &digits,
                    sets,
                    target_set,
                    locale_id,
                    number_data,
                    "",
                    depth,
                ));
            }
            RulePart::SameValue(target) => {
                output.push_str(&eval_target(
                    target,
                    sets,
                    set_name,
                    locale_id,
                    number_data,
                    abs_value,
                    None,
                    depth,
                ));
            }
            RulePart::Plural { ordinal, forms } => {
                output.push_str(&select_plural_form(locale_id, whole, *ordinal, forms));
            }
        }
    }
    output
}

fn format_digit_sequence(
    digits: &str,
    sets: &HashMap<String, RuleSet>,
    set_name: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    separator: &str,
    depth: usize,
) -> String {
    let mut pieces = Vec::with_capacity(digits.len());
    for character in digits.chars() {
        let digit_value = u64::from(character as u8 - b'0');
        let rendered = format_in_set(
            sets,
            set_name,
            locale_id,
            number_data,
            digit_value as f64,
            Some(i128::from(digit_value)),
            depth + 1,
        )
        .unwrap_or_else(|| character.to_string());
        pieces.push(rendered);
    }
    pieces.join(separator)
}

#[allow(clippy::too_many_arguments)]
fn render_parts(
    parts: &[RulePart],
    sets: &HashMap<String, RuleSet>,
    set_name: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    value: f64,
    exact_integer: Option<i128>,
    quotient: u64,
    remainder: u64,
    has_divisor: bool,
    depth: usize,
) -> String {
    let mut output = String::new();
    for part in parts {
        match part {
            RulePart::Literal(text) => output.push_str(text),
            RulePart::Optional(inner) => {
                if remainder != 0 {
                    output.push_str(&render_parts(
                        inner,
                        sets,
                        set_name,
                        locale_id,
                        number_data,
                        value,
                        exact_integer,
                        quotient,
                        remainder,
                        has_divisor,
                        depth,
                    ));
                }
            }
            RulePart::Quotient(target) => {
                output.push_str(&eval_target(
                    target,
                    sets,
                    set_name,
                    locale_id,
                    number_data,
                    quotient as f64,
                    Some(i128::from(quotient)),
                    depth,
                ));
            }
            RulePart::Remainder(target) | RulePart::Modulus(target) => {
                let (sub_value, sub_exact) = if has_divisor {
                    (remainder as f64, Some(i128::from(remainder)))
                } else {
                    (value, exact_integer)
                };
                output.push_str(&eval_target(
                    target,
                    sets,
                    set_name,
                    locale_id,
                    number_data,
                    sub_value,
                    sub_exact,
                    depth,
                ));
            }
            RulePart::SameValue(target) => {
                output.push_str(&eval_target(
                    target,
                    sets,
                    set_name,
                    locale_id,
                    number_data,
                    value,
                    exact_integer,
                    depth,
                ));
            }
            RulePart::Plural { ordinal, forms } => {
                let selector = if has_divisor {
                    quotient
                } else {
                    exact_integer.map_or(value.abs().round() as u64, |whole| whole.unsigned_abs() as u64)
                };
                output.push_str(&select_plural_form(locale_id, selector, *ordinal, forms));
            }
        }
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn eval_target(
    target: &SubstitutionTarget,
    sets: &HashMap<String, RuleSet>,
    current_set: &str,
    locale_id: &str,
    number_data: &NumberLocaleData,
    value: f64,
    exact_integer: Option<i128>,
    depth: usize,
) -> String {
    match target {
        SubstitutionTarget::SameSet => format_in_set(
            sets,
            current_set,
            locale_id,
            number_data,
            value,
            exact_integer,
            depth + 1,
        )
        .unwrap_or_default(),
        SubstitutionTarget::RuleSet(target_name) => format_in_set(
            sets,
            target_name,
            locale_id,
            number_data,
            value,
            exact_integer,
            depth + 1,
        )
        .unwrap_or_default(),
        SubstitutionTarget::DecimalPattern(pattern) => {
            format_decimal_target(pattern, number_data, value, exact_integer)
        }
    }
}

fn select_plural_form(locale_id: &str, value: u64, ordinal: bool, forms: &[(String, String)]) -> String {
    let category = if ordinal {
        ordinal_plural_category_for(locale_id, value)
    } else {
        plural_category_for(locale_id, value as f64, 0)
    };
    let keyword = plural_category_name(category);
    if let Some((_, text)) = forms.iter().find(|(name, _)| name == keyword) {
        return text.clone();
    }
    if let Some((_, text)) = forms.iter().find(|(name, _)| name == "other") {
        return text.clone();
    }
    forms.first().map(|(_, text)| text.clone()).unwrap_or_default()
}

fn format_decimal_target(
    pattern: &str,
    number_data: &NumberLocaleData,
    value: f64,
    exact_integer: Option<i128>,
) -> String {
    let parsed = parse_number_pattern(pattern);
    let body = pattern.split(';').next().unwrap_or(pattern);
    let (integer_spec, fraction_spec) = body.split_once('.').unwrap_or((body, ""));
    let min_integer = integer_spec.chars().filter(|&ch| ch == '0').count().max(1);
    let min_fraction = fraction_spec.chars().filter(|&ch| ch == '0').count();
    let max_fraction = min_fraction + fraction_spec.chars().filter(|&ch| ch == '#').count();
    let has_grouping = integer_spec.contains(',');

    let (integer_digits, fraction_digits_text) = if let Some(whole) = exact_integer {
        let mut digits = whole.unsigned_abs().to_string();
        while digits.len() < min_integer {
            digits.insert(0, '0');
        }
        let fraction = if min_fraction > 0 {
            "0".repeat(min_fraction)
        } else {
            String::new()
        };
        (digits, fraction)
    } else {
        let rounded = format!("{:.*}", max_fraction, value.abs());
        let (int_part, fraction_part) = rounded.split_once('.').unwrap_or((&rounded, ""));
        let mut integer_text = int_part.to_string();
        while integer_text.len() < min_integer {
            integer_text.insert(0, '0');
        }
        let mut fraction_text = fraction_part.to_string();
        while fraction_text.len() > min_fraction && fraction_text.ends_with('0') {
            fraction_text.pop();
        }
        (integer_text, fraction_text)
    };

    let grouped = if has_grouping && parsed.primary_group > 0 {
        group_with_minimum(
            &integer_digits,
            &number_data.group,
            parsed.primary_group,
            parsed.secondary_group,
            number_data.minimum_grouping_digits,
        )
    } else {
        integer_digits
    };
    let combined = if fraction_digits_text.is_empty() {
        grouped
    } else {
        format!("{grouped}{}{fraction_digits_text}", number_data.decimal)
    };
    let localized = to_locale_digits(&combined, &number_data.digits);
    let sign = if value.is_sign_negative() && exact_integer.map_or(value < 0.0, |whole| whole < 0) {
        number_data.minus_sign.as_str()
    } else {
        ""
    };
    format!("{sign}{}{localized}{}", parsed.positive_prefix, parsed.positive_suffix)
}

fn group_with_minimum(
    digits: &str,
    separator: &str,
    primary: usize,
    secondary: usize,
    minimum_grouping: usize,
) -> String {
    if primary == 0 || separator.is_empty() || digits.len() < primary + minimum_grouping {
        return digits.to_string();
    }
    let second = if secondary == 0 { primary } else { secondary };
    let mut parts = Vec::new();
    let mut end = digits.len();
    let mut step = primary;
    while end > step {
        parts.push(&digits[end - step..end]);
        end -= step;
        step = second;
    }
    parts.push(&digits[..end]);
    parts.reverse();
    parts.join(separator)
}

fn round_half_even(value: f64) -> u64 {
    let floor = value.floor();
    let diff = value - floor;
    let base = floor as u64;
    if diff > 0.5 || (diff == 0.5 && !base.is_multiple_of(2)) {
        base.saturating_add(1)
    } else {
        base
    }
}

fn fraction_digits(fraction: f64) -> String {
    let formatted = format!("{:.*}", MAX_FRACTION_DIGITS, fraction.abs());
    let (_, after_dot) = formatted.split_once('.').unwrap_or(("", ""));
    after_dot.trim_end_matches('0').to_string()
}
