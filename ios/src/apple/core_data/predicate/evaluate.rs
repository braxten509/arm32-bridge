//! Predicate evaluation, value comparisons, string matching, and collection filtering methods.
//!
//! Used by `super::mod` (which re-exports `compare_values` and `matches`), `super::sort` (via
//! `key_path_value`), `super::accessors` (via `value_of`), and `super::register`. Uses
//! `crate::apple::core_data::{collections, exception, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: public `compare_values` and `matches`, `register`, shared key-path and
//! expression-value helpers, comparison/wildcard/regex helpers, and collection filtering methods.

use std::cmp::Ordering;

use super::{
    expression_of, predicate_of, Expression, Predicate, ALL, AND, ANY, BEGINS_WITH, BETWEEN, CASE_INSENSITIVE,
    CONTAINS, DIACRITIC_INSENSITIVE, ENDS_WITH, EQUAL, GREATER, GREATER_OR_EQUAL, IN, LESS, LESS_OR_EQUAL, LIKE,
    MATCHES, NOT_EQUAL, OR,
};
use crate::apple::core_data::{collections, exception, regex, string};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Orders two values like `NSComparisonPredicate`: numbers, folded strings, or `-compare:`.
pub fn compare_values(left: Id, right: Id, options: usize) -> Option<Ordering> {
    if left == 0 || right == 0 {
        return None;
    }
    if collections::is_number(left) && collections::is_number(right) {
        let (x, y) = (collections::number_as_f64(left), collections::number_as_f64(right));
        if x.fract() == 0.0 && y.fract() == 0.0 && x.abs() < 9.0e15 && y.abs() < 9.0e15 {
            return Some(collections::number_as_i64(left).cmp(&collections::number_as_i64(right)));
        }
        return x.partial_cmp(&y);
    }
    if string::is_string(left) && string::is_string(right) {
        return Some(fold(&string::get(left), options).cmp(&fold(&string::get(right), options)));
    }
    if runtime::responds(left, "compare:") {
        return Some((runtime::send(left, "compare:", &[right]) as isize).cmp(&0));
    }
    None
}

/// Reports whether `object` satisfies `predicate_id` (built-in or custom game `NSPredicate`).
pub fn matches(predicate_id: Id, object: Id) -> bool {
    if predicate_of(predicate_id).is_some() {
        evaluate(predicate_id, object, 0)
    } else {
        runtime::send(predicate_id, "evaluateWithObject:", &[object]) & 0xFF != 0
    }
}

/// Registers evaluation methods on `NSPredicate` and filter methods on `NSArray`/`NSSet`.
pub(super) fn register(predicate_class: Class) {
    methods(
        predicate_class,
        &[
            ("evaluateWithObject:", evaluate_with_object as usize),
            (
                "evaluateWithObject:substitutionVariables:",
                evaluate_with_variables as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSArray"),
        &[("filteredArrayUsingPredicate:", array_filtered as usize)],
    );
    methods(
        runtime::class_named("NSMutableArray"),
        &[("filterUsingPredicate:", array_filter as usize)],
    );
    methods(
        runtime::class_named("NSSet"),
        &[("filteredSetUsingPredicate:", set_filtered as usize)],
    );
}

pub(super) fn key_path_value(object: Id, path: &str) -> Id {
    if object == 0 {
        return 0;
    }
    runtime::send(object, "valueForKeyPath:", &[string::make(path)])
}

pub(super) fn value_of(expression_id: Id, object: Id, variables: Id) -> Id {
    match expression_of(expression_id) {
        Some(Expression::Constant(value)) => *value,
        Some(Expression::Evaluated) => object,
        Some(Expression::KeyPath(path)) => key_path_value(object, path),
        Some(Expression::Variable(name)) => collections::dictionary_get(variables, string::make(name)),
        Some(Expression::Aggregate(list)) => collections::array_from(
            &list
                .iter()
                .map(|&item| value_of(item, object, variables))
                .collect::<Vec<_>>(),
        ),
        None => 0,
    }
}

fn null_singleton() -> Id {
    runtime::send(runtime::class_named("NSNull"), "null", &[])
}

/// Extracts member elements of an array, set, or dictionary's values.
fn members(value: Id) -> Option<Vec<Id>> {
    if value == 0 {
        return None;
    }
    if collections::is_array(value) {
        return Some(collections::array_items(value));
    }
    if collections::is_dictionary(value) {
        return Some(
            collections::dictionary_pairs(value)
                .into_iter()
                .map(|(_, entry_value)| entry_value)
                .collect(),
        );
    }
    let set = runtime::class_named("NSSet");
    if set != 0 && runtime::send(value, "isKindOfClass:", &[set]) & 0xFF != 0 {
        return Some(collections::array_items(runtime::send(value, "allObjects", &[])));
    }
    None
}

fn fold(text: &str, options: usize) -> String {
    let mut out: String = if options & DIACRITIC_INSENSITIVE != 0 {
        text.chars().map(strip_diacritic).collect()
    } else {
        text.to_string()
    };
    if options & CASE_INSENSITIVE != 0 {
        out = out.to_lowercase();
    }
    out
}

/// Maps accented Latin characters to their unaccented base letter for `[d]` comparisons.
fn strip_diacritic(character: char) -> char {
    const FROM: &str = "àáâãäåāăąçćčďèéêëēėęěìíîïīįłñńňòóôõöøōőŕřśšşťùúûüūůűųýÿźżžÀÁÂÃÄÅĀĂĄÇĆČĎÈÉÊËĒĖĘĚÌÍÎÏĪĮŁÑŃŇÒÓÔÕÖØŌŐŔŘŚŠŞŤÙÚÛÜŪŮŰŲÝŸŹŻŽ";
    const TO: &str = "aaaaaaaaacccdeeeeeeeeiiiiiilnnnoooooooorrsssstuuuuuuuuyyzzzAAAAAAAAACCCDEEEEEEEEIIIIIILNNNOOOOOOOORRSSSTUUUUUUUUYYZZZ";
    FROM.chars()
        .position(|accented| accented == character)
        .and_then(|i| TO.chars().nth(i))
        .unwrap_or(character)
}

fn is_null_or_nil(value: Id) -> bool {
    value == 0 || value == null_singleton()
}

fn values_equal(left: Id, right: Id, options: usize) -> bool {
    if is_null_or_nil(left) || is_null_or_nil(right) {
        return is_null_or_nil(left) && is_null_or_nil(right);
    }
    if string::is_string(left) && string::is_string(right) {
        return fold(&string::get(left), options) == fold(&string::get(right), options);
    }
    if collections::is_number(left) && collections::is_number(right) {
        return collections::number_as_f64(left) == collections::number_as_f64(right);
    }
    left == right || runtime::send(left, "isEqual:", &[right]) & 0xFF != 0
}

/// Evaluates `LIKE` wildcard matching (`*` matches any sequence, `?` matches one character).
fn like_match(text: &[char], pattern: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => (0..=text.len()).any(|skip| like_match(&text[skip..], rest)),
        Some(('?', rest)) => !text.is_empty() && like_match(&text[1..], rest),
        Some(('\\', rest)) if !rest.is_empty() => text.first() == rest.first() && like_match(&text[1..], &rest[1..]),
        Some((character, rest)) => text.first() == Some(character) && like_match(&text[1..], rest),
    }
}

fn compare_one(left: Id, right: Id, operator: usize, options: usize) -> bool {
    let text = |value: Id| string::is_string(value).then(|| fold(&string::get(value), options));
    let pattern = |value: Id| string::is_string(value).then(|| fold(&string::get(value), options & !CASE_INSENSITIVE));
    match operator {
        EQUAL => values_equal(left, right, options),
        NOT_EQUAL => !values_equal(left, right, options),
        LESS => compare_values(left, right, options) == Some(Ordering::Less),
        LESS_OR_EQUAL => matches!(
            compare_values(left, right, options),
            Some(Ordering::Less | Ordering::Equal)
        ),
        GREATER => compare_values(left, right, options) == Some(Ordering::Greater),
        GREATER_OR_EQUAL => matches!(
            compare_values(left, right, options),
            Some(Ordering::Greater | Ordering::Equal)
        ),
        BEGINS_WITH => matches!((text(left), text(right)), (Some(lhs), Some(rhs)) if lhs.starts_with(&rhs)),
        ENDS_WITH => matches!((text(left), text(right)), (Some(lhs), Some(rhs)) if lhs.ends_with(&rhs)),
        LIKE => match (text(left), text(right)) {
            (Some(lhs), Some(rhs)) => like_match(&lhs.chars().collect::<Vec<_>>(), &rhs.chars().collect::<Vec<_>>()),
            _ => false,
        },
        // The pattern keeps its case, which means something in it: `\D` is not `\d`.
        MATCHES => match (text(left), pattern(right)) {
            (Some(lhs), Some(rhs)) => {
                let compiling = if options & CASE_INSENSITIVE != 0 {
                    regex::CASE_INSENSITIVE
                } else {
                    0
                };
                regex::compile(&format!(r"\A(?:{rhs})\z"), compiling)
                    .is_ok_and(|compiled| compiled.is_match(&lhs).unwrap_or(false))
            }
            _ => false,
        },
        CONTAINS => match members(left) {
            Some(list) => list.iter().any(|&item| values_equal(item, right, options)),
            None => matches!((text(left), text(right)), (Some(lhs), Some(rhs)) if lhs.contains(&rhs)),
        },
        IN => match members(right) {
            Some(list) => list.iter().any(|&item| values_equal(left, item, options)),
            None => matches!((text(left), text(right)), (Some(lhs), Some(rhs)) if rhs.contains(&lhs)),
        },
        BETWEEN => match members(right).as_deref() {
            Some([low, high]) => {
                matches!(
                    compare_values(left, *low, options),
                    Some(Ordering::Greater | Ordering::Equal)
                ) && matches!(
                    compare_values(left, *high, options),
                    Some(Ordering::Less | Ordering::Equal)
                )
            }
            _ => false,
        },
        _ => false,
    }
}

/// Asks a predicate's block about one object.
fn call_test(block: usize, object: Id, variables: Id) -> bool {
    let header = block as *const BlockHeader;
    let test: extern "C" fn(usize, Id, Id) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    test(block, object, variables) != 0
}

fn evaluate(predicate_id: Id, object: Id, variables: Id) -> bool {
    match predicate_of(predicate_id) {
        Some(Predicate::Value(value)) => *value,
        Some(Predicate::Block(block)) => call_test(*block, object, variables),
        Some(Predicate::Compound { kind, subpredicates }) => match *kind {
            AND => subpredicates
                .iter()
                .all(|&subpredicate| evaluate(subpredicate, object, variables)),
            OR => subpredicates
                .iter()
                .any(|&subpredicate| evaluate(subpredicate, object, variables)),
            _ => !subpredicates
                .first()
                .is_some_and(|&subpredicate| evaluate(subpredicate, object, variables)),
        },
        Some(Predicate::Comparison {
            left,
            right,
            operator,
            modifier,
            options,
        }) => {
            let left_value = value_of(*left, object, variables);
            let right_value = value_of(*right, object, variables);
            match *modifier {
                ANY => members(left_value).is_some_and(|list| {
                    list.iter()
                        .any(|&item| compare_one(item, right_value, *operator, *options))
                }),
                ALL => members(left_value).is_some_and(|list| {
                    list.iter()
                        .all(|&item| compare_one(item, right_value, *operator, *options))
                }),
                _ => compare_one(left_value, right_value, *operator, *options),
            }
        }
        // Custom subclass overriding `-evaluateWithObject:substitutionVariables:`.
        None if runtime::imp_for(predicate_id, runtime::sel("evaluateWithObject:substitutionVariables:"))
            != Some(evaluate_with_variables as usize) =>
        {
            runtime::send(
                predicate_id,
                "evaluateWithObject:substitutionVariables:",
                &[object, variables],
            ) & 0xFF
                != 0
        }
        // Bare uninitialized `NSPredicate` raises, matching Apple's abstract base class.
        None => {
            let reason = "*** -evaluateWithObject:substitutionVariables: only defined for abstract class.  Define -[NSPredicate evaluateWithObject:substitutionVariables:]!";
            let raised = runtime::send(
                runtime::class_named("NSException"),
                "exceptionWithName:reason:userInfo:",
                &[string::make("NSInvalidArgumentException"), string::make(reason), 0],
            );
            exception::raise(raised);
            false
        }
    }
}

extern "C" fn evaluate_with_object(this: Id, _selector: Sel, object: Id) -> bool {
    evaluate(this, object, 0)
}

extern "C" fn evaluate_with_variables(this: Id, _selector: Sel, object: Id, variables: Id) -> bool {
    evaluate(this, object, variables)
}

extern "C" fn array_filtered(this: Id, _selector: Sel, predicate_id: Id) -> Id {
    let kept: Vec<Id> = collections::array_items(this)
        .into_iter()
        .filter(|&item| matches(predicate_id, item))
        .collect();
    collections::array_from(&kept)
}

extern "C" fn array_filter(this: Id, _selector: Sel, predicate_id: Id) {
    let kept: Vec<Id> = collections::array_items(this)
        .into_iter()
        .filter(|&item| matches(predicate_id, item))
        .collect();
    collections::set_array_items(this, kept);
}

extern "C" fn set_filtered(this: Id, _selector: Sel, predicate_id: Id) -> Id {
    let all = collections::array_items(runtime::send(this, "allObjects", &[]));
    extras::set_from(
        &all.into_iter()
            .filter(|&item| matches(predicate_id, item))
            .collect::<Vec<_>>(),
    )
}
