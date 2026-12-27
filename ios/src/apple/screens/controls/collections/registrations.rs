//! Registrations: how cells and other views of a collection view are made and filled, without names for them.
//!
//! Used by `super::register`. Uses `super::{state, view}`, `core_data::string`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, making a registration, and taking a view with one.

use std::sync::atomic::{AtomicU64, Ordering};

use super::state::Maker;
use super::view::{self, name_for, put_maker};
use crate::apple::core_data::string;
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CELL: &str = "UICollectionViewCellRegistration";
const BESIDE: &str = "UICollectionViewSupplementaryRegistration";
const HANDLER: &str = "configurationHandler";
/// Tells registrations apart, as an address may be used again.
const NUMBER: &str = "registrationNumber";
static NEXT: AtomicU64 = AtomicU64::new(1);

const CLASSES: &[Described] = &[
    Described {
        name: CELL,
        properties: &[("cellClass", Strong), ("cellNib", Strong), (HANDLER, Copied)],
        ..BARE
    },
    Described {
        name: BESIDE,
        properties: &[
            ("supplementaryClass", Strong),
            ("supplementaryNib", Strong),
            ("elementKind", Copied),
            (HANDLER, Copied),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    class_methods(
        runtime::class_named(CELL),
        &[
            ("registrationWithCellClass:configurationHandler:", cell_class as usize),
            ("registrationWithCellNib:configurationHandler:", cell_nib as usize),
        ],
    );
    class_methods(
        runtime::class_named(BESIDE),
        &[
            (
                "registrationWithSupplementaryClass:elementKind:configurationHandler:",
                beside_class as usize,
            ),
            (
                "registrationWithSupplementaryNib:elementKind:configurationHandler:",
                beside_nib as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("UICollectionView"),
        &[
            (
                "dequeueConfiguredReusableCellWithRegistration:forIndexPath:item:",
                take_cell as usize,
            ),
            (
                "dequeueConfiguredReusableSupplementaryViewWithRegistration:forIndexPath:",
                take_beside as usize,
            ),
        ],
    );
}

// ----- Making a registration -----

fn made(class: Class, values: &[(&'static str, Id)], handler: usize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    for (key, value) in values {
        property_set_object(made, key, *value);
    }
    property_set(made, NUMBER, NEXT.fetch_add(1, Ordering::Relaxed));
    let copy = if handler == 0 {
        0
    } else {
        runtime::send(handler, "copy", &[])
    };
    property_set_object(made, HANDLER, copy);
    counted::release(copy);
    counted::autorelease(made)
}

extern "C" fn cell_class(class: Class, _: Sel, cell: Class, handler: usize) -> Id {
    made(class, &[("cellClass", cell)], handler)
}

extern "C" fn cell_nib(class: Class, _: Sel, nib: Id, handler: usize) -> Id {
    made(class, &[("cellNib", nib)], handler)
}

extern "C" fn beside_class(class: Class, _: Sel, view: Class, kind: Id, handler: usize) -> Id {
    made(class, &[("supplementaryClass", view), ("elementKind", kind)], handler)
}

extern "C" fn beside_nib(class: Class, _: Sel, nib: Id, kind: Id, handler: usize) -> Id {
    made(class, &[("supplementaryNib", nib), ("elementKind", kind)], handler)
}

// ----- Taking a view with one -----

/// A view made as the registration says, filled by its block.
fn take(view: Id, registration: Id, kind: &str, keys: [&'static str; 2], path: Id) -> Id {
    let identifier = format!("registration {}", property_get(registration, NUMBER).unwrap_or(0));
    let [class, nib] = keys.map(|key| get_id(registration, key));
    let maker = if nib == 0 { Maker::Class(class) } else { Maker::Nib(nib) };
    put_maker(view, name_for(kind, &identifier), Some(maker));
    view::take(view, kind, &identifier, path)
}

fn fill(registration: Id, arguments: [usize; 3]) {
    let handler = get_id(registration, HANDLER);
    if handler != 0 && arguments[0] != 0 {
        // SAFETY: a block with three objects as arguments.
        let invoke: extern "C-unwind" fn(usize, usize, usize, usize) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, arguments[0], arguments[1], arguments[2]);
    }
}

extern "C-unwind" fn take_cell(this: Id, _: Sel, registration: Id, path: Id, item: Id) -> Id {
    let cell = take(this, registration, view::CELL_KIND, ["cellClass", "cellNib"], path);
    fill(registration, [cell, path, item]);
    cell
}

extern "C-unwind" fn take_beside(this: Id, _: Sel, registration: Id, path: Id) -> Id {
    let kind = get_id(registration, "elementKind");
    let keys = ["supplementaryClass", "supplementaryNib"];
    let view = take(this, registration, &string::get(kind), keys, path);
    fill(registration, [view, kind, path]);
    view
}
