//! Deleting and adding rows by hand: the round buttons of a table that is edited, and "Delete" after a swipe.
//!
//! Used by `super` and `super::cells`. Uses `super::cells`, `crate::apple::screens::controls`,
//! `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: which rows can be edited (`style_of`), `register` with the methods of tables and cells,
//! the buttons and where they lie, and opening and closing "Delete".

use super::cells::table_and_path;
use super::{flag, frame_of, get_id, new_view, path_of, rows_of, set_frame, string, tell};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls;
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UITableViewCellEditingStyle`.
const STYLE_NONE: usize = 0;
const STYLE_DELETE: usize = 1;
const STYLE_INSERT: usize = 2;
const RED: [f64; 4] = [1.0, 0.23, 0.19, 1.0];
const GREEN: [f64; 4] = [0.3, 0.85, 0.39, 1.0];
/// The room the round button takes at the left since iOS 7 and before, and its size.
const CONTROL_ROOM: [f64; 2] = [40.0, 38.0];
const CONTROL_SIDE: f64 = 22.0;
/// The room on either side of the word "Delete".
const WORD_ROOM: f64 = 15.0;
const BUTTON_FONT: f64 = 17.0;
/// `UIFontDescriptorTraitBold` and `UIControlEventTouchUpInside`.
const BOLD: isize = 2;
pub(super) const TOUCH_UP_INSIDE: usize = 1 << 6;

/// What a player may do with a row by hand: nothing, delete it or add one.
fn style_of(table: Id, path: Id) -> usize {
    let source = get_id(table, "dataSource");
    let may = tell(source, "tableView:canEditRowAtIndexPath:", &[table, path]);
    if may.is_some_and(|may| may & 0xFF == 0) {
        return STYLE_NONE;
    }
    let style = tell(
        get_id(table, "delegate"),
        "tableView:editingStyleForRowAtIndexPath:",
        &[table, path],
    );
    style.unwrap_or(STYLE_DELETE)
}

pub(super) fn register() {
    methods(
        runtime::class_named("UITableView"),
        &[
            ("setEditing:", table_edit as usize),
            ("setEditing:animated:", table_edit_animated as usize),
        ],
    );
    methods(
        runtime::class_named("UITableViewCell"),
        &[
            ("isEditing", cell_editing as usize),
            ("setEditing:", cell_edit as usize),
            ("setEditing:animated:", cell_edit_animated as usize),
            ("editingStyle", cell_style as usize),
            ("showingDeleteConfirmation", cell_is_open as usize),
            ("editingAccessoryType", editing_accessory_type as usize),
            ("setEditingAccessoryType:", set_editing_accessory_type as usize),
            ("editingAccessoryView", editing_accessory_view as usize),
            ("setEditingAccessoryView:", set_editing_accessory_view as usize),
            ("shouldIndentWhileEditing", indents as usize),
            ("setShouldIndentWhileEditing:", set_indents as usize),
            ("showsReorderControl", reorders as usize),
            ("setShowsReorderControl:", set_reorders as usize),
            ("gamebridgeEditTapped", edit_tapped as usize),
            ("gamebridgeDeleteTapped", delete_tapped as usize),
        ],
    );
}

define_property!(cell_editing, keep_cell_editing, "editing", bool, false);
define_property!(cell_style, set_cell_style, "editingStyle", isize, 0);
define_property!(cell_is_open, set_cell_open, "deleteOpen", bool, false);
define_property!(
    editing_accessory_type,
    set_editing_accessory_type,
    "editingAccessoryType",
    isize,
    0
);
define_property!(
    editing_accessory_view,
    keep_editing_accessory_view,
    "editingAccessoryView",
    id,
    0
);
define_property!(indents, set_indents, "shouldIndentWhileEditing", bool, true);
define_property!(reorders, set_reorders, "showsReorderControl", bool, false);

extern "C" fn set_editing_accessory_view(this: Id, selector: Sel, view: Id) {
    let old = get_id(this, "editingAccessoryView");
    if old != 0 && old != view && view_state(old).superview == this {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    keep_editing_accessory_view(this, selector, view);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn table_edit(this: Id, _: Sel, editing: u8) {
    runtime::send(this, "setEditing:animated:", &[usize::from(editing), 0]);
}

extern "C" fn table_edit_animated(this: Id, _: Sel, editing: u8, _animated: u8) {
    if flag(this, "editing", false) == (editing != 0) {
        if editing == 0 {
            close_delete_buttons(this);
        }
        return;
    }
    controls::swipe_actions::close_open(this);
    property_set(this, "editing", u64::from(editing != 0));
    for (cell, (section, row)) in rows_of(this) {
        show_state(this, cell, path_of(section, row));
    }
}

extern "C" fn cell_edit(this: Id, _: Sel, editing: u8) {
    runtime::send(this, "setEditing:animated:", &[usize::from(editing), 0]);
}

extern "C" fn cell_edit_animated(this: Id, selector: Sel, editing: u8, _animated: u8) {
    keep_cell_editing(this, selector, editing);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Tells a cell whether its table is being edited, and what can be done with its row.
pub(super) fn show_state(table: Id, cell: Id, path: Id) {
    controls::swipe_actions::watch(table);
    let is_editing = flag(table, "editing", false);
    let was_open = flag(cell, "deleteOpen", false);
    set_cell_open(cell, 0, 0);
    let style = if is_editing { style_of(table, path) } else { STYLE_NONE };
    set_cell_style(cell, 0, style as isize);
    if flag(cell, "editing", false) != is_editing {
        runtime::send(cell, "setEditing:animated:", &[usize::from(is_editing), 0]);
    }
    if was_open {
        runtime::send(cell, "setNeedsLayout", &[]);
    }
}

// ----- the buttons -----

/// A button in `cell` that sends it `action`.
fn button(cell: Id, title: &str, color: [f64; 4], size: Size, action: &str) -> Id {
    let made = new_view("UIButton", Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(made, "setTitle:forState:", &[string::make(title), 0]);
    let font = controls::system_font(BOLD, BUTTON_FONT);
    runtime::send(runtime::send(made, "titleLabel", &[]), "setFont:", &[font]);
    runtime::send(made, "setBackgroundColor:", &[controls::color_of(color)]);
    let target = [cell, runtime::sel(action), TOUCH_UP_INSIDE];
    runtime::send(made, "addTarget:action:forControlEvents:", &target);
    made
}

pub(super) fn round_button(cell: Id, title: &str, color: [f64; 4], side: f64, action: &str) -> Id {
    let size = Size {
        width: side,
        height: side,
    };
    let made = button(cell, title, color, size, action);
    send_struct(runtime::send(made, "layer", &[]), "setCornerRadius:", side / 2.0);
    made
}

/// Replaces the part a cell keeps under `key`, when it was made for something other than `wanted`.
fn part_for(cell: Id, key: &'static str, made_key: &'static str, wanted: u64, make: impl FnOnce() -> Id) -> Id {
    if property_get(cell, made_key).unwrap_or(0) != wanted {
        let old = get_id(cell, key);
        if old != 0 {
            runtime::send(old, "removeFromSuperview", &[]);
        }
        let made = if wanted == 0 { 0 } else { make() };
        if made != 0 {
            runtime::send(cell, "addSubview:", &[made]);
        }
        property_set(cell, key, made as u64);
        property_set(cell, made_key, wanted);
    }
    get_id(cell, key)
}

/// Width the editing control reserves at the leading edge of `cell`.
pub(super) fn control_taken_width(cell: Id) -> f64 {
    let style = property_get(cell, "editingStyle").unwrap_or(0);
    let is_shown = flag(cell, "editing", false) && (style == STYLE_DELETE as u64 || style == STYLE_INSERT as u64);
    if is_shown && flag(cell, "shouldIndentWhileEditing", true) {
        CONTROL_ROOM[usize::from(built_for_ios6())]
    } else {
        0.0
    }
}

/// Places the round button at the left of a cell, and says where its content starts.
pub(super) fn lay_control(cell: Id, size: Size) -> f64 {
    let style = property_get(cell, "editingStyle").unwrap_or(0);
    let is_shown = flag(cell, "editing", false) && (style == STYLE_DELETE as u64 || style == STYLE_INSERT as u64);
    let wanted = if is_shown { style } else { 0 };
    let control = part_for(cell, "editPart", "editPartMade", wanted, || {
        let (title, color) = if style == STYLE_DELETE as u64 {
            ("\u{2212}", RED)
        } else {
            ("+", GREEN)
        };
        round_button(cell, title, color, CONTROL_SIDE, "gamebridgeEditTapped")
    });
    if control == 0 {
        return 0.0;
    }
    let room = CONTROL_ROOM[usize::from(built_for_ios6())];
    let left = (room - CONTROL_SIDE) / 2.0;
    let top = ((size.height - CONTROL_SIDE) / 2.0).round();
    set_frame(control, Rect::new(left, top, CONTROL_SIDE, CONTROL_SIDE));
    if flag(cell, "shouldIndentWhileEditing", true) {
        room
    } else {
        0.0
    }
}

/// Places "Delete" at the right of a cell while it is open, and says how wide it is.
pub(super) fn lay_delete_button(cell: Id, table: Id, size: Size) -> f64 {
    let is_open = u64::from(flag(cell, "deleteOpen", false));
    let shown = part_for(cell, "deletePart", "deletePartMade", is_open, || {
        let path = table_and_path(cell).map_or(0, |(_, path)| path);
        let word = tell(
            get_id(table, "delegate"),
            "tableView:titleForDeleteConfirmationButtonForRowAtIndexPath:",
            &[table, path],
        );
        let word = match word {
            None | Some(0) => "Delete".to_string(),
            Some(word) => string::get(word),
        };
        let font = controls::system_font(BOLD, BUTTON_FONT);
        let width = controls::text_size(&word, font, f64::INFINITY, 1).width.ceil() + 2.0 * WORD_ROOM;
        let size = Size { width, ..size };
        button(cell, &word, RED, size, "gamebridgeDeleteTapped")
    });
    if shown == 0 {
        return 0.0;
    }
    let width = frame_of(shown).size.width;
    set_frame(shown, Rect::new(size.width - width, 0.0, width, size.height));
    width
}

// ----- opening, closing and doing it -----

/// Asks whether to delete a cell's row. After a swipe only games that can delete rows are asked.
pub(super) fn open_delete_button(cell: Id, by_swipe: bool) {
    let Some((table, path)) = table_and_path(cell) else {
        return;
    };
    let source = get_id(table, "dataSource");
    if source == 0 || !runtime::responds(source, "tableView:commitEditingStyle:forRowAtIndexPath:") {
        return;
    }
    if by_swipe && (flag(table, "editing", false) || style_of(table, path) != STYLE_DELETE) {
        return;
    }
    let was_open = flag(cell, "deleteOpen", false);
    close_delete_buttons(table);
    if was_open {
        // The round button closes what it opened.
        return;
    }
    set_cell_open(cell, 0, 1);
    if by_swipe {
        let name = "tableView:willBeginEditingRowAtIndexPath:";
        tell(get_id(table, "delegate"), name, &[table, path]);
    }
    runtime::send(cell, "setNeedsLayout", &[]);
}

/// Closes every open "Delete" of a table, and says whether one was open.
pub(super) fn close_delete_buttons(table: Id) -> bool {
    let mut was_open = false;
    for (cell, (section, row)) in rows_of(table) {
        if !flag(cell, "deleteOpen", false) {
            continue;
        }
        was_open = true;
        set_cell_open(cell, 0, 0);
        runtime::send(cell, "setNeedsLayout", &[]);
        if !flag(table, "editing", false) {
            let name = "tableView:didEndEditingRowAtIndexPath:";
            let path = path_of(section, row);
            tell(get_id(table, "delegate"), name, &[table, path]);
        }
    }
    was_open
}

fn commit(cell: Id, style: usize) {
    if let Some((table, path)) = table_and_path(cell) {
        let name = "tableView:commitEditingStyle:forRowAtIndexPath:";
        tell(get_id(table, "dataSource"), name, &[table, style, path]);
    }
}

extern "C" fn edit_tapped(this: Id, _: Sel) {
    if property_get(this, "editingStyle").unwrap_or(0) == STYLE_INSERT as u64 {
        commit(this, STYLE_INSERT);
    } else {
        match table_and_path(this) {
            Some((table, path)) if controls::swipe_actions::watches(table) => {
                controls::swipe_actions::open_trailing(table, path, this);
            }
            _ => open_delete_button(this, false),
        }
    }
}

extern "C" fn delete_tapped(this: Id, _: Sel) {
    commit(this, STYLE_DELETE);
}
