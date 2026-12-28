//! `UITableView`, `UITableViewController`, `UITableViewCell`, reuse registry, and selection state.
//!
//! Used by `screens::tables` (`registered_class`, `selected`, `same_path`, `select_path`,
//! `deselect_path`, `clear_selection`), sibling `collections`, and table tests.
//!
//! Uses `super::{control, helpers, labels, scroll}`, `core_data::collections`, `graphics::geometry`,
//! `screens::{tables, views}`, `shared::{counted, object, properties}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: default dimensions and tables, crate-internal reuse/selection queries,
//! `register`, sibling cell/controller helpers, and table/controller/cell Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::control;
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{
    call_rect, class_is, copied, frame_of, get_flag, get_id, new_view_named, screen_rect, set_frame, tell, text_of,
    view_class, OBJECT_INSTANCE_SIZE,
};
use super::labels;
use super::scroll::scroll_init_with_frame;
use crate::apple::core_data::collections;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::tables;
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::{built_for_ios6, screen_points, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

const AUTO_HEIGHT_SDK: u32 = 11;
const VALUE2_FONT_SIZE: f64 = 13.0;
const SUBTITLE_DETAIL_FONT_SIZE: f64 = 12.0;
/// With the looks of iOS 26.
const NEWER_SUBTITLE_DETAIL_FONT_SIZE: f64 = 15.0;
const ALIGNMENT_RIGHT: usize = 2;
/// iOS 6 grouped table background.
const GROUPED_BLUE: Shade = ([0.77, 0.8, 0.83, 1.0], [0.77, 0.8, 0.83, 1.0]);
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FLEXIBLE_SIZE: usize = 2 | 16;

/// Classes registered for reuse identifiers by tables and collections.
static REGISTERED: Mutex<Option<HashMap<(Id, String), Class>>> = Mutex::new(None);
/// Selected index paths per table or collection view.
static SELECTED: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

/// Looks up a cell or supplementary view class previously registered under `key`.
pub(crate) fn registered_class(view: Id, key: &str) -> Option<Class> {
    REGISTERED
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&(view, key.to_string())).copied())
}

/// Returns the currently selected index paths for `view`.
pub(crate) fn selected(view: Id) -> Vec<Id> {
    SELECTED
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&view).cloned())
        .unwrap_or_default()
}

/// Reports whether two `NSIndexPath` objects address the same section and row/item.
///
/// Compares `(length, section, row)` across any `NSIndexPath` subclass and falls back to
/// `-isEqual:` when those selectors are unavailable.
pub(crate) fn same_path(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let parts = |path: Id| -> Option<(usize, usize, usize)> {
        let length = if runtime::responds(path, "length") {
            runtime::send(path, "length", &[])
        } else {
            2
        };
        if runtime::responds(path, "section") && runtime::responds(path, "row") {
            Some((
                length,
                runtime::send(path, "section", &[]),
                runtime::send(path, "row", &[]),
            ))
        } else {
            None
        }
    };
    match (parts(first), parts(second)) {
        (Some(left), Some(right)) => left == right,
        _ => runtime::send(first, "isEqual:", &[second]) & 0xFF != 0,
    }
}

/// Selects `path` on `view`, honoring `allowsMultipleSelection` and clearing on nil.
pub(crate) fn select_path(view: Id, path: Id) {
    add_path(view, path, get_flag(view, "allowsMultipleSelection", false));
}

/// Selects `path` on `view`, next to the others when there may be `many`.
pub(crate) fn add_path(view: Id, path: Id, many: bool) {
    let mut list = selected(view);
    select_in(&mut list, path, many, &same_path);
    keep_selected(view, list);
}

/// Holds the selected paths of `view`, and lets go of those held before.
fn keep_selected(view: Id, list: Vec<Id>) {
    for &path in &list {
        counted::retain(path);
    }
    let old = {
        let mut selected = SELECTED.lock().unwrap();
        let selected = selected.get_or_insert_with(HashMap::new);
        if list.is_empty() {
            selected.remove(&view)
        } else {
            selected.insert(view, list)
        }
    };
    for path in old.unwrap_or_default() {
        counted::autorelease(path);
    }
}

/// Lets go of what is kept for a view that is no more.
fn forget(view: Id) {
    if let Some(table) = REGISTERED.lock().unwrap().as_mut() {
        table.retain(|key, _| key.0 != view);
    }
    let old = SELECTED.lock().unwrap().as_mut().and_then(|table| table.remove(&view));
    for path in old.unwrap_or_default() {
        counted::release(path);
    }
}

/// Removes `path` from `view`'s selected index paths.
pub(crate) fn deselect_path(view: Id, path: Id) {
    let mut list = selected(view);
    deselect_in(&mut list, path, &same_path);
    keep_selected(view, list);
}

/// Replaces `view`'s selected index paths in one step, preserving multi-selection regardless of mode.
pub(crate) fn replace_selection(view: Id, list: Vec<Id>) {
    let mut unique = Vec::with_capacity(list.len());
    for path in list {
        if path != 0 && !unique.iter().any(|&existing| same_path(existing, path)) {
            unique.push(path);
        }
    }
    keep_selected(view, unique);
}

/// Clears all selected rows or items for `view` (called on `-reloadData`).
pub(crate) fn clear_selection(view: Id) {
    keep_selected(view, Vec::new());
}

/// Registers `UITableView`, `UITableViewController`, and `UITableViewCell`.
pub(super) fn register() {
    let table = view_class("UITableView", "UIScrollView");
    methods(
        table,
        &[
            ("initWithFrame:", table_init_with_frame as usize),
            ("initWithFrame:style:", table_init_with_style as usize),
            ("style", table_style as usize),
            ("dataSource", table_data_source as usize),
            ("tableHeaderView", table_header as usize),
            ("setTableHeaderView:", table_set_header as usize),
            ("tableFooterView", table_footer as usize),
            ("setTableFooterView:", table_set_footer as usize),
            ("separatorStyle", table_separator_style as usize),
            ("setSeparatorStyle:", table_set_separator_style as usize),
            ("separatorColor", table_separator_color as usize),
            ("setSeparatorColor:", table_set_separator_color as usize),
            ("allowsSelection", table_allows_selection as usize),
            ("setAllowsSelection:", table_set_allows_selection as usize),
            ("allowsMultipleSelection", table_allows_multiple as usize),
            ("setAllowsMultipleSelection:", table_set_allows_multiple as usize),
            ("backgroundView", table_background_view as usize),
            ("setBackgroundView:", table_set_background_view as usize),
            ("isEditing", table_editing as usize),
            ("registerClass:forCellReuseIdentifier:", table_register_class as usize),
            ("numberOfSections", table_number_of_sections as usize),
            ("numberOfRowsInSection:", table_rows_in_section as usize),
            ("indexPathForSelectedRow", table_selected_row as usize),
            ("indexPathsForSelectedRows", table_selected_rows as usize),
        ],
    );
    // Rows, cells, selection, and taps live in screens::tables.
    let _ = (table_set_style_unused, table_set_data_source, table_set_editing_unused);

    let table_controller = define_class("UITableViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        table_controller,
        &[
            ("init", table_controller_init as usize),
            ("initWithStyle:", table_controller_init_style as usize),
            ("loadView", table_controller_load_view as usize),
            ("viewWillAppear:", table_controller_view_will_appear as usize),
            ("tableView", table_controller_table as usize),
            ("setTableView:", table_controller_set_table as usize),
            ("clearsSelectionOnViewWillAppear", controller_clears_selection as usize),
            (
                "setClearsSelectionOnViewWillAppear:",
                controller_set_clears_selection as usize,
            ),
            ("refreshControl", controller_refresh as usize),
            ("setRefreshControl:", controller_set_refresh as usize),
        ],
    );

    let cell = view_class("UITableViewCell", "UIView");
    methods(
        cell,
        &[
            ("initWithStyle:reuseIdentifier:", cell_init_with_style as usize),
            ("reuseIdentifier", cell_reuse_identifier as usize),
            ("contentView", cell_content as usize),
            ("textLabel", cell_text_label as usize),
            ("detailTextLabel", cell_detail_label as usize),
            ("imageView", cell_image_view as usize),
            ("selectionStyle", cell_selection_style as usize),
            ("setSelectionStyle:", cell_set_selection_style as usize),
            ("backgroundView", cell_background_view as usize),
            ("setBackgroundView:", cell_set_background_view as usize),
            ("selectedBackgroundView", cell_selected_background_view as usize),
            ("setSelectedBackgroundView:", cell_set_selected_background_view as usize),
            ("indentationLevel", cell_indentation as usize),
            ("setIndentationLevel:", cell_set_indentation as usize),
            ("isSelected", control::selected_getter()),
            ("isHighlighted", labels::highlighted_getter()),
            ("prepareForReuse", cell_prepare as usize),
        ],
    );
    let _ = cell_set_reuse_identifier_unused;
    runtime::on_object_finished(forget);
}

/// Associates a reuse key on `view` with `class` for dequeuing cells or supplementary views.
pub(super) fn register_class(view: Id, key: String, class: Class) {
    REGISTERED
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert((view, key), class);
}

/// Pure selection helper used by `select_path` and unit tests.
pub(super) fn select_in(list: &mut Vec<Id>, path: Id, multiple: bool, same: &dyn Fn(Id, Id) -> bool) {
    if path == 0 {
        list.clear();
    } else if !list.iter().any(|&existing| same(existing, path)) {
        if !multiple {
            list.clear();
        }
        list.push(path);
    }
}

/// Pure deselection helper used by `deselect_path` and unit tests.
pub(super) fn deselect_in(list: &mut Vec<Id>, path: Id, same: &dyn Fn(Id, Id) -> bool) {
    list.retain(|&existing| !same(existing, path));
}

/// Lazily creates and attaches a cell's `contentView` subview.
pub(super) fn cell_content_view(this: Id) -> Id {
    if let Some(view) = property_get(this, "contentView") {
        return view as Id;
    }
    let size = frame_of(this).size;
    let view = new_view_named(
        "UIView",
        Rect {
            origin: Point::default(),
            size,
        },
    );
    if !built_for_ios6() && built_with_sdk_at_least(AUTO_HEIGHT_SDK) && class_is(this, "UITableViewCell") {
        property_set(view, "preservesSuperviewLayoutMargins", 1);
    }
    property_set(this, "contentView", view as u64);
    runtime::send(this, "addSubview:", &[view]);
    view
}

/// Returns the shared `reuseIdentifier` getter pointer for collection reusable views.
pub(super) fn reuse_identifier_getter() -> usize {
    cell_reuse_identifier as usize
}

/// Returns the shared `clearsSelectionOnViewWillAppear` methods for collection view controllers.
pub(super) fn clears_selection_methods() -> [(&'static str, usize); 2] {
    [
        ("clearsSelectionOnViewWillAppear", controller_clears_selection as usize),
        (
            "setClearsSelectionOnViewWillAppear:",
            controller_set_clears_selection as usize,
        ),
    ]
}

define_property!(table_style, table_set_style_unused, "style", isize, 0);
define_property!(table_data_source, table_set_data_source, "dataSource", assign, 0);
define_property!(table_header, keep_header, "tableHeaderView", id, 0);
define_property!(table_footer, keep_footer, "tableFooterView", id, 0);
define_property!(
    table_separator_style,
    table_set_separator_style,
    "separatorStyle",
    isize,
    1
);
define_property!(
    table_separator_color,
    table_set_separator_color,
    "separatorColor",
    id,
    0
);
define_property!(
    table_allows_selection,
    table_set_allows_selection,
    "allowsSelection",
    bool,
    true
);
define_property!(
    table_allows_multiple,
    table_set_allows_multiple,
    "allowsMultipleSelection",
    bool,
    false
);
define_property!(table_background_view, keep_table_background, "backgroundView", id, 0);
define_property!(table_editing, table_set_editing_unused, "editing", bool, false);
define_property!(
    controller_clears_selection,
    controller_set_clears_selection,
    "clearsSelectionOnViewWillAppear",
    bool,
    true
);
define_property!(
    cell_reuse_identifier,
    cell_set_reuse_identifier_unused,
    "reuseIdentifier",
    id,
    0
);
define_property!(
    cell_selection_style,
    cell_set_selection_style,
    "selectionStyle",
    isize,
    1
);
define_property!(cell_background_view, keep_background_view, "backgroundView", id, 0);
/// A table's controller passes its refresh control on to the table.
extern "C" fn controller_refresh(this: Id, selector: Sel) -> Id {
    match table_controller_table(this, selector) {
        0 => 0,
        table => runtime::send(table, "refreshControl", &[]),
    }
}

extern "C" fn controller_set_refresh(this: Id, selector: Sel, control: Id) {
    let table = table_controller_table(this, selector);
    if table != 0 {
        runtime::send(table, "setRefreshControl:", &[control]);
    }
}
define_property!(
    cell_selected_background_view,
    keep_selected_background_view,
    "selectedBackgroundView",
    id,
    0
);
define_property!(cell_indentation, cell_set_indentation, "indentationLevel", isize, 0);

/// The parts a section's heading has like a cell.
pub(crate) fn heading_parts() -> [(&'static str, usize); 5] {
    [
        ("reuseIdentifier", cell_reuse_identifier as usize),
        ("contentView", cell_content as usize),
        ("textLabel", cell_text_label as usize),
        ("backgroundView", cell_background_view as usize),
        ("setBackgroundView:", cell_set_background_view as usize),
    ]
}

/// Takes the view that was behind the content away when another one comes.
fn leave_background(this: Id, next: Id) {
    leave_part(this, "backgroundView", next);
}

/// Takes the view kept under `key` away when another one comes.
fn leave_part(this: Id, key: &'static str, next: Id) {
    let old = get_id(this, key);
    if old != 0 && old != next && view_state(old).superview == this {
        runtime::send(old, "removeFromSuperview", &[]);
    }
}

extern "C" fn cell_set_background_view(this: Id, selector: Sel, view: Id) {
    leave_background(this, view);
    keep_background_view(this, selector, view);
    if view == 0 {
        return;
    }
    set_frame(
        view,
        Rect {
            origin: Point::default(),
            size: frame_of(this).size,
        },
    );
    runtime::send(view, "setAutoresizingMask:", &[FLEXIBLE_SIZE]);
    runtime::send(this, "insertSubview:atIndex:", &[view, 0]);
}

extern "C" fn cell_set_selected_background_view(this: Id, selector: Sel, view: Id) {
    leave_part(this, "selectedBackgroundView", view);
    keep_selected_background_view(this, selector, view);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Has a cell forget how its last row looked.
extern "C" fn cell_prepare(this: Id, _: Sel) {
    for key in ["highlighted", "deleteOpen", "tapping", "swiping"] {
        if get_flag(this, key, false) {
            property_set(this, key, 0);
            runtime::send(this, "setNeedsLayout", &[]);
        }
    }
}

extern "C" fn table_set_header(this: Id, selector: Sel, view: Id) {
    leave_part(this, "tableHeaderView", view);
    keep_header(this, selector, view);
    tables::lay_out_again(this);
}

extern "C" fn table_set_footer(this: Id, selector: Sel, view: Id) {
    leave_part(this, "tableFooterView", view);
    keep_footer(this, selector, view);
    tables::lay_out_again(this);
}

/// The table itself puts it behind its rows, wherever it is scrolled to.
extern "C" fn table_set_background_view(this: Id, selector: Sel, view: Id) {
    leave_background(this, view);
    keep_table_background(this, selector, view);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn table_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let style = property_get(this, "style").unwrap_or(0) as isize;
    let selector = runtime::sel("initWithFrame:style:");
    let Some(implementation) = runtime::imp_for(this, selector) else {
        return start_table(this, frame);
    };
    // SAFETY: the method takes a rectangle and a style and answers the table.
    let method: extern "C" fn(Id, Sel, Rect, isize) -> Id = unsafe { std::mem::transmute(implementation) };
    method(this, selector, frame, style)
}

/// Makes the table without asking a game's class, whose own ways to begin may each call the other one.
fn start_table(this: Id, frame: Rect) -> Id {
    let this = scroll_init_with_frame(this, 0, frame);
    let color = match (property_get(this, "style").unwrap_or(0), built_for_ios6()) {
        (0, _) => runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]),
        (_, false) => runtime::send(runtime::class_named("UIColor"), "systemGroupedBackgroundColor", &[]),
        (_, true) => shade_color(GROUPED_BLUE),
    };
    runtime::send(this, "setBackgroundColor:", &[color]);
    this
}

extern "C" fn table_init_with_style(this: Id, _: Sel, frame: Rect, style: isize) -> Id {
    property_set(this, "style", style as u64);
    start_table(this, frame)
}

extern "C" fn table_register_class(this: Id, _: Sel, class: Class, identifier: Id) {
    register_class(this, format!("cell:{}", text_of(identifier)), class);
}

extern "C" fn table_number_of_sections(this: Id, _: Sel) -> isize {
    if let Some(count) = tables::known_sections(this) {
        return count as isize;
    }
    let source = get_id(this, "dataSource");
    tell(source, "numberOfSectionsInTableView:", &[this])
        .map(|count| count as isize)
        .unwrap_or(1)
}

extern "C" fn table_rows_in_section(this: Id, _: Sel, section: isize) -> isize {
    if section < 0 {
        return 0;
    }
    if let Some(count) = tables::known_rows(this, section as usize) {
        return count as isize;
    }
    let source = get_id(this, "dataSource");
    tell(source, "tableView:numberOfRowsInSection:", &[this, section as usize])
        .map(|count| count as isize)
        .unwrap_or(0)
}

extern "C" fn table_selected_row(this: Id, _: Sel) -> Id {
    selected(this).first().copied().unwrap_or(0)
}

/// Returns the selected rows array, or nil when nothing is selected (matching `UITableView`).
extern "C" fn table_selected_rows(this: Id, _: Sel) -> Id {
    let list = selected(this);
    if list.is_empty() {
        0
    } else {
        collections::array_autoreleased(&list)
    }
}

extern "C" fn table_controller_init(this: Id, _: Sel) -> Id {
    property_set(this, "tableStyle", 0);
    this
}

extern "C" fn table_controller_init_style(this: Id, _: Sel, style: isize) -> Id {
    property_set(this, "tableStyle", style as u64);
    this
}

extern "C" fn table_controller_load_view(this: Id, _: Sel) {
    if crate::apple::screens::storyboard::has_interface_file(this) {
        crate::apple::screens::storyboard::controller_load_view(this, 0);
        let table = get_id(this, "view");
        if class_is(table, "UITableView") {
            for key in ["dataSource", "delegate"] {
                if get_id(table, key) == 0 {
                    property_set(table, key, this as u64);
                }
            }
            return;
        }
    }
    let style = property_get(this, "tableStyle").unwrap_or(0) as usize;
    let table = runtime::send(runtime::class_named("UITableView"), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:style:");
    let imp = runtime::imp_for(table, selector).expect("UITableView initWithFrame:style:");
    let function: extern "C" fn(Id, Sel, Rect, usize) -> Id = unsafe { std::mem::transmute(imp) };
    let table = function(table, selector, screen_rect(), style);
    if get_id(this, "staticDataSource") != 0 {
        property_set(table, "dataSource", this as u64);
    }
    property_set(table, "delegate", this as u64);
    runtime::send(this, "setView:", &[table]);
}

extern "C" fn table_controller_view_will_appear(this: Id, selector: Sel, animated: u8) {
    let view = get_id(this, "view");
    // Each look-up takes the class table's lock, so none may sit inside another's statement.
    let own_class = runtime::class_named("UITableViewController");
    let is_subclass = runtime::lock().class_of(this) != own_class;
    if is_subclass
        && class_is(view, "UITableView")
        && get_id(view, "dataSource") == 0
        && property_get(view, "dataSource").is_none()
    {
        runtime::send(view, "setDataSource:", &[this]);
    }
    let parent = runtime::class_named("UIViewController");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(super_imp) = found {
        let super_method: extern "C" fn(Id, Sel, u8) = unsafe { std::mem::transmute(super_imp) };
        super_method(this, selector, animated);
    }
}

extern "C" fn table_controller_table(this: Id, _: Sel) -> Id {
    let view = runtime::send(this, "view", &[]);
    if class_is(view, "UITableView") {
        view
    } else {
        0
    }
}

extern "C" fn table_controller_set_table(this: Id, _: Sel, table: Id) {
    runtime::send(this, "setView:", &[table]);
}

extern "C" fn cell_init_with_style(this: Id, _: Sel, style: isize, identifier: Id) -> Id {
    property_set(this, "cellStyle", style as u64);
    property_set(this, "reuseIdentifier", copied(identifier) as u64);
    let (w, _, _) = screen_points();
    let this = call_rect(
        this,
        "initWithFrame:",
        Rect::new(0.0, 0.0, w, tables::usual_row_height()),
    );
    if this != 0 && !built_for_ios6() && built_with_sdk_at_least(AUTO_HEIGHT_SDK) {
        property_set(this, "preservesSuperviewLayoutMargins", 1);
    }
    this
}

extern "C" fn cell_content(this: Id, _: Sel) -> Id {
    cell_content_view(this)
}

fn cell_child(this: Id, key: &'static str, class: &str) -> Id {
    if let Some(view) = property_get(this, key) {
        return view as Id;
    }
    let view = new_view_named(class, Rect::default());
    property_set(this, key, view as u64);
    runtime::send(cell_content_view(this), "addSubview:", &[view]);
    view
}

extern "C" fn cell_text_label(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "textLabel").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let label = cell_child(this, "textLabel", "UILabel");
    if !built_for_ios6() && class_is(this, "UITableViewCell") {
        let color = runtime::send(runtime::class_named("UIColor"), "labelColor", &[]);
        runtime::send(label, "setTextColor:", &[color]);
        if property_get(this, "cellStyle").unwrap_or(0) == 2 {
            runtime::send(label, "setFont:", &[font(SYSTEM_FONT, VALUE2_FONT_SIZE)]);
            runtime::send(label, "setTextAlignment:", &[ALIGNMENT_RIGHT]);
        }
    }
    label
}

/// Returns `detailTextLabel`, or nil for default cell style (`0`), matching UIKit.
extern "C" fn cell_detail_label(this: Id, _: Sel) -> Id {
    let style = property_get(this, "cellStyle").unwrap_or(0);
    if style == 0 {
        return 0;
    }
    let existing = property_get(this, "detailTextLabel").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let label = cell_child(this, "detailTextLabel", "UILabel");
    if !built_for_ios6() {
        let color_name = if style == 1 {
            "secondaryLabelColor"
        } else {
            "labelColor"
        };
        let color = runtime::send(runtime::class_named("UIColor"), color_name, &[]);
        runtime::send(label, "setTextColor:", &[color]);
        if style == 2 || style == 3 {
            let size = if style == 2 {
                VALUE2_FONT_SIZE
            } else if newer_looks() {
                NEWER_SUBTITLE_DETAIL_FONT_SIZE
            } else {
                SUBTITLE_DETAIL_FONT_SIZE
            };
            runtime::send(label, "setFont:", &[font(SYSTEM_FONT, size)]);
        }
    }
    label
}

extern "C" fn cell_image_view(this: Id, _: Sel) -> Id {
    cell_child(this, "imageView", "UIImageView")
}
