//! Items a person moves with a finger, in a collection view with a diffable data source.
//!
//! Used by `super::register`. Uses `super::{outlines, snapshot, sources, transactions}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, and what the collection view asks and tells.

use super::snapshot::{self, make, values};
use super::sources::{self, COLLECTION};
use super::transactions::transaction;
use super::{agrees, answer_of, outlines};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASSES: &[Described] = &[Described {
    name: "UICollectionViewDiffableDataSourceReorderingHandlers",
    properties: &[
        ("canReorderItemHandler", Copied),
        ("willReorderHandler", Copied),
        ("didReorderHandler", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named(COLLECTION),
        &[
            ("collectionView:canMoveItemAtIndexPath:", can_move as usize),
            ("collectionView:moveItemAtIndexPath:toIndexPath:", move_item as usize),
        ],
    );
}

/// A block the program gave for moving items.
fn handler(this: Id, name: &'static str) -> usize {
    match runtime::send(this, "reorderingHandlers", &[]) {
        0 => 0,
        handlers => get_id(handlers, name),
    }
}

/// Only where the program answers may an item be moved.
extern "C" fn can_move(this: Id, _: Sel, _view: Id, path: Id) -> bool {
    match sources::item_at(this, path) {
        0 => false,
        item => agrees(handler(this, "canReorderItemHandler"), [item, 0, 0], false),
    }
}

extern "C" fn move_item(this: Id, _: Sel, _view: Id, from: Id, to: Id) {
    let item = sources::item_at(this, from);
    let place = |path: Id| ["section", "item"].map(|name| runtime::send(path, name, &[]));
    let ([from_section, from_item], [section, place]) = (place(from), place(to));
    let before = counted::autorelease(make(sources::current(this)));
    let after = counted::autorelease(make(sources::current(this)));
    let new = values(after);
    if item == 0 || section >= new.items.len() || place > new.items[section].len() {
        return;
    }
    let moved = new.items[from_section].remove(from_item);
    let place = place.min(new.items[section].len());
    new.items[section].insert(place, moved);
    // Found places are of before the move.
    let after = counted::autorelease(make(&snapshot::Snapshot::with(&new.sections, &new.items)));
    let transaction = transaction(before, after);
    let tell = |name: &'static str| match handler(this, name) {
        0 => {}
        block => {
            answer_of(block, [transaction, 0, 0]);
        }
    };
    tell("willReorderHandler");
    sources::put(this, after);
    outlines::moved(this, item, [from_section, section]);
    tell("didReorderHandler");
}
