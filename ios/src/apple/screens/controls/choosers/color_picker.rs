//! `UIColorPickerViewController`: a grid of colors, a spectrum and three sliders, with the alpha below.
//!
//! Used by `super` and, as a class, by `super::color_well`. Uses `super::{on, part, clear_parts}`,
//! `controls::helpers`, `graphics`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Choosing tells the delegate at once, saying whether the finger still moves. The screen is built once for
//! its mode, so that a slider being dragged stays in place.
//!
//! Main parts, in order: `register`, the settings, building the screen, and choosing.

use super::{clear_parts, on, part, TOUCH_UP_INSIDE, VALUE_CHANGED};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_flag, get_id, set_frame, tell, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::views::load_default_view;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SIDE: f64 = 16.0;
const TOP: f64 = 104.0;
/// The screen's three ways of choosing, by the segment that shows each.
const GRID: u64 = 0;
const SPECTRUM: u64 = 1;
const SLIDERS: u64 = 2;
const GRID_SIZE: (usize, usize) = (12, 10);
const SPECTRUM_SIZE: (usize, usize) = (24, 16);
/// `UIGestureRecognizerStateEnded`.
const ENDED: usize = 3;

pub(super) fn register() {
    let picker = define_class("UIColorPickerViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        picker,
        &[
            ("loadView", load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("selectedColor", selected as usize),
            ("setSelectedColor:", set_selected as usize),
            ("supportsAlpha", alpha as usize),
            ("setSupportsAlpha:", set_alpha as usize),
            ("supportsEyedropper", eyedropper as usize),
            ("setSupportsEyedropper:", set_eyedropper as usize),
            ("maximumLinearExposure", exposure as usize),
            ("setMaximumLinearExposure:", set_exposure as usize),
            ("gamebridgeColorMode:", mode_changed as usize),
            ("gamebridgeColorCell:", cell_tapped as usize),
            ("gamebridgeColorDragged:", dragged as usize),
            ("gamebridgeColorSlid:", slid as usize),
            ("gamebridgeColorClose:", close as usize),
        ],
    );
}

// ----- Settings -----

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn selected(this: Id, _: Sel) -> Id {
    match get_id(this, "selectedColor") {
        0 => colored([0.0, 0.0, 0.0, 1.0]),
        own => own,
    }
}

extern "C" fn set_selected(this: Id, _: Sel, color: Id) {
    property_set_object(this, "selectedColor", color);
    show_choice(this);
}

extern "C" fn alpha(this: Id, _: Sel) -> bool {
    get_flag(this, "supportsAlpha", true)
}

extern "C" fn set_alpha(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsAlpha", value.into());
    property_set(this, "builtWidth", 0);
}

extern "C" fn eyedropper(this: Id, _: Sel) -> bool {
    get_flag(this, "supportsEyedropper", true)
}

extern "C" fn set_eyedropper(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsEyedropper", value.into());
}

extern "C" fn exposure(this: Id, _: Sel) -> f64 {
    property_get(this, "maximumLinearExposure").map_or(1.0, f64::from_bits)
}

extern "C" fn set_exposure(this: Id, _: Sel, value: f64) {
    property_set(this, "maximumLinearExposure", value.to_bits());
}

// ----- The screen -----

extern "C" fn load(this: Id, _: Sel) {
    load_default_view(this);
    let view = runtime::send(this, "view", &[]);
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(view, "setBackgroundColor:", &[white]);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let width = frame_of(view).size.width;
    if property_get(this, "builtWidth") != Some(width.to_bits()) {
        property_set(this, "builtWidth", width.to_bits());
        build(this);
    }
}

fn chosen(this: Id) -> [f64; 4] {
    color_rgba(selected(this, 0)).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

/// The color of a cell of the grid or the spectrum.
fn cell_color(mode: u64, column: usize, row: usize) -> [f64; 4] {
    let (columns, rows) = if mode == SPECTRUM { SPECTRUM_SIZE } else { GRID_SIZE };
    // The grid's first row is grays, from white to black.
    if mode == GRID && row == 0 {
        let gray = 1.0 - column as f64 / (columns - 1) as f64;
        return [gray, gray, gray, 1.0];
    }
    let hue = column as f64 / columns as f64;
    let (row, rows) = if mode == GRID { (row - 1, rows - 1) } else { (row, rows) };
    let down = row as f64 / (rows - 1) as f64;
    // Dark at the top, full in the middle, pale at the bottom.
    let (strength, light) = match mode {
        GRID => (1.0 - (down - 0.55).max(0.0) * 1.9, 0.3 + (down * 1.4).min(0.7)),
        _ => (1.0 - down, 1.0),
    };
    let channel = |shift: f64| {
        let place = (hue * 6.0 + shift).rem_euclid(6.0);
        let full = place.min(4.0 - place).clamp(0.0, 1.0);
        light * (1.0 - strength * (1.0 - full))
    };
    [channel(2.0), channel(0.0), channel(4.0), 1.0]
}

fn label(parent: Id, frame: Rect, text: &str) -> Id {
    let made = part(parent, "UILabel", frame);
    runtime::send(made, "setText:", &[string::hand_out(text)]);
    made
}

fn set_value(slider: Id, value: f64) {
    let selector = runtime::sel("setValue:");
    if let Some(found) = runtime::imp_for(slider, selector) {
        // SAFETY: `-setValue:` of a slider takes a float.
        let set: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(found) };
        set(slider, selector, value as f32);
    }
}

fn value_of(slider: Id) -> f64 {
    let selector = runtime::sel("value");
    runtime::imp_for(slider, selector).map_or(0.0, |found| {
        // SAFETY: `-value` of a slider answers a float.
        let value: extern "C" fn(Id, Sel) -> f32 = unsafe { std::mem::transmute(found) };
        f64::from(value(slider, selector))
    })
}

fn slider(this: Id, view: Id, top: f64, width: f64, name: &str, channel: usize) {
    label(view, Rect::new(SIDE, top, 96.0, 20.0), name);
    let frame = Rect::new(SIDE, top + 20.0, width - 2.0 * SIDE - 56.0, 32.0);
    let made = part(view, "UISlider", frame);
    property_set(made, "channel", channel as u64);
    set_value(made, chosen(this)[channel]);
    on(made, this, "gamebridgeColorSlid:", VALUE_CHANGED);
    let number = label(view, Rect::new(width - SIDE - 48.0, top + 26.0, 48.0, 20.0), "");
    property_set(this, NUMBERS[channel], number as u64);
}

/// Under what the labels beside the four sliders are kept.
const NUMBERS: [&str; 4] = ["redNumber", "greenNumber", "blueNumber", "alphaNumber"];

fn build(this: Id) {
    let view = runtime::send(this, "view", &[]);
    clear_parts(view);
    for key in NUMBERS {
        property_set(this, key, 0);
    }
    let width = frame_of(view).size.width;
    let title = match runtime::send(this, "title", &[]) {
        0 => string::hand_out("Colors"),
        own => own,
    };
    let heading = label(view, Rect::new(56.0, 16.0, width - 112.0, 24.0), "");
    runtime::send(heading, "setText:", &[title]);
    runtime::send(heading, "setTextAlignment:", &[1]);
    let shut = part(view, "UIButton", Rect::new(width - 48.0, 10.0, 36.0, 36.0));
    let cross = string::hand_out("xmark");
    let picture = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[cross]);
    runtime::send(shut, "setImage:forState:", &[picture, 0]);
    on(shut, this, "gamebridgeColorClose:", TOUCH_UP_INSIDE);

    let mode = property_get(this, "mode").unwrap_or(GRID);
    let names: Vec<Id> = ["Grid", "Spectrum", "Sliders"]
        .iter()
        .map(|&name| string::hand_out(name))
        .collect();
    let made = runtime::send(runtime::class_named("UISegmentedControl"), "alloc", &[]);
    let choice = runtime::send(made, "initWithItems:", &[collections::array_autoreleased(&names)]);
    set_frame(choice, Rect::new(SIDE, 56.0, width - 2.0 * SIDE, 32.0));
    property_set(choice, "chooserManaged", 1);
    runtime::send(choice, "setSelectedSegmentIndex:", &[mode as usize]);
    on(choice, this, "gamebridgeColorMode:", VALUE_CHANGED);
    runtime::send(view, "addSubview:", &[choice]);
    counted::autorelease(choice);

    let below = if mode == SLIDERS {
        for (channel, name) in ["Red", "Green", "Blue"].iter().enumerate() {
            slider(this, view, TOP + channel as f64 * 56.0, width, name, channel);
        }
        TOP + 3.0 * 56.0
    } else {
        build_cells(this, view, mode, width)
    };
    let mut bottom = below + 12.0;
    if alpha(this, 0) {
        slider(this, view, bottom, width, "Opacity", 3);
        bottom += 56.0;
    }
    let swatch = part(view, "UIView", Rect::new(SIDE, bottom + 8.0, 64.0, 64.0));
    send_struct(runtime::send(swatch, "layer", &[]), "setCornerRadius:", 12.0f64);
    property_set(this, "swatch", swatch as u64);
    show_choice(this);
}

/// The cells of the grid or the spectrum; says where they end.
fn build_cells(this: Id, view: Id, mode: u64, width: f64) -> f64 {
    let (columns, rows) = if mode == SPECTRUM { SPECTRUM_SIZE } else { GRID_SIZE };
    let wide = (width - 2.0 * SIDE) / columns as f64;
    let tall = if mode == SPECTRUM { wide } else { wide.min(32.0) };
    let area = part(
        view,
        "UIView",
        Rect::new(SIDE, TOP, wide * columns as f64, tall * rows as f64),
    );
    send_struct(runtime::send(area, "layer", &[]), "setCornerRadius:", 8.0f64);
    runtime::send(area, "setClipsToBounds:", &[1]);
    for row in 0..rows {
        for column in 0..columns {
            let frame = Rect::new(column as f64 * wide, row as f64 * tall, wide, tall);
            let cell = part(area, "UIButton", frame);
            runtime::send(cell, "setBackgroundColor:", &[colored(cell_color(mode, column, row))]);
            property_set(cell, "cell", (row * columns + column) as u64);
            on(cell, this, "gamebridgeColorCell:", TOUCH_UP_INSIDE);
        }
    }
    let pan = runtime::send(runtime::class_named("UIPanGestureRecognizer"), "alloc", &[]);
    let pan = runtime::send(
        pan,
        "initWithTarget:action:",
        &[this, runtime::sel("gamebridgeColorDragged:")],
    );
    runtime::send(area, "addGestureRecognizer:", &[pan]);
    counted::release(pan);
    property_set(this, "cellWidth", wide.to_bits());
    property_set(this, "cellHeight", tall.to_bits());
    TOP + tall * rows as f64
}

/// Shows the chosen color in the swatch and beside the sliders.
fn show_choice(this: Id) {
    let color = chosen(this);
    let swatch = get_id(this, "swatch");
    if swatch != 0 {
        runtime::send(swatch, "setBackgroundColor:", &[colored(color)]);
    }
    for (channel, key) in NUMBERS.iter().enumerate() {
        let number = get_id(this, key);
        if number != 0 {
            let value = match channel {
                3 => format!("{:.0}%", color[3] * 100.0),
                _ => format!("{:.0}", color[channel] * 255.0),
            };
            runtime::send(number, "setText:", &[string::hand_out(&value)]);
        }
    }
}

// ----- Choosing -----

fn choose(this: Id, color: [f64; 4], continuously: bool) {
    let made = colored(color);
    property_set_object(this, "selectedColor", made);
    show_choice(this);
    let listener = get_id(this, "delegate");
    let message = "colorPickerViewController:didSelectColor:continuously:";
    tell(listener, message, &[this, made, usize::from(continuously)]);
    if !continuously {
        tell(listener, "colorPickerViewControllerDidSelectColor:", &[this]);
    }
}

extern "C" fn mode_changed(this: Id, _: Sel, sender: Id) {
    let mode = runtime::send(sender, "selectedSegmentIndex", &[]) as u64;
    property_set(this, "mode", mode);
    build(this);
}

/// Chooses the color of a cell, keeping the alpha.
fn choose_cell(this: Id, index: usize, continuously: bool) {
    let mode = property_get(this, "mode").unwrap_or(GRID);
    let (columns, rows) = if mode == SPECTRUM { SPECTRUM_SIZE } else { GRID_SIZE };
    if index >= columns * rows {
        return;
    }
    let mut color = cell_color(mode, index % columns, index / columns);
    color[3] = chosen(this)[3];
    choose(this, color, continuously);
}

extern "C" fn cell_tapped(this: Id, _: Sel, sender: Id) {
    choose_cell(this, property_get(sender, "cell").unwrap_or(0) as usize, false);
}

extern "C" fn dragged(this: Id, _: Sel, recognizer: Id) {
    let area = runtime::send(recognizer, "view", &[]);
    let selector = runtime::sel("locationInView:");
    let Some(found) = runtime::imp_for(recognizer, selector) else {
        return;
    };
    // SAFETY: `-locationInView:` answers a point.
    let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
    let place = ask(recognizer, selector, area);
    let size = frame_of(area).size;
    let wide = property_get(this, "cellWidth").map_or(1.0, f64::from_bits);
    let tall = property_get(this, "cellHeight").map_or(1.0, f64::from_bits);
    let x = place.x.clamp(0.0, (size.width - 1.0).max(0.0));
    let y = place.y.clamp(0.0, (size.height - 1.0).max(0.0));
    let columns = (size.width / wide).round() as usize;
    let index = (y / tall) as usize * columns + (x / wide) as usize;
    let going = runtime::send(recognizer, "state", &[]) != ENDED;
    choose_cell(this, index, going);
}

extern "C" fn slid(this: Id, _: Sel, sender: Id) {
    let channel = property_get(sender, "channel").unwrap_or(0).min(3) as usize;
    let mut color = chosen(this);
    color[channel] = value_of(sender);
    let going = runtime::send(sender, "isTracking", &[]) & 0xFF != 0;
    choose(this, color, going);
}

extern "C" fn close(this: Id, _: Sel, _sender: Id) {
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
    tell(get_id(this, "delegate"), "colorPickerViewControllerDidFinish:", &[this]);
}
