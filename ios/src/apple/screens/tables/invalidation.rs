//! Self-sizing invalidation tracking and margin-change notifications for `UITableView`.
//!
//! Used by `super`, `super::display`, `controls::auto_layout::{guides, holding, own_sizes}`.
//! Uses `super::cells::table_of`, `crate::apple::screens::{controls, views}`,
//! `crate::apple::shared::properties`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the invalidation set, `table_margins_changed`, `note_invalidation`,
//! and `take_invalidated`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::cells::table_of;
use super::{flag, get_id, is_instance, rows_of};
use crate::apple::screens::controls;
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// Visible cells whose self-sized height needs remeasuring on the next layout pass.
static INVALIDATED: Mutex<Option<HashMap<Id, HashSet<Id>>>> = Mutex::new(None);

/// Notifies `table` that its `layoutMargins` changed so cells and headers remeasure and relayout.
pub(in crate::apple::screens) fn table_margins_changed(table: Id) {
    if !flag(table, "rowsLoaded", false) {
        return;
    }
    property_set(table, "marginsDirty", 1);
    for (cell, _) in rows_of(table) {
        let content = get_id(cell, "contentView");
        if content != 0 {
            controls::layout_changed(content);
            runtime::send(content, "setNeedsLayout", &[]);
        }
        runtime::send(cell, "setNeedsLayout", &[]);
    }
    runtime::send(table, "setNeedsLayout", &[]);
}

/// Records a self-sizing invalidation triggered by `view` (cell, content view, or subview).
pub(in crate::apple::screens) fn note_invalidation(view: Id, from_subview: bool) {
    if view == 0 || built_for_ios6() {
        return;
    }
    let (cell, is_direct) = if is_instance(view, "UITableViewCell") {
        (view, !from_subview)
    } else {
        let parent = view_state(view).superview;
        if parent != 0
            && is_instance(parent, "UITableViewCell")
            && get_id(parent, "contentView") == view
            && get_id(parent, "contentConfiguration") != 0
        {
            (parent, true)
        } else {
            let mut cursor = parent;
            while cursor != 0 && !is_instance(cursor, "UITableViewCell") {
                cursor = view_state(cursor).superview;
            }
            (cursor, false)
        }
    };
    let table = if cell == 0 { 0 } else { table_of(cell) };
    if table == 0 || !flag(table, "rowsLoaded", false) {
        return;
    }
    let mode = property_get(table, "selfSizingInvalidation").unwrap_or(1);
    if mode == 1 && is_direct {
        queue_invalidation(table, cell);
    } else if mode >= 2 {
        // Mode 2 (EnabledIncludingConstraints): defer to the next run-loop layout turn.
        controls::later(move || {
            if flag(table, "rowsLoaded", false) && rows_of(table).iter().any(|&(shown, _)| shown == cell) {
                queue_invalidation(table, cell);
            }
        });
    }
}

fn queue_invalidation(table: Id, cell: Id) {
    INVALIDATED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(table)
        .or_default()
        .insert(cell);
    runtime::send(table, "setNeedsLayout", &[]);
}

/// Takes and returns the set of invalidated cells queued for `table`.
pub(super) fn take_invalidated(table: Id) -> Option<HashSet<Id>> {
    INVALIDATED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&table))
}
