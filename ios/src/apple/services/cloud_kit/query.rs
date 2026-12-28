//! `CKQuery`, its sort by distance and its cursor, and how a query picks and orders records.
//!
//! A predicate is walked as CloudKit reads it: references match record IDs, `self CONTAINS` looks for
//! words, and what CloudKit can't do makes the query fail.
//!
//! Used by `operations`, `convenience` and `subscriptions`. Uses `record`, `store`,
//! `core_data::predicate` for comparing and `shared::{described, object}`.
//!
//! Main parts, in order: `register`, `search`, what a predicate may hold, whether a record passes it,
//! and the order of the results.

use std::cmp::Ordering;

use super::database::Record;
use super::errors::{self, CloudError};
use super::store::{self, Place};
use super::{complain, described_as, held, hold, is_kind, items, named, record, string_of, swept, text};
use crate::apple::core_data::predicate::compare_values;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// An `NSSortDescriptor` is its class word and one more.
const SORT_SIZE: usize = 16;

/// `NSPredicateOperatorType`.
const LESS: usize = 0;
const LESS_OR_EQUAL: usize = 1;
const GREATER: usize = 2;
const GREATER_OR_EQUAL: usize = 3;
const EQUAL: usize = 4;
const NOT_EQUAL: usize = 5;
const MATCHES: usize = 6;
const LIKE: usize = 7;
const BEGINS_WITH: usize = 8;
const ENDS_WITH: usize = 9;
const IN: usize = 10;
const CONTAINS: usize = 99;
const BETWEEN: usize = 100;
const TOKEN_MATCHES: usize = 1000;
/// `NSComparisonPredicateModifier`.
const ALL: usize = 1;
const ANY: usize = 2;
const CASE_INSENSITIVE: usize = 1;
/// `NSCompoundPredicateType`.
const NOT: usize = 0;
const OR: usize = 2;
/// `NSExpressionType`.
const CONSTANT: usize = 0;
const EVALUATED_OBJECT: usize = 1;
const KEY_PATH: usize = 3;
const FUNCTION: usize = 4;

const DISTANCE: &str = "distanceToLocation:fromLocation:";

const CLASSES: &[Described] = &[
    Described {
        name: "CKQuery",
        properties: &[
            ("recordType", Copied),
            ("predicate", Copied),
            ("sortDescriptors", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKQueryCursor",
        properties: &[("query", Strong), ("zoneID", Strong), ("offset", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for name in ["CKQuery", "CKQueryCursor"] {
        swept(runtime::class_named(name));
        add_coding(name);
    }
    methods(
        runtime::class_named("CKQuery"),
        &[
            ("initWithRecordType:predicate:", new_query as usize),
            ("description", query_description as usize),
        ],
    );
    let by_distance = define_class("CKLocationSortDescriptor", "NSSortDescriptor", SORT_SIZE);
    methods(
        by_distance,
        &[
            ("initWithKey:relativeLocation:", new_by_distance as usize),
            ("relativeLocation", relative_location as usize),
            ("description", by_distance_description as usize),
        ],
    );
}

/// A query takes any predicate but one made of a block; what the server can't do fails when run.
extern "C" fn new_query(this: Id, _: Sel, kind: Id, predicate: Id) -> Id {
    if !named("recordType", kind) {
        return 0;
    }
    if predicate == 0 {
        let hint = "Use [NSPredicate predicateWithFormat:@\"TRUEPREDICATE\"] to query for all records";
        complain(format!("predicate can not be nil. {hint} of a given type"));
        return 0;
    }
    if format_of(predicate).contains("BLOCKPREDICATE(") {
        super::refuse("Predicate format incompatible with CloudKit".to_string());
        return 0;
    }
    runtime::send(this, "setRecordType:", &[kind]);
    runtime::send(this, "setPredicate:", &[predicate]);
    this
}

extern "C" fn new_by_distance(this: Id, _: Sel, key: Id, location: Id) -> Id {
    let made = runtime::send(this, "initWithKey:ascending:", &[key, 1]);
    hold(made, "relativeLocation", location);
    made
}

extern "C" fn relative_location(this: Id, _: Sel) -> Id {
    held(this, "relativeLocation")
}

extern "C" fn query_description(this: Id, _: Sel) -> Id {
    let rest = format!(
        "recordType={}, predicate={}",
        string_of(runtime::send(this, "recordType", &[])),
        format_of(runtime::send(this, "predicate", &[])),
    );
    described_as(this, "CKQuery", &rest)
}

extern "C" fn by_distance_description(this: Id, _: Sel) -> Id {
    let from = string::describe(held(this, "relativeLocation"));
    described_as(this, "CKLocationSortDescriptor", &format!("relativeLocation={from}"))
}

/// One page of a query's answers, and the cursor for the next.
pub(super) struct Page {
    pub records: Vec<Record>,
    pub cursor: Id,
}

/// The records of a database that pass `query`, in its order, from `offset`; `zone` nil means all.
pub(super) fn search(place: &Place, query: Id, zone: Id, offset: usize, limit: usize) -> Result<Page, CloudError> {
    let predicate = runtime::send(query, "predicate", &[]);
    if query == 0 || !supported(predicate) {
        let format = string_of(runtime::send(predicate, "predicateFormat", &[]));
        let words = format!("Unexpected expression: {format}");
        return Err(errors::error(errors::INVALID_ARGUMENTS, &words));
    }
    let kind = string_of(runtime::send(query, "recordType", &[]));
    let named = (zone != 0).then(|| super::names::zone_of(zone));
    let all: Vec<Record> = store::with(place, |database| {
        if let Some((name, owner)) = &named {
            database.zone(name, owner)?;
        }
        Ok(database
            .zones
            .iter()
            .filter(|zone| named.as_ref().is_none_or(|(name, _)| *name == zone.name))
            .flat_map(|zone| &zone.records)
            .filter(|record| record.kind == kind)
            .cloned()
            .collect())
    })
    .and_then(|all: Result<Vec<Record>, CloudError>| all)?;
    let mut found: Vec<(Record, Id)> = all
        .into_iter()
        .map(|stored| {
            let object = record::from_stored(&stored, None, None);
            (stored, object)
        })
        .filter(|(_, object)| passes(predicate, *object))
        .collect();
    let orders = items(runtime::send(query, "sortDescriptors", &[]));
    if !orders.is_empty() {
        found.sort_by(|(_, first), (_, second)| {
            orders
                .iter()
                .map(|&order| compare_by(order, *first, *second))
                .find(|answer| answer.is_ne())
                .unwrap_or(Ordering::Equal)
        });
    }
    let limit = if limit == 0 {
        super::MOST_ITEMS
    } else {
        limit.min(super::MOST_ITEMS)
    };
    let next = offset.saturating_add(limit);
    let cursor = if next < found.len() {
        let cursor = super::blank("CKQueryCursor");
        hold(cursor, "query", query);
        hold(cursor, "zoneID", zone);
        property_set(cursor, "offset", next as u64);
        cursor
    } else {
        0
    };
    let records = found
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(stored, _)| stored)
        .collect();
    Ok(Page { records, cursor })
}

/// The query, zone and place a cursor goes on from.
pub(super) fn continued(cursor: Id) -> (Id, Id, usize) {
    (
        held(cursor, "query"),
        held(cursor, "zoneID"),
        property_get(cursor, "offset").unwrap_or(0) as usize,
    )
}

// ----- What a predicate may hold -----

fn number(object: Id, message: &str) -> usize {
    runtime::send(object, message, &[])
}

pub(super) fn supported(predicate: Id) -> bool {
    if predicate == 0 {
        false
    } else if is_kind(predicate, "NSCompoundPredicate") {
        number(predicate, "compoundPredicateType") != OR
            && items(runtime::send(predicate, "subpredicates", &[]))
                .into_iter()
                .all(supported)
    } else if is_kind(predicate, "NSComparisonPredicate") {
        let operator = number(predicate, "predicateOperatorType");
        !matches!(operator, MATCHES | LIKE | ENDS_WITH) && number(predicate, "comparisonPredicateModifier") != ALL
    } else {
        let format = string_of(runtime::send(predicate, "predicateFormat", &[]));
        format == "TRUEPREDICATE" || format == "FALSEPREDICATE"
    }
}

// ----- Whether a record passes -----

pub(super) fn passes(predicate: Id, record: Id) -> bool {
    if is_kind(predicate, "NSCompoundPredicate") {
        let parts = items(runtime::send(predicate, "subpredicates", &[]));
        match number(predicate, "compoundPredicateType") {
            NOT => !parts.first().is_some_and(|&part| passes(part, record)),
            OR => parts.into_iter().any(|part| passes(part, record)),
            _ => parts.into_iter().all(|part| passes(part, record)),
        }
    } else if is_kind(predicate, "NSComparisonPredicate") {
        let side = |message| value(runtime::send(predicate, message, &[]), record);
        let (left, right) = (side("leftExpression"), side("rightExpression"));
        let operator = number(predicate, "predicateOperatorType");
        let options = number(predicate, "options");
        if number(predicate, "comparisonPredicateModifier") == ANY && collections::is_array(left) {
            items(left)
                .into_iter()
                .any(|member| compare(operator, member, right, options, record))
        } else {
            compare(operator, left, right, options, record)
        }
    } else {
        runtime::send(predicate, "evaluateWithObject:", &[0]) & 0xFF != 0
    }
}

/// What an expression stands for in this record; the record itself for `self`.
fn value(expression: Id, record: Id) -> Id {
    match number(expression, "expressionType") {
        CONSTANT => runtime::send(expression, "constantValue", &[]),
        EVALUATED_OBJECT => record,
        KEY_PATH => {
            let path = runtime::send(expression, "keyPath", &[]);
            match string_of(path).as_str() {
                "self" | "allTokens" => record,
                _ => runtime::send(record, "valueForKey:", &[path]),
            }
        }
        FUNCTION if string_of(runtime::send(expression, "function", &[])) == DISTANCE => {
            let arguments = items(runtime::send(expression, "arguments", &[]));
            match arguments.as_slice() {
                [from, to] => distance(value(*from, record), value(*to, record))
                    .map_or(0, |metres| counted::autorelease(collections::number_float(metres))),
                _ => 0,
            }
        }
        _ => runtime::send(expression, "expressionValueWithObject:context:", &[record, 0]),
    }
}

fn distance(from: Id, to: Id) -> Option<f64> {
    if from == 0 || to == 0 {
        return None;
    }
    let selector = runtime::sel("distanceFromLocation:");
    let found = runtime::imp_for(from, selector)?;
    // SAFETY: the method takes a location and answers a double.
    let ask: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(found) };
    Some(ask(from, selector, to))
}

/// The record ID a value stands for, if it is a reference or an ID.
fn record_id(value: Id) -> Option<Id> {
    if is_kind(value, "CKReference") {
        Some(runtime::send(value, "recordID", &[]))
    } else {
        is_kind(value, "CKRecordID").then_some(value)
    }
}

fn same(left: Id, right: Id, options: usize) -> bool {
    if left == 0 || right == 0 {
        return left == right;
    }
    if let (Some(first), Some(second)) = (record_id(left), record_id(right)) {
        return runtime::send(first, "isEqual:", &[second]) & 0xFF != 0;
    }
    match compare_values(left, right, options) {
        Some(order) => order.is_eq(),
        None => runtime::send(left, "isEqual:", &[right]) & 0xFF != 0,
    }
}

fn folded(words: Id, options: usize) -> String {
    let words = string_of(words);
    if options & CASE_INSENSITIVE == 0 {
        words
    } else {
        words.to_lowercase()
    }
}

/// Whether every word of `asked` is among the words of the record, or of a text.
fn holds_words(holder: Id, asked: Id, record: Id) -> bool {
    let known = if holder == record {
        record::words_of(record)
    } else {
        string_of(holder)
            .to_lowercase()
            .split(|letter: char| !letter.is_alphanumeric())
            .map(str::to_string)
            .collect()
    };
    let asked = string_of(asked).to_lowercase();
    let mut wanted = asked
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .peekable();
    wanted.peek().is_some() && wanted.all(|word| known.iter().any(|known| known == word))
}

fn compare(operator: usize, left: Id, right: Id, options: usize, record: Id) -> bool {
    let order = || compare_values(left, right, options);
    let text_both = || string::is_string(left) && string::is_string(right);
    let among = |one: Id, many: Id| items(many).into_iter().any(|member| same(one, member, options));
    match operator {
        EQUAL => same(left, right, options),
        NOT_EQUAL => left != 0 && !same(left, right, options),
        LESS => order().is_some_and(Ordering::is_lt),
        LESS_OR_EQUAL => order().is_some_and(Ordering::is_le),
        GREATER => order().is_some_and(Ordering::is_gt),
        GREATER_OR_EQUAL => order().is_some_and(Ordering::is_ge),
        BEGINS_WITH => text_both() && folded(left, options).starts_with(&folded(right, options)),
        CONTAINS if left == record => holds_words(left, right, record),
        CONTAINS if collections::is_array(left) => among(right, left),
        CONTAINS => text_both() && folded(left, options).contains(&folded(right, options)),
        IN if collections::is_array(left) => items(left).into_iter().any(|one| among(one, right)),
        IN if collections::is_array(right) => left != 0 && among(left, right),
        IN => text_both() && folded(right, options).contains(&folded(left, options)),
        BETWEEN => {
            let ends = items(right);
            matches!(ends.as_slice(), [low, high]
                if compare_values(left, *low, options).is_some_and(Ordering::is_ge)
                    && compare_values(left, *high, options).is_some_and(Ordering::is_le))
        }
        TOKEN_MATCHES => holds_words(left, right, record),
        _ => false,
    }
}

// ----- The order of the results -----

/// How one sort descriptor orders two records; a record without the value comes last.
fn compare_by(order: Id, first: Id, second: Id) -> Ordering {
    let key = runtime::send(order, "key", &[]);
    let ascending = runtime::send(order, "ascending", &[]) & 0xFF != 0;
    let of = |record: Id| runtime::send(record, "valueForKey:", &[key]);
    let (mut left, mut right) = (of(first), of(second));
    if is_kind(order, "CKLocationSortDescriptor") {
        let from = held(order, "relativeLocation");
        let far = |place: Id| {
            distance(place, from).map_or(0, |metres| counted::autorelease(collections::number_float(metres)))
        };
        (left, right) = (far(left), far(right));
    }
    match (left, right) {
        (0, 0) => Ordering::Equal,
        (0, _) => Ordering::Greater,
        (_, 0) => Ordering::Less,
        _ => {
            let answer = compare_values(left, right, 0).unwrap_or(Ordering::Equal);
            if ascending {
                answer
            } else {
                answer.reverse()
            }
        }
    }
}

/// A predicate's format, to keep in the store.
pub(super) fn format_of(predicate: Id) -> String {
    string_of(runtime::send(predicate, "predicateFormat", &[]))
}

/// The predicate a kept format stands for; all records for one that can't be read back.
pub(super) fn predicate_from(format: &str) -> Id {
    let (made, raised) = crate::apple::core_data::exception::catching(|| {
        runtime::send(
            runtime::class_named("NSPredicate"),
            "predicateWithFormat:",
            &[text(format)],
        )
    });
    match raised {
        None if made != 0 => made,
        _ => runtime::send(runtime::class_named("NSPredicate"), "predicateWithValue:", &[1]),
    }
}
