//! `UITableViewCell`: its parts and where they lie, how it looks when chosen, and touches on it.
//!
//! Used by `super` and `super::editing`. Uses `super::editing`, `crate::apple::screens::{controls, touch, views}`,
//! `crate::apple::graphics`, `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, the layout (`layout_cell`), what stands at its right and below
//! it (accessories and the line), `cell_fill`, being chosen, and touches.

use super::choosing::tap_row;
use super::{editing, flag, frame_of, get_id, is_instance, new_view, rows_of, set_frame, string, tell};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::{self, configurations, swipe_actions, text_size, Insets};
use crate::apple::screens::touch;
use crate::apple::screens::views::{built_for_ios6, image_points, image_view_shown, screen_points, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Id, Sel};

/// UIKit horizontal margin on the left and right of a cell's labels, since iOS 7 and before.
const CELL_MARGINS: [f64; 2] = [15.0, 10.0];
/// Maximum finger travel on a row before the touch stops counting as a tap.
const TAP_SLOP: f64 = 10.0;
/// How much further in a row is for each level.
const INDENTATION: f64 = 10.0;
/// How far a finger has to go to the left for the button that deletes a row.
const SWIPE: f64 = 30.0;
const CELL_STYLE_VALUE1: u64 = 1;
const CELL_STYLE_VALUE2: u64 = 2;
const CELL_STYLE_SUBTITLE: u64 = 3;

const SELECTION_STYLE_NONE: u64 = 0;
const SELECTION_STYLE_BLUE: u64 = 1;
const SELECTION_STYLE_GREY: u64 = 2;

/// iOS 6 blue for a selected row and grey for the grey selection style.
const SELECTED_BLUE: [f64; 4] = [0.02, 0.45, 0.93, 1.0];
const SELECTED_GREY: [f64; 4] = [0.85, 0.85, 0.85, 1.0];

pub(super) fn register() {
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
    methods(
        runtime::class_named("UITableViewCell"),
        &[
            ("accessoryType", accessory_type as usize),
            ("setAccessoryType:", set_accessory_type as usize),
            ("accessoryView", accessory_view as usize),
            ("setAccessoryView:", set_accessory_view as usize),
            ("indentationWidth", indentation_width as usize),
            ("setIndentationWidth:", set_indentation_width as usize),
            ("tintColorDidChange", cell_tint_changed as usize),
            ("gamebridgeAccessoryTapped", accessory_tapped as usize),
        ],
    );
}

/// Lays out a cell's content view, image view, and text labels according to its `UITableViewCellStyle`.
pub(super) fn layout_cell(cell: Id, table: Id) {
    configurations::settle(cell);
    let margin = CELL_MARGINS[usize::from(built_for_ios6())];
    let size = frame_of(cell).size;
    let start = editing::lay_control(cell, size);
    let end = lay_accessory(
        cell,
        size.width - editing::lay_delete_button(cell, table, size),
        size.height,
    );
    let size = Size {
        width: (end - start).max(0.0),
        ..size
    };
    let content = runtime::send(cell, "contentView", &[]);
    if content != 0 {
        set_frame(content, Rect::new(start, 0.0, size.width, size.height));
    }
    lay_line(cell, table);
    let chosen = get_id(cell, "selectedBackgroundView");
    if chosen != 0 {
        if view_state(chosen).superview == cell {
            set_frame(chosen, Rect::new(0.0, 0.0, frame_of(cell).size.width, size.height));
        } else {
            show_cell_state(cell);
        }
    }
    let level = property_get(cell, "indentationLevel").unwrap_or(0) as i64 as f64;
    let mut left = margin + level * property_get(cell, "indentationWidth").map_or(INDENTATION, f64::from_bits);
    let right = size.width - margin;
    let image_view = get_id(cell, "imageView");
    if image_view != 0 && get_id(image_view, "image") != 0 {
        let shown = image_view_shown(image_view);
        let picture = image_points(shown);
        let (width, height) = (picture.width.min(size.height), picture.height.min(size.height));
        set_frame(
            image_view,
            Rect::new(left, ((size.height - height) / 2.0).round(), width, height),
        );
        left += width + margin;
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
                Rect::new(left, 0.0, (room - detail_width - margin).max(0.0), size.height),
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

// ----- at the right and below -----

/// `UITableViewCellAccessoryType`.
const ACCESSORY_NONE: u64 = 0;
const ACCESSORY_ARROW: u64 = 1;
const ACCESSORY_BUTTON_AND_ARROW: u64 = 2;
const ACCESSORY_CHECKMARK: u64 = 3;
const ACCESSORY_BUTTON: u64 = 4;
/// The room on either side of an accessory.
const ACCESSORY_ROOM: f64 = 10.0;
const ARROW: [Point; 3] = [
    Point { x: 1.0, y: 1.0 },
    Point { x: 7.0, y: 7.0 },
    Point { x: 1.0, y: 13.0 },
];
const CHECKMARK: [Point; 3] = [
    Point { x: 1.0, y: 7.0 },
    Point { x: 5.0, y: 11.0 },
    Point { x: 14.0, y: 1.0 },
];
const BUTTON_SIDE: f64 = 22.0;
/// `UIButtonTypeDetailDisclosure`.
const MORE_ABOUT: usize = 2;
/// Colors since iOS 7 and before.
const ARROW_COLORS: [[f64; 4]; 2] = [[0.78, 0.78, 0.8, 1.0], [0.5, 0.5, 0.5, 1.0]];
const MARK_COLORS: [[f64; 4]; 2] = [[0.0, 0.48, 1.0, 1.0], [0.22, 0.33, 0.53, 1.0]];
const LINE_COLORS: [[f64; 4]; 2] = [[0.78, 0.78, 0.8, 1.0], [0.88, 0.88, 0.88, 1.0]];
const LINE_LEFT: f64 = 15.0;

define_property!(accessory_type, keep_accessory_type, "accessoryType", isize, 0);
define_property!(accessory_view, keep_accessory_view, "accessoryView", id, 0);
define_property!(
    indentation_width,
    set_indentation_width,
    "indentationWidth",
    f64,
    INDENTATION
);

extern "C" fn set_accessory_type(this: Id, selector: Sel, kind: isize) {
    keep_accessory_type(this, selector, kind);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn set_accessory_view(this: Id, selector: Sel, view: Id) {
    let old = get_id(this, "accessoryView");
    if old != 0 && old != view && view_state(old).superview == this {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    keep_accessory_view(this, selector, view);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Places what stands at the right of a cell before `end`, and says where the room for the content ends.
fn lay_accessory(cell: Id, end: f64, height: f64) -> f64 {
    let is_editing = flag(cell, "editing", false);
    let (usual, edited) = (get_id(cell, "accessoryView"), get_id(cell, "editingAccessoryView"));
    let (own, other) = if is_editing { (edited, usual) } else { (usual, edited) };
    if other != 0 && other != own && view_state(other).superview == cell {
        runtime::send(other, "removeFromSuperview", &[]);
    }
    let kind = match (own, is_editing) {
        (0, true) => property_get(cell, "editingAccessoryType").unwrap_or(ACCESSORY_NONE),
        (0, false) => property_get(cell, "accessoryType").unwrap_or(ACCESSORY_NONE),
        _ => ACCESSORY_NONE,
    };
    if property_get(cell, "accessoryMade").unwrap_or(ACCESSORY_NONE) != kind {
        let old = get_id(cell, "accessoryPart");
        if old != 0 {
            runtime::send(old, "removeFromSuperview", &[]);
        }
        let made = make_accessory(cell, kind);
        property_set_object(cell, "accessoryPart", made);
        property_set(cell, "accessoryMade", kind);
    }
    if kind == ACCESSORY_CHECKMARK && !built_for_ios6() {
        color_mark(get_id(cell, "accessoryPart"), controls::tint_of(cell));
    }
    let view = if own != 0 { own } else { get_id(cell, "accessoryPart") };
    if view == 0 {
        return end;
    }
    if view_state(view).superview != cell {
        runtime::send(cell, "addSubview:", &[view]);
    }
    let size = frame_of(view).size;
    let left = end - ACCESSORY_ROOM - size.width;
    let top = ((height - size.height) / 2.0).round();
    set_frame(view, Rect::new(left, top, size.width, size.height));
    left - if own != 0 { 0.0 } else { ACCESSORY_ROOM }
}

/// Gives a check mark the tint color of its row.
fn color_mark(mark: Id, tint: Id) {
    let layers = runtime::send(runtime::send(mark, "layer", &[]), "sublayers", &[]);
    let shape = runtime::send(layers, "lastObject", &[]);
    let color = runtime::send(tint, "CGColor", &[]);
    runtime::send(shape, "setStrokeColor:", &[color]);
}

extern "C" fn cell_tint_changed(this: Id, _: Sel) {
    runtime::send(this, "setNeedsLayout", &[]);
}

fn make_accessory(cell: Id, kind: u64) -> Id {
    let age = usize::from(built_for_ios6());
    match kind {
        ACCESSORY_ARROW => stroked(&ARROW, ARROW_COLORS[age]),
        ACCESSORY_CHECKMARK => stroked(&CHECKMARK, MARK_COLORS[age]),
        ACCESSORY_BUTTON => detail_button(cell),
        ACCESSORY_BUTTON_AND_ARROW => {
            let arrow = stroked(&ARROW, ARROW_COLORS[age]);
            let width = BUTTON_SIDE + ACCESSORY_ROOM + frame_of(arrow).size.width;
            let both = new_view("UIView", Rect::new(0.0, 0.0, width, BUTTON_SIDE));
            let size = frame_of(arrow).size;
            let place = Rect::new(
                width - size.width,
                (BUTTON_SIDE - size.height) / 2.0,
                size.width,
                size.height,
            );
            set_frame(arrow, place);
            runtime::send(both, "addSubview:", &[arrow]);
            runtime::send(both, "addSubview:", &[detail_button(cell)]);
            both
        }
        _ => 0,
    }
}

/// A view that shows a line through `points`.
fn stroked(points: &[Point], color: [f64; 4]) -> Id {
    let far = |pick: fn(&Point) -> f64| points.iter().map(pick).fold(0.0, f64::max) + 1.0;
    let view = new_view(
        "UIView",
        Rect::new(0.0, 0.0, far(|point| point.x), far(|point| point.y)),
    );
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    for (index, &point) in points.iter().enumerate() {
        send_struct(path, if index == 0 { "moveToPoint:" } else { "addLineToPoint:" }, point);
    }
    let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    let color = runtime::send(controls::color_of(color), "CGColor", &[]);
    runtime::send(shape, "setPath:", &[runtime::send(path, "CGPath", &[])]);
    runtime::send(shape, "setStrokeColor:", &[color]);
    runtime::send(shape, "setFillColor:", &[0]);
    send_struct(shape, "setLineWidth:", 2.0f64);
    runtime::send(runtime::send(view, "layer", &[]), "addSublayer:", &[shape]);
    view
}

/// The round button with an "i" that asks for more about a row.
fn detail_button(cell: Id) -> Id {
    let action = "gamebridgeAccessoryTapped";
    if built_for_ios6() {
        return editing::round_button(cell, "i", MARK_COLORS[1], BUTTON_SIDE, action);
    }
    let made = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[MORE_ABOUT]);
    set_frame(made, Rect::new(0.0, 0.0, BUTTON_SIDE, BUTTON_SIDE));
    let target = [cell, runtime::sel(action), editing::TOUCH_UP_INSIDE];
    runtime::send(made, "addTarget:action:forControlEvents:", &target);
    made
}

extern "C" fn accessory_tapped(this: Id, _: Sel) {
    if let Some((table, path)) = table_and_path(this) {
        crate::apple::screens::storyboard::perform_cell_segue(this, table, true);
        let name = "tableView:accessoryButtonTappedForRowWithIndexPath:";
        tell(get_id(table, "delegate"), name, &[table, path]);
    }
}

/// The line between a row and the next one.
fn lay_line(cell: Id, table: Id) {
    let is_wanted = table != 0 && property_get(table, "separatorStyle").unwrap_or(1) != 0;
    let mut line = get_id(cell, "separatorPart");
    if !is_wanted {
        if line != 0 {
            runtime::send(line, "setHidden:", &[1]);
        }
        return;
    }
    if line == 0 {
        line = new_view("UIView", Rect::default());
        runtime::send(line, "setUserInteractionEnabled:", &[0]);
        property_set(cell, "separatorPart", line as u64);
        runtime::send(cell, "addSubview:", &[line]);
    }
    runtime::send(line, "setHidden:", &[0]);
    let age = usize::from(built_for_ios6());
    let color = match get_id(table, "separatorColor") {
        0 => controls::color_of(LINE_COLORS[age]),
        color => color,
    };
    runtime::send(line, "setBackgroundColor:", &[color]);
    let told = [cell, table]
        .into_iter()
        .find_map(|owner| property_get(owner, "separatorInset"));
    let (left, right) = match told.map(|pointer| unsafe { *(pointer as *const Insets) }) {
        Some(inset) => (inset.left, inset.right),
        None if built_for_ios6() => (0.0, 0.0),
        None => (LINE_LEFT, 0.0),
    };
    let size = frame_of(cell).size;
    let thick = if built_for_ios6() {
        1.0
    } else {
        1.0 / screen_points().2.max(1.0)
    };
    let width = (size.width - left - right).max(0.0);
    set_frame(line, Rect::new(left, size.height - thick, width, thick));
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

// ----- being chosen and touched -----

fn line_height(label: Id) -> f64 {
    text_size("X", runtime::send(label, "font", &[]), f64::INFINITY, 1).height
}

fn text_width(label: Id) -> f64 {
    let text = get_id(label, "text");
    let font = runtime::send(label, "font", &[]);
    if text == 0 {
        0.0
    } else {
        text_size(&string::get(text), font, f64::INFINITY, 1).width
    }
}

extern "C" fn cell_layout_subviews(this: Id, _: Sel) {
    layout_cell(this, table_of(this));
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
            let behind = get_id(cell, "backgroundView");
            let is_before = behind != 0 && view_state(behind).superview == cell;
            runtime::send(cell, "insertSubview:atIndex:", &[background, usize::from(is_before)]);
        } else if view_state(background).superview == cell {
            runtime::send(background, "removeFromSuperview", &[]);
        }
    }
}

pub(super) fn set_cell_selected(cell: Id, selected: bool) {
    // Send through Objective-C so custom cell subclasses can react.
    runtime::send(cell, "setSelected:animated:", &[selected as usize, 0]);
}

extern "C" fn cell_set_selected(this: Id, _: Sel, selected: u8) {
    property_set(this, "selected", (selected != 0) as u64);
    show_cell_state(this);
    configurations::need_update(this);
}

extern "C" fn cell_set_selected_animated(this: Id, _: Sel, selected: u8, _animated: u8) {
    runtime::send(this, "setSelected:", &[selected as usize]);
}

extern "C" fn cell_set_highlighted(this: Id, _: Sel, highlighted: u8) {
    property_set(this, "highlighted", (highlighted != 0) as u64);
    show_cell_state(this);
    configurations::need_update(this);
}

extern "C" fn cell_set_highlighted_animated(this: Id, _: Sel, highlighted: u8, _animated: u8) {
    runtime::send(this, "setHighlighted:", &[highlighted as usize]);
}

/// The enclosing `UITableView`, or 0.
fn table_of(cell: Id) -> Id {
    let mut table = view_state(cell).superview;
    while table != 0 && !is_instance(table, "UITableView") {
        table = view_state(table).superview;
    }
    table
}

/// Finds the enclosing `UITableView` and the cell's current index path.
pub(super) fn table_and_path(cell: Id) -> Option<(Id, Id)> {
    let table = table_of(cell);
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
    let found = table_and_path(this);
    // A touch beside an open "Delete" button only closes it.
    if found.is_some_and(|(table, _)| editing::close_delete_buttons(table) || swipe_actions::close_open(table)) {
        property_set(this, "tapping", 0);
        return;
    }
    property_set(this, "tapping", 1);
    let may_choose = |table: Id| match flag(table, "editing", false) {
        true => flag(table, "allowsSelectionDuringEditing", false),
        false => flag(table, "allowsSelection", true),
    };
    if found.is_some_and(|(table, _)| may_choose(table)) {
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
        property_set(this, "swiping", 1);
        runtime::send(this, "setHighlighted:animated:", &[0, 0]);
    }
    let (left, off) = (start.x - location.x, (location.y - start.y).abs());
    let is_swipe = flag(this, "swiping", false) && left > SWIPE && left > 2.0 * off;
    if is_swipe && !swipe_actions::watches(table_of(this)) {
        property_set(this, "swiping", 0);
        editing::open_delete_button(this, true);
    }
}

extern "C" fn cell_touches_ended(this: Id, _: Sel, _touches: Id, _event: Id) {
    let tapped = flag(this, "tapping", false);
    property_set(this, "swiping", 0);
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
    property_set(this, "swiping", 0);
    runtime::send(this, "setHighlighted:animated:", &[0, 0]);
}

extern "C" fn cell_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named("UIView");
    let implementation = lock().lookup(parent, selector).expect("UIView initWithFrame:");
    let init: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    init(this, selector, frame)
}
