//! Core Graphics `CGContext` font/hint state, CMYK/pattern colors, and Quartz text drawing APIs.
//!
//! Used by `drawing::register`, `context_calls::free_context`, and `context_extras` to store per-
//! context interpolation/antialiasing/font-smoothing hints, manage current `CGFont`/size/spacing,
//! set CMYK and pattern colors, and draw glyphs and text via `CGContextShowGlyphs*`/`ShowText*`.
//!
//! Uses `super::{color_extras, context_calls, graphics_font, shapes}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `ttf_parser`, and `crate::loader::symbols`.
//!
//! Main parts, in order: default text/curve constants, `ContextExtras` and `GlyphOutlineCollector`
//! types, `register()`, `clear_context_extras()`, glyph rendering helper, and 29 `CGContext*` C APIs.

use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::sync::Mutex;

use ttf_parser::{GlyphId, OutlineBuilder};

use super::color_extras::cmyk_to_rgba;
use super::color_space::{space_components, to_rgba};
use super::context_calls::{canvas, set_context_text_position};
use super::graphics_font::{create_graphics_font_named, font_loaded_face, font_shape};
use super::pattern_tiles::pattern_tile;
use super::patterns::pattern_is_colored;
use super::pixel_format::Space;
use super::shapes::Outline;
use super::text::LetterShape;
use crate::apple::graphics::geometry::{self, Point, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const DEFAULT_FONT_SIZE: f64 = 12.0;
const QUAD_WEIGHT_SCALE: f64 = 2.0 / 3.0;
const CURVE_FLATTEN_STEPS: usize = 8;

static CONTEXT_EXTRAS: Mutex<Option<HashMap<Id, ContextExtras>>> = Mutex::new(None);

#[derive(Clone)]
struct ContextExtras {
    interpolation_quality: i32,
    flatness: f64,
    rendering_intent: i32,
    allows_antialiasing: bool,
    should_antialias: bool,
    allows_font_smoothing: bool,
    should_smooth_fonts: bool,
    allows_subpixel_positioning: bool,
    should_subpixel_position: bool,
    allows_subpixel_quantization: bool,
    should_subpixel_quantize: bool,
    font: Id,
    font_size: f64,
    character_spacing: f64,
}

impl Default for ContextExtras {
    fn default() -> Self {
        ContextExtras {
            interpolation_quality: 0,
            flatness: 0.5,
            rendering_intent: 0,
            allows_antialiasing: true,
            should_antialias: true,
            allows_font_smoothing: true,
            should_smooth_fonts: true,
            allows_subpixel_positioning: true,
            should_subpixel_position: true,
            allows_subpixel_quantization: true,
            should_subpixel_quantize: true,
            font: 0,
            font_size: DEFAULT_FONT_SIZE,
            character_spacing: 0.0,
        }
    }
}

struct GlyphOutlineCollector<'a> {
    outline: &'a mut Outline,
    transform: Transform,
    origin: Point,
    scale: f64,
    /// How the letters are reshaped, for a face that stands in for another font.
    shape: LetterShape,
    last: (f64, f64),
}

impl GlyphOutlineCollector<'_> {
    fn map(&self, x: f64, y: f64) -> (f64, f64) {
        geometry::apply(
            self.transform,
            self.origin.x + (x * self.shape.stretch + y * self.shape.lean) * self.scale,
            self.origin.y + y * self.scale,
        )
    }
}

impl OutlineBuilder for GlyphOutlineCollector<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let point = (f64::from(x), f64::from(y));
        self.last = point;
        self.outline.move_to(self.map(point.0, point.1));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let point = (f64::from(x), f64::from(y));
        self.last = point;
        self.outline.line_to(self.map(point.0, point.1));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let start = self.last;
        let control = (f64::from(x1), f64::from(y1));
        let end = (f64::from(x), f64::from(y));
        let control_one = (
            start.0 + QUAD_WEIGHT_SCALE * (control.0 - start.0),
            start.1 + QUAD_WEIGHT_SCALE * (control.1 - start.1),
        );
        let control_two = (
            end.0 + QUAD_WEIGHT_SCALE * (control.0 - end.0),
            end.1 + QUAD_WEIGHT_SCALE * (control.1 - end.1),
        );
        self.curve_to(
            control_one.0 as f32,
            control_one.1 as f32,
            control_two.0 as f32,
            control_two.1 as f32,
            x,
            y,
        );
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let point0 = self.last;
        let point1 = (f64::from(x1), f64::from(y1));
        let point2 = (f64::from(x2), f64::from(y2));
        let point3 = (f64::from(x), f64::from(y));
        for step in 1..=CURVE_FLATTEN_STEPS {
            let progress = step as f64 / CURVE_FLATTEN_STEPS as f64;
            let inverse = 1.0 - progress;
            let weight0 = inverse * inverse * inverse;
            let weight1 = 3.0 * inverse * inverse * progress;
            let weight2 = 3.0 * inverse * progress * progress;
            let weight3 = progress * progress * progress;
            let point_x = weight0 * point0.0 + weight1 * point1.0 + weight2 * point2.0 + weight3 * point3.0;
            let point_y = weight0 * point0.1 + weight1 * point1.1 + weight2 * point2.1 + weight3 * point3.1;
            self.outline.line_to(self.map(point_x, point_y));
        }
        self.last = point3;
    }

    fn close(&mut self) {
        self.outline.close();
    }
}

/// Registers the 29 `CGContext` color/pattern, rendering-hint, flush, and Quartz text C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGContextSetTextMatrix", context_set_text_matrix as usize),
        ("CGContextGetTextMatrix", context_get_text_matrix as usize),
        ("CGContextSetTextPosition", context_set_text_position as usize),
        ("CGContextGetTextPosition", context_get_text_position as usize),
        ("CGContextSetCMYKFillColor", context_set_cmyk_fill_color as usize),
        ("CGContextSetCMYKStrokeColor", context_set_cmyk_stroke_color as usize),
        ("CGContextSetFillPattern", context_set_fill_pattern as usize),
        ("CGContextSetStrokePattern", context_set_stroke_pattern as usize),
        ("CGContextSetPatternPhase", context_set_pattern_phase as usize),
        (
            "CGContextSetInterpolationQuality",
            context_set_interpolation_quality as usize,
        ),
        (
            "CGContextGetInterpolationQuality",
            context_get_interpolation_quality as usize,
        ),
        ("CGContextSetFlatness", context_set_flatness as usize),
        ("CGContextSetRenderingIntent", context_set_rendering_intent as usize),
        (
            "CGContextSetAllowsAntialiasing",
            context_set_allows_antialiasing as usize,
        ),
        ("CGContextSetShouldAntialias", context_set_should_antialias as usize),
        (
            "CGContextSetAllowsFontSmoothing",
            context_set_allows_font_smoothing as usize,
        ),
        (
            "CGContextSetShouldSmoothFonts",
            context_set_should_smooth_fonts as usize,
        ),
        (
            "CGContextSetAllowsFontSubpixelPositioning",
            context_set_allows_subpixel_positioning as usize,
        ),
        (
            "CGContextSetShouldSubpixelPositionFonts",
            context_set_should_subpixel_position as usize,
        ),
        (
            "CGContextSetAllowsFontSubpixelQuantization",
            context_set_allows_subpixel_quantization as usize,
        ),
        (
            "CGContextSetShouldSubpixelQuantizeFonts",
            context_set_should_subpixel_quantize as usize,
        ),
        ("CGContextFlush", context_noop as usize),
        ("CGContextSynchronize", context_noop as usize),
        ("CGContextSetFont", context_set_font as usize),
        ("CGContextSetFontSize", context_set_font_size as usize),
        ("CGContextSelectFont", context_select_font as usize),
        ("CGContextSetCharacterSpacing", context_set_character_spacing as usize),
        ("CGContextShowGlyphs", context_show_glyphs as usize),
        ("CGContextShowGlyphsAtPoint", context_show_glyphs_at_point as usize),
        (
            "CGContextShowGlyphsAtPositions",
            context_show_glyphs_at_positions as usize,
        ),
        (
            "CGContextShowGlyphsWithAdvances",
            context_show_glyphs_with_advances as usize,
        ),
        ("CGContextShowText", context_show_text as usize),
        ("CGContextShowTextAtPoint", context_show_text_at_point as usize),
    ] {
        registry.function(name, function);
    }
}

/// Renders a pre-transformed device-space glyph `outline` onto `context` respecting text mode.
pub(crate) fn draw_glyph_outline_in(
    context: Id,
    outline: &Outline,
    fill_override: Option<[f64; 4]>,
    stroke_override: Option<[f64; 4]>,
    stroke_width: Option<f64>,
) {
    let Some(mut surface) = canvas("CoreText", context) else {
        return;
    };
    let mode = surface.state.text_mode;
    let (mut fill, mut stroke) = match mode & 3 {
        0 => (true, false),
        1 => (false, true),
        2 => (true, true),
        _ => (false, false),
    };
    if let Some(width) = stroke_width {
        if width > 0.0 {
            fill = false;
            stroke = true;
        } else if width < 0.0 {
            fill = true;
            stroke = true;
        }
    }
    let clip = (4..=7).contains(&mode);
    if !fill && !stroke && !clip {
        return;
    }
    let saved_fill = surface.state.fill;
    let saved_stroke = surface.state.stroke;
    let saved_width = surface.state.line_width;
    if let Some(color) = fill_override {
        surface.state.fill = color;
    }
    if let Some(color) = stroke_override {
        surface.state.stroke = color;
    }
    if let Some(width) = stroke_width {
        if width != 0.0 {
            surface.state.line_width = width.abs();
        }
    }
    if fill || stroke {
        surface.shadowed(
            |target| target.outline_area(outline, stroke),
            |target, by| {
                let shifted = outline.moved(by);
                if fill {
                    target.fill_outline(&shifted, false);
                }
                if stroke {
                    target.stroke_outline(&shifted);
                }
            },
        );
    }
    if clip {
        surface.clip_to(outline, false);
    }
    surface.state.fill = saved_fill;
    surface.state.stroke = saved_stroke;
    surface.state.line_width = saved_width;
}

/// Releases any stored per-context font and hint metadata when `context` is freed.
pub(super) fn clear_context_extras(context: Id) {
    let removed = CONTEXT_EXTRAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&context));
    if let Some(extras) = removed {
        if extras.font != 0 {
            counted::release(extras.font);
        }
    }
}

fn update_extras(context: Id, work: impl FnOnce(&mut ContextExtras)) {
    if context == 0 {
        return;
    }
    let mut table = CONTEXT_EXTRAS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_or_insert_with(HashMap::new).entry(context).or_default();
    work(entry);
}

fn read_extras(context: Id) -> ContextExtras {
    if context == 0 {
        return ContextExtras::default();
    }
    CONTEXT_EXTRAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&context).cloned())
        .unwrap_or_default()
}

fn show_glyphs_internal(context: Id, glyphs: &[u16], positions: Option<&[Point]>, advances: Option<&[Size]>) {
    if context == 0 || glyphs.is_empty() {
        return;
    }
    let extras = read_extras(context);
    let Some(loaded) = font_loaded_face(extras.font) else {
        return;
    };
    let units_per_em = f64::from(loaded.face.units_per_em().max(1));
    let scale = extras.font_size / units_per_em;
    let Some((ctm, text_matrix)) =
        canvas("CGContextShowGlyphs", context).map(|guard| (guard.state.ctm, guard.text_matrix))
    else {
        return;
    };
    let combined = geometry::concat(text_matrix, ctm);
    let mut outline = Outline::default();
    let shape = font_shape(extras.font);
    let mut pen_x = 0.0f64;
    let mut pen_y = 0.0f64;
    for (index, &glyph) in glyphs.iter().enumerate() {
        let origin = if let Some(position_list) = positions {
            position_list[index]
        } else {
            Point { x: pen_x, y: pen_y }
        };
        let mut collector = GlyphOutlineCollector {
            outline: &mut outline,
            transform: combined,
            origin,
            scale,
            shape,
            last: (0.0, 0.0),
        };
        let _ = loaded.face.outline_glyph(GlyphId(glyph), &mut collector);
        if let Some(advance_list) = advances {
            pen_x += advance_list[index].width + extras.character_spacing;
            pen_y += advance_list[index].height;
        } else {
            let units = f64::from(loaded.face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0));
            let advance = units * scale * shape.stretch;
            pen_x += advance + extras.character_spacing;
        }
    }
    if !outline.is_empty() {
        draw_glyph_outline_in(context, &outline, None, None, None);
    }
    if positions.is_none() {
        let (next_tx, next_ty) = geometry::apply(text_matrix, pen_x, pen_y);
        set_context_text_position(context, Point { x: next_tx, y: next_ty });
    }
}

extern "C" fn context_set_cmyk_fill_color(context: Id, cyan: f64, magenta: f64, yellow: f64, black: f64, alpha: f64) {
    if let Some(mut surface) = canvas("CGContextSetCMYKFillColor", context) {
        surface.state.fill = cmyk_to_rgba(cyan, magenta, yellow, black, alpha);
    }
}

extern "C" fn context_set_cmyk_stroke_color(context: Id, cyan: f64, magenta: f64, yellow: f64, black: f64, alpha: f64) {
    if let Some(mut surface) = canvas("CGContextSetCMYKStrokeColor", context) {
        surface.state.stroke = cmyk_to_rgba(cyan, magenta, yellow, black, alpha);
    }
}

extern "C" fn context_set_fill_pattern(context: Id, pattern: Id, components: *const f64) {
    set_pattern(context, pattern, components, false, "CGContextSetFillPattern");
}

extern "C" fn context_set_stroke_pattern(context: Id, pattern: Id, components: *const f64) {
    set_pattern(context, pattern, components, true, "CGContextSetStrokePattern");
}

/// A colored pattern's components are its alpha; an uncolored one's are its color and alpha.
fn set_pattern(context: Id, pattern: Id, components: *const f64, stroke: bool, function: &str) {
    let side = usize::from(stroke);
    let placed = canvas(function, context).map(|surface| (surface.state.ctm, surface.state.tint_spaces[side]));
    let (Some((base, space)), false) = (placed, components.is_null()) else {
        return;
    };
    let tint = match pattern_is_colored(pattern) {
        Some(false) if space != Space::None => {
            let values = unsafe { std::slice::from_raw_parts(components, space_components(space) + 1) };
            to_rgba(space, values)
        }
        _ => [0.0, 0.0, 0.0, unsafe { *components }.clamp(0.0, 1.0)],
    };
    // The pattern draws into a context of its own, so this one is not held meanwhile.
    let Some(tile) = pattern_tile(pattern, tint, base) else {
        return;
    };
    if let Some(mut surface) = canvas(function, context) {
        let color = tile.color();
        match stroke {
            true => surface.state.stroke = color,
            false => surface.state.fill = color,
        }
        surface.state.tiles[side] = Some(tile);
    }
}

extern "C" fn context_set_pattern_phase(context: Id, phase: Size) {
    if let Some(mut surface) = canvas("CGContextSetPatternPhase", context) {
        surface.state.pattern_phase = phase;
    }
}

extern "C" fn context_set_interpolation_quality(context: Id, quality: i32) {
    update_extras(context, |extras| extras.interpolation_quality = quality);
}

extern "C" fn context_get_interpolation_quality(context: Id) -> i32 {
    read_extras(context).interpolation_quality
}

extern "C" fn context_set_flatness(context: Id, flatness: f64) {
    update_extras(context, |extras| extras.flatness = flatness);
}

extern "C" fn context_set_rendering_intent(context: Id, intent: i32) {
    update_extras(context, |extras| extras.rendering_intent = intent);
}

extern "C" fn context_set_allows_antialiasing(context: Id, allows: bool) {
    update_extras(context, |extras| extras.allows_antialiasing = allows);
}

extern "C" fn context_set_should_antialias(context: Id, should: bool) {
    update_extras(context, |extras| extras.should_antialias = should);
}

extern "C" fn context_set_allows_font_smoothing(context: Id, allows: bool) {
    update_extras(context, |extras| extras.allows_font_smoothing = allows);
}

extern "C" fn context_set_should_smooth_fonts(context: Id, should: bool) {
    update_extras(context, |extras| extras.should_smooth_fonts = should);
}

extern "C" fn context_set_allows_subpixel_positioning(context: Id, allows: bool) {
    update_extras(context, |extras| extras.allows_subpixel_positioning = allows);
}

extern "C" fn context_set_should_subpixel_position(context: Id, should: bool) {
    update_extras(context, |extras| extras.should_subpixel_position = should);
}

extern "C" fn context_set_allows_subpixel_quantization(context: Id, allows: bool) {
    update_extras(context, |extras| extras.allows_subpixel_quantization = allows);
}

extern "C" fn context_set_should_subpixel_quantize(context: Id, should: bool) {
    update_extras(context, |extras| extras.should_subpixel_quantize = should);
}

extern "C" fn context_noop(_context: Id) {}

extern "C" fn context_set_font(context: Id, font: Id) {
    if font != 0 {
        counted::retain(font);
    }
    let mut previous = 0;
    update_extras(context, |extras| {
        previous = extras.font;
        extras.font = font;
    });
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn context_set_font_size(context: Id, size: f64) {
    if size > 0.0 && size.is_finite() {
        update_extras(context, |extras| extras.font_size = size);
    }
}

extern "C" fn context_select_font(context: Id, name: *const c_char, size: f64, _encoding: i32) {
    let font_name = if name.is_null() {
        "Helvetica"
    } else {
        unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("Helvetica")
    };
    let font = create_graphics_font_named(font_name);
    context_set_font(context, font);
    counted::release(font);
    context_set_font_size(context, size);
}

extern "C" fn context_set_character_spacing(context: Id, spacing: f64) {
    update_extras(context, |extras| extras.character_spacing = spacing);
}

extern "C" fn context_show_glyphs(context: Id, glyphs: *const u16, count: usize) {
    if glyphs.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    show_glyphs_internal(context, slice, None, None);
}

extern "C" fn context_show_glyphs_at_point(context: Id, x: f64, y: f64, glyphs: *const u16, count: usize) {
    set_context_text_position(context, Point { x, y });
    context_show_glyphs(context, glyphs, count);
}

extern "C" fn context_show_glyphs_at_positions(context: Id, glyphs: *const u16, positions: *const Point, count: usize) {
    if glyphs.is_null() || positions.is_null() || count == 0 {
        return;
    }
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    let position_slice = unsafe { std::slice::from_raw_parts(positions, count) };
    show_glyphs_internal(context, glyph_slice, Some(position_slice), None);
}

extern "C" fn context_show_glyphs_with_advances(context: Id, glyphs: *const u16, advances: *const Size, count: usize) {
    if glyphs.is_null() || advances.is_null() || count == 0 {
        return;
    }
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    let advance_slice = unsafe { std::slice::from_raw_parts(advances, count) };
    show_glyphs_internal(context, glyph_slice, None, Some(advance_slice));
}

extern "C" fn context_show_text(context: Id, bytes: *const u8, length: usize) {
    if bytes.is_null() || length == 0 {
        return;
    }
    let raw = unsafe { std::slice::from_raw_parts(bytes, length) };
    let text = String::from_utf8_lossy(raw);
    let extras = read_extras(context);
    if super::pdf::is_pdf_context(context) {
        if let Some((ctm, text_matrix, fill)) = super::context_calls::context_text_style(context) {
            if super::pdf::record_pdf_text(context, &text, extras.font_size, fill, ctm, text_matrix) {
                return;
            }
        }
    }
    let Some(loaded) = font_loaded_face(extras.font) else {
        return;
    };
    let glyphs: Vec<u16> = text
        .chars()
        .map(|character| loaded.face.glyph_index(character).map_or(0, |glyph| glyph.0))
        .collect();
    show_glyphs_internal(context, &glyphs, None, None);
}

extern "C" fn context_show_text_at_point(context: Id, x: f64, y: f64, bytes: *const u8, length: usize) {
    set_context_text_position(context, Point { x, y });
    context_show_text(context, bytes, length);
}

extern "C" fn context_set_text_matrix(context: Id, matrix: Transform) {
    if let Some(mut canvas_guard) = canvas("CGContextSetTextMatrix", context) {
        canvas_guard.text_matrix = matrix;
    }
}

extern "C" fn context_get_text_matrix(context: Id) -> Transform {
    canvas("CGContextGetTextMatrix", context).map_or(IDENTITY, |canvas_guard| canvas_guard.text_matrix)
}

extern "C" fn context_set_text_position(context: Id, x: f64, y: f64) {
    set_context_text_position(context, Point { x, y });
}

extern "C" fn context_get_text_position(context: Id) -> Point {
    canvas("CGContextGetTextPosition", context).map_or(Point::default(), |canvas_guard| Point {
        x: canvas_guard.text_matrix.tx,
        y: canvas_guard.text_matrix.ty,
    })
}
