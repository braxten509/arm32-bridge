//! `NSPredicate`, `NSComparisonPredicate`, `NSCompoundPredicate`, `NSExpression`, and `NSSortDescriptor`.
//!
//! Used by `crate::apple::register` at startup and `crate::apple::shared::object::coding` (via
//! `compare_values`). Parses Apple's predicate format language, evaluates predicates via KVC, and
//! filters or sorts `NSArray`, `NSMutableArray`, and `NSSet`.
//!
//! Uses `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules (`accessors`, `evaluate`, `expression_formats`, `format`,
//! `functions`, `lookups`, `sort`), companion
//! tests, public re-exports, operator/type constants, AST storage types, `register`, and shared
//! instance allocation helpers.

mod accessors;
mod calls;
mod evaluate;
mod expression_formats;
mod format;
mod format_factory;
mod functions;
mod lookups;
mod sort;

#[cfg(feature = "own_tests")]
mod predicate_tests;

use std::sync::OnceLock;

use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

pub use evaluate::{compare_values, matches};
pub use format::from_format;
pub use sort::sorted_by;

// `NSPredicateOperatorType` values.
pub(super) const LESS: usize = 0;
pub(super) const LESS_OR_EQUAL: usize = 1;
pub(super) const GREATER: usize = 2;
pub(super) const GREATER_OR_EQUAL: usize = 3;
pub(super) const EQUAL: usize = 4;
pub(super) const NOT_EQUAL: usize = 5;
pub(super) const MATCHES: usize = 6;
pub(super) const LIKE: usize = 7;
pub(super) const BEGINS_WITH: usize = 8;
pub(super) const ENDS_WITH: usize = 9;
pub(super) const IN: usize = 10;
pub(super) const CONTAINS: usize = 99;
pub(super) const BETWEEN: usize = 100;
pub(super) const TOKEN_MATCHES: usize = 1000;
pub(super) const UTI_CONFORMS_TO: usize = 2000;

// `NSComparisonPredicateModifier` values.
pub(super) const DIRECT: usize = 0;
pub(super) const ALL: usize = 1;
pub(super) const ANY: usize = 2;

// `NSComparisonPredicateOptions` bit flags.
pub(super) const CASE_INSENSITIVE: usize = 1;
pub(super) const DIACRITIC_INSENSITIVE: usize = 2;
pub(super) const NORMALIZED: usize = 4;
pub(super) const LOCALE_SENSITIVE: usize = 8;

// `NSCompoundPredicateType` values.
pub(super) const NOT: usize = 0;
pub(super) const AND: usize = 1;
pub(super) const OR: usize = 2;

// `NSExpressionType` values.
pub(super) const CONSTANT_TYPE: usize = 0;
pub(super) const EVALUATED_OBJECT_TYPE: usize = 1;
pub(super) const VARIABLE_TYPE: usize = 2;
pub(super) const KEY_PATH_TYPE: usize = 3;
pub(super) const FUNCTION_TYPE: usize = 4;
pub(super) const UNION_TYPE: usize = 5;
pub(super) const INTERSECTION_TYPE: usize = 6;
pub(super) const DIFFERENCE_TYPE: usize = 7;
pub(super) const SUBQUERY_TYPE: usize = 13;
pub(super) const KEY_PATH_PART_TYPE: usize = 10;
pub(super) const PLACE_TYPE: usize = 11;
pub(super) const SETTING_TYPE: usize = 12;
pub(super) const AGGREGATE_TYPE: usize = 14;
pub(super) const ANY_KEY_TYPE: usize = 15;
pub(super) const BLOCK_TYPE: usize = 19;
pub(super) const CHOICE_TYPE: usize = 20;
/// `NSFetchRequestExpressionType`.
pub(super) const FETCH_TYPE: usize = 50;

/// Instance size (`isa` plus boxed Rust payload pointer) shared by predicate/expression/sort classes.
const OBJECT_INSTANCE_SIZE: usize = 16;
/// Byte offset of the boxed Rust payload pointer inside each instance.
pub(super) const PAYLOAD_OFFSET: usize = 8;

static CLASSES: OnceLock<Classes> = OnceLock::new();

pub(super) enum Predicate {
    Value(bool),
    /// A copied block that answers for one object (`+predicateWithBlock:`).
    Block(usize),
    Comparison {
        left: Id,
        right: Id,
        operator: usize,
        modifier: usize,
        options: usize,
    },
    Compound {
        kind: usize,
        subpredicates: Vec<Id>,
    },
}

pub(super) enum Expression {
    Constant(Id),
    Evaluated,
    Variable(String),
    KeyPath(String),
    /// The keys after a dot, which only mean something to the value before it.
    KeyPathPart(String),
    /// `FIRST`, `LAST` or `SIZE` between the brackets of a lookup.
    Place(&'static str),
    AnyKey,
    /// `$name := value`.
    Setting {
        name: String,
        value: Id,
    },
    Choice {
        predicate: Id,
        when_true: Id,
        when_false: Id,
    },
    /// A message to the target's value.
    Call {
        target: Id,
        method: String,
        arguments: Vec<Id>,
    },
    Aggregate(Vec<Id>),
    /// Two numbers joined by `+`, `-`, `*`, `/`, `**` or one of the signs that work on bits.
    Arithmetic {
        symbol: &'static str,
        left: Id,
        right: Id,
    },
    /// One of Apple's named functions, like `sum:`.
    Function {
        name: &'static str,
        arguments: Vec<Id>,
    },
    /// A copied block that works the value out.
    Block {
        block: usize,
        arguments: Vec<Id>,
    },
    Sets {
        mix: SetMix,
        left: Id,
        right: Id,
    },
    /// The members of a list that pass a predicate, each known to it as `variable`.
    Subquery {
        collection: Id,
        variable: String,
        predicate: Id,
    },
    /// A search in saved objects: what it finds, or only how many.
    Fetch {
        request: Id,
        context: Id,
        count_only: bool,
    },
}

/// How two lists become one set.
#[derive(Clone, Copy)]
pub(super) enum SetMix {
    Union,
    Intersection,
    Difference,
}

pub(super) struct Classes {
    pub(super) predicate: Class,
    pub(super) comparison: Class,
    pub(super) compound: Class,
    pub(super) expression: Class,
    pub(super) sort: Class,
}

/// Registers predicate, expression, sort-descriptor, and collection filter/sort methods.
pub fn register(_registry: &mut Registry) {
    let predicate = define_class("NSPredicate", "NSObject", OBJECT_INSTANCE_SIZE);
    let comparison = define_class("NSComparisonPredicate", "NSPredicate", OBJECT_INSTANCE_SIZE);
    let compound = define_class("NSCompoundPredicate", "NSPredicate", OBJECT_INSTANCE_SIZE);
    let expression = define_class("NSExpression", "NSObject", OBJECT_INSTANCE_SIZE);
    for name in EXPRESSION_CLASSES {
        define_class(name, "NSExpression", OBJECT_INSTANCE_SIZE);
    }
    let sort_class = define_class("NSSortDescriptor", "NSObject", OBJECT_INSTANCE_SIZE);
    CLASSES
        .set(Classes {
            predicate,
            comparison,
            compound,
            expression,
            sort: sort_class,
        })
        .ok();
    format::register(predicate);
    expression_formats::register(expression);
    evaluate::register(predicate);
    accessors::register(predicate, comparison, compound, expression);
    functions::register(expression);
    sort::register(sort_class);
}

pub(super) fn classes() -> &'static Classes {
    CLASSES.get().unwrap()
}

pub(super) fn predicate_of(object: Id) -> Option<&'static Predicate> {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const *const Predicate)).as_ref() }
}

pub(super) fn expression_of(object: Id) -> Option<&'static Expression> {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const *const Expression)).as_ref() }
}

/// Whether `object` is an `NSExpression`, which a format takes as it is.
pub(super) fn expression_of_kind(object: Id) -> bool {
    runtime::is_kind_of(object, classes().expression)
}

pub(super) fn make_predicate(value: Predicate) -> Id {
    let class = match value {
        Predicate::Value(_) | Predicate::Block(_) => classes().predicate,
        Predicate::Comparison { .. } => classes().comparison,
        Predicate::Compound { .. } => classes().compound,
    };
    fill_predicate(runtime::alloc_instance(class), value)
}

/// Attaches `value` to a freshly allocated `NSPredicate` instance (including game subclasses).
pub(super) fn fill_predicate(object: Id, value: Predicate) -> Id {
    match &value {
        Predicate::Comparison { left, right, .. } => [*left, *right].iter().for_each(|&item| counted::keep(item)),
        Predicate::Compound { subpredicates, .. } => subpredicates.iter().for_each(|&item| counted::keep(item)),
        Predicate::Value(_) | Predicate::Block(_) => {}
    }
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Predicate) = Box::into_raw(Box::new(value)) };
    object
}

/// Apple's own subclass for each kind of expression.
const EXPRESSION_CLASSES: [&str; 15] = [
    "NSConstantValueExpression",
    "NSSelfExpression",
    "NSVariableExpression",
    "NSKeyPathExpression",
    "NSKeyPathSpecifierExpression",
    "NSSymbolicExpression",
    "NSAnyKeyExpression",
    "NSVariableAssignmentExpression",
    "NSTernaryExpression",
    "NSFunctionExpression",
    "NSAggregateExpression",
    "NSBlockExpression",
    "NSSetExpression",
    "NSSubqueryExpression",
    "NSFetchRequestExpression",
];

fn class_of_kind(value: &Expression) -> Class {
    let place = match value {
        Expression::Constant(_) => 0,
        Expression::Evaluated => 1,
        Expression::Variable(_) => 2,
        Expression::KeyPath(_) => 3,
        Expression::KeyPathPart(_) => 4,
        Expression::Place(_) => 5,
        Expression::AnyKey => 6,
        Expression::Setting { .. } => 7,
        Expression::Choice { .. } => 8,
        Expression::Call { .. } | Expression::Arithmetic { .. } | Expression::Function { .. } => 9,
        Expression::Aggregate(_) => 10,
        Expression::Block { .. } => 11,
        Expression::Sets { .. } => 12,
        Expression::Subquery { .. } => 13,
        Expression::Fetch { .. } => 14,
    };
    static CLASSES: OnceLock<Vec<Class>> = OnceLock::new();
    CLASSES.get_or_init(|| {
        EXPRESSION_CLASSES
            .iter()
            .map(|name| runtime::class_named(name))
            .collect()
    })[place]
}

pub(super) fn make_expression(value: Expression) -> Id {
    let object = runtime::alloc_instance(class_of_kind(&value));
    match &value {
        Expression::Constant(item) => counted::keep(*item),
        Expression::Aggregate(list)
        | Expression::Function { arguments: list, .. }
        | Expression::Block { arguments: list, .. } => list.iter().for_each(|&item| counted::keep(item)),
        Expression::Arithmetic { left, right, .. }
        | Expression::Sets { left, right, .. }
        | Expression::Subquery {
            collection: left,
            predicate: right,
            ..
        }
        | Expression::Fetch {
            request: left,
            context: right,
            ..
        } => [left, right].iter().for_each(|&&item| counted::keep(item)),
        Expression::Setting { value, .. } => counted::keep(*value),
        Expression::Choice {
            predicate,
            when_true,
            when_false,
        } => [predicate, when_true, when_false]
            .iter()
            .for_each(|&&item| counted::keep(item)),
        Expression::Call { target, arguments, .. } => {
            counted::keep(*target);
            arguments.iter().for_each(|&item| counted::keep(item));
        }
        _ => {}
    }
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Expression) = Box::into_raw(Box::new(value)) };
    object
}

pub(super) extern "C" fn return_self(this: Id, _selector: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
