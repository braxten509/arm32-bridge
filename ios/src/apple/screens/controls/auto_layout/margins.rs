//! Margins: the room a view keeps free at its edges, for its contents and its layout guides.
//!
//! Used by `super::{guides, places, holding}`, stack views, rows of lists and `screen_settings`.
//! Uses `super::holding`, `super::super::helpers`, `crate::apple::screens::{tables, views}` and `runtime`.
//!
//! A view has the margins the program set, else those of its kind or place. The main view of a controller
//! gets at least the system's, and a view may keep those of the view around it.
//!
//! Main parts, in order: a view's own margins, the least ones of a controller, the margins that count,
//! usual ones for our own views, telling about changes, and setting them.

use super::super::helpers::{class_is, get_flag, get_float, get_id, set_float, Insets};
use super::holding::{self, layout_changed};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::views;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;
use views::view_state;

/// `layoutMargins` of a new view, on every side.
const DEFAULT_MARGIN: f64 = 8.0;
/// Where a view of our own keeps the margins it has unless the program sets some: top, left, bottom, right.
const USUAL: [&str; 4] = [
    "usualMarginTop",
    "usualMarginLeft",
    "usualMarginBottom",
    "usualMarginRight",
];

/// Reports whether modern table/cell side margins apply (SDK 11 or later, not iOS 6).
fn modern_table_margins() -> bool {
    !views::built_for_ios6() && built_with_sdk_at_least(11)
}

/// With the looks of iOS 26: the room above and below a row's contents, the side room a row and a heading
/// have of their own (inset grouped rows more), the room a window of a usual iPhone keeps at its sides, and
/// the window width from which it keeps more.
const NEWER_CELL_VERTICAL: f64 = 15.0;
const NEWER_CELL_SIDE: f64 = 8.0;
const NEWER_INSET_CELL_SIDE: f64 = 20.0;
const NEWER_INSET_TABLE_SIDE: f64 = 16.0;
const NEWER_WINDOW_SIDE: f64 = 16.0;
const NEWER_WIDE_WINDOW_SIDE: f64 = 20.0;
const WIDE_WINDOW: f64 = 413.0;

/// The margins of a row with the looks of iOS 26.
fn newer_cell_margins(cell: Id) -> Insets {
    let table = enclosing_table(cell);
    let is_inset = table != 0 && property_get(table, "style").unwrap_or(0) == 2;
    let side = if is_inset {
        NEWER_INSET_CELL_SIDE
    } else {
        NEWER_CELL_SIDE
    };
    Insets {
        top: NEWER_CELL_VERTICAL,
        left: side,
        bottom: NEWER_CELL_VERTICAL,
        right: side,
    }
}

/// A table's own margins with the looks of iOS 26: none at the sides, so that only what it takes over from a
/// controller's view counts; an inset grouped one elsewhere still stands in from the edges.
fn newer_table_margins(table: Id, vertical: f64) -> Insets {
    let parent = view_state(table).superview;
    let in_controller = parent != 0 && property_get(parent, "viewController").unwrap_or(0) != 0;
    let is_inset = property_get(table, "style").unwrap_or(0) == 2;
    let side = if is_inset && !in_controller {
        NEWER_INSET_TABLE_SIDE
    } else {
        0.0
    };
    Insets {
        top: vertical,
        left: side,
        bottom: vertical,
        right: side,
    }
}

/// Default side margin of a table or cell for `width` points (20 above 320, 16 at or below).
fn table_side_margin(width: f64) -> f64 {
    if width > 320.0 {
        20.0
    } else {
        16.0
    }
}

/// Nearest enclosing `UITableView` of `view`, or `0`.
fn enclosing_table(view: Id) -> Id {
    let mut parent = view_state(view).superview;
    while parent != 0 && !class_is(parent, "UITableView") {
        parent = view_state(parent).superview;
    }
    parent
}

/// Own margins of `view` before applying controller minimums or `preservesSuperviewLayoutMargins`.
fn own_margins(view: Id) -> Insets {
    let controller = property_get(view, "viewController").unwrap_or(0) as Id;
    let explicit = property_get(view, "ownLayoutMargins").unwrap_or(0) != 0;
    let first = if controller != 0 || class_is(view, "UIStackView") {
        0.0
    } else {
        DEFAULT_MARGIN
    };
    if explicit {
        return Insets {
            top: get_float(view, "marginTop", first),
            left: get_float(view, "marginLeft", first),
            bottom: get_float(view, "marginBottom", first),
            right: get_float(view, "marginRight", first),
        };
    }
    if has_usual_margins(view) {
        let [top, left, bottom, right] = USUAL.map(|name| get_float(view, name, 0.0));
        return Insets {
            top,
            left,
            bottom,
            right,
        };
    }
    if modern_table_margins() && class_is(view, "UITableView") {
        let vertical = if controller != 0 { 0.0 } else { DEFAULT_MARGIN };
        if views::window_of(view) == 0 {
            let side = if controller != 0 { 0.0 } else { DEFAULT_MARGIN };
            return Insets {
                top: vertical,
                left: side,
                bottom: vertical,
                right: side,
            };
        }
        if newer_looks() {
            return newer_table_margins(view, vertical);
        }
        let side = table_side_margin(view_state(view).frame.size.width);
        return Insets {
            top: vertical,
            left: side,
            bottom: vertical,
            right: side,
        };
    }
    if newer_looks() && class_is(view, "UITableViewCell") {
        return newer_cell_margins(view);
    }
    if modern_table_margins() && class_is(view, "UITableViewCell") {
        let side = table_side_margin(view_state(view).frame.size.width);
        return Insets {
            top: 11.0,
            left: side,
            bottom: 11.0,
            right: side,
        };
    }
    if modern_table_margins() && class_is(view, "UITableViewHeaderFooterView") {
        let table = enclosing_table(view);
        let width = if table != 0 {
            view_state(table).frame.size.width
        } else {
            view_state(view).frame.size.width
        };
        if table != 0 && property_get(table, "style").unwrap_or(0) == 2 {
            let table_insets = margins_of(table);
            let inner_width = (width - table_insets.left - table_insets.right).max(0.0);
            let side = table_side_margin(inner_width);
            return Insets {
                top: 0.0,
                left: table_insets.left + side,
                bottom: 0.0,
                right: table_insets.right + side,
            };
        }
        let side = if newer_looks() {
            NEWER_CELL_SIDE
        } else {
            table_side_margin(width)
        };
        return Insets {
            top: DEFAULT_MARGIN,
            left: side,
            bottom: DEFAULT_MARGIN,
            right: side,
        };
    }
    Insets {
        top: first,
        left: first,
        bottom: first,
        right: first,
    }
}

/// System minimum layout margins for `controller`'s main view in its current window.
pub(in crate::apple::screens) fn system_minimum_margins(controller: Id) -> Insets {
    let view = property_get(controller, "view").unwrap_or(0) as Id;
    if view == 0 {
        return Insets::default();
    }
    controller_minimum_for_view(view)
}

fn controller_minimum_for_view(view: Id) -> Insets {
    if views::built_for_ios6() {
        return Insets::default();
    }
    let window = views::window_of(view);
    if window == 0 {
        return Insets::default();
    }
    let mut left = 0.0;
    let mut cursor = view;
    let mut steps = 0usize;
    while cursor != 0 && cursor != window && steps < 64 {
        let state = view_state(cursor);
        left += state.frame.origin.x - state.bounds_origin.x;
        cursor = state.superview;
        steps += 1;
    }
    let width = view_state(view).frame.size.width;
    let window_width = view_state(window).frame.size.width;
    if newer_looks() {
        // The window's side room reaches into a view as far as the view comes near the window's edge.
        let side = if window_width >= WIDE_WINDOW {
            NEWER_WIDE_WINDOW_SIDE
        } else {
            NEWER_WINDOW_SIDE
        };
        return Insets {
            top: 0.0,
            left: (side - left.max(0.0)).max(0.0),
            bottom: 0.0,
            right: (side - (window_width - left - width).max(0.0)).max(0.0),
        };
    }
    let side = if window_width >= WIDE_WINDOW { 20.0 } else { 16.0 };
    Insets {
        top: 0.0,
        left: if left <= 0.5 { side } else { 0.0 },
        bottom: 0.0,
        right: if left + width >= window_width - 0.5 { side } else { 0.0 },
    }
}

fn apply_controller_minimum(view: Id, current: &mut Insets) {
    let controller = property_get(view, "viewController").unwrap_or(0) as Id;
    if controller == 0 || !get_flag(controller, "viewRespectsSystemMinimumLayoutMargins", true) {
        return;
    }
    let minimum = controller_minimum_for_view(view);
    current.top = current.top.max(minimum.top);
    current.left = current.left.max(minimum.left);
    current.bottom = current.bottom.max(minimum.bottom);
    current.right = current.right.max(minimum.right);
}

fn preserve_superview_margins(view: Id, current: &mut Insets) {
    let parent = view_state(view).superview;
    if parent == 0 {
        return;
    }
    let explicit = property_get(view, "ownLayoutMargins").unwrap_or(0) != 0;
    if modern_table_margins() && (class_is(view, "UITableViewCell") || class_is(view, "UITableViewHeaderFooterView")) {
        let table = enclosing_table(view);
        if table != 0 && property_get(table, "style").unwrap_or(0) != 2 {
            let outer = margins_of(table);
            if explicit || newer_looks() {
                current.left = current.left.max(outer.left);
                current.right = current.right.max(outer.right);
            } else {
                current.left = outer.left;
                current.right = outer.right;
            }
        }
        return;
    }
    let outer = margins_of(parent);
    let frame = view_state(view).frame;
    let parent_size = view_state(parent).frame.size;
    let left_gap = frame.origin.x.max(0.0);
    let top_gap = frame.origin.y.max(0.0);
    let right_gap = (parent_size.width - (frame.origin.x + frame.size.width)).max(0.0);
    let bottom_gap = (parent_size.height - (frame.origin.y + frame.size.height)).max(0.0);
    current.left = current.left.max(outer.left - left_gap);
    current.top = current.top.max(outer.top - top_gap);
    current.right = current.right.max(outer.right - right_gap);
    current.bottom = current.bottom.max(outer.bottom - bottom_gap);
}

/// Whether `view` is a table lying in a controller's main view.
fn in_controller(view: Id) -> bool {
    let parent = view_state(view).superview;
    parent != 0 && property_get(parent, "viewController").unwrap_or(0) != 0 && class_is(view, "UITableView")
}

/// The room `view` keeps free at its edges. A stack view or controller's main view starts at 0.
pub(in crate::apple::screens) fn margins_of(view: Id) -> Insets {
    let mut current = own_margins(view);
    apply_controller_minimum(view, &mut current);
    let takes_over = get_flag(view, "preservesSuperviewLayoutMargins", false) || (newer_looks() && in_controller(view));
    if !views::built_for_ios6() && takes_over {
        preserve_superview_margins(view, &mut current);
    }
    current
}

/// Whether a view of our own has margins that depend on its place.
pub(in crate::apple::screens) fn has_usual_margins(view: Id) -> bool {
    property_get(view, USUAL[0]).is_some()
}

/// Whether the program chose the margins of a view.
pub(in crate::apple::screens) fn has_own_margins(view: Id) -> bool {
    property_get(view, "marginLeft").is_some()
}

/// Gives a view the margins it has as long as the program sets none.
pub(in crate::apple::screens) fn set_usual_margins(view: Id, margins: Insets) {
    let old = margins_of(view);
    let values = [margins.top, margins.left, margins.bottom, margins.right];
    for (name, value) in USUAL.iter().zip(values) {
        set_float(view, name, value);
    }
    if margins_of(view) != old {
        margins_changed(view);
    }
}

fn notify_controller_margins(view: Id) {
    let controller = property_get(view, "viewController").unwrap_or(0) as Id;
    if controller == 0 {
        return;
    }
    let now = margins_of(view);
    let last = Insets {
        top: get_float(view, "lastCtrlMarginTop", 0.0),
        left: get_float(view, "lastCtrlMarginLeft", 0.0),
        bottom: get_float(view, "lastCtrlMarginBottom", 0.0),
        right: get_float(view, "lastCtrlMarginRight", 0.0),
    };
    if now == last {
        return;
    }
    set_float(view, "lastCtrlMarginTop", now.top);
    set_float(view, "lastCtrlMarginLeft", now.left);
    set_float(view, "lastCtrlMarginBottom", now.bottom);
    set_float(view, "lastCtrlMarginRight", now.right);
    if holding::in_use() {
        layout_changed(view);
    }
    runtime::send(view, "layoutMarginsDidChange", &[]);
    runtime::send(controller, "viewLayoutMarginsDidChange", &[]);
}

fn notify_subtree_controllers(view: Id, depth: usize) {
    if view == 0 || depth > 32 {
        return;
    }
    notify_controller_margins(view);
    for child in view_state(view).subviews.clone() {
        notify_subtree_controllers(child, depth + 1);
    }
}

/// Called when `view` joins a superview so controller views entering a window update their margins.
pub(super) fn view_joined(view: Id) {
    if views::window_of(view) != 0 {
        notify_subtree_controllers(view, 0);
    }
}

/// Called when `view`'s frame or bounds change so window resizes and moved controller views update margins.
pub(super) fn view_geometry_changed(view: Id) {
    if class_is(view, "UIWindow") {
        let width = view_state(view).frame.size.width;
        let last = get_float(view, "lastWindowMarginWidth", -1.0);
        if (width - last).abs() > 1e-4 {
            set_float(view, "lastWindowMarginWidth", width);
            notify_subtree_controllers(view, 0);
        }
    } else if property_get(view, "viewController").unwrap_or(0) != 0 {
        notify_controller_margins(view);
    }
}

/// Called when `viewRespectsSystemMinimumLayoutMargins` changes on `controller`.
pub(in crate::apple::screens) fn controller_respects_changed(controller: Id) {
    let view = property_get(controller, "view").unwrap_or(0) as Id;
    if view == 0 {
        return;
    }
    if holding::in_use() {
        layout_changed(view);
    }
    notify_controller_margins(view);
    runtime::send(view, "setNeedsLayout", &[]);
}

pub(super) extern "C" fn margins(this: Id, _: Sel) -> Insets {
    margins_of(this)
}

pub(super) extern "C" fn set_margins(this: Id, _: Sel, value: Insets) {
    let was_explicit = property_get(this, "ownLayoutMargins").unwrap_or(0) != 0;
    if was_explicit && own_margins(this) == value {
        return;
    }
    property_set(this, "ownLayoutMargins", 1);
    set_float(this, "marginTop", value.top);
    set_float(this, "marginLeft", value.left);
    set_float(this, "marginBottom", value.bottom);
    set_float(this, "marginRight", value.right);
    margins_changed(this);
}

fn margins_changed(view: Id) {
    if holding::in_use() {
        layout_changed(view);
    }
    if class_is(view, "UITableView") {
        crate::apple::screens::tables::table_margins_changed(view);
    } else if class_is(view, "UITableViewCell") {
        let content = get_id(view, "contentView");
        if content != 0 {
            if holding::in_use() {
                layout_changed(content);
            }
            runtime::send(content, "setNeedsLayout", &[]);
        }
    }
    runtime::send(view, "layoutMarginsDidChange", &[]);
    if property_get(view, "viewController").unwrap_or(0) != 0 {
        let now = margins_of(view);
        set_float(view, "lastCtrlMarginTop", now.top);
        set_float(view, "lastCtrlMarginLeft", now.left);
        set_float(view, "lastCtrlMarginBottom", now.bottom);
        set_float(view, "lastCtrlMarginRight", now.right);
        let controller = property_get(view, "viewController").unwrap_or(0) as Id;
        runtime::send(controller, "viewLayoutMarginsDidChange", &[]);
    }
    runtime::send(view, "setNeedsLayout", &[]);
}
