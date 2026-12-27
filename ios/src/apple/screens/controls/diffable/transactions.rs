//! What a program is told when a person moved an item: the states before and after, and the difference.
//!
//! Used by `super::{register, reordering}`. Uses `super::{changing, section_snapshot, snapshot}`,
//! `core_data::collections`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, a difference, and `transaction`.

use super::changing::{list_changes, Moves};
use super::{section_snapshot, snapshot};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};

const WHOLE: &str = "NSDiffableDataSourceTransaction";
const OF_SECTION: &str = "NSDiffableDataSourceSectionTransaction";
/// `NSCollectionChangeType`
const INSERT: usize = 0;
const REMOVE: usize = 1;

const CLASSES: &[Described] = &[
    Described {
        name: WHOLE,
        properties: &[
            ("initialSnapshot", Strong),
            ("finalSnapshot", Strong),
            ("difference", Strong),
            ("sectionTransactions", Strong),
        ],
        ..BARE
    },
    Described {
        name: OF_SECTION,
        properties: &[
            ("sectionIdentifier", Strong),
            ("initialSnapshot", Strong),
            ("finalSnapshot", Strong),
            ("difference", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
}

fn new_object(class: &str) -> Id {
    let made = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    counted::autorelease(made)
}

/// The difference of two lists as an `NSOrderedCollectionDifference`.
fn difference(old: &[Id], new: &[Id]) -> Id {
    let class = runtime::class_named("NSOrderedCollectionChange");
    let changes = |moves: Moves, kind: usize| -> Vec<Id> {
        let message = "changeWithObject:type:index:associatedIndex:";
        let changes = moves.into_iter().map(|(item, place, other)| {
            runtime::send(class, message, &[item, kind, place, other.unwrap_or(super::NOT_FOUND)])
        });
        changes.collect()
    };
    let (gone, came) = list_changes(old, new);
    let changes = [changes(gone, REMOVE), changes(came, INSERT)].concat();
    let made = runtime::send(runtime::class_named("NSOrderedCollectionDifference"), "alloc", &[]);
    let changes = collections::array_autoreleased(&changes);
    counted::autorelease(runtime::send(made, "initWithChanges:", &[changes]))
}

/// What changed between two snapshots, with one part for each section that has a change.
pub(super) fn transaction(before: Id, after: Id) -> Id {
    let (old, new) = (snapshot::values(before), snapshot::values(after));
    let mut parts = Vec::new();
    for (place, items) in new.items.iter().enumerate() {
        let section = new.sections[place];
        let nothing = Vec::new();
        let old_items = old.section(section).map_or(&nothing, |place| &old.items[place]);
        let (gone, came) = list_changes(old_items, items);
        if gone.is_empty() && came.is_empty() {
            continue;
        }
        let part = new_object(OF_SECTION);
        property_set_object(part, "sectionIdentifier", section);
        for (name, items) in [("initialSnapshot", old_items), ("finalSnapshot", items)] {
            property_set_object(part, name, counted::autorelease(section_snapshot::flat(items)));
        }
        property_set_object(part, "difference", difference(old_items, items));
        parts.push(part);
    }
    let made = new_object(WHOLE);
    property_set_object(made, "initialSnapshot", before);
    property_set_object(made, "finalSnapshot", after);
    property_set_object(made, "difference", difference(&old.items.concat(), &new.items.concat()));
    property_set_object(made, "sectionTransactions", collections::array_autoreleased(&parts));
    made
}
