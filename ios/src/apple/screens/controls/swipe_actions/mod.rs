//! Actions beside a row of a table or list, which come out when a finger pulls the row to a side.
//!
//! Used by `super::register`, `super::collections`, `super::list_cells`, `super::scroll_drag` and `screens::tables`.
//! Uses `super::helpers`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! `offers` asks a program which actions a row has, `buttons` draws them, and `pulling` moves the row with the
//! finger. The buttons lie inside the cell just past its edge, and the cell shows its content shifted.
//!
//! Main parts, in order: the tables of the classes programs make, and `register`.

mod buttons;
mod offers;
mod pulling;

pub(in crate::apple::screens) use pulling::{close_open, open_trailing, reset, watch, watches};

use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};

/// `UIContextualActionStyleDestructive`; a table's row action has the same number for its red kind.
const DESTRUCTIVE: usize = 1;

const CLASSES: &[Described] = &[
    Described {
        name: "UIContextualAction",
        properties: &[
            ("style", Whole(0)),
            ("title", Copied),
            ("handler", Copied),
            ("backgroundColor", Strong),
            ("image", Copied),
        ],
        of_class: &[(
            "contextualActionWithStyle:title:handler:",
            Make(&["style", "title", "handler"]),
        )],
        ..BARE
    },
    Described {
        name: "UISwipeActionsConfiguration",
        properties: &[("actions", Copied), ("performsFirstActionWithFullSwipe", Flag(true))],
        of_class: &[("configurationWithActions:", Make(&["actions"]))],
        ..BARE
    },
    Described {
        name: "UITableViewRowAction",
        properties: &[
            ("style", Whole(0)),
            ("title", Copied),
            ("handler", Copied),
            ("backgroundColor", Strong),
            ("backgroundEffect", Copied),
        ],
        of_class: &[(
            "rowActionWithStyle:title:handler:",
            Make(&["style", "title", "handler"]),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    offers::register();
    buttons::register();
    pulling::register();
}
