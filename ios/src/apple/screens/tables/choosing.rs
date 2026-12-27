//! Choosing the rows of a table, by a tap or by the game.
//!
//! Used by `super` and `super::cells`. Uses `super::{cells, changes}`, `crate::apple::screens::controls` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `show_selection`, the methods, `tap_row` and `leave_row`.

use super::cells::set_cell_selected;
use super::{changes, flag, get_id, rows_of, tell};
use crate::apple::screens::controls;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Syncs every displayed cell's selected flag with the table's current selection set.
fn show_selection(table: Id) {
    let selection = controls::selected(table);
    for (cell, path) in rows_of(table) {
        set_cell_selected(
            cell,
            selection
                .iter()
                .any(|&selected_path| controls::same_path(selected_path, path)),
        );
    }
}

pub(super) extern "C" fn table_select(this: Id, _: Sel, path: Id, animated: u8, position: isize) {
    controls::select_path(this, path);
    show_selection(this);
    if path != 0 && position != changes::NO_POSITION {
        changes::scroll_to(this, path, position, animated != 0);
    }
}

pub(super) extern "C" fn table_deselect(this: Id, _: Sel, path: Id, _animated: u8) {
    controls::deselect_path(this, path);
    show_selection(this);
}

/// Return or a controller's A button on the focused row does what a tap would.
pub(super) extern "C" fn choose_focused(this: Id, _: Sel, path: Id) {
    tap_row(this, path);
}

/// Handles a row tap through `willSelect`, deselection callbacks, selection update, and `didSelect`.
pub(super) fn tap_row(table: Id, path: Id) {
    let (may, many) = match flag(table, "editing", false) {
        true => (
            flag(table, "allowsSelectionDuringEditing", false),
            flag(table, "allowsMultipleSelectionDuringEditing", false),
        ),
        false => (
            flag(table, "allowsSelection", true),
            flag(table, "allowsMultipleSelection", false),
        ),
    };
    if !may && !many {
        return;
    }
    let is_chosen = |path: Id| {
        let mut chosen = controls::selected(table).into_iter();
        chosen.any(|old| controls::same_path(old, path))
    };
    if many && is_chosen(path) {
        leave_row(table, path);
        return;
    }
    let delegate = get_id(table, "delegate");
    let path = match tell(delegate, "tableView:willSelectRowAtIndexPath:", &[table, path]) {
        Some(chosen) => chosen as Id,
        None => path,
    };
    if path == 0 {
        return;
    }
    if !many {
        let others = controls::selected(table).into_iter();
        for old in others.filter(|&old| !controls::same_path(old, path)) {
            leave_row(table, old);
        }
    }
    controls::add_path(table, path, many);
    show_selection(table);
    let cell = runtime::send(table, "cellForRowAtIndexPath:", &[path]);
    crate::apple::screens::storyboard::perform_cell_segue(cell, table, false);
    tell(delegate, "tableView:didSelectRowAtIndexPath:", &[table, path]);
}

/// Has a chosen row no longer be chosen, when the game agrees.
fn leave_row(table: Id, path: Id) {
    let delegate = get_id(table, "delegate");
    let path = match tell(delegate, "tableView:willDeselectRowAtIndexPath:", &[table, path]) {
        Some(chosen) => chosen as Id,
        None => path,
    };
    if path != 0 {
        controls::deselect_path(table, path);
        show_selection(table);
        tell(delegate, "tableView:didDeselectRowAtIndexPath:", &[table, path]);
    }
}
