//! `CATextLayer`: a layer that draws a plain or attributed string.
//!
//! Used by `super::register`, and through `text_layer_look` by `graphics::pictures` (the screen)
//! and `graphics::drawing::render` (`renderInContext:`). Uses `super::super::drawing` to measure
//! text, `core_data::{attributed, string}`, `core_text`, `shared::{object, properties}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: defaults and text mode constants, `text_layer_look`, `register`, and the
//! Objective-C property methods.
//!
//! As on iOS the text starts at the layer's top, is cut at its bounds, and is white 36-point
//! Helvetica until the game says otherwise. Justified text is drawn flush left.

use super::super::core_text;
use super::super::drawing::{self, color_rgba, TextLook};
use super::geometry::bounds;
use super::state::is_kind;
use crate::apple::core_data::{attributed, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const DEFAULT_FONT_NAME: &str = "Helvetica";
const DEFAULT_FONT_SIZE: f64 = 36.0;
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

const ALIGN_LEFT: isize = 0;
const ALIGN_CENTER: isize = 1;
const ALIGN_RIGHT: isize = 2;
const BREAK_WORDS: isize = 0;
const BREAK_CLIP: isize = 2;
const BREAK_HEAD: isize = 3;
const BREAK_TAIL: isize = 4;
const BREAK_MIDDLE: isize = 5;

/// What a `CATextLayer` shows, in its own bounds from the top, or `None` with no text.
pub fn text_layer_look(layer: Id) -> Option<TextLook> {
    let object = text_string(layer, 0);
    // The string first: most layers have none, and asking their class costs a lock.
    if object == 0 || !is_kind(layer, "CATextLayer") {
        return None;
    }
    let attributed_text = runtime::responds(object, "attributesAtIndex:effectiveRange:");
    let text = if attributed_text {
        attributed::text(object)
    } else {
        string::get(object)
    };
    let size = bounds(layer).size;
    if text.is_empty() || !(size.width > 0.0 && size.height > 0.0) {
        return None;
    }
    let mut name = font_name(text_font(layer, 0));
    let mut point_size = text_font_size(layer, 0);
    let mut color = match property_get(layer, "foregroundColor") {
        Some(color) => color_rgba(color as Id).unwrap_or(WHITE),
        None => WHITE,
    };
    // An attributed string brings its own font and colour (those at its start).
    if attributed_text {
        let own_font = attributed::attribute(object, "NSFont");
        if own_font != 0 {
            (name, point_size) = core_text::font_name_and_point_size(own_font);
        }
        let own_color = match attributed::attribute(object, "NSColor") {
            0 => attributed::attribute(object, "CTForegroundColor"),
            found => found,
        };
        if let Some(own) = color_rgba(own_color) {
            color = own;
        }
    }
    let wrapped = text_wrapped(layer, 0);
    let paragraphs = text.split('\n').count() as isize;
    let lines = match (wrapped, paragraphs) {
        (true, _) => 0,
        (false, count) => count,
    };
    let truncation = mode_name(text_truncation(layer, 0));
    let line_break = match truncation.as_str() {
        "start" => BREAK_HEAD,
        "end" => BREAK_TAIL,
        "middle" => BREAK_MIDDLE,
        _ if wrapped => BREAK_WORDS,
        _ => BREAK_CLIP,
    };
    let alignment = match mode_name(text_alignment(layer, 0)).as_str() {
        "center" => ALIGN_CENTER,
        "right" => ALIGN_RIGHT,
        _ => ALIGN_LEFT,
    };
    let font = (name, point_size);
    let (_, high) = drawing::text_box(&text, &font, size.width, lines, line_break);
    Some(TextLook {
        text,
        font,
        color,
        shadow: None,
        alignment,
        line_break,
        lines,
        // Only as high as its lines, so they sit at the top of the layer.
        size: (size.width, high.min(size.height)),
        minimum_font_size: None,
    })
}

/// Defines `CATextLayer` and registers its properties.
pub(super) fn register() {
    let layer = define_class("CATextLayer", "CALayer", INSTANCE_SIZE);
    methods(
        layer,
        &[
            ("string", text_string as usize),
            ("setString:", set_text_string as usize),
            ("font", text_font as usize),
            ("setFont:", set_text_font as usize),
            ("fontSize", text_font_size as usize),
            ("setFontSize:", set_text_font_size as usize),
            ("foregroundColor", text_color as usize),
            ("setForegroundColor:", set_text_color as usize),
            ("isWrapped", text_wrapped as usize),
            ("setWrapped:", set_text_wrapped as usize),
            ("truncationMode", text_truncation as usize),
            ("setTruncationMode:", set_text_truncation as usize),
            ("alignmentMode", text_alignment as usize),
            ("setAlignmentMode:", set_text_alignment as usize),
            ("allowsFontSubpixelQuantization", text_quantization as usize),
            ("setAllowsFontSubpixelQuantization:", set_text_quantization as usize),
        ],
    );
}

define_property!(text_string, set_text_string, "string", copy, 0);
define_property!(text_font, set_text_font, "font", id, 0);
define_property!(text_font_size, set_text_font_size, "fontSize", f64, DEFAULT_FONT_SIZE);
define_property!(text_wrapped, set_text_wrapped, "wrapped", bool, false);
define_property!(
    text_quantization,
    set_text_quantization,
    "allowsFontSubpixelQuantization",
    bool,
    false
);

/// The name a `font` value stands for: a name string, a `CGFont`, a `CTFont`, or a `UIFont`.
fn font_name(font: Id) -> String {
    if font == 0 {
        DEFAULT_FONT_NAME.to_string()
    } else if string::is_string(font) {
        string::get(font)
    } else if let Some(state) = core_text::graphics_font_state(font) {
        state.name.clone()
    } else {
        core_text::font_name_and_point_size(font).0
    }
}

fn mode_name(mode: Id) -> String {
    if mode == 0 {
        String::new()
    } else {
        string::get(mode)
    }
}

extern "C" fn text_color(this: Id, _: Sel) -> Id {
    match property_get(this, "foregroundColor") {
        Some(color) => color as Id,
        None => drawing::make_color(WHITE),
    }
}

extern "C" fn set_text_color(this: Id, _: Sel, color: Id) {
    property_set_held(this, "foregroundColor", color);
}

extern "C" fn text_truncation(this: Id, _: Sel) -> Id {
    match property_get(this, "truncationMode") {
        Some(mode) => mode as Id,
        None => string::make("none"),
    }
}

extern "C" fn set_text_truncation(this: Id, _: Sel, mode: Id) {
    property_set_object(this, "truncationMode", mode);
}

extern "C" fn text_alignment(this: Id, _: Sel) -> Id {
    match property_get(this, "alignmentMode") {
        Some(mode) => mode as Id,
        None => string::make("natural"),
    }
}

extern "C" fn set_text_alignment(this: Id, _: Sel, mode: Id) {
    property_set_object(this, "alignmentMode", mode);
}
