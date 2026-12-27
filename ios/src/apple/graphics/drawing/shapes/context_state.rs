//! Core Graphics context state setters, transparency layers, and CGColor accessors.
//!
//! Used by `shapes/mod.rs` registration, `drawing/render` (for transparency layers and layer
//! shadows), and `shapes_tests`. Uses `drawing`'s `canvas`, color-space helpers, and `Shadow`.
//!
//! Main parts, in order: color and blend constants, drawing-internal layer/shadow helpers,
//! `register()`, and `CGContext`/`CGColor` C entry points.

use std::sync::{Arc, Once};

use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::super::color_extras::is_gray_color;
use super::super::color_extras::{own_numbers, pattern_base};
use super::super::pattern_tiles::set_color;
use super::super::{canvas, color_rgba, space_components, space_of, to_rgba, Shadow, Space};

/// `UIColor`/`CGColor` objects store four `f64` RGBA components after their `isa` word.
const COLOR_COMPONENT_COUNT: usize = 4;
const GRAY_COMPONENT_COUNT: usize = 2;
const COLOR_COMPONENTS_OFFSET: usize = 8;

/// Highest defined `CGBlendMode` value (`kCGBlendModePlusLighter`).
const MAX_BLEND_MODE: i32 = 27;

/// Quartz's default shadow color alpha for `CGContextSetShadow`.
const DEFAULT_SHADOW_ALPHA: f64 = 1.0 / 3.0;

/// Opens a transparency layer on a context (-renderInContext: draws a
/// faded or shadowed layer through one).
pub(in crate::apple::graphics::drawing) fn begin_layer_in(context: Id) {
    begin_transparency_layer(context, 0);
}

/// Ends a transparency layer opened by `begin_layer_in`.
pub(in crate::apple::graphics::drawing) fn end_layer_in(context: Id) {
    end_transparency_layer(context);
}

/// Sets a context's shadow in device pixels (y up) and multiplies its alpha
/// (inside a layer the alpha is 1; a layer drawn straight on keeps the
/// faded layers' around it).
pub(in crate::apple::graphics::drawing) fn set_shadow_and_alpha_in(
    context: Id,
    offset: (f64, f64),
    blur: f64,
    color: Option<[f64; 4]>,
    alpha: Option<f64>,
) {
    if let Some(mut surface) = canvas("-[CALayer renderInContext:]", context) {
        if let Some(color) = color {
            surface.state.shadow = Some(Shadow { offset, blur, color });
        }
        if let Some(alpha) = alpha {
            surface.state.alpha = (surface.state.alpha * alpha).clamp(0.0, 1.0);
        }
    }
}

/// Registers Core Graphics context state, transparency-layer, and color accessor functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGContextSetFillColor", set_fill_color as usize),
        ("CGContextSetStrokeColor", set_stroke_color as usize),
        ("CGContextSetFillColorSpace", set_fill_color_space as usize),
        ("CGContextSetStrokeColorSpace", set_stroke_color_space as usize),
        ("CGContextSetGrayFillColor", set_gray_fill_color as usize),
        ("CGContextSetGrayStrokeColor", set_gray_stroke_color as usize),
        ("CGContextSetRGBStrokeColor", set_rgb_stroke_color as usize),
        ("CGContextSetStrokeColorWithColor", set_stroke_color_with_color as usize),
        ("CGContextSetLineWidth", set_line_width as usize),
        ("CGContextSetLineCap", set_line_cap as usize),
        ("CGContextSetLineJoin", set_line_join as usize),
        ("CGContextSetMiterLimit", set_miter_limit as usize),
        ("CGContextSetLineDash", set_line_dash as usize),
        ("CGContextSetBlendMode", set_blend_mode as usize),
        ("CGContextSetShadow", set_shadow as usize),
        ("CGContextSetShadowWithColor", set_shadow_with_color as usize),
        ("CGContextSetTextDrawingMode", set_text_drawing_mode as usize),
        ("CGContextBeginTransparencyLayer", begin_transparency_layer as usize),
        (
            "CGContextBeginTransparencyLayerWithRect",
            begin_transparency_layer_with_rect as usize,
        ),
        ("CGContextEndTransparencyLayer", end_transparency_layer as usize),
        ("CGColorGetNumberOfComponents", color_get_number_of_components as usize),
        ("CGColorGetComponents", color_get_components as usize),
        ("CGColorGetAlpha", color_get_alpha as usize),
    ] {
        registry.function(name, function);
    }
}

pub(super) extern "C" fn set_fill_color(context: Id, values: *const f64) {
    if let Some(mut surface) = canvas("CGContextSetFillColor", context) {
        if let Some(rgba) = components(surface.state.fill_space, values) {
            surface.state.fill = rgba;
        }
    }
}

pub(super) extern "C" fn set_line_width(context: Id, width: f64) {
    if let Some(mut surface) = canvas("CGContextSetLineWidth", context) {
        surface.state.line_width = width.max(0.0);
    }
}

pub(super) extern "C" fn set_line_cap(context: Id, cap: i32) {
    if let Some(mut surface) = canvas("CGContextSetLineCap", context) {
        surface.state.line_cap = cap;
    }
}

/// CGContextSetLineDash: lengths on and off along each line from `phase`
/// in; none (or NULL) draws lines whole.
pub(super) extern "C" fn set_line_dash(context: Id, phase: f64, lengths: *const f64, count: usize) {
    let lengths = if lengths.is_null() || count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(lengths, count) }.to_vec()
    };
    if let Some(mut surface) = canvas("CGContextSetLineDash", context) {
        surface.state.dash = (lengths.iter().any(|&length| length > 0.0)
            && lengths.iter().all(|&length| length >= 0.0))
        .then(|| Arc::new((phase, lengths)));
    }
}

pub(in crate::apple::graphics::drawing) extern "C" fn set_blend_mode(context: Id, mode: i32) {
    if !(0..=MAX_BLEND_MODE).contains(&mode) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| crate::log!("CGContextSetBlendMode: unknown mode {mode} draws as normal"));
    }
    if let Some(mut surface) = canvas("CGContextSetBlendMode", context) {
        surface.state.blend_mode = mode;
    }
}

/// CGContextSetShadowWithColor: a NULL colour or a clear one draws no shadow.
pub(super) extern "C" fn set_shadow_with_color(context: Id, offset: Size, blur: f64, color: Id) {
    set_shadow_to(context, offset, blur, color_rgba(color));
}

/// Drawing goes into a layer of its own until it ends; then it is put down
/// as one picture with the context's alpha, blend, clip and shadow.
pub(super) extern "C" fn begin_transparency_layer(context: Id, _auxiliary: Id) {
    if let Some(mut surface) = canvas("CGContextBeginTransparencyLayer", context) {
        surface.begin_layer(None, false);
    }
}

pub(super) extern "C" fn end_transparency_layer(context: Id) {
    if let Some(mut surface) = canvas("CGContextEndTransparencyLayer", context) {
        surface.end_layer();
    }
}

fn components(space: Space, values: *const f64) -> Option<[f64; 4]> {
    if values.is_null() || space == Space::None {
        return None;
    }
    let values = unsafe { std::slice::from_raw_parts(values, space_components(space) + 1) };
    Some(to_rgba(space, values))
}

extern "C" fn set_stroke_color(context: Id, values: *const f64) {
    if let Some(mut surface) = canvas("CGContextSetStrokeColor", context) {
        if let Some(rgba) = components(surface.state.stroke_space, values) {
            surface.state.stroke = rgba;
        }
    }
}

extern "C" fn set_fill_color_space(context: Id, space: Id) {
    if let Some(mut surface) = canvas("CGContextSetFillColorSpace", context) {
        surface.state.fill_space = space_of(space);
        surface.state.tint_spaces[0] = pattern_base(space).map_or(Space::None, space_of);
        surface.state.fill = [0.0, 0.0, 0.0, 1.0];
    }
}

extern "C" fn set_stroke_color_space(context: Id, space: Id) {
    if let Some(mut surface) = canvas("CGContextSetStrokeColorSpace", context) {
        surface.state.stroke_space = space_of(space);
        surface.state.tint_spaces[1] = pattern_base(space).map_or(Space::None, space_of);
        surface.state.stroke = [0.0, 0.0, 0.0, 1.0];
    }
}

extern "C" fn set_gray_fill_color(context: Id, gray: f64, alpha: f64) {
    if let Some(mut surface) = canvas("CGContextSetGrayFillColor", context) {
        surface.state.fill = [gray, gray, gray, alpha];
    }
}

extern "C" fn set_gray_stroke_color(context: Id, gray: f64, alpha: f64) {
    if let Some(mut surface) = canvas("CGContextSetGrayStrokeColor", context) {
        surface.state.stroke = [gray, gray, gray, alpha];
    }
}

extern "C" fn set_rgb_stroke_color(context: Id, red: f64, green: f64, blue: f64, alpha: f64) {
    if let Some(mut surface) = canvas("CGContextSetRGBStrokeColor", context) {
        surface.state.stroke = [red, green, blue, alpha];
    }
}

extern "C" fn set_stroke_color_with_color(context: Id, color: Id) {
    set_color(context, color, true, "CGContextSetStrokeColorWithColor");
}

extern "C" fn set_line_join(context: Id, join: i32) {
    if let Some(mut surface) = canvas("CGContextSetLineJoin", context) {
        surface.state.line_join = join;
    }
}

extern "C" fn set_miter_limit(context: Id, limit: f64) {
    if let Some(mut surface) = canvas("CGContextSetMiterLimit", context) {
        surface.state.miter_limit = limit;
    }
}

/// CGContextSetShadow: black at a third alpha (Quartz's default colour).
extern "C" fn set_shadow(context: Id, offset: Size, blur: f64) {
    set_shadow_to(context, offset, blur, Some([0.0, 0.0, 0.0, DEFAULT_SHADOW_ALPHA]));
}

fn set_shadow_to(context: Id, offset: Size, blur: f64, color: Option<[f64; 4]>) {
    if let Some(mut surface) = canvas("CGContextSetShadowWithColor", context) {
        surface.state.shadow = color.filter(|rgba| rgba[3] > 0.0).map(|color| Shadow {
            offset: (offset.width, offset.height),
            blur: blur.max(0.0),
            color,
        });
    }
}

extern "C" fn set_text_drawing_mode(context: Id, mode: i32) {
    if let Some(mut surface) = canvas("CGContextSetTextDrawingMode", context) {
        surface.state.text_mode = mode;
    }
}

/// The layer's drawing is cut to `rect` (as Quartz's is).
extern "C" fn begin_transparency_layer_with_rect(context: Id, rect: Rect, _auxiliary: Id) {
    if let Some(mut surface) = canvas("CGContextBeginTransparencyLayerWithRect", context) {
        let area = surface.rect_area(rect);
        surface.begin_layer(Some(area), false);
    }
}

/// Colours are RGBA here (UIColor's layout): four components.
extern "C" fn color_get_number_of_components(color: Id) -> usize {
    if color == 0 {
        0
    } else if let Some((_, count)) = own_numbers(color) {
        count
    } else if is_gray_color(color) {
        GRAY_COMPONENT_COUNT
    } else {
        COLOR_COMPONENT_COUNT
    }
}

extern "C" fn color_get_components(color: Id) -> *const f64 {
    if color == 0 {
        std::ptr::null()
    } else if let Some((numbers, _)) = own_numbers(color) {
        numbers
    } else {
        // A gray color's red, green, and blue are alike: its two parts are the last two numbers.
        let count = color_get_number_of_components(color);
        let skipped = COLOR_COMPONENT_COUNT - count;
        (color + COLOR_COMPONENTS_OFFSET + skipped * std::mem::size_of::<f64>()) as *const f64
    }
}

extern "C" fn color_get_alpha(color: Id) -> f64 {
    color_rgba(color).map_or(0.0, |rgba| rgba[3])
}
