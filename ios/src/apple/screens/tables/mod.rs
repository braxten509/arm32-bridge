//! `UITableView`: which rows and headings a table has, where they lie, and the cells of those on show.
//!
//! Used by `apple::register`, `storyboard` (`register_nib`), and `graphics::pictures` (`cell_fill`,
//! `ensure_rows`). Uses sibling `controls` and `views`, along with `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{counted, object, properties}`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! `cells` lays out and touches a cell, `headings` is the view of a section's title, `sections` places and
//! shows headings, `changes` adds, moves and deletes rows and scrolls to them, and `editing` lets the player
//! delete rows.
//!
//! Main parts, in order: the global row, nib and reuse tables, public API (`register_nib`, `cell_from_nib`,
//! `load_rows`, `ensure_rows`, `register`), helpers, making cells, and the visible rows and selection.

mod cells;
mod changes;
mod editing;
mod headings;
mod sections;

use std::collections::HashMap;
use std::sync::Mutex;

pub use cells::cell_fill;
use cells::{layout_cell, set_cell_selected};
use sections::{Edge, Section};

use super::controls;
use super::views::view_state;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::Registry;

const DEFAULT_ROW_HEIGHT: f64 = 44.0;
const CELL_CLASS_INSTANCE_SIZE: usize = 8;

/// `(table, reuse identifier) -> (nib, external objects)`.
static NIBS: Mutex<Option<HashMap<(Id, String), (Id, Id)>>> = Mutex::new(None);
/// Off-screen cells waiting to be dequeued again, keyed by `(table, reuse identifier)`.
static REUSE: Mutex<Option<HashMap<(Id, String), Vec<Id>>>> = Mutex::new(None);
/// Cells currently displayed in each table, paired with their index paths top to bottom.
static ROWS: Mutex<Option<HashMap<Id, Vec<(Id, Id)>>>> = Mutex::new(None);
/// Each table's row geometry `(index_path, top, height)` in content points, top to bottom.
static PLACES: Mutex<Option<HashMap<Id, Vec<(Id, f64, f64)>>>> = Mutex::new(None);

/// Registers a prototype or external cell nib for `identifier` on `table`.
pub fn register_nib(table: Id, identifier: &str, nib: Id, externals: Id) {
    counted::retain(nib);
    NIBS.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert((table, identifier.to_string()), (nib, externals));
}

/// Instantiates a fresh `UITableViewCell` from the nib registered for `identifier`, or returns `0`.
pub fn cell_from_nib(table: Id, identifier: &str) -> Id {
    from_nib(table, identifier, "UITableViewCell")
}

/// The first view of `class` in the nib registered for `identifier`, or `0`.
fn from_nib(table: Id, identifier: &str, class: &str) -> Id {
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

/// Lays the table out anew and makes the cells and headings on show again.
///
/// Cells that were previously shown are placed on the reuse queue first.
pub fn load_rows(table: Id) {
    for (cell, _) in rows_of(table) {
        put_aside(table, cell);
    }
    lay_out(table, &[]);
}

/// Recomputes every height, stacks header, sections and footer, and populates what is on show.
///
/// `kept` are cells that stay, each with the section and row it shows from now on.
fn lay_out(table: Id, kept: &[(Id, (usize, usize))]) {
    sections::forget(table);
    ROWS.lock().unwrap().get_or_insert_with(HashMap::new).remove(&table);
    let before = PLACES.lock().unwrap().get_or_insert_with(HashMap::new).remove(&table);
    property_set(table, "needsReload", 0);
    if get_id(table, "dataSource") == 0 {
        return;
    }
    property_set(table, "rowsLoaded", 1);
    let width = frame_of(table).size.width;
    let mut y = 0.0;
    let header = get_id(table, "tableHeaderView");
    if header != 0 {
        let height = frame_of(header).size.height;
        set_frame(header, Rect::new(0.0, 0.0, width, height));
        runtime::send(table, "addSubview:", &[header]);
        y += height;
    }
    let mut places = Vec::new();
    let mut stacked = Vec::new();
    for section in 0..section_count(table) {
        let header = sections::Band::measured(table, section, Edge::Header, y);
        y += header.height;
        let first = places.len();
        for row in 0..row_count(table, section) {
            let path = path_of(section, row);
            counted::retain(path);
            let height = row_height(table, path);
            places.push((path, y, height));
            y += height;
        }
        let footer = sections::Band::measured(table, section, Edge::Footer, y);
        y += footer.height;
        stacked.push(Section {
            header,
            footer,
            rows: first..places.len(),
        });
    }
    let staying = kept
        .iter()
        .filter_map(|&(cell, (section, row))| {
            let rows = stacked.get(section)?.rows.clone();
            let &(path, top, height) = places[rows].get(row)?;
            set_frame(cell, Rect::new(0.0, top, width, height));
            Some((cell, path))
        })
        .collect();
    sections::keep(table, stacked);
    PLACES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, places);
    set_rows(table, staying);
    for (path, _, _) in before.unwrap_or_default() {
        counted::autorelease(path);
    }
    let footer = get_id(table, "tableFooterView");
    if footer != 0 {
        let height = frame_of(footer).size.height;
        set_frame(footer, Rect::new(0.0, y, width, height));
        runtime::send(table, "addSubview:", &[footer]);
        y += height;
    }
    property_set(table, "contentSize.w", width.to_bits());
    property_set(table, "contentSize.h", y.to_bits());
    controls::stay_within_end(table);
    show_rows(table);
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
    // UIKit internal classes for cell labels and content views referenced by nibs.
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
            ("selectRowAtIndexPath:animated:scrollPosition:", table_select as usize),
            ("deselectRowAtIndexPath:animated:", table_deselect as usize),
        ],
    );
    cells::register();
    headings::register();
    sections::register();
    changes::register();
    editing::register();
}

fn path_of(section: usize, row: usize) -> Id {
    runtime::send(
        runtime::class_named("NSIndexPath"),
        "indexPathForRow:inSection:",
        &[row, section],
    )
}

/// The section and row a path tells.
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

/// Calls a two-argument delegate method returning `CGFloat` when `receiver` implements `name`.
fn ask_f64(receiver: Id, name: &str, first: usize, second: usize) -> Option<f64> {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(receiver, selector).filter(|_| receiver != 0)?;
    let method: extern "C" fn(Id, Sel, usize, usize) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(method(receiver, selector, first, second))
}

fn tell(receiver: Id, name: &str, args: &[usize]) -> Option<usize> {
    (receiver != 0 && runtime::responds(receiver, name)).then(|| runtime::send(receiver, name, args))
}

// ----- prototype cells and reuse queue -----

extern "C" fn table_register_nib(this: Id, _: Sel, nib: Id, identifier: Id) {
    if identifier != 0 {
        register_nib(this, &string::get(identifier), nib, 0);
    }
}

/// Removes a cell from the table and queues it for reuse under its reuse identifier.
fn put_aside(table: Id, cell: Id) {
    put_aside_as(table, cell, "");
}

/// Like `put_aside`, for a view whose identifier has `kind` before it in the queue.
fn put_aside_as(table: Id, view: Id, kind: &str) {
    let identifier = get_id(view, "reuseIdentifier");
    // The reuse queue retains the view before its superview lets go.
    if identifier != 0 {
        counted::retain(view);
    }
    runtime::send(view, "removeFromSuperview", &[]);
    if identifier == 0 {
        return;
    }
    REUSE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry((table, format!("{kind}{}", string::get(identifier))))
        .or_default()
        .push(view);
}

/// A view waiting under `name`, made ready to be used again; 0 for none.
fn take_waiting(table: Id, name: &str) -> Id {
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
    if runtime::responds(view, "prepareForReuse") {
        runtime::send(view, "prepareForReuse", &[]);
    }
    view
}

/// Returns a recycled cell (after `-prepareForReuse`), a nib/class cell, or `0` when unregistered.
fn make_cell(table: Id, identifier: Id) -> Id {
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
            Some(class) => runtime::send(
                runtime::send(class, "alloc", &[]),
                "initWithStyle:reuseIdentifier:",
                &[0, identifier],
            ),
            None => 0,
        },
        cell => cell,
    }
}

extern "C" fn table_dequeue(this: Id, _: Sel, identifier: Id) -> Id {
    make_cell(this, identifier)
}

extern "C" fn table_dequeue_for_path(this: Id, _: Sel, identifier: Id, _path: Id) -> Id {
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

// ----- visible rows and selection -----

fn rows_of(table: Id) -> Vec<(Id, Id)> {
    ROWS.lock()
        .unwrap()
        .as_ref()
        .and_then(|table_map| table_map.get(&table).cloned())
        .unwrap_or_default()
}

fn set_rows(table: Id, rows: Vec<(Id, Id)>) {
    ROWS.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, rows);
}

/// Every row's path, top and height.
fn places_of(table: Id) -> Vec<(Id, f64, f64)> {
    PLACES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table_map| table_map.get(&table).cloned())
        .unwrap_or_default()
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
}

fn row_height(table: Id, path: Id) -> f64 {
    let delegate = get_id(table, "delegate");
    ask_f64(delegate, "tableView:heightForRowAtIndexPath:", table, path)
        .unwrap_or_else(|| property_get(table, "rowHeight").map_or(DEFAULT_ROW_HEIGHT, f64::from_bits))
}

/// Populates cells for rows intersecting the table's bounds and recycles rows that left view.
fn show_rows(table: Id) {
    let source = get_id(table, "dataSource");
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    let width = state.frame.size.width;
    let delegate = get_id(table, "delegate");
    let visible: Vec<(Id, f64, f64)> = places_of(table)
        .into_iter()
        .filter(|&(_, y, height)| y + height > top && y < bottom)
        .collect();
    // Recycle off-screen cells first so newly visible rows can dequeue them.
    let mut kept = Vec::new();
    for (cell, path) in rows_of(table) {
        if visible.iter().any(|&(candidate_path, _, _)| candidate_path == path) {
            kept.push((cell, path));
        } else {
            put_aside(table, cell);
            tell(
                delegate,
                "tableView:didEndDisplayingCell:forRowAtIndexPath:",
                &[table, cell, path],
            );
        }
    }
    let selection = controls::selected(table);
    let mut shown = Vec::new();
    for &(path, y, height) in &visible {
        if let Some(&(cell, _)) = kept.iter().find(|&&(_, candidate_path)| candidate_path == path) {
            let place = Rect::new(0.0, y, width, height);
            if frame_of(cell) != place {
                set_frame(cell, place);
            }
            shown.push((cell, path));
            continue;
        }
        if source == 0 {
            continue;
        }
        let cell = runtime::send(source, "tableView:cellForRowAtIndexPath:", &[table, path]);
        if cell == 0 {
            continue;
        }
        set_frame(cell, Rect::new(0.0, y, width, height));
        editing::show_state(table, cell, path);
        layout_cell(cell, table);
        set_cell_selected(
            cell,
            selection
                .iter()
                .any(|&selected_path| controls::same_path(selected_path, path)),
        );
        tell(
            delegate,
            "tableView:willDisplayCell:forRowAtIndexPath:",
            &[table, cell, path],
        );
        runtime::send(table, "addSubview:", &[cell]);
        shown.push((cell, path));
    }
    let has_new = shown.len() > kept.len();
    set_rows(table, shown);
    show_background(table);
    sections::show(table, has_new);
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

/// Marks the table for reload at the next layout pass or cell query (`-reloadData`).
extern "C" fn table_reload(this: Id, _: Sel) {
    controls::clear_selection(this);
    property_set(this, "needsReload", 1);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Lays out table rows: rebuilds when dirty, or updates visible cells during scrolling.
extern "C" fn table_layout_subviews(this: Id, _: Sel) {
    if (!flag(this, "rowsLoaded", false) || flag(this, "needsReload", false)) && get_id(this, "dataSource") != 0 {
        load_rows(this);
    } else {
        show_rows(this);
    }
}

extern "C" fn table_set_data_source(this: Id, _: Sel, source: Id) {
    property_set(this, "dataSource", source as u64);
    property_set(this, "rowsLoaded", 0);
}

extern "C" fn table_cell_for_path(this: Id, _: Sel, path: Id) -> Id {
    ensure_rows(this);
    rows_of(this)
        .into_iter()
        .find(|&(_, candidate_path)| controls::same_path(candidate_path, path))
        .map_or(0, |(cell, _)| cell)
}

extern "C" fn table_path_for_cell(this: Id, _: Sel, cell: Id) -> Id {
    ensure_rows(this);
    rows_of(this)
        .into_iter()
        .find(|&(candidate_cell, _)| candidate_cell == cell)
        .map_or(0, |(_, path)| path)
}

extern "C" fn table_visible_cells(this: Id, _: Sel) -> Id {
    ensure_rows(this);
    let cells: Vec<Id> = rows_of(this).into_iter().map(|(cell, _)| cell).collect();
    collections::array_from(&cells)
}

extern "C" fn table_visible_paths(this: Id, _: Sel) -> Id {
    ensure_rows(this);
    let paths: Vec<Id> = rows_of(this).into_iter().map(|(_, path)| path).collect();
    collections::array_from(&paths)
}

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

extern "C" fn table_select(this: Id, _: Sel, path: Id, animated: u8, position: isize) {
    controls::select_path(this, path);
    show_selection(this);
    if path != 0 && position != changes::NO_POSITION {
        changes::scroll_to(this, path, position, animated != 0);
    }
}

extern "C" fn table_deselect(this: Id, _: Sel, path: Id, _animated: u8) {
    controls::deselect_path(this, path);
    show_selection(this);
}

/// Handles a row tap through `willSelect`, deselection callbacks, selection update, and `didSelect`.
fn tap_row(table: Id, path: Id) {
    let is_editing = flag(table, "editing", false);
    if !flag(table, "allowsSelection", true) || is_editing && !flag(table, "allowsSelectionDuringEditing", false) {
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
    if !flag(table, "allowsMultipleSelection", false) {
        for old in controls::selected(table)
            .into_iter()
            .filter(|&old| !controls::same_path(old, path))
        {
            let old = match tell(delegate, "tableView:willDeselectRowAtIndexPath:", &[table, old]) {
                Some(chosen) => chosen as Id,
                None => old,
            };
            if old != 0 {
                controls::deselect_path(table, old);
                show_selection(table);
                tell(delegate, "tableView:didDeselectRowAtIndexPath:", &[table, old]);
            }
        }
    }
    controls::select_path(table, path);
    show_selection(table);
    tell(delegate, "tableView:didSelectRowAtIndexPath:", &[table, path]);
}
