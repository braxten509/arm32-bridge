//! `UITableView`: which rows and headings a table has, where they lie, and the cells of those on show.
//!
//! Used by `apple::register`, `storyboard` (`register_nib`), `controls` (`table_margins_changed`,
//! `note_invalidation`, `table_separator_inset`, `cell_separator_inset`), and `graphics::pictures`
//! (`cell_fill`, `ensure_rows`).
//!
//! Uses sibling `controls` and `views`, along with `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{counted, object, properties}`, `apple_objects::runtime`, and
//! `loader::{linked_sdk, symbols}`.
//!
//! `geometry` stores compact row/section heights, `sizing` measures self-sizing cells and standard
//! layouts, `display` populates and remeasures visible rows, and `band_sizing` measures section bands.
//!
//! `cells` lays out and touches a cell, `headings` is the view of a section's title, `sections`
//! places and shows headings, `changes` adds/moves/deletes rows and scrolls, `editing` lets the
//! player delete rows, `choosing` handles selection, and `reuse` pools cells.
//!
//! Main parts, in order: constants and globals, public/crate API, height settings and `lay_out`,
//! shared table helpers, and `UITableView` Objective-C methods.

mod band_sizing;
pub mod cells;
mod changes;
mod choosing;
mod display;
mod editing;
mod geometry;
mod headings;
mod invalidation;
mod reuse;
mod row_heights;
mod sections;
mod sizing;

use std::collections::HashMap;
use std::sync::Mutex;

use band_sizing::Edge;
use cells::apply_group_corners;
pub use cells::cell_fill;
pub(in crate::apple::screens) use changes::{adjust_scroll_target, clear_scroll_target};
use display::{
    attach_cell_to_container, drain_pending, place_end, remeasure_visible_rows, show_rows, sync_content_size,
};
use geometry::{SectionPlan, SectionRows, TablePlan};
use invalidation::take_invalidated;
pub(in crate::apple::screens) use invalidation::{note_invalidation, table_margins_changed};
pub use reuse::register_nib;
use reuse::{put_aside, table_dequeue, table_dequeue_for_path, table_register_nib};
use sizing::{cell_frame_width, is_grouped, measure_cell_height};
pub(crate) use sizing::{cell_separator_inset, table_separator_inset};

use super::controls;
use super::controls::drag_and_drop::extra_rows;
use super::views::{built_for_ios6, view_state};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;
use crate::loader::symbols::Registry;

const OLDER_ROW_HEIGHT: f64 = 44.0;
/// With the looks of iOS 26.
const NEWER_ROW_HEIGHT: f64 = 52.0;
const CELL_CLASS_INSTANCE_SIZE: usize = 8;
/// SDK major version where automatic row/header/footer heights and estimates became defaults.
const AUTO_HEIGHT_SDK: u32 = 11;
/// Extra bottom padding Apple appends to grouped and inset-grouped tables.
const GROUPED_BOTTOM_PADDING: f64 = 20.0;

/// The height of a row nothing else is said about.
pub(crate) fn usual_row_height() -> f64 {
    if newer_looks() {
        NEWER_ROW_HEIGHT
    } else {
        OLDER_ROW_HEIGHT
    }
}

/// Cells currently displayed in each table, paired with their `(section, row)` coordinates top to bottom.
static ROWS: Mutex<Option<HashMap<Id, Vec<(Id, (usize, usize))>>>> = Mutex::new(None);

/// Lays the table out anew and makes the cells and headings on show again.
///
/// Cells that were previously shown are notified via `didEndDisplayingCell:` before entering reuse.
pub fn load_rows(table: Id) {
    let leaving = rows_of(table);
    set_rows(table, Vec::new());
    end_showing(table, &leaving);
    lay_out(table, &[]);
}

/// Loads rows immediately when a reload is pending and returns whether rows were loaded.
pub fn ensure_rows(table: Id) -> bool {
    let due =
        (!flag(table, "rowsLoaded", false) || flag(table, "needsReload", false)) && get_id(table, "dataSource") != 0;
    if due {
        load_rows(table);
    }
    due
}

/// Registers internal table cell helper classes and `UITableView` / `UITableViewCell` methods.
pub fn register(_: &mut Registry) {
    define_class("UITableViewLabel", "UILabel", CELL_CLASS_INSTANCE_SIZE);
    define_class("UITableViewCellContentView", "UIView", CELL_CLASS_INSTANCE_SIZE);
    methods(
        runtime::class_named("UITableView"),
        &[
            ("registerNib:forCellReuseIdentifier:", table_register_nib as usize),
            ("dequeueReusableCellWithIdentifier:", table_dequeue as usize),
            (
                "dequeueReusableCellWithIdentifier:forIndexPath:",
                table_dequeue_for_path as usize,
            ),
            ("reloadData", table_reload as usize),
            ("layoutSubviews", table_layout_subviews as usize),
            ("setDataSource:", table_set_data_source as usize),
            ("cellForRowAtIndexPath:", table_cell_for_path as usize),
            ("indexPathForCell:", table_path_for_cell as usize),
            ("visibleCells", table_visible_cells as usize),
            ("indexPathsForVisibleRows", table_visible_paths as usize),
            (
                "selectRowAtIndexPath:animated:scrollPosition:",
                choosing::table_select as usize,
            ),
            ("deselectRowAtIndexPath:animated:", choosing::table_deselect as usize),
            ("_chooseFocused:", choosing::choose_focused as usize),
        ],
    );
    cells::register();
    sizing::register();
    headings::register();
    sections::register();
    changes::register();
    editing::register();
    runtime::on_object_finished(forget_table);
}

// ----- Height settings and layout plan -----

pub(super) fn default_row_height_setting() -> f64 {
    if built_with_sdk_at_least(AUTO_HEIGHT_SDK) && !built_for_ios6() {
        -1.0
    } else {
        usual_row_height()
    }
}

fn default_estimated_row_height() -> f64 {
    if built_with_sdk_at_least(AUTO_HEIGHT_SDK) && !built_for_ios6() {
        -1.0
    } else {
        0.0
    }
}

fn row_height_setting(table: Id) -> f64 {
    property_get(table, "rowHeight")
        .map(f64::from_bits)
        .unwrap_or_else(default_row_height_setting)
}

fn estimated_row_height_setting(table: Id) -> f64 {
    property_get(table, "estimatedRowHeight")
        .map(f64::from_bits)
        .unwrap_or_else(default_estimated_row_height)
}

/// Reports whether `table` has automatic `rowHeight` with estimation explicitly disabled (`0`).
pub(super) fn automatic_without_estimate(table: Id) -> bool {
    let setting = row_height_setting(table);
    let estimate = estimated_row_height_setting(table);
    let delegate = get_id(table, "delegate");
    let has_est_delegate = delegate != 0 && runtime::responds(delegate, "tableView:estimatedHeightForRowAtIndexPath:");
    let has_height_delegate = delegate != 0 && runtime::responds(delegate, "tableView:heightForRowAtIndexPath:");
    setting < 0.0 && estimate == 0.0 && !has_est_delegate && !has_height_delegate
}

pub(super) fn estimating_rows(table: Id) -> bool {
    if built_for_ios6() {
        return false;
    }
    let delegate = get_id(table, "delegate");
    let has_est_delegate = delegate != 0 && runtime::responds(delegate, "tableView:estimatedHeightForRowAtIndexPath:");
    has_est_delegate || estimated_row_height_setting(table) != 0.0
}

pub(super) fn is_fixed_row_height(table: Id) -> bool {
    let delegate = get_id(table, "delegate");
    let has_height_delegate = delegate != 0 && runtime::responds(delegate, "tableView:heightForRowAtIndexPath:");
    !has_height_delegate && row_height_setting(table) >= 0.0
}

fn default_row_estimate(table: Id) -> f64 {
    let setting = estimated_row_height_setting(table);
    if setting.is_finite() && setting > 0.0 {
        setting
    } else {
        usual_row_height()
    }
}

/// Resolves the concrete height for a visible `cell` at `place` and `cell_width`.
pub(super) fn resolve_row_height(table: Id, cell: Id, place: (usize, usize), cell_width: f64) -> f64 {
    let standing = extra_rows::standing_at(table, place);
    let query_path = match standing {
        Err(extra) if extra.height > 0.0 => return extra.height,
        Err(_) => 0,
        Ok(mapped) => path_of(mapped.0, mapped.1),
    };
    let delegate = get_id(table, "delegate");
    if query_path != 0 {
        if let Some(height) = ask_f64(delegate, "tableView:heightForRowAtIndexPath:", table, query_path) {
            if height.is_finite() && height >= 0.0 {
                return height;
            }
            return if estimating_rows(table) {
                measure_cell_height(cell, cell_width)
            } else {
                usual_row_height()
            };
        }
    }
    let setting = row_height_setting(table);
    if setting.is_finite() && setting >= 0.0 {
        return setting;
    }
    if estimating_rows(table) {
        measure_cell_height(cell, cell_width)
    } else {
        usual_row_height()
    }
}

/// Builds the initial `SectionRows` for one section without measuring off-screen self-sizing cells.
fn build_section_rows(table: Id, section: usize, count: usize, turn: u64) -> SectionRows {
    let delegate = get_id(table, "delegate");
    let has_height_delegate = delegate != 0 && runtime::responds(delegate, "tableView:heightForRowAtIndexPath:");
    let has_est_delegate = delegate != 0 && runtime::responds(delegate, "tableView:estimatedHeightForRowAtIndexPath:");
    let setting = row_height_setting(table);
    let estimating = estimating_rows(table);
    let has_extra = extra_rows::count(table, section) > 0;

    if !has_height_delegate && !has_extra && setting.is_finite() && setting >= 0.0 {
        return SectionRows::uniform(count, setting, true);
    }
    if !has_height_delegate && !has_extra && !estimating {
        return SectionRows::uniform(count, usual_row_height(), true);
    }
    if !has_est_delegate && !has_extra && estimating {
        return SectionRows::uniform(count, default_row_estimate(table), false);
    }

    let mut heights = Vec::with_capacity(count);
    let mut measured = Vec::with_capacity(count);
    for row in 0..count {
        if !is_turn(table, turn) {
            break;
        }
        let standing = extra_rows::standing_at(table, (section, row));
        let query_path = match standing {
            Err(extra) if extra.height > 0.0 => {
                heights.push(extra.height);
                measured.push(true);
                continue;
            }
            Err(_) => 0,
            Ok((mapped_section, mapped_row)) => path_of(mapped_section, mapped_row),
        };
        if has_est_delegate && query_path != 0 {
            let est = ask_f64(
                delegate,
                "tableView:estimatedHeightForRowAtIndexPath:",
                table,
                query_path,
            )
            .filter(|&value| value.is_finite() && value > 0.0)
            .unwrap_or_else(|| default_row_estimate(table));
            heights.push(est);
            measured.push(false);
            continue;
        }
        if has_height_delegate && query_path != 0 {
            let told = ask_f64(delegate, "tableView:heightForRowAtIndexPath:", table, query_path)
                .filter(|&value| value.is_finite() && value >= 0.0);
            if let Some(height) = told {
                heights.push(height);
                measured.push(true);
            } else if estimating {
                heights.push(default_row_estimate(table));
                measured.push(false);
            } else {
                heights.push(usual_row_height());
                measured.push(true);
            }
            continue;
        }
        if setting.is_finite() && setting >= 0.0 {
            heights.push(setting);
            measured.push(true);
        } else if estimating {
            heights.push(default_row_estimate(table));
            measured.push(false);
        } else {
            heights.push(usual_row_height());
            measured.push(true);
        }
    }
    SectionRows::from_heights(heights, measured)
}

/// Recomputes section geometry, stacks header/sections/footer, and populates visible rows.
///
/// `kept` holds cells that stay on screen, each paired with its new `(section, row)` coordinates.
pub(super) fn lay_out(table: Id, kept: &[(Id, (usize, usize))]) {
    lay_out_with_carried(table, kept, &HashMap::new(), None);
}

/// Recomputes section geometry, carrying measured heights and optional scroll anchor across batch edits.
pub(super) fn lay_out_with_carried(
    table: Id,
    kept: &[(Id, (usize, usize))],
    carried: &HashMap<(usize, usize), f64>,
    anchor: Option<((usize, usize), f64, f64)>,
) {
    let turn = begin_turn(table);
    drain_pending(table);
    set_rows(table, kept.to_vec());
    if let Some(previous) = geometry::take_plan(table) {
        sections::release_bands(table, previous.sections);
    }
    if !is_turn(table, turn) {
        return;
    }
    property_set(table, "needsReload", 0);
    property_set(table, "marginsDirty", 0);
    take_invalidated(table);
    if get_id(table, "dataSource") == 0 {
        set_rows(table, Vec::new());
        for &(cell, _) in kept {
            put_aside(table, cell);
        }
        return;
    }
    property_set(table, "rowsLoaded", 1);
    let width = frame_of(table).size.width;
    let cell_width = cell_frame_width(table, width);
    let header_end = place_end(table, "tableHeaderView", 0.0, width);
    let mut stacked = Vec::new();
    let mut previous_had_footer = false;
    for section in 0..section_count(table) {
        if !is_turn(table, turn) {
            break;
        }
        let header = band_sizing::initial_band(table, section, Edge::Header, previous_had_footer, width);
        let top_padding = band_sizing::plain_top_padding(table, header.height > 0.0 || header.has_content);
        let count = row_count(table, section);
        let rows = build_section_rows(table, section, count, turn);
        if !is_turn(table, turn) {
            break;
        }
        let footer = band_sizing::initial_band(table, section, Edge::Footer, previous_had_footer, width);
        previous_had_footer = footer.has_content;
        stacked.push(SectionPlan {
            top_padding,
            header,
            rows,
            footer,
        });
    }
    if !is_turn(table, turn) {
        let held: Vec<Id> = stacked
            .iter()
            .flat_map(|section| [section.header.view, section.footer.view])
            .filter(|&view| view != 0)
            .collect();
        for view in held {
            counted::autorelease(view);
        }
        return;
    }
    let bottom_padding = if is_grouped(table) && !built_for_ios6() {
        GROUPED_BOTTOM_PADDING
    } else {
        0.0
    };
    let mut plan = TablePlan::new(header_end, stacked, bottom_padding, width);
    for (&(section, row), &height) in carried {
        plan.set_row_height(section, row, height);
    }
    if let Some((anchor_place, old_top, old_offset_y)) = anchor {
        if let Some((new_top, _)) = plan.row_top_and_height(anchor_place.0, anchor_place.1) {
            let delta = new_top - old_top;
            if delta.abs() > 1e-6 {
                let layer = super::views::view_state(table).layer;
                crate::apple::graphics::layers::notify_change(layer, &["bounds"], || {
                    super::views::view_state_mut(table).bounds_origin.y = old_offset_y + delta;
                });
            }
        }
    }

    let mut staying_cells = Vec::new();
    let mut left_over = Vec::new();
    for &(cell, (section, row)) in kept {
        match plan.row_top_and_height(section, row) {
            Some((top, height)) => {
                staying_cells.push((cell, (section, row), Rect::new(0.0, top, cell_width, height)));
            }
            None => left_over.push(cell),
        }
    }
    geometry::set_plan(table, plan);
    set_rows(
        table,
        staying_cells.iter().map(|&(cell, place, _)| (cell, place)).collect(),
    );
    for (cell, (section, row), place) in staying_cells {
        attach_cell_to_container(table, cell);
        set_frame(cell, place);
        let count = sections::rows_in(table, section);
        apply_group_corners(cell, table, row == 0, row + 1 == count);
    }
    for cell in left_over {
        put_aside(table, cell);
    }
    sync_content_size(table);
    controls::stay_within_end(table);
    if is_turn(table, turn) {
        show_rows(table);
    }
}

/// Lays a loaded table out with the cells it has, as after its first or last view changed.
pub(super) fn lay_out_again(table: Id) {
    if !flag(table, "rowsLoaded", false) || flag(table, "needsReload", false) {
        return;
    }
    let kept = rows_of(table);
    lay_out(table, &kept);
}

/// How many sections the table has loaded; `None` when it is about to be loaded.
pub(super) fn known_sections(table: Id) -> Option<usize> {
    let is_known = !flag(table, "needsReload", false) && sections::count(table) > 0;
    is_known.then(|| sections::count(table))
}

/// How many rows a section has as loaded; `None` when the table is about to be loaded.
pub(super) fn known_rows(table: Id, section: usize) -> Option<usize> {
    known_sections(table).map(|_| sections::rows_in(table, section))
}

// ----- Shared helpers -----

fn forget_table(table: Id) {
    extra_rows::forget(table);
    drain_pending(table);
    let mut held: Vec<Id> = Vec::new();
    reuse::forget_table(table, &mut held);
    if let Some(rows) = ROWS.lock().unwrap().as_mut() {
        rows.remove(&table);
    }
    take_invalidated(table);
    if let Some(plan) = geometry::take_plan(table) {
        held.extend(plan.held_views());
    }
    changes::forget_table(table);
    for object in held.into_iter().filter(|&object| object != 0) {
        counted::release(object);
    }
}

fn begin_turn(table: Id) -> u64 {
    let turn = property_get(table, "tableTurn").unwrap_or(0) + 1;
    property_set(table, "tableTurn", turn);
    turn
}

fn is_turn(table: Id, turn: u64) -> bool {
    property_get(table, "tableTurn") == Some(turn)
}

fn path_of(section: usize, row: usize) -> Id {
    counted::autorelease(runtime::send(
        runtime::class_named("NSIndexPath"),
        "indexPathForRow:inSection:",
        &[row, section],
    ))
}

fn parts_of(path: Id) -> (usize, usize) {
    (runtime::send(path, "section", &[]), runtime::send(path, "row", &[]))
}

fn new_view(class: &str, frame: Rect) -> Id {
    let view = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    set_frame(view, frame);
    view
}

fn is_instance(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    object != 0 && class != 0 && {
        let runtime_state = lock();
        runtime_state.is_subclass(runtime_state.class_of(object), class)
    }
}

fn get_id(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

fn flag(object: Id, key: &'static str, default: bool) -> bool {
    property_get(object, key).map_or(default, |value| value != 0)
}

fn set_frame(view: Id, frame: Rect) {
    let selector = runtime::sel("setFrame:");
    if let Some(implementation) = runtime::imp_for(view, selector) {
        let method: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        method(view, selector, frame);
    }
}

fn frame_of(view: Id) -> Rect {
    view_state(view).frame
}

fn ask_f64(receiver: Id, name: &str, first: usize, second: usize) -> Option<f64> {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_to_tell(receiver, selector).filter(|_| receiver != 0)?;
    let method: extern "C" fn(Id, Sel, usize, usize) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(method(receiver, selector, first, second))
}

fn tell(receiver: Id, name: &str, args: &[usize]) -> Option<usize> {
    (receiver != 0 && runtime::responds(receiver, name)).then(|| runtime::send(receiver, name, args))
}

fn rows_of(table: Id) -> Vec<(Id, (usize, usize))> {
    ROWS.lock()
        .unwrap()
        .as_ref()
        .and_then(|table_map| table_map.get(&table).cloned())
        .unwrap_or_default()
}

fn set_rows(table: Id, rows: Vec<(Id, (usize, usize))>) {
    ROWS.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, rows);
}

fn section_count(table: Id) -> usize {
    tell(get_id(table, "dataSource"), "numberOfSectionsInTableView:", &[table])
        .map_or(1, |count| count as isize)
        .max(0) as usize
}

fn row_count(table: Id, section: usize) -> usize {
    tell(
        get_id(table, "dataSource"),
        "tableView:numberOfRowsInSection:",
        &[table, section],
    )
    .map_or(0, |count| count as isize)
    .max(0) as usize
        + extra_rows::count(table, section)
}

fn end_showing(table: Id, leaving: &[(Id, (usize, usize))]) {
    if leaving.is_empty() {
        return;
    }
    for &(cell, _) in leaving {
        counted::autorelease(counted::retain(cell));
        runtime::send(cell, "removeFromSuperview", &[]);
    }
    let name = "tableView:didEndDisplayingCell:forRowAtIndexPath:";
    for &(cell, (section, row)) in leaving {
        let path = path_of(section, row);
        tell(get_id(table, "delegate"), name, &[table, cell, path]);
    }
    for &(cell, _) in leaving {
        put_aside(table, cell);
    }
}

// ----- Objective-C methods -----

extern "C" fn table_reload(this: Id, _: Sel) {
    extra_rows::forget(this);
    clear_scroll_target(this);
    controls::section_index::forget(this);
    controls::clear_selection(this);
    property_set(this, "needsReload", 1);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn table_layout_subviews(this: Id, _: Sel) {
    if (!flag(this, "rowsLoaded", false) || flag(this, "needsReload", false)) && get_id(this, "dataSource") != 0 {
        load_rows(this);
    } else {
        show_rows(this);
    }
    controls::section_index::lay_out(this);
}

extern "C" fn table_set_data_source(this: Id, _: Sel, source: Id) {
    property_set(this, "dataSource", source as u64);
    property_set(this, "rowsLoaded", 0);
}

extern "C" fn table_cell_for_path(this: Id, _: Sel, path: Id) -> Id {
    if path == 0 {
        return 0;
    }
    ensure_rows(this);
    let wanted = parts_of(path);
    rows_of(this)
        .into_iter()
        .find(|&(_, place)| place == wanted)
        .map_or(0, |(cell, _)| cell)
}

extern "C" fn table_path_for_cell(this: Id, _: Sel, cell: Id) -> Id {
    ensure_rows(this);
    rows_of(this)
        .into_iter()
        .find(|&(candidate_cell, _)| candidate_cell == cell)
        .map_or(0, |(_, (section, row))| path_of(section, row))
}

extern "C" fn table_visible_cells(this: Id, _: Sel) -> Id {
    ensure_rows(this);
    let cells: Vec<Id> = rows_of(this).into_iter().map(|(cell, _)| cell).collect();
    collections::array_autoreleased(&cells)
}

extern "C" fn table_visible_paths(this: Id, _: Sel) -> Id {
    ensure_rows(this);
    let paths: Vec<Id> = rows_of(this)
        .into_iter()
        .map(|(_, (section, row))| path_of(section, row))
        .collect();
    collections::array_autoreleased(&paths)
}
