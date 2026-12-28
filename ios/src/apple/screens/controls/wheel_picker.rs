//! `UIPickerView`: wheels of rows that a finger turns, and that come to rest on one.
//!
//! Used by `super::register`, and by `screens::pickers::pieces` for what a picker draws. Uses
//! `super::{fonts, helpers, scroll_motion, wheel_motion}`, `core_data::{attributed, run_loop, string}`,
//! `graphics::{drawing, geometry, pictures}`, `screens::{pickers, touch}`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! A turn made by the player tells the delegate once the wheel rests; one the game makes doesn't, and
//! counts as chosen at once. Rows are titles drawn by the picker, or views the delegate gives, which
//! become its subviews while they are in sight.
//!
//! Main parts, in order: `Wheel` and `Picker`, `register`, asking the game, the chosen row, turning
//! by itself, turning by finger, laying out row views, drawing, and tests.

use std::collections::HashMap;
use std::sync::Mutex;

use super::fonts::font_name_and_size;
use super::helpers::{self, set_frame, tell};
use super::scroll_motion::frame_delay;
use super::wheel_motion::{Ends, Motion};
use crate::apple::core_data::{attributed, run_loop, string};
use crate::apple::graphics::drawing::render::pieces::Piece;
use crate::apple::graphics::drawing::{color_rgba, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::pictures;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const ROW_HEIGHT: f64 = 32.0;
const PICKER_SIZE: Size = Size {
    width: 320.0,
    height: 216.0,
};
/// Space at each side of a picker and between adjacent components.
const COMPONENT_GAP: f64 = 8.0;
const TITLE_SIZE: f64 = 21.0;
const SEPARATOR_COLOR: Shade = ([0.78, 0.78, 0.8, 1.0], [0.33, 0.33, 0.345, 0.6]);
const SEPARATOR_THICKNESS: f64 = 0.5;
const TITLE_COLOR: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const UNSELECTED_TITLE_ALPHA: f64 = 0.45;
const TEXT_ALIGNMENT_CENTER: isize = 1;
const LINE_BREAK_TRUNCATE_TAIL: isize = 4;
const NO_SELECTED_ROW: isize = -1;

static PICKERS: Mutex<Option<HashMap<Id, Picker>>> = Mutex::new(None);

#[derive(Default, Clone)]
struct Wheel {
    rows: isize,
    selected: isize,
    motion: Motion,
    /// The delegate's views in sight, by row.
    views: HashMap<isize, Id>,
}

impl Wheel {
    fn ends(&self) -> Ends {
        (0, (self.rows - 1).max(0))
    }

    fn within(&self, row: isize) -> isize {
        row.clamp(0, self.ends().1)
    }
}

#[derive(Default)]
struct Picker {
    wheels: Vec<Wheel>,
    loaded: bool,
    ticking: bool,
}

/// Registers `UIPickerView`.
pub(super) fn register() {
    let class = helpers::view_class("UIPickerView", "UIView");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("dataSource", source as usize),
            ("setDataSource:", set_source as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("showsSelectionIndicator", shows_indicator as usize),
            ("setShowsSelectionIndicator:", set_shows_indicator as usize),
            ("numberOfComponents", number_of_components as usize),
            ("numberOfRowsInComponent:", rows_in_component as usize),
            ("reloadAllComponents", reload_all as usize),
            ("reloadComponent:", reload_component as usize),
            ("selectRow:inComponent:animated:", select_row as usize),
            ("selectedRowInComponent:", selected_row as usize),
            ("rowSizeForComponent:", row_size as usize),
            ("viewForRow:forComponent:", view_for_row as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("layoutSubviews", layout as usize),
            ("touchesBegan:withEvent:", touches_began as usize),
            ("touchesMoved:withEvent:", touches_moved as usize),
            ("touchesEnded:withEvent:", touches_ended as usize),
            ("touchesCancelled:withEvent:", touches_cancelled as usize),
        ],
    );
    runtime::on_object_finished(forget);
}

fn forget(object: Id) {
    let mut all = PICKERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(all) = all.as_mut() {
        all.remove(&object);
    }
}

define_property!(source, set_source_raw, "dataSource", assign, 0);
define_property!(delegate, set_delegate_raw, "delegate", assign, 0);
define_property!(
    shows_indicator,
    set_shows_indicator,
    "showsSelectionIndicator",
    bool,
    false
);

/// Runs `action` on a picker's state. It must not send messages: the table is locked meanwhile.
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

fn with_wheel<Output>(picker: Id, component: usize, action: impl FnOnce(&mut Wheel) -> Output) -> Option<Output> {
    with_picker(picker, |state| state.wheels.get_mut(component).map(action))
}

fn wheels_of(picker: Id) -> Vec<Wheel> {
    ensure_loaded(picker);
    with_picker(picker, |state| state.wheels.clone())
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    helpers::super_init_frame(this, "UIView", frame);
    // A picker takes touches (UIView's default).
    property_set(this, "userInteraction", 1);
    this
}

extern "C" fn set_source(this: Id, selector: Sel, value: Id) {
    set_source_raw(this, selector, value);
    asks_anew(this);
}

extern "C" fn set_delegate(this: Id, selector: Sel, value: Id) {
    set_delegate_raw(this, selector, value);
    asks_anew(this);
}

/// The game is asked again when its answers are next needed, so not while it still sets itself up.
fn asks_anew(picker: Id) {
    with_picker(picker, |state| state.loaded = false);
    changed(picker);
}

fn changed(picker: Id) {
    runtime::send(picker, "setNeedsLayout", &[]);
    pictures::draw_soon();
}

// ----- Asking the game -----

/// Asks the picker's delegate for a `CGFloat` metric about `component`.
fn ask_f64(picker: Id, name: &str, component: usize) -> Option<f64> {
    let delegate = delegate(picker, 0);
    let selector = runtime::sel(name);
    let implementation = runtime::imp_to_tell(delegate, selector).filter(|_| delegate != 0)?;
    let method: extern "C" fn(Id, Sel, Id, usize) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(method(delegate, selector, picker, component)).filter(|value| value.is_finite())
}

/// Queries the data source for component and row counts (for all components or a single one).
fn load(picker: Id, only: Option<usize>) {
    let data_source = source(picker, 0);
    let components = tell(data_source, "numberOfComponentsInPickerView:", &[picker])
        .map_or(0, |count| count as isize)
        .max(0) as usize;
    let counts: Vec<(usize, isize)> = (0..components)
        .filter(|&component| only.is_none_or(|target| target == component))
        .map(|component| {
            let rows = tell(data_source, "pickerView:numberOfRowsInComponent:", &[picker, component]);
            (component, rows.map_or(0, |count| count as isize).max(0))
        })
        .collect();
    // Row views may show something else now: they are asked for again.
    let old_views = with_picker(picker, |state| {
        let mut old_views = Vec::new();
        let gone = state.wheels.len().min(components);
        for wheel in state.wheels.drain(gone..) {
            old_views.extend(wheel.views.into_values());
        }
        state.wheels.resize(components, Wheel::default());
        for (component, rows) in counts {
            let wheel = &mut state.wheels[component];
            wheel.rows = rows;
            let selected = wheel.within(wheel.selected);
            if selected != wheel.selected || wheel.motion.goal().is_some_and(|row| row >= rows) {
                wheel.motion.stand_on(selected);
            }
            wheel.selected = selected;
            old_views.extend(std::mem::take(&mut wheel.views).into_values());
        }
        state.loaded = true;
        old_views
    });
    for view in old_views {
        runtime::send(view, "removeFromSuperview", &[]);
    }
}

fn ensure_loaded(picker: Id) {
    if !with_picker(picker, |state| state.loaded) {
        load(picker, None);
    }
}

extern "C" fn reload_all(this: Id, _: Sel) {
    load(this, None);
    changed(this);
}

extern "C" fn reload_component(this: Id, _: Sel, component: isize) {
    if component >= 0 {
        ensure_loaded(this);
        load(this, Some(component as usize));
        changed(this);
    }
}

extern "C" fn number_of_components(this: Id, _: Sel) -> isize {
    ensure_loaded(this);
    with_picker(this, |state| state.wheels.len() as isize)
}

extern "C" fn rows_in_component(this: Id, _: Sel, component: isize) -> isize {
    ensure_loaded(this);
    with_wheel(this, component as usize, |wheel| wheel.rows).unwrap_or(0)
}

fn row_height(picker: Id, component: usize) -> f64 {
    ask_f64(picker, "pickerView:rowHeightForComponent:", component)
        .filter(|&height| height >= 1.0)
        .unwrap_or(ROW_HEIGHT)
}

/// Returns each component's `(left, width)` from delegate widths or equal shares across the picker.
fn columns(picker: Id) -> Vec<(f64, f64)> {
    let count = with_picker(picker, |state| state.wheels.len());
    let size = helpers::frame_of(picker).size;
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

extern "C" fn row_size(this: Id, _: Sel, component: isize) -> Size {
    ensure_loaded(this);
    let width = columns(this).get(component as usize).map_or(0.0, |&(_, width)| width);
    Size {
        width,
        height: row_height(this, component.max(0) as usize),
    }
}

extern "C" fn size_that_fits(_this: Id, _: Sel, _size: Size) -> Size {
    PICKER_SIZE
}

extern "C" fn intrinsic_size(_this: Id, _: Sel) -> Size {
    PICKER_SIZE
}

// ----- The chosen row -----

/// Returns the selected row index in `component`, or `-1` when the component has no rows.
extern "C" fn selected_row(this: Id, _: Sel, component: isize) -> isize {
    ensure_loaded(this);
    with_wheel(this, component as usize, |wheel| {
        if wheel.rows > 0 {
            wheel.selected
        } else {
            NO_SELECTED_ROW
        }
    })
    .unwrap_or(NO_SELECTED_ROW)
}

/// Selects a row clamped to the component's bounds without notifying the delegate, matching UIKit.
extern "C" fn select_row(this: Id, _: Sel, row: isize, component: isize, animated: u8) {
    ensure_loaded(this);
    let in_window = runtime::send(this, "window", &[]) != 0;
    with_wheel(this, component as usize, |wheel| {
        // A row it doesn't have changes nothing.
        if wheel.within(row) != row {
            return;
        }
        wheel.selected = wheel.within(row);
        if animated != 0 && in_window {
            wheel.motion.slide_to(wheel.selected, run_loop::media_time());
        } else {
            wheel.motion.stand_on(wheel.selected);
        }
    });
    keep_turning(this);
    changed(this);
}

// ----- Turning by itself -----

/// Starts the picker's clock, unless it already runs or nothing turns.
fn keep_turning(picker: Id) {
    let starts = with_picker(picker, |state| {
        let starts = !state.ticking && state.wheels.iter().any(|wheel| wheel.motion.is_turning());
        state.ticking |= starts;
        starts
    });
    if starts {
        next_turn(picker);
    }
}

fn next_turn(picker: Id) {
    // The clock holds the picker, so it cannot be gone when it strikes.
    runtime::send(picker, "retain", &[]);
    let strike = move || {
        turn_wheels(picker);
        runtime::send(picker, "release", &[]);
    };
    run_loop::post_after(frame_delay(), Box::new(strike));
}

fn turn_wheels(picker: Id) {
    let now = run_loop::media_time();
    let (rested, goes_on) = with_picker(picker, |state| {
        let mut rows = Vec::new();
        for (component, wheel) in state.wheels.iter_mut().enumerate() {
            if let Some(rested) = wheel.motion.step(now).filter(|rested| rested.by_player) {
                wheel.selected = rested.row;
                rows.push((component, rested.row));
            }
        }
        state.ticking = state.wheels.iter().any(|wheel| wheel.motion.is_turning());
        (rows, state.ticking)
    });
    changed(picker);
    if goes_on {
        next_turn(picker);
    }
    for (component, row) in rested {
        let arguments = [picker, row as usize, component];
        tell(delegate(picker, 0), "pickerView:didSelectRow:inComponent:", &arguments);
    }
}

// ----- Turning by finger -----

fn touch_place(picker: Id, touches: Id) -> Point {
    touch::location_in(runtime::send(touches, "anyObject", &[]), picker)
}

fn column_at(columns: &[(f64, f64)], x: f64) -> Option<usize> {
    columns.iter().position(|&(left, width)| x >= left && x < left + width)
}

extern "C" fn touches_began(this: Id, _: Sel, touches: Id, _event: Id) {
    ensure_loaded(this);
    let place = touch_place(this, touches);
    let Some(component) = column_at(&columns(this), place.x) else {
        return;
    };
    let now = run_loop::media_time();
    with_wheel(this, component, |wheel| {
        // A wheel without rows has nothing to rest on.
        if wheel.rows > 0 {
            wheel.motion.touch(place.y, now);
        }
    });
}

/// The wheel a finger is on.
fn held_wheel(picker: Id) -> Option<usize> {
    with_picker(picker, |state| {
        state.wheels.iter().position(|wheel| wheel.motion.is_held())
    })
}

extern "C" fn touches_moved(this: Id, _: Sel, touches: Id, _event: Id) {
    let Some(component) = held_wheel(this) else {
        return;
    };
    let place = touch_place(this, touches);
    let height = row_height(this, component);
    let now = run_loop::media_time();
    with_wheel(this, component, |wheel| {
        wheel.motion.drag(place.y, height, wheel.ends(), now);
    });
    changed(this);
}

extern "C" fn touches_ended(this: Id, _: Sel, touches: Id, _event: Id) {
    let Some(component) = held_wheel(this) else {
        return;
    };
    let place = touch_place(this, touches);
    let (height, middle) = (row_height(this, component), helpers::frame_of(this).size.height / 2.0);
    let now = run_loop::media_time();
    with_wheel(this, component, |wheel| {
        wheel.motion.let_go(place.y, middle, height, wheel.ends(), now);
    });
    keep_turning(this);
}

extern "C" fn touches_cancelled(this: Id, _: Sel, _touches: Id, _event: Id) {
    let Some(component) = held_wheel(this) else {
        return;
    };
    let now = run_loop::media_time();
    with_wheel(this, component, |wheel| wheel.motion.cancel(wheel.ends(), now));
    keep_turning(this);
}

// ----- Rows -----

/// The rows in sight of a wheel, each with its top.
fn rows_in_sight(wheel: &Wheel, height: f64, size: Size) -> impl Iterator<Item = (isize, f64)> {
    let middle = (size.height - height) / 2.0;
    let reach = (middle.max(0.0) / height).ceil() as isize + 1;
    let (turned, rows) = (wheel.motion.place, wheel.rows);
    let nearest = turned.round() as isize;
    (nearest.saturating_sub(reach).max(0)..=nearest.saturating_add(reach).min(rows - 1))
        .map(move |row| (row, middle + (row as f64 - turned) * height))
        .filter(move |&(_, top)| top + height > 0.0 && top < size.height)
}

/// Puts the delegate's row views where their rows are, asking for those that came into sight.
extern "C" fn layout(this: Id, _: Sel) {
    const GIVES_VIEWS: &str = "pickerView:viewForRow:forComponent:reusingView:";
    let delegate = delegate(this, 0);
    let wheels = wheels_of(this);
    if delegate == 0 || !runtime::responds(delegate, GIVES_VIEWS) {
        return;
    }
    let size = helpers::frame_of(this).size;
    for (component, ((left, width), wheel)) in columns(this).into_iter().zip(wheels).enumerate() {
        let height = row_height(this, component);
        let in_sight: Vec<(isize, f64)> = rows_in_sight(&wheel, height, size).collect();
        let mut left_over = wheel.views;
        let mut shown = HashMap::new();
        for &(row, _) in &in_sight {
            if let Some(view) = left_over.remove(&row) {
                shown.insert(row, view);
            }
        }
        let mut spare: Vec<Id> = left_over.into_values().collect();
        for &(row, _) in &in_sight {
            if shown.contains_key(&row) {
                continue;
            }
            let old = spare.pop().unwrap_or(0);
            let view = runtime::send(delegate, GIVES_VIEWS, &[this, row as usize, component, old]);
            if old != 0 && old != view {
                runtime::send(old, "removeFromSuperview", &[]);
            }
            if view != 0 {
                if runtime::send(view, "superview", &[]) != this {
                    runtime::send(this, "addSubview:", &[view]);
                }
                shown.insert(row, view);
            }
        }
        for view in spare {
            runtime::send(view, "removeFromSuperview", &[]);
        }
        for (row, top) in in_sight {
            if let Some(&view) = shown.get(&row) {
                set_frame(
                    view,
                    view_place(helpers::frame_of(view).size, Rect::new(left, top, width, height)),
                );
            }
        }
        with_wheel(this, component, |wheel| wheel.views = shown);
    }
}

/// A row view keeps the size the game gave it, in the middle of its row; one without a size fills it.
fn view_place(own: Size, row: Rect) -> Rect {
    if own.width <= 0.0 || own.height <= 0.0 {
        return row;
    }
    Rect::new(
        row.origin.x + (row.size.width - own.width) / 2.0,
        row.origin.y + (row.size.height - own.height) / 2.0,
        own.width,
        own.height,
    )
}

extern "C" fn view_for_row(this: Id, _: Sel, row: isize, component: isize) -> Id {
    with_wheel(this, component as usize, |wheel| wheel.views.get(&row).copied())
        .flatten()
        .unwrap_or(0)
}

/// A row's text and its own color, when the delegate gives them.
fn title(picker: Id, row: isize, component: usize) -> Option<(String, Option<[f64; 4]>)> {
    let delegate = delegate(picker, 0);
    let arguments = [picker, row as usize, component];
    let fancy = tell(delegate, "pickerView:attributedTitleForRow:forComponent:", &arguments);
    if let Some(text) = fancy.filter(|&text| text != 0) {
        return Some((
            attributed::text(text),
            color_rgba(attributed::attribute(text, "NSColor")),
        ));
    }
    let plain = tell(delegate, "pickerView:titleForRow:forComponent:", &arguments);
    plain.filter(|&text| text != 0).map(|text| (string::get(text), None))
}

/// What a picker draws itself: the lines around the chosen row, and titles.
pub(in crate::apple::screens) fn pieces(this: Id) -> Vec<Piece> {
    let wheels = wheels_of(this);
    let size = helpers::frame_of(this).size;
    let band = if wheels.is_empty() {
        ROW_HEIGHT
    } else {
        row_height(this, 0)
    };
    let top = (size.height - band) / 2.0;
    let line = |y: f64| {
        Piece::Color(
            shade(SEPARATOR_COLOR),
            Rect::new(0.0, y, size.width, SEPARATOR_THICKNESS),
        )
    };
    let mut output = vec![line(top), line(top + band - SEPARATOR_THICKNESS)];
    let delegate = delegate(this, 0);
    if delegate != 0 && runtime::responds(delegate, "pickerView:viewForRow:forComponent:reusingView:") {
        return output;
    }
    for (component, ((left, width), wheel)) in columns(this).into_iter().zip(wheels).enumerate() {
        let height = row_height(this, component);
        for (row, top) in rows_in_sight(&wheel, height, size) {
            let Some((text, color)) = title(this, row, component).filter(|(text, _)| !text.is_empty()) else {
                continue;
            };
            let mut color = color.unwrap_or(shade(TITLE_COLOR));
            // A row gets its full color as it comes to the middle.
            let away = (row as f64 - wheel.motion.place).abs().min(1.0);
            color[3] *= 1.0 - away * (1.0 - UNSELECTED_TITLE_ALPHA);
            let look = TextLook {
                text,
                font: (font_name_and_size(0).0, TITLE_SIZE),
                color,
                shadow: None,
                alignment: TEXT_ALIGNMENT_CENTER,
                line_break: LINE_BREAK_TRUNCATE_TAIL,
                lines: 1,
                size: (width, height),
                minimum_font_size: None,
                rich: None,
            };
            output.push(Piece::Text(look, Rect::new(left, top, width, height)));
        }
    }
    output
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple::shared::properties::property_get;
    use crate::loader::run;

    /// A tap turns the wheel to the row it lands on; places without a row do not count.
    #[own_test]
    fn picker_taps_find_their_row() {
        let middle = PICKER_SIZE.height / 2.0;
        let tap = |row: isize, rows: isize, y: f64| {
            let mut motion = Motion::default();
            motion.stand_on(row);
            motion.touch(y, 0.0);
            motion.let_go(y, middle, ROW_HEIGHT, (0, rows - 1), 0.05);
            motion.goal()
        };
        assert_eq!(tap(5, 10, middle + 24.0), Some(6));
        assert_eq!(tap(5, 10, middle - 86.0), Some(2));
        assert_eq!(tap(5, 10, middle - 6.0), None, "the chosen row");
        assert_eq!(tap(0, 3, middle - 26.0), None, "above row 0");
        assert_eq!(tap(0, 3, middle + 17.0), Some(1));
        assert_eq!(
            column_at(&[(8.0, 148.0), (164.0, 148.0)], 160.0),
            None,
            "between components"
        );
    }

    /// Making a picker runs `UIView`'s initializer without holding the runtime lock.
    #[own_test]
    fn pickers_can_be_made() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let picker = helpers::new_view_named("UIPickerView", Rect::new(0.0, 0.0, 320.0, 216.0));
            let _ = sender.send(property_get(picker, "userInteraction"));
        });
        let touches = receiver
            .recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT)
            .expect("the picker is made");
        assert_eq!(touches, Some(1));
    }
}
