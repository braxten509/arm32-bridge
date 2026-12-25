//! `UIPageControl` and `UIPickerView` state, layout, drawing pieces, and tap handling.
//!
//! Used by `apple::register` to define both classes and by `graphics::pictures` (via `pieces`)
//! to draw page dots and picker rows. Uses sibling `controls`, `touch`, and `views`, along with
//! `core_data::string`, `graphics::{drawing, geometry}`, `shared::{object, properties}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: shared constants and state tables, `Piece` and `Picker` types, public
//! `pieces` and `register` entry points, `UIPageControl` methods, `UIPickerView` methods, and tests.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::controls;
use super::touch;
use super::views::view_state;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{color_rgba, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIControlEventValueChanged`.
const VALUE_CHANGED: usize = 1 << 12;
const DOT_DIAMETER: f64 = 7.0;
/// Distance from one page dot's left edge to the next dot's left edge.
const DOT_PITCH: f64 = 16.0;
const PAGE_CONTROL_HEIGHT: f64 = 36.0;
const DEFAULT_DOT_COLOR: [f64; 4] = [1.0, 1.0, 1.0, 0.3];
const DEFAULT_CURRENT_DOT_COLOR: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

const ROW_HEIGHT: f64 = 32.0;
const PICKER_SIZE: Size = Size {
    width: 320.0,
    height: 216.0,
};
/// Space at each side of a picker and between adjacent components.
const COMPONENT_GAP: f64 = 8.0;
const TITLE_SIZE: f64 = 21.0;
const SEPARATOR_COLOR: [f64; 4] = [0.78, 0.78, 0.8, 1.0];
const SEPARATOR_THICKNESS: f64 = 0.5;
const UNSELECTED_TITLE_ALPHA: f64 = 0.45;
const TEXT_ALIGNMENT_CENTER: isize = 1;
const LINE_BREAK_TRUNCATE_TAIL: isize = 4;
const CONTROL_INSTANCE_SIZE: usize = 16;
const NO_SELECTED_ROW: isize = -1;

static PICKERS: Mutex<Option<HashMap<Id, Picker>>> = Mutex::new(None);
static PAGE_CONTROL_CLASS: OnceLock<Class> = OnceLock::new();
static PICKER_VIEW_CLASS: OnceLock<Class> = OnceLock::new();

/// Something a page control or picker shows, in its own points.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Color([f64; 4], Rect),
    /// A round dot filling the rectangle.
    Dot([f64; 4], Rect),
    Text(TextLook, Rect),
}

#[derive(Default)]
struct Picker {
    /// Rows per component, as the data source last reported.
    rows: Vec<isize>,
    selected: Vec<isize>,
    loaded: bool,
}

/// Returns the visual pieces a page control or picker draws, or `None` for other views.
pub fn pieces(view: Id) -> Option<Vec<Piece>> {
    let page_class = picker_class(&PAGE_CONTROL_CLASS, "UIPageControl");
    if page_class != 0 && runtime::is_kind_of(view, page_class) {
        return Some(page_pieces(view));
    }
    let picker_class_id = picker_class(&PICKER_VIEW_CLASS, "UIPickerView");
    if picker_class_id != 0 && runtime::is_kind_of(view, picker_class_id) {
        return Some(picker_pieces(view));
    }
    None
}

/// Registers the `UIPageControl` and `UIPickerView` Objective-C classes and their methods.
pub fn register() {
    let page_control = define_class("UIPageControl", "UIControl", CONTROL_INSTANCE_SIZE);
    methods(
        page_control,
        &[
            ("numberOfPages", pages as usize),
            ("setNumberOfPages:", set_pages as usize),
            ("currentPage", current_page as usize),
            ("setCurrentPage:", set_current_page as usize),
            ("hidesForSinglePage", hides_single as usize),
            ("setHidesForSinglePage:", set_hides_single as usize),
            ("defersCurrentPageDisplay", defers as usize),
            ("setDefersCurrentPageDisplay:", set_defers as usize),
            ("updateCurrentPageDisplay", update_display as usize),
            ("pageIndicatorTintColor", dot_color as usize),
            ("setPageIndicatorTintColor:", set_dot_color as usize),
            ("currentPageIndicatorTintColor", current_dot_color as usize),
            ("setCurrentPageIndicatorTintColor:", set_current_dot_color as usize),
            ("sizeForNumberOfPages:", size_for_pages as usize),
            ("sizeThatFits:", page_size_that_fits as usize),
            ("endTrackingWithTouch:withEvent:", page_end_tracking as usize),
        ],
    );
    let picker_view = define_class("UIPickerView", "UIView", CONTROL_INSTANCE_SIZE);
    methods(
        picker_view,
        &[
            ("initWithFrame:", picker_init_with_frame as usize),
            ("dataSource", source as usize),
            ("setDataSource:", set_source as usize),
            ("delegate", picker_delegate as usize),
            ("setDelegate:", set_picker_delegate as usize),
            ("showsSelectionIndicator", shows_indicator as usize),
            ("setShowsSelectionIndicator:", set_shows_indicator as usize),
            ("numberOfComponents", number_of_components as usize),
            ("numberOfRowsInComponent:", rows_in_component as usize),
            ("reloadAllComponents", reload_all as usize),
            ("reloadComponent:", reload_component as usize),
            ("selectRow:inComponent:animated:", select_row as usize),
            ("selectedRowInComponent:", selected_row as usize),
            ("rowSizeForComponent:", row_size as usize),
            ("sizeThatFits:", picker_size_that_fits as usize),
            ("touchesBegan:withEvent:", ignore_touches as usize),
            ("touchesMoved:withEvent:", ignore_touches as usize),
            ("touchesEnded:withEvent:", picker_touches_ended as usize),
            ("touchesCancelled:withEvent:", ignore_touches as usize),
        ],
    );
}

fn color_of(color: Id, default: [f64; 4]) -> [f64; 4] {
    color_rgba(color).unwrap_or(default)
}

fn size_of(view: Id) -> Size {
    view_state(view).frame.size
}

/// Looks up a class pointer once it exists, retrying while it is still unregistered (`0`).
fn picker_class(cell: &'static OnceLock<Class>, name: &str) -> Class {
    if let Some(&class) = cell.get() {
        return class;
    }
    let class = runtime::class_named(name);
    if class != 0 {
        let _ = cell.set(class);
    }
    class
}

// ----- UIPageControl -----

define_property!(pages, set_pages_raw, "numberOfPages", isize, 0);
define_property!(current_page, set_current_raw, "currentPage", isize, 0);
define_property!(hides_single, set_hides_single, "hidesForSinglePage", bool, false);
define_property!(defers, set_defers, "defersCurrentPageDisplay", bool, false);
define_property!(dot_color, set_dot_color, "pageIndicatorTintColor", id, 0);
define_property!(
    current_dot_color,
    set_current_dot_color,
    "currentPageIndicatorTintColor",
    id,
    0
);

fn clamp_page(page: isize, page_count: isize) -> isize {
    page.clamp(0, (page_count - 1).max(0))
}

/// Returns the page whose dot shows bright, respecting `defersCurrentPageDisplay`.
fn shown_page(this: Id) -> isize {
    if defers(this, 0) {
        property_get(this, "displayedPage").map_or_else(|| current_page(this, 0), |value| value as isize)
    } else {
        current_page(this, 0)
    }
}

extern "C" fn set_current_page(this: Id, selector: Sel, page: isize) {
    set_current_raw(this, selector, clamp_page(page, pages(this, 0)));
    property_set(this, "displayedPage", current_page(this, 0) as u64);
}

extern "C" fn set_pages(this: Id, selector: Sel, count: isize) {
    set_pages_raw(this, selector, count.max(0));
    set_current_page(this, selector, current_page(this, 0));
    controls::own_size_changed(this);
}

extern "C" fn update_display(this: Id, _: Sel) {
    property_set(this, "displayedPage", current_page(this, 0) as u64);
}

fn dots_width(count: isize) -> f64 {
    if count <= 0 {
        0.0
    } else {
        count as f64 * DOT_PITCH - (DOT_PITCH - DOT_DIAMETER)
    }
}

extern "C" fn size_for_pages(_this: Id, _: Sel, count: isize) -> Size {
    Size {
        width: dots_width(count),
        height: PAGE_CONTROL_HEIGHT,
    }
}

extern "C" fn page_size_that_fits(this: Id, _: Sel, _size: Size) -> Size {
    size_for_pages(this, 0, pages(this, 0))
}

/// Returns the page dot rectangles centred within the control bounds.
fn dot_rects(count: isize, size: Size) -> Vec<Rect> {
    let left = (size.width - dots_width(count)) / 2.0;
    let top = (size.height - DOT_DIAMETER) / 2.0;
    (0..count.max(0))
        .map(|i| Rect::new(left + i as f64 * DOT_PITCH, top, DOT_DIAMETER, DOT_DIAMETER))
        .collect()
}

fn page_pieces(this: Id) -> Vec<Piece> {
    let count = pages(this, 0);
    if count == 0 || (count == 1 && hides_single(this, 0)) {
        return Vec::new();
    }
    let shown = shown_page(this);
    let (dim, bright) = (
        color_of(dot_color(this, 0), DEFAULT_DOT_COLOR),
        color_of(current_dot_color(this, 0), DEFAULT_CURRENT_DOT_COLOR),
    );
    dot_rects(count, size_of(this))
        .into_iter()
        .enumerate()
        .map(|(i, rect)| Piece::Dot(if i as isize == shown { bright } else { dim }, rect))
        .collect()
}

/// Computes the page after a tap at `x`: one page toward whichever side of the current dot was tapped.
fn page_after_tap(current: isize, count: isize, x: f64, size: Size) -> isize {
    let Some(dot) = dot_rects(count, size).get(current as usize).copied() else {
        return current;
    };
    let middle = dot.origin.x + DOT_DIAMETER / 2.0;
    clamp_page(if x < middle { current - 1 } else { current + 1 }, count)
}

/// Handles `UIControl` tracking end on a page control: a tap inside advances or steps back one page.
extern "C" fn page_end_tracking(this: Id, _: Sel, tracked_touch: Id, _event: Id) {
    let location = touch::location_in(tracked_touch, this);
    let size = size_of(this);
    if location.x < 0.0 || location.y < 0.0 || location.x >= size.width || location.y >= size.height {
        return;
    }
    let (current, count) = (current_page(this, 0), pages(this, 0));
    let next = page_after_tap(current, count, location.x, size);
    if next != current {
        set_current_raw(this, 0, next);
        if !defers(this, 0) {
            property_set(this, "displayedPage", next as u64);
        }
        runtime::send(this, "sendActionsForControlEvents:", &[VALUE_CHANGED]);
    }
}

// ----- UIPickerView -----

define_property!(source, set_source, "dataSource", assign, 0);
define_property!(picker_delegate, set_picker_delegate, "delegate", assign, 0);
define_property!(
    shows_indicator,
    set_shows_indicator,
    "showsSelectionIndicator",
    bool,
    false
);

fn with_picker<Output>(picker: Id, action: impl FnOnce(&mut Picker) -> Output) -> Output {
    action(
        PICKERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(picker)
            .or_default(),
    )
}

fn ask(receiver: Id, name: &str, args: &[usize]) -> Option<usize> {
    (receiver != 0 && runtime::responds(receiver, name)).then(|| runtime::send(receiver, name, args))
}

/// Asks the picker's delegate for a `CGFloat` metric about `component`.
fn ask_f64(picker: Id, name: &str, component: usize) -> Option<f64> {
    let delegate = picker_delegate(picker, 0);
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(delegate, selector).filter(|_| delegate != 0)?;
    let method: extern "C" fn(Id, Sel, Id, usize) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(method(delegate, selector, picker, component)).filter(|value| value.is_finite())
}

/// Queries the data source for component and row counts (for all components or a single one).
fn load(picker: Id, only: Option<usize>) {
    let data_source = source(picker, 0);
    let components = ask(data_source, "numberOfComponentsInPickerView:", &[picker])
        .map_or(0, |count| count as isize)
        .max(0) as usize;
    let counts: Vec<(usize, isize)> = (0..components)
        .filter(|&component| only.is_none_or(|target| target == component))
        .map(|component| {
            (
                component,
                ask(data_source, "pickerView:numberOfRowsInComponent:", &[picker, component])
                    .map_or(0, |count| count as isize)
                    .max(0),
            )
        })
        .collect();
    with_picker(picker, |state| {
        state.rows.resize(components, 0);
        state.selected.resize(components, 0);
        for (component, rows) in counts {
            state.rows[component] = rows;
            state.selected[component] = state.selected[component].clamp(0, (rows - 1).max(0));
        }
        state.loaded = true;
    });
}

fn ensure_loaded(picker: Id) {
    if !with_picker(picker, |state| state.loaded) {
        load(picker, None);
    }
}

extern "C" fn reload_all(this: Id, _: Sel) {
    load(this, None);
}

extern "C" fn reload_component(this: Id, _: Sel, component: isize) {
    if component >= 0 {
        load(this, Some(component as usize));
    }
}

extern "C" fn number_of_components(this: Id, _: Sel) -> isize {
    ensure_loaded(this);
    with_picker(this, |state| state.rows.len() as isize)
}

extern "C" fn rows_in_component(this: Id, _: Sel, component: isize) -> isize {
    ensure_loaded(this);
    with_picker(this, |state| state.rows.get(component as usize).copied().unwrap_or(0))
}

/// Returns the selected row index in `component`, or `-1` when the component has no rows.
extern "C" fn selected_row(this: Id, _: Sel, component: isize) -> isize {
    ensure_loaded(this);
    with_picker(this, |state| {
        match (
            state.rows.get(component as usize),
            state.selected.get(component as usize),
        ) {
            (Some(&rows), Some(&row)) if rows > 0 => row,
            _ => NO_SELECTED_ROW,
        }
    })
}

/// Selects a row clamped to the component's bounds without notifying the delegate, matching UIKit.
extern "C" fn select_row(this: Id, _: Sel, row: isize, component: isize, _animated: u8) {
    ensure_loaded(this);
    with_picker(this, |state| {
        if let (Some(&rows), Some(selected)) = (
            state.rows.get(component as usize),
            state.selected.get_mut(component as usize),
        ) {
            *selected = row.clamp(0, (rows - 1).max(0));
        }
    });
}

fn row_height(picker: Id, component: usize) -> f64 {
    ask_f64(picker, "pickerView:rowHeightForComponent:", component)
        .filter(|&height| height > 0.0)
        .unwrap_or(ROW_HEIGHT)
}

extern "C" fn row_size(this: Id, _: Sel, component: isize) -> Size {
    let component_columns = columns(this);
    let width = component_columns.get(component as usize).map_or(0.0, |&(_, w)| w);
    Size {
        width,
        height: row_height(this, component.max(0) as usize),
    }
}

extern "C" fn picker_size_that_fits(_this: Id, _: Sel, _size: Size) -> Size {
    PICKER_SIZE
}

/// Returns each component's `(left, width)` from delegate widths or equal shares across the picker.
fn columns(picker: Id) -> Vec<(f64, f64)> {
    let count = with_picker(picker, |state| state.rows.len());
    let size = size_of(picker);
    let share = ((size.width - COMPONENT_GAP * (count as f64 + 1.0)) / count.max(1) as f64).max(0.0);
    let widths: Vec<f64> = (0..count)
        .map(|component| ask_f64(picker, "pickerView:widthForComponent:", component).unwrap_or(share))
        .collect();
    let total: f64 = widths.iter().sum::<f64>() + COMPONENT_GAP * (count as f64 - 1.0).max(0.0);
    let mut x = (size.width - total) / 2.0;
    widths
        .into_iter()
        .map(|width| {
            let column = (x, width);
            x += width + COMPONENT_GAP;
            column
        })
        .collect()
}

fn title(picker: Id, row: isize, component: usize) -> String {
    let delegate = picker_delegate(picker, 0);
    let args = [picker, row as usize, component];
    if let Some(text) = ask(delegate, "pickerView:titleForRow:forComponent:", &args) {
        return if text == 0 { String::new() } else { string::get(text) };
    }
    match ask(delegate, "pickerView:attributedTitleForRow:forComponent:", &args) {
        Some(text) if text != 0 => string::get(runtime::send(text, "string", &[])),
        _ => {
            if ask(
                delegate,
                "pickerView:viewForRow:forComponent:reusingView:",
                &[picker, row as usize, component, 0],
            )
            .is_some()
            {
                controls::not_drawn("UIPickerView row views");
            }
            String::new()
        }
    }
}

/// Returns the centred selection band rectangle for the picker's active row.
fn middle_band(size: Size, height: f64) -> Rect {
    Rect::new(0.0, (size.height - height) / 2.0, size.width, height)
}

fn picker_pieces(this: Id) -> Vec<Piece> {
    ensure_loaded(this);
    let size = size_of(this);
    let (rows, selected) = with_picker(this, |state| (state.rows.clone(), state.selected.clone()));
    let mut output = Vec::new();
    let band = middle_band(size, row_height(this, 0));
    output.push(Piece::Color(
        SEPARATOR_COLOR,
        Rect::new(0.0, band.origin.y, size.width, SEPARATOR_THICKNESS),
    ));
    output.push(Piece::Color(
        SEPARATOR_COLOR,
        Rect::new(
            0.0,
            band.origin.y + band.size.height - SEPARATOR_THICKNESS,
            size.width,
            SEPARATOR_THICKNESS,
        ),
    ));
    for (component, &(left, width)) in columns(this).iter().enumerate() {
        let height = row_height(this, component);
        let middle = (size.height - height) / 2.0;
        let reach = (middle / height).ceil() as isize + 1;
        for offset in -reach..=reach {
            let row = selected[component] + offset;
            let top = middle + offset as f64 * height;
            if row < 0 || row >= rows[component] || top + height <= 0.0 || top >= size.height {
                continue;
            }
            let text = title(this, row, component);
            if text.is_empty() {
                continue;
            }
            let look = TextLook {
                text,
                font: (controls::font_name_and_size(0).0, TITLE_SIZE),
                color: [0.0, 0.0, 0.0, if offset == 0 { 1.0 } else { UNSELECTED_TITLE_ALPHA }],
                shadow: None,
                alignment: TEXT_ALIGNMENT_CENTER,
                line_break: LINE_BREAK_TRUNCATE_TAIL,
                lines: 1,
                size: (width, height),
                minimum_font_size: None,
            };
            output.push(Piece::Text(look, Rect::new(left, top, width, height)));
        }
    }
    output
}

/// Returns `(component, row)` for a tap at `location` when it lands on a non-selected row.
fn tapped_row(
    component_columns: &[(f64, f64)],
    rows: &[isize],
    selected: &[isize],
    heights: &[f64],
    size: Size,
    location: Point,
) -> Option<(usize, isize)> {
    let component = component_columns
        .iter()
        .position(|&(left, width)| location.x >= left && location.x < left + width)?;
    let height = heights[component];
    let middle = (size.height - height) / 2.0;
    let offset = ((location.y - middle) / height).floor() as isize;
    let row = selected[component] + offset;
    (offset != 0 && row >= 0 && row < rows[component]).then_some((component, row))
}

extern "C" fn picker_touches_ended(this: Id, _: Sel, touches: Id, _event: Id) {
    let lifted_touch = runtime::send(touches, "anyObject", &[]);
    let location = touch::location_in(lifted_touch, this);
    ensure_loaded(this);
    let (rows, selected) = with_picker(this, |state| (state.rows.clone(), state.selected.clone()));
    let heights: Vec<f64> = (0..rows.len()).map(|component| row_height(this, component)).collect();
    if let Some((component, row)) = tapped_row(&columns(this), &rows, &selected, &heights, size_of(this), location) {
        with_picker(this, |state| state.selected[component] = row);
        ask(
            picker_delegate(this, 0),
            "pickerView:didSelectRow:inComponent:",
            &[this, row as usize, component],
        );
    }
}

extern "C" fn ignore_touches(_this: Id, _: Sel, _touches: Id, _event: Id) {}

extern "C" fn picker_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let view_class = runtime::class_named("UIView"); // before taking the lock: it locks too
                                                     // Keep lookup in its own statement so the runtime lock drops before invoking the initializer.
    let implementation = runtime::lock().lookup(view_class, selector);
    if let Some(implementation) = implementation {
        let init: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
        init(this, selector, frame);
    }
    // A picker takes touches (UIView's default).
    property_set(this, "userInteraction", 1);
    this
}

#[cfg(test)]
mod tests {
    use super::super::views::send_rect;
    use super::*;
    use crate::loader::run;

    /// Dots are centred and a tap moves one page toward its side of the current dot, never past the ends.
    #[test]
    fn page_taps_move_one_page_toward_their_side() {
        let size = Size {
            width: 100.0,
            height: 36.0,
        };
        let dots = dot_rects(3, size);
        assert_eq!(dots[0], Rect::new(100.0 / 2.0 - 39.0 / 2.0, 14.5, 7.0, 7.0));
        assert_eq!(dots[2].origin.x + DOT_DIAMETER - dots[0].origin.x, 39.0);
        assert_eq!(page_after_tap(1, 3, 10.0, size), 0);
        assert_eq!(page_after_tap(1, 3, 90.0, size), 2);
        assert_eq!(page_after_tap(2, 3, 90.0, size), 2);
        assert_eq!(page_after_tap(0, 3, 0.0, size), 0);
        assert_eq!(clamp_page(7, 3), 2);
        assert_eq!(clamp_page(-1, 0), 0);
    }

    /// A tap lands on the row above or below the selected one; the selected row and out-of-range rows do not count.
    #[test]
    fn picker_taps_find_their_row() {
        let size = Size {
            width: 320.0,
            height: 216.0,
        };
        let component_columns = [(8.0, 148.0), (164.0, 148.0)];
        let (rows, selected, heights) = ([10, 3], [5, 0], [32.0, 32.0]);
        let middle = (216.0 - 32.0) / 2.0;
        let tap = |x: f64, y: f64| tapped_row(&component_columns, &rows, &selected, &heights, size, Point { x, y });
        assert_eq!(tap(50.0, middle + 40.0), Some((0, 6)));
        assert_eq!(tap(50.0, middle - 70.0), Some((0, 2)));
        assert_eq!(tap(50.0, middle + 10.0), None, "the selected row");
        assert_eq!(tap(200.0, middle - 10.0), None, "above row 0");
        assert_eq!(tap(200.0, middle + 33.0), Some((1, 1)));
        assert_eq!(tap(2.0, middle + 40.0), None, "between components");
    }

    /// Making a picker runs `UIView`'s initializer without holding the runtime lock.
    #[test]
    fn pickers_can_be_made() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let picker = runtime::send(runtime::class_named("UIPickerView"), "alloc", &[]);
            send_rect(picker, "initWithFrame:", Rect::new(0.0, 0.0, 320.0, 216.0));
            let _ = sender.send(property_get(picker, "userInteraction"));
        });
        let touches = receiver
            .recv_timeout(std::time::Duration::from_millis(500))
            .expect("the picker is made");
        assert_eq!(touches, Some(1));
    }
}
