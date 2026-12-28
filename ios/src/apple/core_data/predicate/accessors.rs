//! Objective-C constructors, property accessors, and formatters for predicates and expressions.
//!
//! Used by `super::register` at startup and `super::predicate_tests` (via `predicate_text`).
//! Uses `super::{evaluate, ...}` AST helpers, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `predicate_text` formatter, `NSComparisonPredicate` and
//! `NSCompoundPredicate` Objective-C methods, and `NSExpression` Objective-C methods.

use super::evaluate::value_of;
use super::functions::{CONVERSION_FUNCTION, ITEM_FUNCTION, KEY_PATH_FUNCTION};
use super::{
    expression_of, fill_predicate, make_expression, make_predicate, predicate_of, return_self, Expression, Predicate,
    SetMix, AGGREGATE_TYPE, ALL, AND, ANY, ANY_KEY_TYPE, BEGINS_WITH, BETWEEN, BLOCK_TYPE, CASE_INSENSITIVE,
    CHOICE_TYPE, CONSTANT_TYPE, CONTAINS, DIACRITIC_INSENSITIVE, DIFFERENCE_TYPE, ENDS_WITH, EQUAL,
    EVALUATED_OBJECT_TYPE, FETCH_TYPE, FUNCTION_TYPE, GREATER, GREATER_OR_EQUAL, IN, INTERSECTION_TYPE,
    KEY_PATH_PART_TYPE, KEY_PATH_TYPE, LESS, LESS_OR_EQUAL, LIKE, LOCALE_SENSITIVE, MATCHES, NORMALIZED, NOT,
    NOT_EQUAL, OR, PLACE_TYPE, SETTING_TYPE, SUBQUERY_TYPE, TOKEN_MATCHES, UNION_TYPE, UTI_CONFORMS_TO, VARIABLE_TYPE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers formatting, copying, constructor, and property-accessor methods on predicate classes.
pub(super) fn register(
    predicate_class: Class,
    comparison_class: Class,
    compound_class: Class,
    expression_class: Class,
) {
    methods(
        predicate_class,
        &[
            ("predicateFormat", predicate_format as usize),
            ("description", predicate_description as usize),
            ("copyWithZone:", return_self as usize),
        ],
    );
    class_methods(
        comparison_class,
        &[(
            "predicateWithLeftExpression:rightExpression:modifier:type:options:",
            comparison_with as usize,
        )],
    );
    methods(
        comparison_class,
        &[
            (
                "initWithLeftExpression:rightExpression:modifier:type:options:",
                comparison_init as usize,
            ),
            ("leftExpression", left_expression as usize),
            ("rightExpression", right_expression as usize),
            ("predicateOperatorType", operator_type as usize),
            ("comparisonPredicateModifier", comparison_modifier as usize),
            ("options", comparison_options as usize),
        ],
    );
    class_methods(
        compound_class,
        &[
            ("andPredicateWithSubpredicates:", compound_and as usize),
            ("orPredicateWithSubpredicates:", compound_or as usize),
            ("notPredicateWithSubpredicate:", compound_not as usize),
        ],
    );
    methods(
        compound_class,
        &[
            ("initWithType:subpredicates:", compound_init as usize),
            ("compoundPredicateType", compound_type as usize),
            ("subpredicates", subpredicates as usize),
        ],
    );
    class_methods(
        expression_class,
        &[
            ("expressionForConstantValue:", expression_for_constant as usize),
            ("expressionForKeyPath:", expression_for_key_path as usize),
            ("expressionForEvaluatedObject", expression_for_evaluated as usize),
            ("expressionForVariable:", expression_for_variable as usize),
        ],
    );
    methods(
        expression_class,
        &[
            ("expressionType", expression_type as usize),
            ("constantValue", expression_constant as usize),
            ("keyPath", expression_key_path as usize),
            ("variable", expression_variable as usize),
            ("expressionValueWithObject:context:", expression_value as usize),
            ("description", expression_description as usize),
            ("copyWithZone:", return_self as usize),
        ],
    );
}

/// Formats an `NSPredicate` back into Apple's predicate format string syntax.
pub(super) fn predicate_text(predicate_id: Id) -> String {
    match predicate_of(predicate_id) {
        Some(Predicate::Value(true)) => "TRUEPREDICATE".into(),
        Some(Predicate::Value(false)) => "FALSEPREDICATE".into(),
        Some(Predicate::Block(block)) => format!("BLOCKPREDICATE({block:#x})"),
        Some(Predicate::Compound { kind, subpredicates }) => {
            let parts: Vec<String> = subpredicates
                .iter()
                .map(|&subpredicate| {
                    if matches!(predicate_of(subpredicate), Some(Predicate::Compound { .. })) {
                        format!("({})", predicate_text(subpredicate))
                    } else {
                        predicate_text(subpredicate)
                    }
                })
                .collect();
            match *kind {
                AND => parts.join(" AND "),
                OR => parts.join(" OR "),
                _ => format!("NOT {}", parts.first().cloned().unwrap_or_default()),
            }
        }
        Some(Predicate::Comparison {
            left,
            right,
            operator,
            modifier,
            options,
        }) => {
            let name = match *operator {
                LESS => "<",
                LESS_OR_EQUAL => "<=",
                GREATER => ">",
                GREATER_OR_EQUAL => ">=",
                EQUAL => "==",
                NOT_EQUAL => "!=",
                MATCHES => "MATCHES",
                LIKE => "LIKE",
                BEGINS_WITH => "BEGINSWITH",
                ENDS_WITH => "ENDSWITH",
                IN => "IN",
                CONTAINS => "CONTAINS",
                BETWEEN => "BETWEEN",
                TOKEN_MATCHES => "TOKENMATCHES",
                UTI_CONFORMS_TO => "UTI-CONFORMS-TO",
                _ => "?",
            };
            let flags: String = [
                (CASE_INSENSITIVE, 'c'),
                (DIACRITIC_INSENSITIVE, 'd'),
                (NORMALIZED, 'n'),
                (LOCALE_SENSITIVE, 'l'),
            ]
            .iter()
            .filter(|(flag, _)| *options & flag != 0)
            .map(|(_, letter)| *letter)
            .collect();
            let flags = if flags.is_empty() { flags } else { format!("[{flags}]") };
            let prefix = match *modifier {
                ANY => "ANY ",
                ALL => "ALL ",
                _ => "",
            };
            format!(
                "{prefix}{} {name}{flags} {}",
                expression_text(*left),
                expression_text(*right)
            )
        }
        None => string::describe(predicate_id),
    }
}

fn expression_text(expression_id: Id) -> String {
    match expression_of(expression_id) {
        Some(Expression::Constant(0)) => "nil".into(),
        Some(Expression::Constant(value)) if runtime::is_kind_of(*value, runtime::class_named("NSArray")) => {
            let items = collections::array_items(*value).into_iter();
            format!("{{{}}}", items.map(constant_text).collect::<Vec<String>>().join(", "))
        }
        Some(Expression::Constant(value)) => constant_text(*value),
        Some(Expression::Evaluated) => "SELF".into(),
        Some(Expression::Variable(name)) => format!("${name}"),
        Some(Expression::KeyPath(path) | Expression::KeyPathPart(path)) => path.clone(),
        Some(Expression::Place(place)) => (*place).into(),
        Some(Expression::AnyKey) => "ANYKEY".into(),
        Some(Expression::Setting { name, value }) => format!("${name} := {}", expression_text(*value)),
        Some(Expression::Choice {
            predicate,
            when_true,
            when_false,
        }) => format!(
            "TERNARY({}, {}, {})",
            predicate_text(*predicate),
            expression_text(*when_true),
            expression_text(*when_false)
        ),
        Some(Expression::Call {
            target,
            method,
            arguments,
        }) => {
            let target = expression_text(*target);
            match arguments.is_empty() {
                true => format!("FUNCTION({target}, {method:?})"),
                false => format!("FUNCTION({target}, {method:?} , {})", texts(arguments)),
            }
        }
        Some(Expression::Arithmetic { symbol, left, right }) => {
            format!("{} {symbol} {}", side_text(*left), side_text(*right))
        }
        Some(Expression::Aggregate(list)) => format!("{{{}}}", texts(list)),
        Some(Expression::Function { name, arguments }) if arguments.is_empty() => format!("{name}()"),
        Some(Expression::Function { name, arguments }) if arguments.len() == 2 => {
            let (first, second) = (expression_text(arguments[0]), expression_text(arguments[1]));
            match *name {
                KEY_PATH_FUNCTION => format!("{first}.{second}"),
                ITEM_FUNCTION => format!("{}[{second}]", side_text(arguments[0])),
                CONVERSION_FUNCTION => format!("CAST({first}, {second})"),
                _ => format!("{name}({first}, {second})"),
            }
        }
        Some(Expression::Function { name, arguments }) if *name == "onesComplement:" => {
            format!("~{}", side_text(arguments[0]))
        }
        Some(Expression::Function { name, arguments }) => format!("{name}({})", texts(arguments)),
        Some(Expression::Block { block, arguments }) => format!("BLOCK({block:#x}, {})", texts(arguments)),
        Some(Expression::Sets { mix, left, right }) => {
            let word = match mix {
                SetMix::Union => "UNION",
                SetMix::Intersection => "INTERSECT",
                SetMix::Difference => "MINUS",
            };
            format!("{} {word} {}", side_text(*left), side_text(*right))
        }
        Some(Expression::Subquery {
            collection,
            variable,
            predicate,
        }) => format!(
            "SUBQUERY({}, ${variable}, {})",
            expression_text(*collection),
            predicate_text(*predicate)
        ),
        Some(Expression::Fetch {
            request,
            context,
            count_only,
        }) => format!(
            "FETCH({}, {}, {})",
            expression_text(*request),
            expression_text(*context),
            if *count_only { "YES" } else { "NO" }
        ),
        None => string::describe(expression_id),
    }
}

/// One value in a predicate's words: a text in quotes, and a date by its seconds since 2001, so
/// that the words can be read back.
fn constant_text(value: Id) -> String {
    if string::is_string(value) {
        format!("{:?}", string::get(value))
    } else if value != 0 && runtime::is_kind_of(value, runtime::class_named("NSDate")) {
        format!("CAST({:.6}, \"NSDate\")", extras::date_value(value))
    } else {
        string::describe(value)
    }
}

fn texts(list: &[Id]) -> String {
    let texts: Vec<String> = list.iter().map(|&item| expression_text(item)).collect();
    texts.join(", ")
}

/// One side of a calculation: a calculation inside another always gets brackets.
fn side_text(expression_id: Id) -> String {
    let text = expression_text(expression_id);
    match expression_of(expression_id) {
        Some(Expression::Arithmetic { .. }) => format!("({text})"),
        _ => text,
    }
}

extern "C" fn left_expression(this: Id, _selector: Sel) -> Id {
    match predicate_of(this) {
        Some(Predicate::Comparison { left, .. }) => *left,
        _ => 0,
    }
}

extern "C" fn right_expression(this: Id, _selector: Sel) -> Id {
    match predicate_of(this) {
        Some(Predicate::Comparison { right, .. }) => *right,
        _ => 0,
    }
}

extern "C" fn operator_type(this: Id, _selector: Sel) -> usize {
    match predicate_of(this) {
        Some(Predicate::Comparison { operator, .. }) => *operator,
        _ => 0,
    }
}

extern "C" fn comparison_modifier(this: Id, _selector: Sel) -> usize {
    match predicate_of(this) {
        Some(Predicate::Comparison { modifier, .. }) => *modifier,
        _ => 0,
    }
}

extern "C" fn comparison_options(this: Id, _selector: Sel) -> usize {
    match predicate_of(this) {
        Some(Predicate::Comparison { options, .. }) => *options,
        _ => 0,
    }
}

extern "C" fn compound_type(this: Id, _selector: Sel) -> usize {
    match predicate_of(this) {
        Some(Predicate::Compound { kind, .. }) => *kind,
        _ => 0,
    }
}

extern "C" fn subpredicates(this: Id, _selector: Sel) -> Id {
    match predicate_of(this) {
        Some(Predicate::Compound { subpredicates, .. }) => collections::array_autoreleased(subpredicates),
        _ => 0,
    }
}

extern "C" fn comparison_init(
    this: Id,
    _selector: Sel,
    left: Id,
    right: Id,
    modifier: usize,
    operator: usize,
    options: usize,
) -> Id {
    fill_predicate(
        this,
        Predicate::Comparison {
            left,
            right,
            operator,
            modifier,
            options,
        },
    )
}

extern "C" fn comparison_with(
    _class: Class,
    _selector: Sel,
    left: Id,
    right: Id,
    modifier: usize,
    operator: usize,
    options: usize,
) -> Id {
    make_predicate(Predicate::Comparison {
        left,
        right,
        operator,
        modifier,
        options,
    })
}

extern "C" fn compound_init(this: Id, _selector: Sel, kind: usize, list: Id) -> Id {
    fill_predicate(
        this,
        Predicate::Compound {
            kind,
            subpredicates: collections::array_items(list),
        },
    )
}

extern "C" fn compound_and(_class: Class, _selector: Sel, list: Id) -> Id {
    make_predicate(Predicate::Compound {
        kind: AND,
        subpredicates: collections::array_items(list),
    })
}

extern "C" fn compound_or(_class: Class, _selector: Sel, list: Id) -> Id {
    make_predicate(Predicate::Compound {
        kind: OR,
        subpredicates: collections::array_items(list),
    })
}

extern "C" fn compound_not(_class: Class, _selector: Sel, inner: Id) -> Id {
    make_predicate(Predicate::Compound {
        kind: NOT,
        subpredicates: vec![inner],
    })
}

extern "C" fn expression_type(this: Id, _selector: Sel) -> usize {
    match expression_of(this) {
        Some(Expression::Constant(_)) | None => CONSTANT_TYPE,
        Some(Expression::Evaluated) => EVALUATED_OBJECT_TYPE,
        Some(Expression::Variable(_)) => VARIABLE_TYPE,
        Some(Expression::KeyPath(_)) => KEY_PATH_TYPE,
        Some(Expression::KeyPathPart(_)) => KEY_PATH_PART_TYPE,
        Some(Expression::Place(_)) => PLACE_TYPE,
        Some(Expression::Setting { .. }) => SETTING_TYPE,
        Some(Expression::AnyKey) => ANY_KEY_TYPE,
        Some(Expression::Choice { .. }) => CHOICE_TYPE,
        Some(Expression::Aggregate(_)) => AGGREGATE_TYPE,
        Some(Expression::Arithmetic { .. } | Expression::Function { .. } | Expression::Call { .. }) => FUNCTION_TYPE,
        Some(Expression::Block { .. }) => BLOCK_TYPE,
        Some(Expression::Subquery { .. }) => SUBQUERY_TYPE,
        Some(Expression::Fetch { .. }) => FETCH_TYPE,
        Some(Expression::Sets { mix, .. }) => match mix {
            SetMix::Union => UNION_TYPE,
            SetMix::Intersection => INTERSECTION_TYPE,
            SetMix::Difference => DIFFERENCE_TYPE,
        },
    }
}

extern "C" fn expression_constant(this: Id, _selector: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Constant(value)) => *value,
        Some(Expression::Aggregate(list)) => collections::array_autoreleased(list),
        _ => 0,
    }
}

extern "C" fn expression_key_path(this: Id, _selector: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::KeyPath(path)) => string::hand_out(path),
        _ => 0,
    }
}

extern "C" fn expression_variable(this: Id, _selector: Sel) -> Id {
    match expression_of(this) {
        Some(Expression::Variable(name)) => string::hand_out(name),
        _ => 0,
    }
}

extern "C" fn expression_value(this: Id, _selector: Sel, object: Id, context: Id) -> Id {
    value_of(this, object, context)
}

extern "C" fn expression_for_constant(_class: Class, _selector: Sel, value: Id) -> Id {
    make_expression(Expression::Constant(value))
}

extern "C" fn expression_for_key_path(_class: Class, _selector: Sel, path: Id) -> Id {
    make_expression(Expression::KeyPath(string::get(path)))
}

extern "C" fn expression_for_evaluated(_class: Class, _selector: Sel) -> Id {
    make_expression(Expression::Evaluated)
}

extern "C" fn expression_for_variable(_class: Class, _selector: Sel, name: Id) -> Id {
    make_expression(Expression::Variable(string::get(name)))
}

extern "C" fn predicate_format(this: Id, _selector: Sel) -> Id {
    match predicate_of(this) {
        Some(_) => string::hand_out(&predicate_text(this)),
        None => without_parts(this),
    }
}

/// A predicate's description is its format, which a subclass may write itself.
extern "C" fn predicate_description(this: Id, _selector: Sel) -> Id {
    runtime::send(this, "predicateFormat", &[])
}

extern "C" fn expression_description(this: Id, _selector: Sel) -> Id {
    match expression_of(this) {
        Some(_) => string::hand_out(&expression_text(this)),
        None => without_parts(this),
    }
}

/// The text of a subclass made elsewhere, which holds no parts of ours to write: asking the object for its
/// description from here would ask this again, for ever.
fn without_parts(this: Id) -> Id {
    string::hand_out(&format!("<{}: {this:#x}>", string::describe_class_of(this)))
}
