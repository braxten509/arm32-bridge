//! `NSConstraintConflict`: describes a CoreData uniqueness constraint conflict.
//!
//! Used by `super::register_layout`. Stores the constraint key names, database object and
//! snapshot, and conflicting objects and snapshots, plus a readable `-description`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, initializer, property accessors, and `-description`.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_SIZE: usize = 8;

/// Registers the `NSConstraintConflict` class and its standard CoreData methods.
pub(super) fn register() {
    let class = define_class("NSConstraintConflict", "NSObject", OBJECT_SIZE);
    methods(
        class,
        &[
            (
                "initWithConstraint:databaseObject:databaseSnapshot:conflictingObjects:conflictingSnapshots:",
                conflict_init as usize,
            ),
            ("constraint", conflict_constraint as usize),
            ("constraintValues", conflict_constraint_values as usize),
            ("databaseObject", conflict_database_object as usize),
            ("databaseSnapshot", conflict_database_snapshot as usize),
            ("conflictingObjects", conflict_conflicting_objects as usize),
            ("conflictingSnapshots", conflict_conflicting_snapshots as usize),
            ("description", conflict_description as usize),
        ],
    );
}

fn copy_array(source: Id) -> Id {
    let items = if source == 0 {
        Vec::new()
    } else {
        collections::array_items(source)
    };
    collections::array_from(&items)
}

extern "C" fn conflict_init(
    this: Id,
    _: Sel,
    constraint: Id,
    database_object: Id,
    database_snapshot: Id,
    conflicting_objects: Id,
    conflicting_snapshots: Id,
) -> Id {
    let constraint_copy = copy_array(constraint);
    property_set_object(this, "constraint", constraint_copy);
    counted::release(constraint_copy);
    property_set_object(this, "databaseObject", database_object);
    property_set_object(this, "databaseSnapshot", database_snapshot);
    let objects_copy = copy_array(conflicting_objects);
    property_set_object(this, "conflictingObjects", objects_copy);
    counted::release(objects_copy);
    let snapshots_copy = copy_array(conflicting_snapshots);
    property_set_object(this, "conflictingSnapshots", snapshots_copy);
    counted::release(snapshots_copy);
    let values = build_constraint_values(constraint_copy, database_snapshot);
    property_set_object(this, "constraintValues", values);
    counted::release(values);
    this
}

fn build_constraint_values(constraint: Id, snapshot: Id) -> Id {
    if snapshot == 0 {
        return collections::dictionary_from(&[]);
    }
    let mut pairs = Vec::new();
    for key in collections::array_items(constraint) {
        let value = runtime::send(snapshot, "objectForKey:", &[key]);
        if value != 0 {
            pairs.push((key, value));
        }
    }
    collections::dictionary_from(&pairs)
}

fn stored_or_empty_array(this: Id, key: &'static str) -> Id {
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let empty = collections::array_from(&[]);
    property_set_object(this, key, empty);
    counted::release(empty);
    empty
}

extern "C" fn conflict_constraint(this: Id, _: Sel) -> Id {
    stored_or_empty_array(this, "constraint")
}

extern "C" fn conflict_constraint_values(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "constraintValues").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let empty = collections::dictionary_from(&[]);
    property_set_object(this, "constraintValues", empty);
    counted::release(empty);
    empty
}

extern "C" fn conflict_database_object(this: Id, _: Sel) -> Id {
    property_get(this, "databaseObject").unwrap_or(0) as Id
}

extern "C" fn conflict_database_snapshot(this: Id, _: Sel) -> Id {
    property_get(this, "databaseSnapshot").unwrap_or(0) as Id
}

extern "C" fn conflict_conflicting_objects(this: Id, _: Sel) -> Id {
    stored_or_empty_array(this, "conflictingObjects")
}

extern "C" fn conflict_conflicting_snapshots(this: Id, _: Sel) -> Id {
    stored_or_empty_array(this, "conflictingSnapshots")
}

extern "C" fn conflict_description(this: Id, _: Sel) -> Id {
    let count = collections::array_items(conflict_conflicting_objects(this, 0)).len();
    string::hand_out(&format!("<NSConstraintConflict: {this:#x} conflicting={count}>"))
}
