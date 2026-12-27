//! CoreText `CTRun` glyph shaping, metric queries, underline helpers, and drawing.
//!
//! Used by `core_text::register`, `core_text::line`, and `core_text::frame` to shape UTF-16 text
//! runs into positioned glyphs, query advances/positions/indices/bounds, and draw runs on `Canvas`.
//!
//! Uses `super::{constants, font, font_metrics, paragraph}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: status/shift constants, `RunState` type, sibling shaping/cloning helpers,
//! `register()`, and all 17 `CTRun*` C entry points.

use std::sync::OnceLock;

use super::constants::{
    KEY_ATTRIBUTE_FONT, KEY_ATTRIBUTE_FOREGROUND_COLOR, KEY_ATTRIBUTE_FOREGROUND_FROM_CONTEXT,
    KEY_ATTRIBUTE_GLYPH_INFO, KEY_ATTRIBUTE_STROKE_COLOR, KEY_ATTRIBUTE_STROKE_WIDTH, KEY_ATTRIBUTE_SUPERSCRIPT,
    KEY_ATTRIBUTE_UNDERLINE_COLOR, KEY_ATTRIBUTE_UNDERLINE_STYLE,
};
use super::font::FontState;
use super::font_metrics::{font_metrics_tuple, glyph_bounds, render_glyphs_in_context};
use super::paragraph::glyph_info_override_glyph;
use super::{
    clamp_range, define_counted_class, dictionary_bool, dictionary_entry, dictionary_f64, make_counted_object,
    object_state, CfRange,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    color_rgba, context_text_transform, draw_glyph_outline_in, Kind, Outline, Piece,
};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

const STATUS_RIGHT_TO_LEFT: u32 = 1 << 0;
const STATUS_NON_MONOTONIC: u32 = 1 << 1;
const STATUS_NON_IDENTITY_MATRIX: u32 = 1 << 2;
const SUPERSCRIPT_SHIFT_RATIO: f64 = 0.35;

/// Backing state for a single shaped `CTRunRef`.
#[derive(Clone)]
pub(super) struct RunState {
    pub(super) font: FontState,
    pub(super) attributes: Id,
    pub(super) string_range: CfRange,
    pub(super) glyphs: Vec<u16>,
    pub(super) positions: Vec<Point>,
    pub(super) advances: Vec<Size>,
    pub(super) string_indices: Vec<isize>,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    pub(super) leading: f64,
    /// Where its first glyph stands in the line.
    pub(super) left: f64,
    pub(super) width: f64,
    /// Whether it is read from right to left.
    pub(super) backward: bool,
    pub(super) is_delegate: bool,
}

impl Drop for RunState {
    fn drop(&mut self) {
        release_attributes(self.attributes);
    }
}

/// Gives back what `retained_attributes` made.
pub(super) fn release_attributes(attributes: Id) {
    if attributes == 0 {
        return;
    }
    for (key, value) in collections::dictionary_pairs(attributes) {
        for part in [key, value].into_iter().filter(|&part| counted::is_tracked(part)) {
            counted::release(part);
        }
    }
    counted::release(attributes);
}

static RUN_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 17 `CTRun*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_run_class();
    for (name, function) in [
        ("CTRunGetTypeID", run_get_type_id as usize),
        ("CTRunGetGlyphCount", run_get_glyph_count as usize),
        ("CTRunGetAttributes", run_get_attributes as usize),
        ("CTRunGetStatus", run_get_status as usize),
        ("CTRunGetGlyphsPtr", run_get_glyphs_pointer as usize),
        ("CTRunGetGlyphs", run_get_glyphs as usize),
        ("CTRunGetPositionsPtr", run_get_positions_pointer as usize),
        ("CTRunGetPositions", run_get_positions as usize),
        ("CTRunGetAdvancesPtr", run_get_advances_pointer as usize),
        ("CTRunGetAdvances", run_get_advances as usize),
        ("CTRunGetStringIndicesPtr", run_get_string_indices_pointer as usize),
        ("CTRunGetStringIndices", run_get_string_indices as usize),
        ("CTRunGetStringRange", run_get_string_range as usize),
        ("CTRunGetTypographicBounds", run_get_typographic_bounds as usize),
        ("CTRunGetImageBounds", run_get_image_bounds as usize),
        ("CTRunGetTextMatrix", run_get_text_matrix as usize),
        ("CTRunDraw", run_draw as usize),
    ] {
        registry.function(name, function);
    }
}

/// Returns the backing `RunState` for `run`, if valid.
pub(super) fn run_state(run: Id) -> Option<&'static RunState> {
    let (class, _) = ensure_run_class();
    object_state::<RunState>(run, class)
}

/// Allocates a new counted `CTRunRef` wrapping `state`.
pub(super) fn make_run_object(state: RunState) -> Id {
    let (class, _) = ensure_run_class();
    make_counted_object(class, state)
}

/// A run that shows `piece` in `font`; takes over the reference to `attributes`.
pub(super) fn run_of_piece(piece: &Piece, font: FontState, attributes: Id) -> RunState {
    let shift = dictionary_f64(attributes, KEY_ATTRIBUTE_SUPERSCRIPT).unwrap_or(0.0);
    let shift = shift * font.size * SUPERSCRIPT_SHIFT_RATIO;
    let glyph_info = dictionary_entry(attributes, KEY_ATTRIBUTE_GLYPH_INFO);
    let named = glyph_info_override_glyph(glyph_info);
    let is_delegate = piece.kind == Kind::Picture && named.is_none();
    let (ascent, descent, leading) = match (&piece.style.picture, is_delegate) {
        (Some(room), true) => (room.size.1 + room.bottom, -room.bottom, 0.0),
        _ => font_metrics_tuple(&font),
    };
    let stretch = &piece.stretch;
    let mut run = RunState {
        font,
        attributes,
        string_range: CfRange {
            location: stretch.units.start as isize,
            length: stretch.units.len() as isize,
        },
        glyphs: Vec::with_capacity(stretch.glyphs.len()),
        positions: Vec::with_capacity(stretch.glyphs.len()),
        advances: Vec::with_capacity(stretch.glyphs.len()),
        string_indices: Vec::with_capacity(stretch.glyphs.len()),
        ascent,
        descent,
        leading,
        left: piece.left,
        width: piece.width,
        backward: stretch.backward,
        is_delegate,
    };
    let mut left = piece.left;
    for glyph in &stretch.glyphs {
        run.glyphs.push(named.unwrap_or(glyph.id));
        run.positions.push(Point {
            x: left + glyph.right,
            y: glyph.up + shift,
        });
        run.advances.push(Size {
            width: glyph.advance,
            height: 0.0,
        });
        run.string_indices.push(glyph.unit as isize);
        left += glyph.advance;
    }
    run
}

/// Copies glyph slice `[start, end)` from `source`, rebasing its x positions at `start_x`.
pub(super) fn clone_run_shifted(source: &RunState, start: usize, end: usize, start_x: f64) -> RunState {
    let mut glyphs = Vec::new();
    let mut positions = Vec::new();
    let mut advances = Vec::new();
    let mut string_indices = Vec::new();
    let mut cursor_x = start_x;
    // A glyph may be drawn a little away from where it stands.
    let before: f64 = source.advances[..start.min(source.advances.len())]
        .iter()
        .map(|size| size.width)
        .sum();
    let mut stands_at = source.left + before;
    for index in start..end.min(source.glyphs.len()) {
        glyphs.push(source.glyphs[index]);
        positions.push(Point {
            x: cursor_x + source.positions[index].x - stands_at,
            y: source.positions[index].y,
        });
        stands_at += source.advances[index].width;
        advances.push(source.advances[index]);
        string_indices.push(source.string_indices[index]);
        cursor_x += source.advances[index].width;
    }
    let whole = glyphs.len() == source.glyphs.len();
    let range = match (string_indices.iter().min(), string_indices.iter().max()) {
        _ if whole => source.string_range,
        (Some(&first), Some(&last)) => CfRange {
            location: first,
            length: last - first + 1,
        },
        _ => CfRange::default(),
    };
    RunState {
        font: source.font.clone(),
        attributes: retained_attributes(source.attributes, None),
        string_range: range,
        glyphs,
        positions,
        advances,
        string_indices,
        ascent: source.ascent,
        descent: source.descent,
        leading: source.leading,
        left: start_x,
        width: cursor_x - start_x,
        backward: source.backward,
        is_delegate: source.is_delegate,
    }
}

/// Computes the union of two rectangles, ignoring empty zero-sized rectangles.
pub(super) fn union_rect(first: Rect, second: Rect) -> Rect {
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

/// Computes the glyph image bounds of `run` across `range`.
pub(super) extern "C" fn run_get_image_bounds(run: Id, _context: Id, range: CfRange) -> Rect {
    let Some(state) = run_state(run) else {
        return Rect::default();
    };
    let (start, end) = clamp_range(range, state.glyphs.len(), true);
    let mut combined = Rect::default();
    for index in start..end {
        let mut rect = glyph_bounds(&state.font, state.glyphs[index]);
        rect.origin.x += state.positions[index].x;
        rect.origin.y += state.positions[index].y;
        combined = union_rect(combined, rect);
    }
    combined
}

/// Draws `run` across `range` into `context`.
pub(super) extern "C" fn run_draw(run: Id, context: Id, range: CfRange) {
    if context == 0 {
        return;
    }
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.glyphs.len(), true);
    if start >= end {
        return;
    }
    if !state.is_delegate {
        let (fill_color, stroke_color, stroke_width) = run_colors(state.attributes);
        let scaled_stroke = stroke_width.map(|percent| percent * state.font.size / 100.0);
        render_glyphs_in_context(
            &state.font,
            &state.glyphs[start..end],
            &state.positions[start..end],
            context,
            fill_color,
            stroke_color,
            scaled_stroke,
        );
    }
    draw_run_underline(state, start, end, context);
}

fn ensure_run_class() -> (Class, usize) {
    *RUN_CLASS.get_or_init(|| define_counted_class("CTRun"))
}

/// A held copy of `attributes`, with this font, which it takes over, in place of its own if one is given.
pub(super) fn retained_attributes(attributes: Id, font: Option<Id>) -> Id {
    let mut pairs = match attributes != 0 && collections::is_dictionary(attributes) {
        true => collections::dictionary_pairs(attributes),
        false => Vec::new(),
    };
    let key = font.map(|_| string::make(KEY_ATTRIBUTE_FONT));
    if let (Some(font), Some(key)) = (font, key) {
        pairs.retain(|(own, _)| !string::is_string(*own) || string::get(*own) != KEY_ATTRIBUTE_FONT);
        pairs.push((key, font));
    }
    let created = collections::dictionary_from(&pairs);
    counted::retain(created);
    for given in [font, key].into_iter().flatten() {
        counted::release(given);
    }
    created
}

fn run_colors(attributes: Id) -> (Option<[f64; 4]>, Option<[f64; 4]>, Option<f64>) {
    let use_context_color = dictionary_bool(attributes, KEY_ATTRIBUTE_FOREGROUND_FROM_CONTEXT).unwrap_or(false);
    let fill = if use_context_color {
        None
    } else {
        let color_object = dictionary_entry(attributes, KEY_ATTRIBUTE_FOREGROUND_COLOR);
        let fallback_color = if color_object == 0 {
            dictionary_entry(attributes, "NSColor")
        } else {
            color_object
        };
        color_rgba(fallback_color)
    };
    let stroke_color = color_rgba(dictionary_entry(attributes, KEY_ATTRIBUTE_STROKE_COLOR));
    let stroke_width = dictionary_f64(attributes, KEY_ATTRIBUTE_STROKE_WIDTH);
    (fill, stroke_color, stroke_width)
}

fn draw_run_underline(state: &RunState, start: usize, end: usize, context: Id) {
    let underline_style = dictionary_f64(state.attributes, KEY_ATTRIBUTE_UNDERLINE_STYLE).unwrap_or(0.0) as i64;
    if underline_style == 0 || start >= end {
        return;
    }
    let Some((ctm, text_matrix)) = context_text_transform(context) else {
        return;
    };
    let combined = geometry::concat(text_matrix, ctm);
    let x_start = state.positions[start].x;
    let x_end = state.positions[end - 1].x + state.advances[end - 1].width;
    let underline_y = -state.font.size * 0.1;
    let thickness = (state.font.size * 0.06).max(1.0);
    let mut outline = Outline::default();
    outline.rect(
        Rect::new(x_start, underline_y - thickness * 0.5, x_end - x_start, thickness),
        &|(x, y)| geometry::apply(combined, x, y),
    );
    let underline_color = color_rgba(dictionary_entry(state.attributes, KEY_ATTRIBUTE_UNDERLINE_COLOR))
        .or_else(|| run_colors(state.attributes).0);
    draw_glyph_outline_in(context, &outline, underline_color, None, None);
}

extern "C" fn run_get_type_id() -> usize {
    ensure_run_class().1
}

extern "C" fn run_get_glyph_count(run: Id) -> isize {
    run_state(run).map_or(0, |state| state.glyphs.len() as isize)
}

extern "C" fn run_get_attributes(run: Id) -> Id {
    run_state(run).map_or(0, |state| state.attributes)
}

extern "C" fn run_get_status(run: Id) -> u32 {
    let Some(state) = run_state(run) else {
        return 0;
    };
    let turns = |pair: &[isize]| {
        if state.backward {
            pair[0] < pair[1]
        } else {
            pair[0] > pair[1]
        }
    };
    let mut status = 0;
    if state.backward {
        status |= STATUS_RIGHT_TO_LEFT;
    }
    if state.string_indices.windows(2).any(turns) {
        status |= STATUS_NON_MONOTONIC;
    }
    if state.font.matrix != IDENTITY {
        status |= STATUS_NON_IDENTITY_MATRIX;
    }
    status
}

extern "C" fn run_get_glyphs_pointer(run: Id) -> *const u16 {
    run_state(run).map_or(std::ptr::null(), |state| state.glyphs.as_ptr())
}

extern "C" fn run_get_glyphs(run: Id, range: CfRange, buffer: *mut u16) {
    if buffer.is_null() {
        return;
    }
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.glyphs.len(), true);
    let count = end.saturating_sub(start);
    if count > 0 {
        unsafe { std::ptr::copy_nonoverlapping(state.glyphs.as_ptr().add(start), buffer, count) };
    }
}

extern "C" fn run_get_positions_pointer(run: Id) -> *const Point {
    run_state(run).map_or(std::ptr::null(), |state| state.positions.as_ptr())
}

extern "C" fn run_get_positions(run: Id, range: CfRange, buffer: *mut Point) {
    if buffer.is_null() {
        return;
    }
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.positions.len(), true);
    let count = end.saturating_sub(start);
    if count > 0 {
        unsafe { std::ptr::copy_nonoverlapping(state.positions.as_ptr().add(start), buffer, count) };
    }
}

extern "C" fn run_get_advances_pointer(run: Id) -> *const Size {
    run_state(run).map_or(std::ptr::null(), |state| state.advances.as_ptr())
}

extern "C" fn run_get_advances(run: Id, range: CfRange, buffer: *mut Size) {
    if buffer.is_null() {
        return;
    }
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.advances.len(), true);
    let count = end.saturating_sub(start);
    if count > 0 {
        unsafe { std::ptr::copy_nonoverlapping(state.advances.as_ptr().add(start), buffer, count) };
    }
}

extern "C" fn run_get_string_indices_pointer(run: Id) -> *const isize {
    run_state(run).map_or(std::ptr::null(), |state| state.string_indices.as_ptr())
}

extern "C" fn run_get_string_indices(run: Id, range: CfRange, buffer: *mut isize) {
    if buffer.is_null() {
        return;
    }
    let Some(state) = run_state(run) else {
        return;
    };
    let (start, end) = clamp_range(range, state.string_indices.len(), true);
    let count = end.saturating_sub(start);
    if count > 0 {
        unsafe { std::ptr::copy_nonoverlapping(state.string_indices.as_ptr().add(start), buffer, count) };
    }
}

extern "C" fn run_get_string_range(run: Id) -> CfRange {
    run_state(run).map_or(CfRange::default(), |state| state.string_range)
}

extern "C" fn run_get_typographic_bounds(
    run: Id,
    range: CfRange,
    ascent: *mut f64,
    descent: *mut f64,
    leading: *mut f64,
) -> f64 {
    let Some(state) = run_state(run) else {
        return 0.0;
    };
    let (start, end) = clamp_range(range, state.advances.len(), true);
    if !ascent.is_null() {
        unsafe { *ascent = state.ascent };
    }
    if !descent.is_null() {
        unsafe { *descent = state.descent };
    }
    if !leading.is_null() {
        unsafe { *leading = state.leading };
    }
    state.advances[start..end].iter().map(|size| size.width).sum()
}

extern "C" fn run_get_text_matrix(run: Id) -> Transform {
    run_state(run).map_or(IDENTITY, |state| state.font.matrix)
}
