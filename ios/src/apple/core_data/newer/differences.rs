//! What changed between two lists: `NSOrderedCollectionDifference` and its changes.
//!
//! Used by `super::register`. Uses `core_data::collections`, `shared::{described, object, properties, counted}`,
//! `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: the table, `register`, comparing lists, the difference, and applying one.

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `NSOrderedCollectionDifferenceCalculationOptions`.
const OMIT_INSERTED: usize = 1 << 0;
const OMIT_REMOVED: usize = 1 << 1;
const INSERT: isize = 0;
const REMOVE: isize = 1;
/// `NSNotFound`.
const NOWHERE: isize = isize::MAX;

const CLASSES: &[Described] = &[
    Described {
        name: "NSOrderedCollectionChange",
        properties: &[
            ("object", Strong),
            ("changeType", Whole(INSERT)),
            ("index", Whole(0)),
            ("associatedIndex", Whole(NOWHERE)),
        ],
        ..BARE
    },
    Described {
        name: "NSOrderedCollectionDifference",
        properties: &[("insertions", Strong), ("removals", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    class_methods(
        runtime::class_named("NSOrderedCollectionChange"),
        &[
            ("changeWithObject:type:index:", change as usize),
            (
                "changeWithObject:type:index:associatedIndex:",
                change_with_other as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSOrderedCollectionDifference"),
        &[
            ("hasChanges", has_changes as usize),
            ("initWithChanges:", init_with_changes as usize),
            ("inverseDifference", inverse as usize),
        ],
    );
    for class in ["NSArray", "NSOrderedSet"] {
        let from = if class == "NSArray" {
            "differenceFromArray:"
        } else {
            "differenceFromOrderedSet:"
        };
        methods(
            runtime::class_named(class),
            &[
                (from, difference as usize),
                (&format!("{from}withOptions:"), difference_with_options as usize),
                (
                    &format!("{from}withOptions:usingEquivalenceTest:"),
                    difference_by_test as usize,
                ),
            ],
        );
    }
    methods(
        runtime::class_named("NSArray"),
        &[("arrayByApplyingDifference:", applied as usize)],
    );
    methods(
        runtime::class_named("NSMutableArray"),
        &[("applyDifference:", apply as usize)],
    );
}

// ----- Comparing -----

/// The pairs of places that stay, from the longest run of equal items both lists have in order.
fn kept(before: &[Id], after: &[Id], same: &dyn Fn(Id, Id) -> bool) -> Vec<(usize, usize)> {
    let (rows, columns) = (before.len(), after.len());
    let mut longest = vec![0u32; (rows + 1) * (columns + 1)];
    let at = |row: usize, column: usize| row * (columns + 1) + column;
    let equal: Vec<bool> = before
        .iter()
        .flat_map(|&first| after.iter().map(move |&second| same(first, second)))
        .collect();
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            longest[at(row, column)] = if equal[row * columns + column] {
                longest[at(row + 1, column + 1)] + 1
            } else {
                longest[at(row + 1, column)].max(longest[at(row, column + 1)])
            };
        }
    }
    let (mut row, mut column, mut pairs) = (0, 0, Vec::new());
    while row < rows && column < columns {
        if equal[row * columns + column] {
            pairs.push((row, column));
            row += 1;
            column += 1;
        } else if longest[at(row + 1, column)] >= longest[at(row, column + 1)] {
            row += 1;
        } else {
            column += 1;
        }
    }
    pairs
}

fn items(list: Id) -> Vec<Id> {
    match list {
        0 => Vec::new(),
        list if runtime::responds(list, "array") => collections::array_items(runtime::send(list, "array", &[])),
        list => collections::array_items(list),
    }
}

fn compare(after: Id, before: Id, options: usize, same: &dyn Fn(Id, Id) -> bool) -> Id {
    let (before, after) = (items(before), items(after));
    let pairs = kept(&before, &after, same);
    let removed: Vec<(Id, usize)> = (0..before.len())
        .filter(|place| !pairs.iter().any(|(from, _)| from == place))
        .map(|place| (before[place], place))
        .collect();
    let inserted: Vec<(Id, usize)> = (0..after.len())
        .filter(|place| !pairs.iter().any(|(_, to)| to == place))
        .map(|place| (after[place], place))
        .collect();
    let list = |kind: isize, changes: &[(Id, usize)], omit: bool| {
        let made: Vec<Id> = changes
            .iter()
            .map(|&(object, place)| make_change(if omit { 0 } else { object }, kind, place as isize, NOWHERE))
            .collect();
        counted::autorelease(collections::array_from(&made))
    };
    make_difference(
        list(INSERT, &inserted, options & OMIT_INSERTED != 0),
        list(REMOVE, &removed, options & OMIT_REMOVED != 0),
    )
}

fn equal_objects(first: Id, second: Id) -> bool {
    first == second || runtime::send(first, "isEqual:", &[second]) & 0xFF != 0
}

extern "C" fn difference(this: Id, _: Sel, before: Id) -> Id {
    compare(this, before, 0, &equal_objects)
}

extern "C" fn difference_with_options(this: Id, _: Sel, before: Id, options: usize) -> Id {
    compare(this, before, options, &equal_objects)
}

extern "C" fn difference_by_test(this: Id, _: Sel, before: Id, options: usize, test: usize) -> Id {
    let header = test as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id) -> bool = unsafe { std::mem::transmute((*header).invoke) };
    compare(this, before, options, &|first, second| invoke(test, first, second))
}

// ----- The difference -----

fn new_object(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

fn make_change(object: Id, kind: isize, index: isize, other: isize) -> Id {
    let made = new_object("NSOrderedCollectionChange");
    runtime::send(made, "setObject:", &[object]);
    property_set(made, "changeType", kind as u64);
    property_set(made, "index", index as u64);
    property_set(made, "associatedIndex", other as u64);
    made
}

fn make_difference(insertions: Id, removals: Id) -> Id {
    let made = new_object("NSOrderedCollectionDifference");
    runtime::send(made, "setInsertions:", &[insertions]);
    runtime::send(made, "setRemovals:", &[removals]);
    made
}

extern "C" fn change(_: Class, _: Sel, object: Id, kind: isize, index: isize) -> Id {
    make_change(object, kind, index, NOWHERE)
}

extern "C" fn change_with_other(_: Class, _: Sel, object: Id, kind: isize, index: isize, other: isize) -> Id {
    make_change(object, kind, index, other)
}

fn part(this: Id, name: &str) -> Vec<Id> {
    items(runtime::send(this, name, &[]))
}

fn number(change: Id, name: &str) -> isize {
    runtime::send(change, name, &[]) as isize
}

extern "C" fn has_changes(this: Id, _: Sel) -> bool {
    !part(this, "insertions").is_empty() || !part(this, "removals").is_empty()
}

/// Each kind goes by itself, in the order of the places.
extern "C" fn init_with_changes(this: Id, _: Sel, changes: Id) -> Id {
    let of_kind = |kind: isize| {
        let mut found: Vec<Id> = items(changes)
            .into_iter()
            .filter(|&change| number(change, "changeType") == kind)
            .collect();
        found.sort_by_key(|&change| number(change, "index"));
        counted::autorelease(collections::array_from(&found))
    };
    runtime::send(this, "setInsertions:", &[of_kind(INSERT)]);
    runtime::send(this, "setRemovals:", &[of_kind(REMOVE)]);
    this
}

extern "C" fn inverse(this: Id, _: Sel) -> Id {
    let turned = |name: &str, kind: isize| {
        let made: Vec<Id> = part(this, name)
            .into_iter()
            .map(|change| {
                let object = runtime::send(change, "object", &[]);
                make_change(object, kind, number(change, "index"), number(change, "associatedIndex"))
            })
            .collect();
        counted::autorelease(collections::array_from(&made))
    };
    make_difference(turned("removals", INSERT), turned("insertions", REMOVE))
}

/// Takes the removed items out from the end on, then puts the new ones in from the front on. None when one
/// doesn't fit.
fn result(this: Id, difference: Id) -> Option<Vec<Id>> {
    let mut list = items(this);
    for change in part(difference, "removals").into_iter().rev() {
        let place = usize::try_from(number(change, "index")).ok()?;
        if place >= list.len() {
            return None;
        }
        list.remove(place);
    }
    for change in part(difference, "insertions") {
        let place = usize::try_from(number(change, "index")).ok()?;
        let object = runtime::send(change, "object", &[]);
        if place > list.len() || object == 0 {
            return None;
        }
        list.insert(place, object);
    }
    Some(list)
}

extern "C" fn applied(this: Id, _: Sel, difference: Id) -> Id {
    result(this, difference).map_or(0, |list| counted::autorelease(collections::array_from(&list)))
}

extern "C" fn apply(this: Id, _: Sel, difference: Id) {
    if let Some(list) = result(this, difference) {
        let list = counted::autorelease(collections::array_from(&list));
        runtime::send(this, "setArray:", &[list]);
    }
}
