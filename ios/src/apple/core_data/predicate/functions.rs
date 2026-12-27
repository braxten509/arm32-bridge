//! `NSExpression` functions, blocks, set mixes and subqueries.
//!
//! Used by `super::register`, `super::evaluate` (working an expression out) and `super::accessors`
//! (an expression's text and type). Uses `super::evaluate` for values and predicates,
//! `crate::apple::core_data::collections` and `crate::apple::services::extras`.
//!
//! Main parts, in order: `register`, the constructors, `worked_out`, number and list functions, and
//! the property getters.

use super::evaluate::{arithmetic, compare_values, evaluate, fold, key_path_value, members, value_of};
use super::lookups::{call_method, converted, found, item_of};
use super::{expression_of, make_expression, Expression, SetMix, CASE_INSENSITIVE, DIACRITIC_INSENSITIVE};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::libc::arc4random;
use crate::apple_system::mach::{block_copy, BlockHeader};

/// The functions Apple names, besides those on two numbers in `TWO_NUMBERS`.
const OTHER_FUNCTIONS: [&str; 30] = [
    "sum:",
    "count:",
    "min:",
    "max:",
    "average:",
    "median:",
    "mode:",
    "stddev:",
    "modulus:by:",
    "sqrt:",
    "log:",
    "ln:",
    "exp:",
    "ceiling:",
    "floor:",
    "trunc:",
    "abs:",
    "now",
    "uppercase:",
    "lowercase:",
    "onesComplement:",
    "noindex:",
    "random",
    "randomn:",
    "canonical:",
    "length:",
    "distanceToLocation:fromLocation:",
    KEY_PATH_FUNCTION,
    ITEM_FUNCTION,
    CONVERSION_FUNCTION,
];
/// How `$thing.name` in a format string is kept: as a call that looks the keys up in the first argument.
pub(super) const KEY_PATH_FUNCTION: &str = "valueForKeyPath:";
/// How `list[index]` is kept.
pub(super) const ITEM_FUNCTION: &str = "objectFrom:withIndex:";
/// How `CAST(value, 'Class')` is kept.
pub(super) const CONVERSION_FUNCTION: &str = "castObject:toType:";
/// Functions that are the same as a sign between two numbers.
const TWO_NUMBERS: [(&str, &str); 10] = [
    ("add:to:", "+"),
    ("from:subtract:", "-"),
    ("multiply:by:", "*"),
    ("divide:by:", "/"),
    ("raise:toPower:", "**"),
    ("bitwiseAnd:with:", "&"),
    ("bitwiseOr:with:", "|"),
    ("bitwiseXor:with:", "^"),
    ("leftshift:by:", "<<"),
    ("rightshift:by:", ">>"),
];

const DISTANCE: &str = "distanceFromLocation:";
/// The class Apple's own functions belong to.
const HELPER_CLASS: &str = "_NSPredicateUtilities";

/// Registers the constructors and getters on `NSExpression`.
pub(super) fn register(class: Class) {
    define_class(HELPER_CLASS, "NSObject", 8);
    class_methods(
        class,
        &[
            ("expressionForAggregate:", for_aggregate as usize),
            ("expressionForFunction:arguments:", for_function as usize),
            (
                "expressionForFunction:selectorName:arguments:",
                for_method_call as usize,
            ),
            (
                "expressionForConditional:trueExpression:falseExpression:",
                for_choice as usize,
            ),
            ("expressionForAnyKey", for_any_key as usize),
            ("expressionForBlock:arguments:", for_block as usize),
            ("expressionForUnionSet:with:", for_union as usize),
            ("expressionForIntersectSet:with:", for_intersection as usize),
            ("expressionForMinusSet:with:", for_difference as usize),
            (
                "expressionForSubquery:usingIteratorVariable:predicate:",
                for_subquery as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("function", function_name as usize),
            ("operand", function_operand as usize),
            ("arguments", function_arguments as usize),
            ("trueExpression", when_true as usize),
            ("falseExpression", when_false as usize),
            ("expressionBlock", inner_block as usize),
            ("collection", inner_collection as usize),
            ("predicate", inner_predicate as usize),
            ("leftExpression", first_side as usize),
            ("rightExpression", second_side as usize),
        ],
    );
    let search = runtime::class_named("NSFetchRequestExpression");
    class_methods(
        search,
        &[("expressionForFetch:context:countOnly:", for_search as usize)],
    );
    methods(
        search,
        &[
            ("requestExpression", search_request as usize),
            ("contextExpression", search_context as usize),
            ("isCountOnlyRequest", search_counts as usize),
        ],
    );
}

extern "C" fn for_aggregate(_: Class, _: Sel, list: Id) -> Id {
    make_expression(Expression::Aggregate(members(list).unwrap_or_default()))
}

extern "C" fn for_function(_: Class, _: Sel, name: Id, arguments: Id) -> Id {
    let name = string::get(name);
    let list = members(arguments).unwrap_or_default();
    if let Some((_, symbol)) = TWO_NUMBERS.iter().find(|(known, _)| *known == name) {
        if let [left, right] = list[..] {
            return make_expression(Expression::Arithmetic { symbol, left, right });
        }
    }
    match OTHER_FUNCTIONS.iter().find(|known| **known == name) {
        Some(name) if list.len() == name.matches(':').count() => {
            make_expression(Expression::Function { name, arguments: list })
        }
        _ => {
            let reason = format!("Unable to parse function name '{name}' into supported selector ({name})");
            collections::raise_named("NSInvalidArgumentException", reason);
            0
        }
    }
}

extern "C" fn for_method_call(_: Class, _: Sel, target: Id, method: Id, arguments: Id) -> Id {
    make_expression(Expression::Call {
        target,
        method: string::get(method),
        arguments: members(arguments).unwrap_or_default(),
    })
}

extern "C" fn for_choice(_: Class, _: Sel, predicate: Id, when_true: Id, when_false: Id) -> Id {
    make_expression(Expression::Choice {
        predicate,
        when_true,
        when_false,
    })
}

extern "C" fn for_any_key(_: Class, _: Sel) -> Id {
    make_expression(Expression::AnyKey)
}

/// The sign that means the same as the function called `name`.
pub(super) fn sign_of(name: &str) -> Option<&'static str> {
    TWO_NUMBERS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, sign)| *sign)
}

/// The full name of a function called `name` in a format string.
pub(super) fn known_function(name: &str) -> Option<&'static str> {
    if name.contains(':') {
        return OTHER_FUNCTIONS.iter().find(|known| **known == name).copied();
    }
    OTHER_FUNCTIONS
        .iter()
        .find(|known| known.matches(':').count() <= 1 && known.trim_end_matches(':').eq_ignore_ascii_case(name))
        .copied()
}

extern "C" fn for_block(_: Class, _: Sel, block: usize, arguments: Id) -> Id {
    make_expression(Expression::Block {
        block: block_copy(block as *mut BlockHeader) as usize,
        arguments: members(arguments).unwrap_or_default(),
    })
}

fn mixed(mix: SetMix, left: Id, right: Id) -> Id {
    make_expression(Expression::Sets { mix, left, right })
}

extern "C" fn for_union(_: Class, _: Sel, left: Id, right: Id) -> Id {
    mixed(SetMix::Union, left, right)
}

extern "C" fn for_intersection(_: Class, _: Sel, left: Id, right: Id) -> Id {
    mixed(SetMix::Intersection, left, right)
}

extern "C" fn for_difference(_: Class, _: Sel, left: Id, right: Id) -> Id {
    mixed(SetMix::Difference, left, right)
}

extern "C" fn for_subquery(_: Class, _: Sel, collection: Id, variable: Id, predicate: Id) -> Id {
    make_expression(Expression::Subquery {
        collection,
        variable: string::get(variable),
        predicate,
    })
}

extern "C" fn for_search(_: Class, _: Sel, request: Id, context: Id, count_only: u8) -> Id {
    make_expression(Expression::Fetch {
        request,
        context,
        count_only: count_only != 0,
    })
}

extern "C" fn search_request(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Fetch { request, .. }) => *request,
        _ => 0,
    }
}

extern "C" fn search_context(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Fetch { context, .. }) => *context,
        _ => 0,
    }
}

extern "C" fn search_counts(this: Id, _: Sel) -> bool {
    matches!(expression_of(this), Some(Expression::Fetch { count_only: true, .. }))
}

/// The value of one of the kinds of expression this file makes, or nil for any other.
pub(super) fn worked_out(expression: &Expression, object: Id, variables: Id) -> Id {
    let value = |item: Id| value_of(item, object, variables);
    match expression {
        Expression::Function { name, arguments } if *name == ITEM_FUNCTION => {
            let place = match expression_of(arguments[1]) {
                Some(Expression::Place(place)) => Some(*place),
                _ => None,
            };
            item_of(value(arguments[0]), place, value(arguments[1]))
        }
        Expression::KeyPathPart(path) => string::hand_out(path),
        Expression::Place(place) => string::hand_out(place),
        Expression::AnyKey => {
            let reason = "Cannot evaluate an ANYKEY predicate in memory.  This predicate is for Spotlight use only.";
            collections::raise_named("NSInvalidArgumentException", reason.into());
            0
        }
        Expression::Setting { name, value: new } => {
            let new = value(*new);
            if new != 0 && runtime::responds(variables, "setObject:forKey:") {
                runtime::send(variables, "setObject:forKey:", &[new, string::hand_out(name)]);
            }
            new
        }
        Expression::Choice {
            predicate,
            when_true,
            when_false,
        } => value(match evaluate(*predicate, object, variables) {
            true => *when_true,
            false => *when_false,
        }),
        Expression::Call {
            target,
            method,
            arguments,
        } => {
            let values: Vec<Id> = arguments.iter().map(|&item| value(item)).collect();
            call_method(value(*target), method, &values)
        }
        Expression::Function { name, arguments } => {
            let values: Vec<Id> = arguments.iter().map(|&item| value(item)).collect();
            call_function(name, &values)
        }
        Expression::Block { block, arguments } => {
            let header = *block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, Id, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
            invoke(*block, object, collections::array_autoreleased(arguments), variables)
        }
        Expression::Sets { mix, left, right } => {
            let (Some(first), Some(second)) = (members(value(*left)), members(value(*right))) else {
                return 0;
            };
            mix_sets(*mix, first, second)
        }
        Expression::Fetch {
            request,
            context,
            count_only,
        } => found(value(*request), value(*context), *count_only),
        Expression::Subquery {
            collection,
            variable,
            predicate,
        } => {
            let Some(list) = members(value(*collection)) else {
                return 0;
            };
            let mut known = if variables == 0 {
                Vec::new()
            } else {
                collections::dictionary_pairs(variables)
            };
            known.retain(|(name, _)| string::get(*name) != *variable);
            let passes = |&item: &Id| {
                let mut pairs = known.clone();
                pairs.push((string::hand_out(variable), item));
                evaluate(
                    *predicate,
                    object,
                    counted::autorelease(collections::dictionary_from(&pairs)),
                )
            };
            collections::array_autoreleased(&list.into_iter().filter(passes).collect::<Vec<_>>())
        }
        _ => 0,
    }
}

fn mix_sets(mix: SetMix, mut first: Vec<Id>, second: Vec<Id>) -> Id {
    let has = |list: &[Id], item: Id| {
        list.iter()
            .any(|&other| other == item || runtime::send(other, "isEqual:", &[item]) & 0xFF != 0)
    };
    match mix {
        SetMix::Union => first.extend(second),
        SetMix::Intersection => first.retain(|&item| has(&second, item)),
        SetMix::Difference => first.retain(|&item| !has(&second, item)),
    }
    counted::autorelease(extras::set_from(&first))
}

fn call_function(name: &str, values: &[Id]) -> Id {
    match (name, values) {
        ("now", _) => runtime::send(runtime::class_named("NSDate"), "date", &[]),
        ("noindex:", &[value]) => value,
        (KEY_PATH_FUNCTION, &[object, path]) => key_path_value(object, &string::get(path)),
        ("uppercase:" | "lowercase:", &[text]) if string::is_string(text) => {
            let selector = if name == "uppercase:" {
                "uppercaseString"
            } else {
                "lowercaseString"
            };
            runtime::send(text, selector, &[])
        }
        (CONVERSION_FUNCTION, &[value, kind]) => converted(value, kind),
        ("random", _) => counted::autorelease(collections::number_float(
            f64::from(arc4random()) / (f64::from(u32::MAX) + 1.0),
        )),
        ("randomn:", &[limit]) if collections::is_number(limit) => {
            let limit = collections::number_as_i64(limit).max(1);
            counted::autorelease(collections::number_int(i64::from(arc4random()) % limit))
        }
        ("length:", &[text]) if string::is_string(text) => {
            counted::autorelease(collections::number_int(string::units(text).len() as i64))
        }
        ("canonical:", &[text]) if string::is_string(text) => {
            let ignored = CASE_INSENSITIVE | DIACRITIC_INSENSITIVE;
            counted::autorelease(string::make(&fold(&string::get(text), ignored)))
        }
        ("distanceToLocation:fromLocation:", &[place, from]) if runtime::responds(place, DISTANCE) => {
            let imp = runtime::imp_for(place, runtime::sel(DISTANCE)).unwrap_or(0);
            let distance: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(imp) };
            counted::autorelease(collections::number_float(distance(place, runtime::sel(DISTANCE), from)))
        }
        ("onesComplement:", &[value]) if collections::is_number(value) => {
            counted::autorelease(collections::number_int(!collections::number_as_i64(value)))
        }
        ("abs:", &[value]) if collections::is_number(value) && !collections::number_is_float(value) => {
            counted::autorelease(collections::number_int(
                collections::number_as_i64(value).wrapping_abs(),
            ))
        }
        ("modulus:by:", &[left, right]) if collections::is_number(left) && collections::is_number(right) => {
            match collections::number_as_i64(left).checked_rem(collections::number_as_i64(right)) {
                Some(rest) => counted::autorelease(collections::number_int(rest)),
                None => 0,
            }
        }
        (_, &[list]) if members(list).is_some() => of_list(name, &members(list).unwrap_or_default()),
        (_, &[value]) if collections::is_number(value) => of_number(name, collections::number_as_f64(value))
            .map_or(0, |number| counted::autorelease(collections::number_float(number))),
        _ => 0,
    }
}

fn of_number(name: &str, value: f64) -> Option<f64> {
    Some(match name {
        "sqrt:" => value.sqrt(),
        "log:" => value.log10(),
        "ln:" => value.ln(),
        "exp:" => value.exp(),
        "ceiling:" => value.ceil(),
        "floor:" => value.floor(),
        "trunc:" => value.trunc(),
        "abs:" => value.abs(),
        _ => return None,
    })
}

fn of_list(name: &str, list: &[Id]) -> Id {
    if name == "count:" {
        return counted::autorelease(collections::number_int(list.len() as i64));
    }
    let sorted = collections::merge_sort(list.to_vec(), &mut |left, right| {
        compare_values(left, right, 0).unwrap_or(std::cmp::Ordering::Equal)
    });
    match name {
        "min:" => return sorted.first().copied().unwrap_or(0),
        "max:" => return sorted.last().copied().unwrap_or(0),
        "mode:" => return most_common(&sorted),
        _ => {}
    }
    let mut numbers = sorted.iter().copied().filter(|&item| collections::is_number(item));
    if name == "sum:" {
        let first = counted::autorelease(collections::number_int(0));
        return numbers.fold(first, |total, item| arithmetic("+", total, item));
    }
    let numbers: Vec<f64> = numbers.by_ref().map(collections::number_as_f64).collect();
    if numbers.is_empty() {
        return 0;
    }
    let average = numbers.iter().sum::<f64>() / numbers.len() as f64;
    let middle = numbers.len() / 2;
    counted::autorelease(collections::number_float(match name {
        "average:" => average,
        "median:" if numbers.len() % 2 == 1 => numbers[middle],
        "median:" => f64::midpoint(numbers[middle - 1], numbers[middle]),
        "stddev:" => {
            let spread: f64 = numbers.iter().map(|number| (number - average).powi(2)).sum();
            (spread / numbers.len() as f64).sqrt()
        }
        _ => return 0,
    }))
}

/// The values that turn up most in a sorted list, as a list.
fn most_common(sorted: &[Id]) -> Id {
    let runs: Vec<&[Id]> = sorted
        .chunk_by(|&left, &right| compare_values(left, right, 0) == Some(std::cmp::Ordering::Equal))
        .collect();
    let longest = runs.iter().map(|run| run.len()).max().unwrap_or(0);
    let common: Vec<Id> = runs
        .iter()
        .filter(|run| run.len() == longest)
        .map(|run| run[0])
        .collect();
    collections::array_autoreleased(&common)
}

/// The function's name in Apple's words, also for a sign between two numbers.
pub(super) fn name_of(expression: &Expression) -> Option<&'static str> {
    match expression {
        Expression::Function { name, .. } => Some(name),
        Expression::Arithmetic { symbol, .. } => TWO_NUMBERS
            .iter()
            .find(|(_, sign)| sign == symbol)
            .map(|(name, _)| *name),
        _ => None,
    }
}

extern "C" fn function_name(this: Id, _: Sel) -> Id {
    if let Some(Expression::Call { method, .. }) = expression_of(this) {
        return string::hand_out(method);
    }
    expression_of(this).and_then(name_of).map_or(0, string::hand_out)
}

/// Whom the function is sent to; Apple's own functions belong to a helper class.
extern "C" fn function_operand(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Call { target, .. }) => *target,
        Some(Expression::Function { name, arguments }) if *name == KEY_PATH_FUNCTION && arguments.len() == 2 => {
            arguments[0]
        }
        Some(Expression::Function { .. } | Expression::Arithmetic { .. }) => {
            make_expression(Expression::Constant(runtime::class_named(HELPER_CLASS)))
        }
        _ => 0,
    }
}

extern "C" fn when_true(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Choice { when_true, .. }) => *when_true,
        _ => 0,
    }
}

extern "C" fn when_false(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Choice { when_false, .. }) => *when_false,
        _ => 0,
    }
}

extern "C" fn inner_block(this: Id, _: Sel) -> usize {
    match expression_of(this) {
        Some(Expression::Block { block, .. }) => *block,
        _ => 0,
    }
}

extern "C" fn function_arguments(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Function { name, arguments }) if *name == KEY_PATH_FUNCTION && arguments.len() == 2 => {
            collections::array_autoreleased(&arguments[1..])
        }
        Some(Expression::Call { arguments, .. }) => collections::array_autoreleased(arguments),
        Some(Expression::Function { arguments, .. } | Expression::Block { arguments, .. }) => {
            collections::array_autoreleased(arguments)
        }
        Some(Expression::Arithmetic { left, right, .. }) => collections::array_autoreleased(&[*left, *right]),
        _ => 0,
    }
}

extern "C" fn inner_collection(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Aggregate(list)) => collections::array_autoreleased(list),
        Some(Expression::Subquery { collection, .. }) => *collection,
        _ => 0,
    }
}

extern "C" fn inner_predicate(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Subquery { predicate, .. } | Expression::Choice { predicate, .. }) => *predicate,
        _ => 0,
    }
}

extern "C" fn first_side(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Sets { left, .. }) => *left,
        _ => 0,
    }
}

extern "C" fn second_side(this: Id, _: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Sets { right, .. }) => *right,
        _ => 0,
    }
}
