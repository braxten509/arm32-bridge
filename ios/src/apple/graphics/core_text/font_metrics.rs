//! CoreText `CTFont` glyph lookup, font metrics, glyph outlines, and `CTFontDrawGlyphs`.
//!
//! Used by `core_text::register`, `core_text::paragraph`, `core_text::line_run`, and
//! `core_text::frame` to map UTF-16 characters to glyph indices, measure advances and bounding
//! boxes, build `CGPath` glyph outlines, and rasterize positioned glyphs into a `CGContext`.
//!
//! Uses `super::{font, outline_builders}`, `ttf_parser`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::{drawing, geometry}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: fallback metric constants, `register()`, sibling metric/drawing helpers, and `CTFont`
//! metric/glyph C functions.

use ttf_parser::GlyphId;

use super::font::{default_font_state, resolve_font_state, FontState};
use super::outline_builders::{CanvasOutlineBuilder, PathOutlineBuilder};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{
    context_text_transform, draw_color_glyph_in, draw_glyph_outline_in, letter_of, new_path, stand_in_measures,
    system_loaded_face, Measures, Outline,
};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const FALLBACK_ASCENT_RATIO: f64 = 0.8;
const FALLBACK_DESCENT_RATIO: f64 = 0.2;
const FALLBACK_CAP_HEIGHT_RATIO: f64 = 0.72;
const FALLBACK_X_HEIGHT_RATIO: f64 = 0.52;
const FALLBACK_ADVANCE_RATIO: f64 = 0.55;
const FALLBACK_UNITS_PER_EM: u32 = 1000;
const FALLBACK_UNDERLINE_POSITION_RATIO: f64 = -0.1;
const FALLBACK_UNDERLINE_THICKNESS_RATIO: f64 = 0.05;
const ORIENTATION_VERTICAL: u32 = 2;

/// Registers all 20 `CTFont` glyph lookup, metric, outline, and drawing functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CTFontGetGlyphsForCharacters", font_get_glyphs_for_characters as usize),
        ("CTFontGetAscent", font_get_ascent as usize),
        ("CTFontGetDescent", font_get_descent as usize),
        ("CTFontGetLeading", font_get_leading as usize),
        ("CTFontGetUnitsPerEm", font_get_units_per_em as usize),
        ("CTFontGetGlyphCount", font_get_glyph_count as usize),
        ("CTFontGetBoundingBox", font_get_bounding_box as usize),
        ("CTFontGetUnderlinePosition", font_get_underline_position as usize),
        ("CTFontGetUnderlineThickness", font_get_underline_thickness as usize),
        ("CTFontGetSlantAngle", font_get_slant_angle as usize),
        ("CTFontGetCapHeight", font_get_cap_height as usize),
        ("CTFontGetXHeight", font_get_x_height as usize),
        ("CTFontGetGlyphWithName", font_get_glyph_with_name as usize),
        (
            "CTFontGetBoundingRectsForGlyphs",
            font_get_bounding_rects_for_glyphs as usize,
        ),
        (
            "CTFontGetOpticalBoundsForGlyphs",
            font_get_optical_bounds_for_glyphs as usize,
        ),
        ("CTFontGetAdvancesForGlyphs", font_get_advances_for_glyphs as usize),
        (
            "CTFontGetVerticalTranslationsForGlyphs",
            font_get_vertical_translations as usize,
        ),
        ("CTFontCreatePathForGlyph", font_create_path_for_glyph as usize),
        ("CTFontDrawGlyphs", font_draw_glyphs as usize),
        (
            "CTFontGetLigatureCaretPositions",
            font_get_ligature_caret_positions as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// What Apple's font measures, when the face is only the system's stand-in for it.
fn stand_in(state: &FontState) -> Option<Measures> {
    let loaded = state.loaded?;
    let is_systems = (1..=9)
        .filter_map(|weight| system_loaded_face(weight * 100))
        .any(|system| std::ptr::eq(system.face, loaded.face));
    stand_in_measures(&state.name).filter(|_| is_systems)
}

/// Computes `(ascent, descent, leading)` in points for `state` (descent is positive).
pub(super) fn font_metrics_tuple(state: &FontState) -> (f64, f64, f64) {
    if let Some(measures) = stand_in(state) {
        return (
            state.size * measures.own_ascender,
            state.size * measures.descender,
            state.size * measures.leading,
        );
    }
    if let Some(loaded) = state.loaded {
        let scale = state.scale();
        let ascent = f64::from(loaded.face.ascender()) * scale;
        let descent = (-f64::from(loaded.face.descender())).max(0.0) * scale;
        let leading = f64::from(loaded.face.line_gap()).max(0.0) * scale;
        (ascent, descent, leading)
    } else {
        (
            state.size * FALLBACK_ASCENT_RATIO,
            state.size * FALLBACK_DESCENT_RATIO,
            0.0,
        )
    }
}

/// Maps `character` to its glyph ID in `state`, returning `0` when absent.
pub(super) fn glyph_for_character(state: &FontState, character: char) -> u16 {
    let lookup = if character == '\t' { ' ' } else { character };
    if let Some(loaded) = state.loaded {
        loaded.face.glyph_index(lookup).map_or(0, |glyph| glyph.0)
    } else if lookup.is_control() {
        0
    } else {
        (lookup as u32).min(u16::MAX as u32) as u16
    }
}

/// Resolves a PostScript glyph name in `font` to a `CGGlyph`.
pub(super) fn glyph_id_for_name(font: Id, glyph_name: &str) -> u16 {
    let Some(state) = resolve_font_state(font) else {
        return 0;
    };
    if let Some(character) = postscript_name_to_character(glyph_name) {
        return glyph_for_character(&state, character);
    }
    if let Some(hex) = glyph_name.strip_prefix("uni").or_else(|| glyph_name.strip_prefix("u")) {
        if let Ok(codepoint) = u32::from_str_radix(hex, 16) {
            if let Some(character) = char::from_u32(codepoint) {
                return glyph_for_character(&state, character);
            }
        }
    }
    0
}

pub(crate) fn postscript_name_to_character(name: &str) -> Option<char> {
    let mut characters = name.chars();
    if let (Some(character), None) = (characters.next(), characters.next()) {
        return Some(character);
    }
    match name {
        "space" => Some(' '),
        "exclam" => Some('!'),
        "quotedbl" => Some('"'),
        "numbersign" => Some('#'),
        "dollar" => Some('$'),
        "percent" => Some('%'),
        "ampersand" => Some('&'),
        "quotesingle" => Some('\''),
        "parenleft" => Some('('),
        "parenright" => Some(')'),
        "asterisk" => Some('*'),
        "plus" => Some('+'),
        "comma" => Some(','),
        "hyphen" | "minus" => Some('-'),
        "period" => Some('.'),
        "slash" => Some('/'),
        "zero" => Some('0'),
        "one" => Some('1'),
        "two" => Some('2'),
        "three" => Some('3'),
        "four" => Some('4'),
        "five" => Some('5'),
        "six" => Some('6'),
        "seven" => Some('7'),
        "eight" => Some('8'),
        "nine" => Some('9'),
        "colon" => Some(':'),
        "semicolon" => Some(';'),
        "less" => Some('<'),
        "equal" => Some('='),
        "greater" => Some('>'),
        "question" => Some('?'),
        "at" => Some('@'),
        "underscore" => Some('_'),
        _ => None,
    }
}

/// Returns the horizontal advance width of `glyph` in points.
pub(super) fn glyph_advance(state: &FontState, glyph: u16) -> f64 {
    if let Some(loaded) = state.loaded {
        let width = state
            .widths
            .and_then(|widths| widths.at(state.size).width(letter_of(loaded, glyph)?));
        if let Some(width) = width {
            return width * state.size;
        }
        let advance = loaded.face.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0);
        f64::from(advance) * state.scale() * state.shape.stretch
    } else if glyph == 0 {
        0.0
    } else {
        state.size * FALLBACK_ADVANCE_RATIO
    }
}

/// Returns the bounding box of `glyph` in font point coordinates.
pub(super) fn glyph_bounds(state: &FontState, glyph: u16) -> Rect {
    if let Some(loaded) = state.loaded {
        let scale = state.scale();
        let across = scale * state.shape.stretch;
        if let Some(box_rect) = loaded.face.glyph_bounding_box(GlyphId(glyph)) {
            return Rect::new(
                f64::from(box_rect.x_min) * across,
                f64::from(box_rect.y_min) * scale,
                f64::from(i32::from(box_rect.x_max) - i32::from(box_rect.x_min)) * across,
                f64::from(i32::from(box_rect.y_max) - i32::from(box_rect.y_min)) * scale,
            );
        }
        return Rect::default();
    }
    let advance = glyph_advance(state, glyph);
    Rect::new(0.0, -state.size * FALLBACK_DESCENT_RATIO, advance, state.size)
}

/// Rasterizes `glyphs` at `positions` using `state` onto `context`, with optional attribute colors.
pub(super) fn render_glyphs_in_context(
    state: &FontState,
    glyphs: &[u16],
    positions: &[Point],
    context: Id,
    fill_override: Option<[f64; 4]>,
    stroke_override: Option<[f64; 4]>,
    stroke_width: Option<f64>,
) {
    let Some(loaded) = state.loaded else {
        return;
    };
    let Some((ctm, text_matrix)) = context_text_transform(context) else {
        return;
    };
    let combined = geometry::concat(geometry::concat(state.matrix, text_matrix), ctm);
    let scale = state.scale();
    let mut outline = Outline::default();
    let count = glyphs.len().min(positions.len());
    for i in 0..count {
        let place = Transform {
            a: state.size,
            b: 0.0,
            c: 0.0,
            d: state.size,
            tx: positions[i].x,
            ty: positions[i].y,
        };
        if draw_color_glyph_in(context, loaded, glyphs[i], geometry::concat(place, combined)) {
            continue;
        }
        let mut builder = CanvasOutlineBuilder {
            outline: &mut outline,
            transform: combined,
            origin: positions[i],
            scale,
            shape: state.shape,
            last: (0.0, 0.0),
        };
        let _ = loaded.face.outline_glyph(GlyphId(glyphs[i]), &mut builder);
    }
    if !outline.is_empty() {
        draw_glyph_outline_in(context, &outline, fill_override, stroke_override, stroke_width);
    }
}

fn union_rect(first: Rect, second: Rect) -> Rect {
    if first.size.width <= 0.0 && first.size.height <= 0.0 {
        return second;
    }
    if second.size.width <= 0.0 && second.size.height <= 0.0 {
        return first;
    }
    let min_x = first.origin.x.min(second.origin.x);
    let min_y = first.origin.y.min(second.origin.y);
    let max_x = (first.origin.x + first.size.width).max(second.origin.x + second.size.width);
    let max_y = (first.origin.y + first.size.height).max(second.origin.y + second.size.height);
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn font_get_glyphs_for_characters(font: Id, characters: *const u16, glyphs: *mut u16, count: isize) -> bool {
    if characters.is_null() || glyphs.is_null() || count <= 0 {
        return true;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let total = count as usize;
    let units = unsafe { std::slice::from_raw_parts(characters, total) };
    let output = unsafe { std::slice::from_raw_parts_mut(glyphs, total) };
    let mut all_mapped = true;
    let mut index = 0usize;
    while index < total {
        let unit = units[index];
        let (character, consumed) = if (0xD800..=0xDBFF).contains(&unit)
            && index + 1 < total
            && (0xDC00..=0xDFFF).contains(&units[index + 1])
        {
            let high = u32::from(unit - 0xD800);
            let low = u32::from(units[index + 1] - 0xDC00);
            let codepoint = 0x1_0000 + ((high << 10) | low);
            (char::from_u32(codepoint).unwrap_or('\u{FFFD}'), 2)
        } else {
            (char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'), 1)
        };
        let glyph = glyph_for_character(&state, character);
        output[index] = glyph;
        if consumed == 2 {
            output[index + 1] = 0;
        }
        if glyph == 0 {
            all_mapped = false;
        }
        index += consumed;
    }
    all_mapped
}

extern "C" fn font_get_ascent(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    font_metrics_tuple(&state).0
}

extern "C" fn font_get_descent(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    font_metrics_tuple(&state).1
}

extern "C" fn font_get_leading(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    font_metrics_tuple(&state).2
}

extern "C" fn font_get_units_per_em(font: Id) -> u32 {
    resolve_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(FALLBACK_UNITS_PER_EM, |loaded| u32::from(loaded.face.units_per_em()))
}

extern "C" fn font_get_glyph_count(font: Id) -> isize {
    resolve_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(0, |loaded| loaded.face.number_of_glyphs() as isize)
}

extern "C" fn font_get_bounding_box(font: Id) -> Rect {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if let Some(loaded) = state.loaded {
        let scale = state.scale();
        let box_rect = loaded.face.global_bounding_box();
        return Rect::new(
            f64::from(box_rect.x_min) * scale,
            f64::from(box_rect.y_min) * scale,
            f64::from(i32::from(box_rect.x_max) - i32::from(box_rect.x_min)) * scale,
            f64::from(i32::from(box_rect.y_max) - i32::from(box_rect.y_min)) * scale,
        );
    }
    Rect::new(0.0, -state.size * FALLBACK_DESCENT_RATIO, state.size, state.size)
}

extern "C" fn font_get_underline_position(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if let Some(loaded) = state.loaded {
        if let Some(metrics) = loaded.face.underline_metrics() {
            return f64::from(metrics.position) * state.scale();
        }
    }
    state.size * FALLBACK_UNDERLINE_POSITION_RATIO
}

extern "C" fn font_get_underline_thickness(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if let Some(loaded) = state.loaded {
        if let Some(metrics) = loaded.face.underline_metrics() {
            return f64::from(metrics.thickness).abs() * state.scale();
        }
    }
    state.size * FALLBACK_UNDERLINE_THICKNESS_RATIO
}

extern "C" fn font_get_slant_angle(font: Id) -> f64 {
    resolve_font_state(font)
        .and_then(|state| state.loaded)
        .map_or(0.0, |loaded| f64::from(loaded.face.italic_angle()))
}

extern "C" fn font_get_cap_height(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if let Some(measures) = stand_in(&state) {
        return state.size * measures.capital;
    }
    if let Some(loaded) = state.loaded {
        if let Some(height) = loaded.face.capital_height() {
            return f64::from(height) * state.scale();
        }
    }
    state.size * FALLBACK_CAP_HEIGHT_RATIO
}

extern "C" fn font_get_x_height(font: Id) -> f64 {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    if let Some(measures) = stand_in(&state) {
        return state.size * measures.small;
    }
    if let Some(loaded) = state.loaded {
        if let Some(height) = loaded.face.x_height() {
            return f64::from(height) * state.scale();
        }
    }
    state.size * FALLBACK_X_HEIGHT_RATIO
}

extern "C" fn font_get_glyph_with_name(font: Id, glyph_name: Id) -> u16 {
    if glyph_name == 0 || !string::is_string(glyph_name) {
        return 0;
    }
    glyph_id_for_name(font, &string::get(glyph_name))
}

extern "C" fn font_get_bounding_rects_for_glyphs(
    font: Id,
    _orientation: u32,
    glyphs: *const u16,
    bounding_rects: *mut Rect,
    count: isize,
) -> Rect {
    if glyphs.is_null() || count <= 0 {
        return Rect::default();
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count as usize) };
    let mut combined = Rect::default();
    for (index, &glyph) in glyph_slice.iter().enumerate() {
        let rect = glyph_bounds(&state, glyph);
        if !bounding_rects.is_null() {
            unsafe { *bounding_rects.add(index) = rect };
        }
        combined = union_rect(combined, rect);
    }
    combined
}

extern "C" fn font_get_optical_bounds_for_glyphs(
    font: Id,
    glyphs: *const u16,
    bounding_rects: *mut Rect,
    count: isize,
    _options: usize,
) -> Rect {
    font_get_bounding_rects_for_glyphs(font, 0, glyphs, bounding_rects, count)
}

extern "C" fn font_get_advances_for_glyphs(
    font: Id,
    orientation: u32,
    glyphs: *const u16,
    advances: *mut Size,
    count: isize,
) -> f64 {
    if glyphs.is_null() || count <= 0 {
        return 0.0;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count as usize) };
    let mut total = 0.0;
    for (index, &glyph) in glyph_slice.iter().enumerate() {
        let size = if orientation == ORIENTATION_VERTICAL {
            let vertical = state
                .loaded
                .and_then(|loaded| loaded.face.glyph_ver_advance(GlyphId(glyph)))
                .map_or(state.size, |value| f64::from(value) * state.scale());
            total += vertical;
            Size {
                width: 0.0,
                height: -vertical,
            }
        } else {
            let horizontal = glyph_advance(&state, glyph);
            total += horizontal;
            Size {
                width: horizontal,
                height: 0.0,
            }
        };
        if !advances.is_null() {
            unsafe { *advances.add(index) = size };
        }
    }
    total
}

extern "C" fn font_get_vertical_translations(font: Id, glyphs: *const u16, translations: *mut Size, count: isize) {
    if glyphs.is_null() || translations.is_null() || count <= 0 {
        return;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let ascent = font_metrics_tuple(&state).0;
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count as usize) };
    for (index, &glyph) in glyph_slice.iter().enumerate() {
        let half_advance = glyph_advance(&state, glyph) * 0.5;
        unsafe {
            *translations.add(index) = Size {
                width: -half_advance,
                height: -ascent,
            };
        }
    }
}

extern "C" fn font_create_path_for_glyph(font: Id, glyph: u16, transform: *const Transform) -> Id {
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let Some(loaded) = state.loaded else {
        return 0;
    };
    let path = new_path();
    let extra = if transform.is_null() {
        IDENTITY
    } else {
        unsafe { *transform }
    };
    let mut builder = PathOutlineBuilder {
        path,
        scale: state.scale(),
        transform: geometry::concat(state.matrix, extra),
        shape: state.shape,
    };
    if loaded.face.outline_glyph(GlyphId(glyph), &mut builder).is_none() {
        return 0;
    }
    path
}

extern "C" fn font_draw_glyphs(font: Id, glyphs: *const u16, positions: *const Point, count: usize, context: Id) {
    if glyphs.is_null() || positions.is_null() || count == 0 || context == 0 {
        return;
    }
    let state = resolve_font_state(font).unwrap_or_else(default_font_state);
    let glyph_slice = unsafe { std::slice::from_raw_parts(glyphs, count) };
    let position_slice = unsafe { std::slice::from_raw_parts(positions, count) };
    render_glyphs_in_context(&state, glyph_slice, position_slice, context, None, None, None);
}

extern "C" fn font_get_ligature_caret_positions(
    _font: Id,
    _glyph: u16,
    _positions: *mut f64,
    _max_positions: isize,
) -> isize {
    0
}
