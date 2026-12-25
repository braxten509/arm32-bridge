//! `UITableView`: which rows and headings a table has, where they lie, and the cells of those on show.
//!
//! Used by `apple::register`, `storyboard` (`register_nib`), and `graphics::pictures` (`cell_fill`,
//! `ensure_rows`). Uses sibling `controls` and `views`, along with `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{counted, object, properties}`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! `cells` lays out and touches a cell, `headings` is the view of a section's title, `sections` places and
//! shows headings, `changes` adds, moves and deletes rows and scrolls to them, and `editing` lets the player
//! delete rows, and `choosing` has rows chosen.
//!
//! Main parts, in order: the global row, nib and reuse tables, public API (`register_nib`, `cell_from_nib`,
//! `load_rows`, `ensure_rows`, `register`), helpers, making cells, and the visible rows.

mod cells;
mod changes;
mod choosing;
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

/// Lets go of all that is kept for a table that is no more.
fn forget_table(table: Id) {
    let mut held: Vec<Id> = Vec::new();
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
    if let Some(rows) = ROWS.lock().unwrap().as_mut() {
        rows.remove(&table);
    }
    if let Some(places) = PLACES.lock().unwrap().as_mut() {
        held.extend(
            places
                .remove(&table)
                .unwrap_or_default()
                .into_iter()
                .map(|place| place.0),
        );
    }
    held.append(&mut sections::forget_table(table));
    changes::forget_table(table);
    for object in held.into_iter().filter(|&object| object != 0) {
        counted::release(object);
    }
}

/// Starts a new turn of work on a table. Work of an earlier turn stops when it finds that its turn is over,
/// as when a game loads the table again from within one of the table's questions.
fn begin_turn(table: Id) -> u64 {
    let turn = property_get(table, "tableTurn").unwrap_or(0) + 1;
    property_set(table, "tableTurn", turn);
    turn
}

fn is_turn(table: Id, turn: u64) -> bool {
    property_get(table, "tableTurn") == Some(turn)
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
    let turn = begin_turn(table);
    // Until the new places are known, the cells that stay are the table's rows.
    let staying = kept.iter().map(|&(cell, (section, row))| (cell, path_of(section, row)));
    set_rows(table, staying.collect());
    sections::forget(table);
    if !is_turn(table, turn) {
        return;
    }
    let before = PLACES.lock().unwrap().get_or_insert_with(HashMap::new).remove(&table);
    for (path, _, _) in before.unwrap_or_default() {
        counted::autorelease(path);
    }
    property_set(table, "needsReload", 0);
    if get_id(table, "dataSource") == 0 {
        set_rows(table, Vec::new());
        for &(cell, _) in kept {
            put_aside(table, cell);
        }
        return;
    }
    property_set(table, "rowsLoaded", 1);
    let width = frame_of(table).size.width;
    let mut y = place_end(table, "tableHeaderView", 0.0, width);
    let mut places = Vec::new();
    let mut stacked = Vec::new();
    for section in 0..section_count(table) {
        if !is_turn(table, turn) {
            break;
        }
        let header = sections::Band::measured(table, section, Edge::Header, y);
        y += header.height;
        let first = places.len();
        for row in 0..row_count(table, section) {
            let path = path_of(section, row);
            counted::retain(path);
            let height = row_height(table, path);
            places.push((path, y, height));
            y += height;
            if !is_turn(table, turn) {
                break;
            }
        }
        let footer = sections::Band::measured(table, section, Edge::Footer, y);
        y += footer.height;
        stacked.push(Section {
            header,
            footer,
            rows: first..places.len(),
        });
    }
    if !is_turn(table, turn) {
        // The game had the table laid out meanwhile, so this is out of date.
        for path in places
            .into_iter()
            .map(|place| place.0)
            .chain(sections::held_by(&stacked))
        {
            counted::autorelease(path);
        }
        return;
    }
    let mut staying = Vec::new();
    let mut left_over = Vec::new();
    for &(cell, (section, row)) in kept {
        let rows = stacked
            .get(section)
            .and_then(|section| places.get(section.rows.clone()));
        match rows.and_then(|rows| rows.get(row)) {
            Some(&(path, top, height)) => staying.push((cell, path, Rect::new(0.0, top, width, height))),
            None => left_over.push(cell),
        }
    }
    sections::keep(table, stacked);
    PLACES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, places);
    set_rows(table, staying.iter().map(|&(cell, path, _)| (cell, path)).collect());
    for (cell, _, place) in staying {
        set_frame(cell, place);
    }
    for cell in left_over {
        put_aside(table, cell);
    }
    property_set(table, "rowsEnd", y.to_bits());
    y = place_end(table, "tableFooterView", y, width);
    property_set(table, "contentSize.w", width.to_bits());
    property_set(table, "contentSize.h", y.to_bits());
    controls::stay_within_end(table);
    if is_turn(table, turn) {
        show_rows(table);
    }
}

/// Puts the view a table keeps under `key` at `top`, as wide as the table, and says where it ends.
fn place_end(table: Id, key: &'static str, top: f64, width: f64) -> f64 {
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

/// Makes the first and last view as wide as a table that changed its width.
fn follow_width(table: Id) {
    let width = frame_of(table).size.width;
    if !flag(table, "rowsLoaded", false) || property_get(table, "contentSize.w") == Some(width.to_bits()) {
        return;
    }
    property_set(table, "contentSize.w", width.to_bits());
    place_end(table, "tableHeaderView", 0.0, width);
    let end = property_get(table, "rowsEnd").map_or(0.0, f64::from_bits);
    place_end(table, "tableFooterView", end, width);
}

/// Lays a loaded table out with the cells it has, as after its first or last view changed.
pub(super) fn lay_out_again(table: Id) {
    if !flag(table, "rowsLoaded", false) || flag(table, "needsReload", false) {
        return;
    }
    let rows = rows_of(table).into_iter();
    let kept: Vec<_> = rows.map(|(cell, path)| (cell, parts_of(path))).collect();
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
            (
                "selectRowAtIndexPath:animated:scrollPosition:",
                choosing::table_select as usize,
            ),
            ("deselectRowAtIndexPath:animated:", choosing::table_deselect as usize),
        ],
    );
    cells::register();
    headings::register();
    sections::register();
    changes::register();
    editing::register();
    runtime::on_object_finished(forget_table);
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

/// The path, top and height of the rows between two heights, without going through all the others.
fn places_between(table: Id, top: f64, bottom: f64) -> Vec<(Id, f64, f64)> {
    let places = PLACES.lock().unwrap();
    let Some(places) = places.as_ref().and_then(|table_map| table_map.get(&table)) else {
        return Vec::new();
    };
    let first = places.partition_point(|&(_, y, height)| y + height <= top);
    let end = places.partition_point(|&(_, y, _)| y < bottom);
    places.get(first..end).unwrap_or_default().to_vec()
}

/// The place of the row that is number `at` in the whole table.
fn place_at(table: Id, at: usize) -> Option<(Id, f64, f64)> {
    let places = PLACES.lock().unwrap();
    places.as_ref()?.get(&table)?.get(at).copied()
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
    // `UITableViewAutomaticDimension` is negative and stands for the usual height.
    let told = |height: &f64| height.is_finite() && *height >= 0.0;
    let delegate = get_id(table, "delegate");
    ask_f64(delegate, "tableView:heightForRowAtIndexPath:", table, path)
        .filter(told)
        .or_else(|| property_get(table, "rowHeight").map(f64::from_bits).filter(told))
        .unwrap_or(DEFAULT_ROW_HEIGHT)
}

/// Takes cells off the table, then tells the game that they are gone.
fn end_showing(table: Id, leaving: &[(Id, Id)]) {
    for &(cell, path) in leaving {
        counted::autorelease(counted::retain(cell));
        counted::autorelease(counted::retain(path));
        put_aside(table, cell);
    }
    let name = "tableView:didEndDisplayingCell:forRowAtIndexPath:";
    for &(cell, path) in leaving {
        tell(get_id(table, "delegate"), name, &[table, cell, path]);
    }
}

/// Populates cells for rows intersecting the table's bounds and recycles rows that left view.
fn show_rows(table: Id) {
    let turn = begin_turn(table);
    follow_width(table);
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    let width = state.frame.size.width;
    let visible = places_between(table, top, bottom);
    // Recycle off-screen cells first so newly visible rows can dequeue them.
    let is_visible = |row: &(Id, Id)| visible.iter().any(|place| place.0 == row.1);
    let (kept, leaving): (Vec<_>, Vec<_>) = rows_of(table).into_iter().partition(is_visible);
    if !leaving.is_empty() {
        set_rows(table, kept.clone());
        end_showing(table, &leaving);
    }
    let mut has_new = false;
    for &(path, y, height) in &visible {
        if !is_turn(table, turn) {
            return;
        }
        let place = Rect::new(0.0, y, width, height);
        if let Some(&(cell, _)) = kept.iter().find(|row| row.1 == path) {
            if frame_of(cell) != place {
                set_frame(cell, place);
            }
            continue;
        }
        has_new |= show_new_row(table, path, place, turn);
    }
    if is_turn(table, turn) {
        show_background(table);
        sections::show(table, has_new, turn);
    }
}

/// Asks the game for the cell of a row and puts it on the table; says whether there is one.
fn show_new_row(table: Id, path: Id, place: Rect, turn: u64) -> bool {
    let source = get_id(table, "dataSource");
    if source == 0 {
        return false;
    }
    let cell = runtime::send(source, "tableView:cellForRowAtIndexPath:", &[table, path]);
    if cell == 0 || !is_turn(table, turn) {
        return false;
    }
    set_frame(cell, place);
    editing::show_state(table, cell, path);
    layout_cell(cell, table);
    let selection = controls::selected(table);
    set_cell_selected(cell, selection.iter().any(|&chosen| controls::same_path(chosen, path)));
    runtime::send(table, "addSubview:", &[cell]);
    let mut rows = rows_of(table);
    let order = |row: &(Id, Id)| parts_of(row.1);
    let at = rows.partition_point(|row| order(row) < parts_of(path));
    rows.insert(at, (cell, path));
    set_rows(table, rows);
    let name = "tableView:willDisplayCell:forRowAtIndexPath:";
    tell(get_id(table, "delegate"), name, &[table, cell, path]);
    true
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
    collections::array_autoreleased(&cells)
}

extern "C" fn table_visible_paths(this: Id, _: Sel) -> Id {
    ensure_rows(this);
    let paths: Vec<Id> = rows_of(this).into_iter().map(|(_, path)| path).collect();
    collections::array_autoreleased(&paths)
}
