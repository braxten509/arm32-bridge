//! The cells of tables: from a nib or a class, or one that was used before.
//!
//! Used by `super`, `super::{sections, changes}` and `storyboard` (`register_nib`). Uses `controls`, `core_data`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables of nibs and waiting cells, registering, making from a nib, cells put aside, cells
//! handed out, and filling a cell again.

use std::collections::HashMap;
use std::sync::Mutex;

use super::super::controls;
use super::super::controls::drag_and_drop::extra_rows;
use super::{get_id, is_instance, parts_of, path_of, rows_of, tell};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `(table, reuse identifier) -> (nib, external objects)`.
static NIBS: Mutex<Option<HashMap<(Id, String), (Id, Id)>>> = Mutex::new(None);
/// Off-screen cells waiting to be dequeued again, keyed by `(table, reuse identifier)`.
static REUSE: Mutex<Option<HashMap<(Id, String), Vec<Id>>>> = Mutex::new(None);

/// Registers a prototype or external cell nib for `identifier` on `table`; no nib takes the old one away.
pub fn register_nib(table: Id, identifier: &str, nib: Id, externals: Id) {
    counted::retain(nib);
    counted::retain(externals);
    let old = {
        let mut nibs = NIBS.lock().unwrap();
        let nibs = nibs.get_or_insert_with(HashMap::new);
        let key = (table, identifier.to_string());
        match nib {
            0 => nibs.remove(&key),
            _ => nibs.insert(key, (nib, externals)),
        }
    };
    if let Some((nib, externals)) = old {
        counted::release(nib);
        counted::release(externals);
    }
}

/// Takes out all that waits for a table that is no more; `held` gets what has to be let go.
pub(super) fn forget_table(table: Id, held: &mut Vec<Id>) {
    if let Some(nibs) = NIBS.lock().unwrap().as_mut() {
        nibs.retain(|key, &mut (nib, externals)| {
            let stays = key.0 != table;
            if !stays {
                held.extend([nib, externals]);
            }
            stays
        });
    }
    if let Some(waiting) = REUSE.lock().unwrap().as_mut() {
        waiting.retain(|key, views| {
            let stays = key.0 != table;
            if !stays {
                held.append(views);
            }
            stays
        });
    }
}

/// Instantiates a fresh `UITableViewCell` from the nib registered for `identifier`, or returns `0`.
fn cell_from_nib(table: Id, identifier: &str) -> Id {
    from_nib(table, identifier, "UITableViewCell")
}

/// The first view of `class` in the nib registered for `identifier`, or `0`.
pub(super) fn from_nib(table: Id, identifier: &str, class: &str) -> Id {
    let Some((nib, externals)) = NIBS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table_map| table_map.get(&(table, identifier.to_string())).copied())
    else {
        return 0;
    };
    let options = if externals == 0 {
        0
    } else {
        collections::dictionary_from(&[(string::make("UINibExternalObjects"), externals)])
    };
    let objects = collections::array_items(runtime::send(nib, "instantiateWithOwner:options:", &[0, options]));
    objects
        .into_iter()
        .find(|&object| is_instance(object, class))
        .unwrap_or(0)
}

pub(super) extern "C" fn table_register_nib(this: Id, _: Sel, nib: Id, identifier: Id) {
    if identifier != 0 {
        register_nib(this, &string::get(identifier), nib, 0);
    }
}

/// Removes a cell from the table and queues it for reuse under its reuse identifier.
pub(super) fn put_aside(table: Id, cell: Id) {
    put_aside_as(table, cell, "");
}

/// Like `put_aside`, for a view whose identifier has `kind` before it in the queue.
pub(super) fn put_aside_as(table: Id, view: Id, kind: &str) {
    if property_get(view, "staticTableCell") == Some(1) {
        runtime::send(view, "removeFromSuperview", &[]);
        return;
    }
    // Games may answer this themselves.
    let identifier = tell(view, "reuseIdentifier", &[]).unwrap_or(0);
    // The reuse queue retains the view before its superview lets go.
    if identifier != 0 {
        counted::retain(view);
    }
    runtime::send(view, "removeFromSuperview", &[]);
    if identifier == 0 {
        return;
    }
    let mut queued = false;
    {
        let mut guard = REUSE.lock().unwrap();
        let list = guard
            .get_or_insert_with(HashMap::new)
            .entry((table, format!("{kind}{}", string::get(identifier))))
            .or_default();
        if !list.contains(&view) {
            list.push(view);
            queued = true;
        }
    }
    if !queued {
        counted::release(view);
    }
}

/// A view waiting under `name`, made ready to be used again; 0 for none.
pub(super) fn take_waiting(table: Id, name: &str) -> Id {
    let waiting = REUSE
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|table_map| table_map.get_mut(&(table, name.to_string())))
        .and_then(|list| list.pop());
    let Some(view) = waiting else {
        return 0;
    };
    // Out of the queue, handed back autoreleased (+0), as UIKit does.
    counted::autorelease(view);
    controls::swipe_actions::reset(view);
    if runtime::responds(view, "prepareForReuse") {
        runtime::send(view, "prepareForReuse", &[]);
    }
    view
}

/// On a table: the cell its data source is to fill again, which it gets instead of another one.
const FILLED_AGAIN: &str = "cellFilledAgain";

/// Returns a recycled cell (after `-prepareForReuse`), a nib/class cell, or `0` when unregistered.
fn make_cell(table: Id, identifier: Id) -> Id {
    let being_filled = property_get(table, FILLED_AGAIN).unwrap_or(0) as Id;
    if being_filled != 0 {
        property_set(table, FILLED_AGAIN, 0);
        return being_filled;
    }
    let name = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    let waiting = take_waiting(table, &name);
    if waiting != 0 {
        return waiting;
    }
    match cell_from_nib(table, &name) {
        0 => match controls::registered_class(table, &format!("cell:{name}")) {
            Some(class) => counted::autorelease(runtime::send(
                runtime::send(class, "alloc", &[]),
                "initWithStyle:reuseIdentifier:",
                &[0, identifier],
            )),
            None => 0,
        },
        cell => cell,
    }
}

pub(super) extern "C" fn table_dequeue(this: Id, _: Sel, identifier: Id) -> Id {
    make_cell(this, identifier)
}

pub(super) extern "C" fn table_dequeue_for_path(this: Id, _: Sel, identifier: Id, _path: Id) -> Id {
    let cell = make_cell(this, identifier);
    if cell == 0 {
        crate::log!(
            "table {this:#x}: no cell class or nib registered for \"{}\"",
            if identifier == 0 {
                String::new()
            } else {
                string::get(identifier)
            }
        );
    }
    cell
}

/// Has the game fill the cell of a row on show once more, without taking another.
pub(super) fn fill_again(table: Id, place: (usize, usize)) {
    let shown = rows_of(table).into_iter().find(|row| parts_of(row.1) == place);
    let known = extra_rows::standing_at(table, place).ok();
    if let (Some((cell, _)), Some((section, row))) = (shown, known) {
        property_set(table, FILLED_AGAIN, cell as u64);
        let source = get_id(table, "dataSource");
        tell(
            source,
            "tableView:cellForRowAtIndexPath:",
            &[table, path_of(section, row)],
        );
        property_set(table, FILLED_AGAIN, 0);
    }
}
