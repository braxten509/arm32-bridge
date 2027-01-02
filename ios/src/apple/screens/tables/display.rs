//! Visible row population, dynamic width/margin remeasuring, and inset container sync for `UITableView`.
//!
//! Used by `super` and `super::changes`. Uses `super::{band_sizing, cells, editing, geometry, reuse,
//! sections, sizing}`, `crate::apple::screens::{controls, views}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::properties`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and pending-cell tracking, content-size and inset-container helpers,
//! width/margin and invalidation remeasuring, `show_rows`, and `show_new_row`.

use std::collections::HashMap;
use std::sync::Mutex;

use super::band_sizing::{self, Edge};
use super::cells::{apply_group_corners, layout_cell, set_cell_selected};
use super::editing;
use super::geometry;
use super::invalidation::take_invalidated;
use super::reuse::put_aside;
use super::sections;
use super::sizing::{cell_frame_width, inset_left, is_inset_grouped};
use super::{
    ask_f64, begin_turn, end_showing, estimating_rows, flag, frame_of, get_id, is_fixed_row_height, is_turn, new_view,
    path_of, resolve_row_height, rows_of, set_frame, set_rows, tell, usual_row_height,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls;
use crate::apple::screens::controls::drag_and_drop::{extra_cell, extra_rows};
use crate::apple::screens::views::{built_for_ios6, view_state, view_state_mut};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// Maximum visible-window stabilization passes in one `show_rows` call.
const MAX_SHOW_PASSES: usize = 32;

/// Cells attached mid-measurement before being committed to `ROWS`, cleaned up if a turn cancels.
static PENDING: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

fn add_pending(table: Id, cell: Id) {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(table)
        .or_default()
        .push(cell);
}

fn take_pending_cell(table: Id, cell: Id) -> bool {
    let mut map = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(list) = map.as_mut().and_then(|entries| entries.get_mut(&table)) else {
        return false;
    };
    if let Some(index) = list.iter().position(|&item| item == cell) {
        list.swap_remove(index);
        true
    } else {
        false
    }
}

/// Removes and pools any cells left mid-measurement when `table` reloads, edits, or ends.
pub(super) fn drain_pending(table: Id) {
    let cells = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|entries| entries.remove(&table))
        .unwrap_or_default();
    if cells.is_empty() {
        return;
    }
    let active = rows_of(table);
    for cell in cells {
        if !active.iter().any(|&(shown, _)| shown == cell) {
            put_aside(table, cell);
        }
    }
}

/// Updates `rowsEnd`, `tableFooterView`, inset wrapper frame, and `contentSize` from `TablePlan`.
pub(super) fn sync_content_size(table: Id) {
    let width = frame_of(table).size.width;
    let Some(rows_end) = geometry::with_plan(table, |plan| plan.rows_end()) else {
        return;
    };
    property_set(table, "rowsEnd", rows_end.to_bits());
    let total_height = place_end(table, "tableFooterView", rows_end, width);
    property_set(table, "contentSize.w", width.to_bits());
    property_set(table, "contentSize.h", total_height.to_bits());
    sync_inset_container(table, width, total_height);
}

/// Puts the view a table keeps under `key` at `top`, as wide as the table, and says where it ends.
pub(super) fn place_end(table: Id, key: &'static str, top: f64, width: f64) -> f64 {
    let view = get_id(table, key);
    if view == 0 {
        return top;
    }
    let height = frame_of(view).size.height;
    set_frame(view, Rect::new(0.0, top, width, height));
    if view_state(view).superview != table {
        runtime::send(table, "addSubview:", &[view]);
    }
    top + height
}

/// Attaches `cell` to `table` or to its inset-grouped wrapper view.
pub(super) fn attach_cell_to_container(table: Id, cell: Id) {
    let container = row_container(table);
    if view_state(cell).superview != container {
        runtime::send(container, "addSubview:", &[cell]);
    }
}

/// Remeasures visible cells without recreating them (for `reconfigureRowsAtIndexPaths:` and `beginUpdates`).
pub(super) fn remeasure_visible_rows(table: Id) {
    if !flag(table, "rowsLoaded", false) || flag(table, "needsReload", false) {
        return;
    }
    let turn = begin_turn(table);
    let width = frame_of(table).size.width;
    let cell_width = cell_frame_width(table, width);
    for (cell, place) in rows_of(table) {
        if !is_turn(table, turn) {
            return;
        }
        let new_height = resolve_row_height(table, cell, place, cell_width);
        if !is_turn(table, turn) {
            return;
        }
        geometry::with_plan(table, |plan| {
            plan.set_row_height(place.0, place.1, new_height);
        });
    }
    if !is_turn(table, turn) {
        return;
    }
    sync_visible_cell_frames(table, cell_width, true);
    sync_content_size(table);
    controls::stay_within_end(table);
}

/// Populates cells for rows intersecting the table's bounds, measures newly visible rows, and recycles the rest.
pub(super) fn show_rows(table: Id) {
    let turn = begin_turn(table);
    follow_width_and_margins(table, turn);
    if !is_turn(table, turn) {
        return;
    }
    let mut anchor = top_visible_anchor(table);
    let mut invalidation_changed = apply_invalidations(table, turn);
    if !is_turn(table, turn) {
        return;
    }
    let mut has_new = false;
    let mut hit_limit = false;
    for pass in 0..MAX_SHOW_PASSES {
        if !is_turn(table, turn) {
            return;
        }
        let state = view_state(table);
        let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
        let cell_width = cell_frame_width(table, state.frame.size.width);
        let visible = geometry::with_plan(table, |plan| plan.rows_in_range(top, bottom)).unwrap_or_default();
        let is_visible =
            |row: &(Id, (usize, usize))| visible.iter().any(|&(section, index, _, _)| (section, index) == row.1);
        let (kept, leaving): (Vec<_>, Vec<_>) = rows_of(table).into_iter().partition(is_visible);
        if !leaving.is_empty() {
            set_rows(table, kept.clone());
            end_showing(table, &leaving);
            if !is_turn(table, turn) {
                return;
            }
        }
        if anchor.is_none() {
            anchor = top_visible_anchor(table);
        }
        let mut height_changed = std::mem::take(&mut invalidation_changed);

        for (section, row, _, _) in visible {
            if !is_turn(table, turn) {
                return;
            }
            let live_state = view_state(table);
            let live_top = live_state.bounds_origin.y;
            let live_bottom = live_top + live_state.frame.size.height;
            let Some((y, height)) = geometry::with_plan(table, |plan| plan.row_top_and_height(section, row)).flatten()
            else {
                continue;
            };
            if y >= live_bottom || (height > 0.0 && y + height <= live_top) {
                continue;
            }
            let place = Rect::new(0.0, y, cell_width, height);
            if let Some(&(cell, coords)) = kept.iter().find(|entry| entry.1 == (section, row)) {
                let measured = geometry::with_plan(table, |plan| {
                    plan.sections
                        .get(section)
                        .is_some_and(|section_plan| section_plan.rows.is_measured(row))
                })
                .unwrap_or(true);
                if !measured {
                    let real_height = resolve_row_height(table, cell, coords, cell_width);
                    if !is_turn(table, turn) {
                        return;
                    }
                    let delta = geometry::with_plan(table, |plan| plan.set_row_height(section, row, real_height))
                        .unwrap_or(0.0);
                    if delta != 0.0 {
                        height_changed = true;
                    }
                    let updated = Rect::new(0.0, y, cell_width, real_height);
                    if frame_of(cell) != updated {
                        set_frame(cell, updated);
                        layout_cell(cell, table);
                    }
                } else if frame_of(cell) != place {
                    set_frame(cell, place);
                    layout_cell(cell, table);
                }
                continue;
            }
            let (shown, delta) = show_new_row(table, section, row, cell_width, y, height, turn);
            if !is_turn(table, turn) {
                return;
            }
            has_new |= shown;
            if delta != 0.0 {
                height_changed = true;
            }
        }
        let bands_changed = sections::show(table, has_new, turn);
        if !is_turn(table, turn) {
            return;
        }
        let any_changed = height_changed || bands_changed;
        if let Some((anchor_place, old_top)) = anchor {
            if let Some((new_top, _)) =
                geometry::with_plan(table, |plan| plan.row_top_and_height(anchor_place.0, anchor_place.1)).flatten()
            {
                let shift = new_top - old_top;
                if shift.abs() > 1e-6 && !at_the_top(table) {
                    let layer = view_state(table).layer;
                    crate::apple::graphics::layers::notify_change(layer, &["bounds"], || {
                        view_state_mut(table).bounds_origin.y += shift;
                    });
                    anchor = Some((anchor_place, new_top));
                }
            }
        }
        if any_changed {
            sync_visible_cell_frames(table, cell_width, false);
            sync_content_size(table);
        }
        if !any_changed {
            break;
        }
        if pass + 1 == MAX_SHOW_PASSES {
            hit_limit = true;
        }
    }
    if !is_turn(table, turn) {
        return;
    }
    sync_content_size(table);
    controls::stay_within_end(table);
    if !is_turn(table, turn) {
        return;
    }
    if hit_limit {
        runtime::send(table, "setNeedsLayout", &[]);
    }
    show_background(table);
}

/// Whether the table is scrolled to its start, which no row's new height may move it from.
fn at_the_top(table: Id) -> bool {
    view_state(table).bounds_origin.y <= -controls::insets_around(table).top + 0.5
}

fn top_visible_anchor(table: Id) -> Option<((usize, usize), f64)> {
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    for (_, place) in rows_of(table) {
        let Some((row_top, height)) =
            geometry::with_plan(table, |plan| plan.row_top_and_height(place.0, place.1)).flatten()
        else {
            continue;
        };
        if row_top < bottom && (row_top + height > top || (height == 0.0 && row_top >= top)) {
            return Some((place, row_top));
        }
    }
    None
}

/// Returns the container view that owns row cells (`table` itself, or the inset wrapper view).
fn row_container(table: Id) -> Id {
    if !is_inset_grouped(table) || built_for_ios6() {
        return table;
    }
    let existing = get_id(table, "insetContainer");
    if existing != 0 {
        return existing;
    }
    let width = frame_of(table).size.width;
    let height = property_get(table, "contentSize.h")
        .map(f64::from_bits)
        .unwrap_or_else(|| frame_of(table).size.height);
    let container = new_view(
        "UIView",
        Rect::new(
            inset_left(table),
            0.0,
            cell_frame_width(table, width),
            height.max(frame_of(table).size.height),
        ),
    );
    property_set(table, "insetContainer", container as u64);
    runtime::send(table, "addSubview:", &[container]);
    container
}

fn sync_inset_container(table: Id, table_width: f64, content_height: f64) {
    if !is_inset_grouped(table) || built_for_ios6() {
        return;
    }
    let container = get_id(table, "insetContainer");
    if container == 0 {
        return;
    }
    let height = content_height.max(frame_of(table).size.height);
    let frame = Rect::new(inset_left(table), 0.0, cell_frame_width(table, table_width), height);
    if frame_of(container) != frame {
        set_frame(container, frame);
    }
}

/// Rebuilds geometry and remeasures visible rows and bands when width or margins change, preserving anchor.
fn follow_width_and_margins(table: Id, turn: u64) {
    if !flag(table, "rowsLoaded", false) {
        return;
    }
    let width = frame_of(table).size.width;
    let width_changed = geometry::with_plan(table, |plan| (plan.width - width).abs() > 1e-4).unwrap_or(false);
    let margins_dirty = flag(table, "marginsDirty", false);
    if !width_changed && !margins_dirty {
        return;
    }
    let anchor = top_visible_anchor(table)
        .filter(|_| !at_the_top(table))
        .map(|(place, top)| (place, top - view_state(table).bounds_origin.y));
    property_set(table, "marginsDirty", 0);
    if width_changed {
        let header_end = place_end(table, "tableHeaderView", 0.0, width);
        let reset_rows = !is_fixed_row_height(table);
        geometry::with_plan(table, |plan| {
            plan.width = width;
            plan.header_end = header_end;
            for section in &mut plan.sections {
                if reset_rows {
                    section.rows.clear_measured_flags();
                }
                if !section.header.fixed {
                    section.header.measured = false;
                }
                if !section.footer.fixed {
                    section.footer.measured = false;
                }
            }
            plan.rebuild_index();
        });
    }
    let shown_bands: Vec<(usize, bool)> =
        geometry::with_plan(table, |plan| plan.shown_bands.iter().copied().collect()).unwrap_or_default();
    for (section, is_footer) in shown_bands {
        if !is_turn(table, turn) {
            return;
        }
        let edge = if is_footer { Edge::Footer } else { Edge::Header };
        let needs_measure = geometry::with_plan(table, |plan| {
            plan.snapshot(section).is_some_and(|snap| !snap.band(is_footer).fixed)
        })
        .unwrap_or(false);
        if needs_measure {
            band_sizing::measure_visible_band(table, section, edge, width, turn);
        }
    }
    if !is_turn(table, turn) {
        return;
    }
    let cell_width = cell_frame_width(table, width);
    let can_self_size = !is_fixed_row_height(table) && estimating_rows(table);
    for (cell, place) in rows_of(table) {
        if !is_turn(table, turn) {
            return;
        }
        let new_height = if can_self_size {
            resolve_row_height(table, cell, place, cell_width)
        } else {
            geometry::with_plan(table, |plan| {
                plan.sections
                    .get(place.0)
                    .map(|section_plan| section_plan.rows.height_of(place.1))
            })
            .flatten()
            .unwrap_or_else(usual_row_height)
        };
        if !is_turn(table, turn) {
            return;
        }
        geometry::with_plan(table, |plan| {
            plan.set_row_height(place.0, place.1, new_height);
        });
    }
    if !is_turn(table, turn) {
        return;
    }
    if let Some((anchor_place, screen_y)) = anchor {
        if let Some((new_top, _)) =
            geometry::with_plan(table, |plan| plan.row_top_and_height(anchor_place.0, anchor_place.1)).flatten()
        {
            let layer = view_state(table).layer;
            crate::apple::graphics::layers::notify_change(layer, &["bounds"], || {
                view_state_mut(table).bounds_origin.y = new_top - screen_y;
            });
        }
    }
    sync_visible_cell_frames(table, cell_width, true);
    sync_content_size(table);
    controls::stay_within_end(table);
}

/// Processes cells invalidated via `selfSizingInvalidation` before layout.
fn apply_invalidations(table: Id, turn: u64) -> bool {
    let Some(cells) = take_invalidated(table) else {
        return false;
    };
    if cells.is_empty() || !flag(table, "rowsLoaded", false) {
        return false;
    }
    let cell_width = cell_frame_width(table, frame_of(table).size.width);
    let mut changed = false;
    for (cell, place) in rows_of(table) {
        if !cells.contains(&cell) {
            continue;
        }
        if !is_turn(table, turn) {
            return changed;
        }
        let new_height = resolve_row_height(table, cell, place, cell_width);
        if !is_turn(table, turn) {
            return changed;
        }
        let delta = geometry::with_plan(table, |plan| plan.set_row_height(place.0, place.1, new_height)).unwrap_or(0.0);
        if delta != 0.0 {
            changed = true;
        }
    }
    changed
}

/// Updates all currently displayed cells' frames from `TablePlan`, optionally re-running `layout_cell`.
fn sync_visible_cell_frames(table: Id, cell_width: f64, force_layout: bool) {
    for (cell, place) in rows_of(table) {
        let Some((top, height)) =
            geometry::with_plan(table, |plan| plan.row_top_and_height(place.0, place.1)).flatten()
        else {
            continue;
        };
        let rect = Rect::new(0.0, top, cell_width, height);
        let resized = frame_of(cell) != rect;
        if resized {
            set_frame(cell, rect);
        }
        if resized || force_layout {
            layout_cell(cell, table);
        }
    }
}

/// Queries a fixed positive height from the delegate before cell creation when unmeasured.
fn fixed_delegate_height(table: Id, section: usize, row: usize) -> Option<f64> {
    let standing = extra_rows::standing_at(table, (section, row));
    let query_path = match standing {
        Err(extra) if extra.height > 0.0 => return Some(extra.height),
        Err(_) => return None,
        Ok((mapped_section, mapped_row)) => path_of(mapped_section, mapped_row),
    };
    ask_f64(
        get_id(table, "delegate"),
        "tableView:heightForRowAtIndexPath:",
        table,
        query_path,
    )
    .filter(|&height| height.is_finite() && height >= 0.0)
}

/// Asks the game for the cell of a row, measures it if unmeasured, and puts it on the table.
fn show_new_row(
    table: Id,
    section: usize,
    row: usize,
    cell_width: f64,
    y: f64,
    estimated_height: f64,
    turn: u64,
) -> (bool, f64) {
    let source = get_id(table, "dataSource");
    if source == 0 {
        return (false, 0.0);
    }
    let was_measured = geometry::with_plan(table, |plan| {
        plan.sections
            .get(section)
            .is_some_and(|section_plan| section_plan.rows.is_measured(row))
    })
    .unwrap_or(true);
    let mut delta = 0.0;
    let mut initial_height = estimated_height;
    let mut resolved_early = was_measured;
    if !was_measured {
        if let Some(fixed) = fixed_delegate_height(table, section, row) {
            if !is_turn(table, turn) {
                return (false, 0.0);
            }
            delta = geometry::with_plan(table, |plan| plan.set_row_height(section, row, fixed)).unwrap_or(0.0);
            initial_height = fixed;
            resolved_early = true;
            let live_state = view_state(table);
            let live_top = live_state.bounds_origin.y;
            let live_bottom = live_top + live_state.frame.size.height;
            if y >= live_bottom || (initial_height > 0.0 && y + initial_height <= live_top) {
                return (false, delta);
            }
        }
        if !is_turn(table, turn) {
            return (false, 0.0);
        }
    }

    let place_rect = Rect::new(0.0, y, cell_width, initial_height);
    let standing = extra_rows::standing_at(table, (section, row));
    let known = standing.ok().map(|mapped| path_of(mapped.0, mapped.1));
    let cell = match standing {
        Ok(_) => runtime::send(
            source,
            "tableView:cellForRowAtIndexPath:",
            &[table, known.unwrap_or_else(|| path_of(section, row))],
        ),
        Err(extra) => extra_cell(table, extra, place_rect),
    };
    if cell == 0 || !is_turn(table, turn) {
        return (false, delta);
    }
    add_pending(table, cell);
    set_frame(cell, place_rect);
    attach_cell_to_container(table, cell);
    let total_in_section = sections::rows_in(table, section);
    apply_group_corners(cell, table, row == 0, row + 1 == total_in_section);
    if let Some(known_path) = known {
        editing::show_state(table, cell, known_path);
        if !is_turn(table, turn) {
            if take_pending_cell(table, cell) {
                put_aside(table, cell);
            }
            return (false, delta);
        }
    }

    if !resolved_early {
        let final_height = resolve_row_height(table, cell, (section, row), cell_width);
        if !is_turn(table, turn) {
            if take_pending_cell(table, cell) {
                put_aside(table, cell);
            }
            return (false, delta);
        }
        delta += geometry::with_plan(table, |plan| plan.set_row_height(section, row, final_height)).unwrap_or(0.0);
        if (final_height - initial_height).abs() > 1e-6 {
            set_frame(cell, Rect::new(0.0, y, cell_width, final_height));
        }
    }

    layout_cell(cell, table);
    if !is_turn(table, turn) {
        if take_pending_cell(table, cell) {
            put_aside(table, cell);
        }
        return (false, delta);
    }
    take_pending_cell(table, cell);
    let selection = controls::selected(table);
    let path = path_of(section, row);
    set_cell_selected(cell, selection.iter().any(|&chosen| controls::same_path(chosen, path)));
    let mut rows = rows_of(table);
    let at = rows.partition_point(|entry| entry.1 < (section, row));
    rows.insert(at, (cell, (section, row)));
    set_rows(table, rows);
    if let Some(known_path) = known {
        let name = "tableView:willDisplayCell:forRowAtIndexPath:";
        tell(get_id(table, "delegate"), name, &[table, cell, known_path]);
    }
    (true, delta)
}

/// Keeps the view behind the rows where the table is, however far it is scrolled.
fn show_background(table: Id) {
    let background = get_id(table, "backgroundView");
    if background == 0 {
        return;
    }
    let state = view_state(table);
    let place = Rect {
        origin: state.bounds_origin,
        size: state.frame.size,
    };
    if view_state(background).superview != table {
        runtime::send(table, "insertSubview:atIndex:", &[background, 0]);
    }
    if frame_of(background) != place {
        set_frame(background, place);
    }
}
