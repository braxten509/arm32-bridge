//! `UITableView` row layout, cell reuse, prototype nib instantiation, and tap-to-select handling.
//!
//! Used by `apple::register`, `storyboard` (`register_nib`), and `graphics::pictures`
//! (`cell_fill`). Uses sibling `controls`, `touch`, and `views`, along with `core_data::{collections,
//! string}`, `graphics::geometry`, `shared::{counted, object, properties}`, `apple_objects::runtime`,
//! and `loader::symbols`.
//!
//! Main parts, in order: constants and global row/nib/reuse tables, public API (`register_nib`,
//! `cell_from_nib`, `load_rows`, `ensure_rows`, `layout_cell`, `cell_fill`, `register`), private
//! table helpers and Objective-C methods, and private cell layout, selection, and touch handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::controls::{self, text_size};
use super::touch;
use super::views::{image_points, view_state};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::Registry;

const DEFAULT_ROW_HEIGHT: f64 = 44.0;
/// UIKit horizontal margin on the left and right of a cell's labels.
const CELL_MARGIN: f64 = 10.0;
/// Maximum finger travel on a row before the touch stops counting as a tap.
const TAP_SLOP: f64 = 10.0;
const CELL_CLASS_INSTANCE_SIZE: usize = 8;

const CELL_STYLE_VALUE1: u64 = 1;
const CELL_STYLE_VALUE2: u64 = 2;
const CELL_STYLE_SUBTITLE: u64 = 3;

const SELECTION_STYLE_NONE: u64 = 0;
const SELECTION_STYLE_BLUE: u64 = 1;
const SELECTION_STYLE_GREY: u64 = 2;

/// iOS 6 blue for a selected row and grey for the grey selection style.
const SELECTED_BLUE: [f64; 4] = [0.02, 0.45, 0.93, 1.0];
const SELECTED_GREY: [f64; 4] = [0.85, 0.85, 0.85, 1.0];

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
        .find(|&object| is_instance(object, "UITableViewCell"))
        .unwrap_or(0)
}

/// Recomputes every row's height, stacks header/rows/footer, and populates visible cells.
///
/// Cells that were previously shown are placed on the reuse queue first; content height is updated
/// to match the stacked header, rows, and footer before `show_rows` populates visible rows.
pub fn load_rows(table: Id) {
    let source = get_id(table, "dataSource");
    for (cell, _) in rows_of(table) {
        put_aside(table, cell);
    }
    ROWS.lock().unwrap().get_or_insert_with(HashMap::new).remove(&table);
    PLACES.lock().unwrap().get_or_insert_with(HashMap::new).remove(&table);
    property_set(table, "needsReload", 0);
    if source == 0 {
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
    for section in 0..section_count(table) {
        for row in 0..row_count(table, section) {
            let path = runtime::send(
                runtime::class_named("NSIndexPath"),
                "indexPathForRow:inSection:",
                &[row, section],
            );
            counted::retain(path);
            let height = row_height(table, path);
            places.push((path, y, height));
            y += height;
        }
    }
    PLACES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, places);
    let footer = get_id(table, "tableFooterView");
    if footer != 0 {
        let height = frame_of(footer).size.height;
        set_frame(footer, Rect::new(0.0, y, width, height));
        runtime::send(table, "addSubview:", &[footer]);
        y += height;
    }
    property_set(table, "contentSize.w", width.to_bits());
    property_set(table, "contentSize.h", y.to_bits());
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

/// Lays out a cell's content view, image view, and text labels according to its `UITableViewCellStyle`.
pub fn layout_cell(cell: Id) {
    let size = frame_of(cell).size;
    let content = runtime::send(cell, "contentView", &[]);
    if content != 0 {
        set_frame(content, Rect::new(0.0, 0.0, size.width, size.height));
    }
    let mut left = CELL_MARGIN;
    let right = size.width - CELL_MARGIN;
    let image_view = get_id(cell, "imageView");
    if image_view != 0 && get_id(image_view, "image") != 0 {
        let picture = image_points(get_id(image_view, "image"));
        let (width, height) = (picture.width.min(size.height), picture.height.min(size.height));
        set_frame(
            image_view,
            Rect::new(left, ((size.height - height) / 2.0).round(), width, height),
        );
        left += width + CELL_MARGIN;
    }
    let text = get_id(cell, "textLabel");
    let detail = get_id(cell, "detailTextLabel");
    let room = (right - left).max(0.0);
    match property_get(cell, "cellStyle").unwrap_or(0) {
        CELL_STYLE_VALUE1 | CELL_STYLE_VALUE2 if text != 0 && detail != 0 => {
            let detail_width = text_width(detail).min(room);
            set_frame(detail, Rect::new(right - detail_width, 0.0, detail_width, size.height));
            set_frame(
                text,
                Rect::new(left, 0.0, (room - detail_width - CELL_MARGIN).max(0.0), size.height),
            );
        }
        CELL_STYLE_SUBTITLE if text != 0 && detail != 0 => {
            let (text_height, detail_height) = (line_height(text), line_height(detail));
            let top = ((size.height - text_height - detail_height) / 2.0).max(0.0).round();
            set_frame(text, Rect::new(left, top, room, text_height));
            set_frame(detail, Rect::new(left, top + text_height, room, detail_height));
        }
        _ if text != 0 => set_frame(text, Rect::new(left, 0.0, room, size.height)),
        _ => {}
    }
}

/// Returns the fill colour for a selected or highlighted cell without a `selectedBackgroundView`.
pub fn cell_fill(cell: Id) -> Option<[f64; 4]> {
    let shown = flag(cell, "selected", false) || flag(cell, "highlighted", false);
    if !shown || get_id(cell, "selectedBackgroundView") != 0 {
        return None;
    }
    match property_get(cell, "selectionStyle").unwrap_or(SELECTION_STYLE_BLUE) {
        SELECTION_STYLE_NONE => None,
        SELECTION_STYLE_GREY => Some(SELECTED_GREY),
        _ => Some(SELECTED_BLUE),
    }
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
    methods(
        runtime::class_named("UITableViewCell"),
        &[
            ("initWithFrame:", cell_init_with_frame as usize),
            ("layoutSubviews", cell_layout_subviews as usize),
            ("setSelected:", cell_set_selected as usize),
            ("setSelected:animated:", cell_set_selected_animated as usize),
            ("setHighlighted:", cell_set_highlighted as usize),
            ("setHighlighted:animated:", cell_set_highlighted_animated as usize),
            ("touchesBegan:withEvent:", cell_touches_began as usize),
            ("touchesMoved:withEvent:", cell_touches_moved as usize),
            ("touchesEnded:withEvent:", cell_touches_ended as usize),
            ("touchesCancelled:withEvent:", cell_touches_cancelled as usize),
        ],
    );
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
    let identifier = get_id(cell, "reuseIdentifier");
    // The reuse queue retains the cell before its superview lets go.
    if identifier != 0 {
        counted::retain(cell);
    }
    runtime::send(cell, "removeFromSuperview", &[]);
    if identifier == 0 {
        return;
    }
    REUSE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry((table, string::get(identifier)))
        .or_default()
        .push(cell);
}

/// Returns a recycled cell (after `-prepareForReuse`), a nib/class cell, or `0` when unregistered.
fn make_cell(table: Id, identifier: Id) -> Id {
    let name = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    let waiting = REUSE
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|table_map| table_map.get_mut(&(table, name.clone())))
        .and_then(|list| list.pop());
    if let Some(cell) = waiting {
        // Out of the queue, handed back autoreleased (+0), as UIKit does.
        counted::autorelease(cell);
        if runtime::responds(cell, "prepareForReuse") {
            runtime::send(cell, "prepareForReuse", &[]);
        }
        return cell;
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
    let places = PLACES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table_map| table_map.get(&table).cloned())
        .unwrap_or_default();
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    let width = state.frame.size.width;
    let delegate = get_id(table, "delegate");
    let visible: Vec<(Id, f64, f64)> = places
        .iter()
        .copied()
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
        layout_cell(cell);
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
    ROWS.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(table, shown);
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

extern "C" fn table_select(this: Id, _: Sel, path: Id, _animated: u8, _position: isize) {
    controls::select_path(this, path);
    show_selection(this);
}

extern "C" fn table_deselect(this: Id, _: Sel, path: Id, _animated: u8) {
    controls::deselect_path(this, path);
    show_selection(this);
}

/// Handles a row tap through `willSelect`, deselection callbacks, selection update, and `didSelect`.
fn tap_row(table: Id, path: Id) {
    if !flag(table, "allowsSelection", true) {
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

// ----- cells -----

fn line_height(label: Id) -> f64 {
    let (_, size) = controls::font_name_and_size(runtime::send(label, "font", &[]));
    text_size("X", size, f64::INFINITY, 1).height
}

fn text_width(label: Id) -> f64 {
    let text = get_id(label, "text");
    let (_, size) = controls::font_name_and_size(runtime::send(label, "font", &[]));
    if text == 0 {
        0.0
    } else {
        text_size(&string::get(text), size, f64::INFINITY, 1).width
    }
}

extern "C" fn cell_layout_subviews(this: Id, _: Sel) {
    layout_cell(this);
}

/// Updates label highlight flags and inserts or removes `selectedBackgroundView`.
fn show_cell_state(cell: Id) {
    let on = flag(cell, "selected", false) || flag(cell, "highlighted", false);
    let lit = on && property_get(cell, "selectionStyle").unwrap_or(SELECTION_STYLE_BLUE) != SELECTION_STYLE_NONE;
    for key in ["textLabel", "detailTextLabel"] {
        let label = get_id(cell, key);
        if label != 0 {
            property_set(label, "highlighted", lit as u64);
        }
    }
    let background = get_id(cell, "selectedBackgroundView");
    if background != 0 {
        if lit {
            let size = frame_of(cell).size;
            set_frame(background, Rect::new(0.0, 0.0, size.width, size.height));
            runtime::send(cell, "insertSubview:atIndex:", &[background, 0]);
        } else if view_state(background).superview == cell {
            runtime::send(background, "removeFromSuperview", &[]);
        }
    }
}

fn set_cell_selected(cell: Id, selected: bool) {
    // Send through Objective-C so custom cell subclasses can react.
    runtime::send(cell, "setSelected:animated:", &[selected as usize, 0]);
}

extern "C" fn cell_set_selected(this: Id, _: Sel, selected: u8) {
    property_set(this, "selected", (selected != 0) as u64);
    show_cell_state(this);
}

extern "C" fn cell_set_selected_animated(this: Id, _: Sel, selected: u8, _animated: u8) {
    runtime::send(this, "setSelected:", &[selected as usize]);
}

extern "C" fn cell_set_highlighted(this: Id, _: Sel, highlighted: u8) {
    property_set(this, "highlighted", (highlighted != 0) as u64);
    show_cell_state(this);
}

extern "C" fn cell_set_highlighted_animated(this: Id, _: Sel, highlighted: u8, _animated: u8) {
    runtime::send(this, "setHighlighted:", &[highlighted as usize]);
}

/// Finds the enclosing `UITableView` and the cell's current index path.
fn table_and_path(cell: Id) -> Option<(Id, Id)> {
    let mut table = view_state(cell).superview;
    while table != 0 && !is_instance(table, "UITableView") {
        table = view_state(table).superview;
    }
    let path = rows_of(table)
        .into_iter()
        .find(|&(candidate_cell, _)| candidate_cell == cell)?
        .1;
    Some((table, path))
}

fn finger_location(touches: Id) -> Point {
    let active_touch = runtime::send(touches, "anyObject", &[]);
    touch::location_in(active_touch, 0)
}

extern "C" fn cell_touches_began(this: Id, _: Sel, touches: Id, _event: Id) {
    let location = finger_location(touches);
    property_set(this, "tapStart.x", location.x.to_bits());
    property_set(this, "tapStart.y", location.y.to_bits());
    property_set(this, "tapping", 1);
    let allowed = table_and_path(this).is_some_and(|(table, _)| flag(table, "allowsSelection", true));
    if allowed {
        runtime::send(this, "setHighlighted:animated:", &[1, 0]);
    }
}

extern "C" fn cell_touches_moved(this: Id, _: Sel, touches: Id, _event: Id) {
    let location = finger_location(touches);
    let start = Point {
        x: property_get(this, "tapStart.x").map_or(location.x, f64::from_bits),
        y: property_get(this, "tapStart.y").map_or(location.y, f64::from_bits),
    };
    if flag(this, "tapping", false)
        && ((location.x - start.x).abs() > TAP_SLOP || (location.y - start.y).abs() > TAP_SLOP)
    {
        property_set(this, "tapping", 0);
        runtime::send(this, "setHighlighted:animated:", &[0, 0]);
    }
}

extern "C" fn cell_touches_ended(this: Id, _: Sel, _touches: Id, _event: Id) {
    let tapped = flag(this, "tapping", false);
    property_set(this, "tapping", 0);
    runtime::send(this, "setHighlighted:animated:", &[0, 0]);
    if tapped {
        if let Some((table, path)) = table_and_path(this) {
            tap_row(table, path);
        }
    }
}

extern "C" fn cell_touches_cancelled(this: Id, _: Sel, _touches: Id, _event: Id) {
    property_set(this, "tapping", 0);
    runtime::send(this, "setHighlighted:animated:", &[0, 0]);
}

extern "C" fn cell_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named("UIView");
    let implementation = lock().lookup(parent, selector).expect("UIView initWithFrame:");
    let init: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    init(this, selector, frame)
}
