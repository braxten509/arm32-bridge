//! Apple classes that only keep settings, as tables: ways to put up a screen.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{EmptyList, Itself, Make, Nothing};
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{describe, Described, BARE};

pub(super) fn register() {
    describe(SCREENS);
}

const SCREENS: &[Described] = &[
    Described {
        name: "NSFileCoordinator",
        properties: &[("purposeIdentifier", Copied)],
        of_class: &[
            ("addFilePresenter:", Nothing),
            ("removeFilePresenter:", Nothing),
            ("filePresenters", EmptyList),
        ],
        of_object: &[("initWithFilePresenter:", Itself), ("cancel", Nothing)],
        ..BARE
    },
    Described {
        name: "CAValueFunction",
        properties: &[("name", Copied)],
        of_class: &[("functionWithName:", Make(&["name"]))],
        ..BARE
    },
];
