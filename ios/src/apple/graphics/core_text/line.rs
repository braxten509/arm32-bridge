//! CoreText `CTLine` line creation, truncation, justification, bounds, hit-testing, and drawing.
//!
//! Used by `core_text::register` and `core_text::frame` to build lines from attributed strings,
//! truncate or justify runs, compute typographic and image bounds, map hit coordinates to string
//! indices, and draw lines into a `CGContext`.
//!
//! Uses `super::{constants, font, font_metrics, run}`, `crate::apple::core_data::{attributed,
//! collections, string}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: truncation/bounds constants, `LineState` type, sibling line-building and
//! attributed-string helpers, `register()`, and all 15 `CTLine*` C entry points.

use std::sync::OnceLock;

use super::constants::KEY_ATTRIBUTE_FONT;
use super::font::{default_font_state, resolve_font_state, FontState};
use super::font_metrics::font_metrics_tuple;
use super::run::{
    clone_run_shifted, make_run_object, run_draw, run_get_image_bounds, run_state, shape_run_for_units, union_rect,
    RunState,
};
use super::{define_counted_class, dictionary_entry, make_counted_object, object_state, CfRange};
use crate::apple::core_data::{attributed, collections, string};
use crate::apple::graphics::drawing::{context_text_transform, set_context_text_position};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const TRUNCATION_START: u32 = 0;
const TRUNCATION_MIDDLE: u32 = 2;
const BOUNDS_EXCLUDE_LEADING: usize = 1 << 0;
const BOUNDS_USE_GLYPH_PATH: usize = 1 << 3;
const BOUNDS_USE_OPTICAL: usize = 1 << 4;

/// Backing state for a `CTLineRef` holding one or more shaped `CTRunRef` objects.
pub(super) struct LineState {
    pub(super) runs: Vec<Id>,
    pub(super) runs_array: Id,
    pub(super) string_range: CfRange,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    pub(super) leading: f64,
    pub(super) width: f64,
    pub(super) trailing_whitespace: f64,
    pub(super) glyph_count: usize,
}

impl Drop for LineState {
    fn drop(&mut self) {
        for &run in &self.runs {
            counted::release(run);
        }
    }
}

static LINE_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 15 `CTLine*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_line_class();
    for (name, function) in [
        ("CTLineGetTypeID", line_get_type_id as usize),
        ("CTLineCreateWithAttributedString", line_create_with_attributed as usize),
        ("CTLineCreateTruncatedLine", line_create_truncated as usize),
        ("CTLineCreateJustifiedLine", line_create_justified as usize),
        ("CTLineGetGlyphCount", line_get_glyph_count as usize),
        ("CTLineGetGlyphRuns", line_get_glyph_runs as usize),
        ("CTLineGetStringRange", line_get_string_range as usize),
        ("CTLineGetPenOffsetForFlush", line_get_pen_offset_for_flush as usize),
        ("CTLineDraw", line_draw as usize),
        ("CTLineGetTypographicBounds", line_get_typographic_bounds as usize),
        ("CTLineGetBoundsWithOptions", line_get_bounds_with_options as usize),
        (
            "CTLineGetTrailingWhitespaceWidth",
            line_get_trailing_whitespace_width as usize,
        ),
        ("CTLineGetImageBounds", line_get_image_bounds as usize),
        (
            "CTLineGetStringIndexForPosition",
            line_get_string_index_for_position as usize,
        ),
        (
            "CTLineGetOffsetForStringIndex",
            line_get_offset_for_string_index as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Builds a `CTLineRef` covering UTF-16 slice `[start, end)` of `attributed_string` at `offset_x`.
pub(super) fn create_line_for_slice(attributed_string: Id, start: usize, end: usize, offset_x: f64) -> Id {
    let full_text = attributed_plain_text(attributed_string);
    let units: Vec<u16> = full_text.encode_utf16().collect();
    let clamped_start = start.min(units.len());
    let clamped_end = end.min(units.len()).max(clamped_start);
    let mut runs = Vec::new();
    let mut cursor = clamped_start;
    let mut cursor_x = offset_x;
    while cursor < clamped_end {
        let (attributes, run_end) = attributed_run_at(attributed_string, cursor, clamped_end);
        let font = resolve_font_attribute(attributes);
        let run = shape_run_for_units(&units[cursor..run_end], cursor, font, attributes, cursor_x);
        cursor_x += run.width;
        if !run.glyphs.is_empty() {
            runs.push(make_run_object(run));
        }
        cursor = run_end;
    }
    make_line_from_runs(
        runs,
        CfRange {
            location: clamped_start as isize,
            length: (clamped_end - clamped_start) as isize,
        },
    )
}

/// Queries the attribute dictionary and effective end UTF-16 index at `index` (clamped to `limit`).
pub(super) fn attributed_run_at(attributed_string: Id, index: usize, limit: usize) -> (Id, usize) {
    if attributed_string == 0 || !runtime::responds(attributed_string, "attributesAtIndex:effectiveRange:") {
        return (0, limit);
    }
    let mut effective = CfRange::default();
    let attributes = runtime::send(
        attributed_string,
        "attributesAtIndex:effectiveRange:",
        &[index, &mut effective as *mut CfRange as usize],
    );
    let end = if effective.length > 0 {
        (effective.location.max(0) as usize)
            .saturating_add(effective.length as usize)
            .clamp(index + 1, limit)
    } else {
        limit
    };
    (attributes, end)
}

/// Returns the plain text string from an `NSAttributedString`/`CFAttributedString` or `NSString`.
pub(super) fn attributed_plain_text(attributed_string: Id) -> String {
    if attributed_string == 0 {
        return String::new();
    }
    if string::is_string(attributed_string) {
        return string::get(attributed_string);
    }
    let text = attributed::text(attributed_string);
    if !text.is_empty() || !runtime::responds(attributed_string, "string") {
        return text;
    }
    let string_object = runtime::send(attributed_string, "string", &[]);
    if string_object != 0 && string::is_string(string_object) {
        string::get(string_object)
    } else {
        String::new()
    }
}

/// Returns the attribute dictionary of an attributed string, or `0` if absent.
pub(super) fn attributed_dictionary(attributed_string: Id) -> Id {
    if attributed_string == 0 || !runtime::responds(attributed_string, "attributesAtIndex:effectiveRange:") {
        return 0;
    }
    runtime::send(attributed_string, "attributesAtIndex:effectiveRange:", &[0, 0])
}

/// Returns the `FontState` specified by `attributes` (falling back to Helvetica 12pt).
pub(super) fn resolve_font_attribute(attributes: Id) -> FontState {
    let font_object = dictionary_entry(attributes, KEY_ATTRIBUTE_FONT);
    resolve_font_state(font_object).unwrap_or_else(default_font_state)
}

/// Returns the `LineState` backing `line`, if valid.
pub(super) fn line_state(line: Id) -> Option<&'static LineState> {
    let (class, _) = ensure_line_class();
    object_state::<LineState>(line, class)
}

/// Draws `line` into `context` at the context's current text position.
pub(super) fn draw_line_on_context(line: Id, context: Id) {
    line_draw(line, context);
}

fn ensure_line_class() -> (Class, usize) {
    *LINE_CLASS.get_or_init(|| define_counted_class("CTLine"))
}

fn make_line_from_runs(runs: Vec<Id>, string_range: CfRange) -> Id {
    let mut ascent = 0.0f64;
    let mut descent = 0.0f64;
    let mut leading = 0.0f64;
    let mut width = 0.0f64;
    let mut glyph_count = 0usize;
    let mut trailing_whitespace = 0.0f64;
    for &run in &runs {
        if let Some(state) = run_state(run) {
            ascent = ascent.max(state.ascent);
            descent = descent.max(state.descent);
            leading = leading.max(state.leading);
            width += state.width;
            glyph_count += state.glyphs.len();
            trailing_whitespace = state.trailing_whitespace;
        }
    }
    if runs.is_empty() {
        let defaults = font_metrics_tuple(&default_font_state());
        ascent = defaults.0;
        descent = defaults.1;
        leading = defaults.2;
    }
    let runs_array = collections::array_from_unretained(&runs);
    let (class, _) = ensure_line_class();
    make_counted_object(
        class,
        LineState {
            runs,
            runs_array,
            string_range,
            ascent,
            descent,
            leading,
            width,
            trailing_whitespace,
            glyph_count,
        },
    )
}

extern "C" fn line_get_type_id() -> usize {
    ensure_line_class().1
}

extern "C" fn line_create_with_attributed(attributed_string: Id) -> Id {
    let total = attributed_plain_text(attributed_string).encode_utf16().count();
    create_line_for_slice(attributed_string, 0, total, 0.0)
}

extern "C" fn line_create_truncated(line: Id, width: f64, truncation_type: u32, truncation_token: Id) -> Id {
    let Some(state) = line_state(line) else {
        return 0;
    };
    if state.width <= width {
        let copied_runs: Vec<Id> = state
            .runs
            .iter()
            .filter_map(|&run| run_state(run))
            .map(|entry| make_run_object(clone_run_shifted(entry, 0, entry.glyphs.len(), 0.0)))
            .collect();
        return make_line_from_runs(copied_runs, state.string_range);
    }
    let token_runs: Vec<RunState> = if truncation_token != 0 {
        line_state(truncation_token)
            .map(|token| token.runs.iter().filter_map(|&run| run_state(run).cloned()).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let token_width: f64 = token_runs.iter().map(|run| run.width).sum();
    let budget = (width - token_width).max(0.0);
    let Some(first_run) = state.runs.first().and_then(|&run| run_state(run)) else {
        return 0;
    };
    let mut output_runs = Vec::new();
    let mut cursor_x = 0.0;
    match truncation_type {
        TRUNCATION_START => {
            for token_run in &token_runs {
                let shifted = clone_run_shifted(token_run, 0, token_run.glyphs.len(), cursor_x);
                cursor_x += shifted.width;
                output_runs.push(make_run_object(shifted));
            }
            let mut used = 0.0;
            let mut keep_start = first_run.glyphs.len();
            while keep_start > 0 && used + first_run.advances[keep_start - 1].width <= budget {
                keep_start -= 1;
                used += first_run.advances[keep_start].width;
            }
            if keep_start < first_run.glyphs.len() {
                output_runs.push(make_run_object(clone_run_shifted(
                    first_run,
                    keep_start,
                    first_run.glyphs.len(),
                    cursor_x,
                )));
            }
        }
        TRUNCATION_MIDDLE => {
            let half = budget * 0.5;
            let (mut head_end, mut head_width) = (0usize, 0.0);
            while head_end < first_run.glyphs.len() && head_width + first_run.advances[head_end].width <= half {
                head_width += first_run.advances[head_end].width;
                head_end += 1;
            }
            if head_end > 0 {
                let head = clone_run_shifted(first_run, 0, head_end, cursor_x);
                cursor_x += head.width;
                output_runs.push(make_run_object(head));
            }
            for token_run in &token_runs {
                let shifted = clone_run_shifted(token_run, 0, token_run.glyphs.len(), cursor_x);
                cursor_x += shifted.width;
                output_runs.push(make_run_object(shifted));
            }
            let (mut tail_start, mut tail_width) = (first_run.glyphs.len(), 0.0);
            while tail_start > head_end && tail_width + first_run.advances[tail_start - 1].width <= half {
                tail_start -= 1;
                tail_width += first_run.advances[tail_start].width;
            }
            if tail_start < first_run.glyphs.len() {
                output_runs.push(make_run_object(clone_run_shifted(
                    first_run,
                    tail_start,
                    first_run.glyphs.len(),
                    cursor_x,
                )));
            }
        }
        _ => {
            // `kCTLineTruncationEnd` and fallback.
            let (mut keep_end, mut used) = (0usize, 0.0);
            while keep_end < first_run.glyphs.len() && used + first_run.advances[keep_end].width <= budget {
                used += first_run.advances[keep_end].width;
                keep_end += 1;
            }
            if keep_end > 0 {
                let kept = clone_run_shifted(first_run, 0, keep_end, cursor_x);
                cursor_x += kept.width;
                output_runs.push(make_run_object(kept));
            }
            for token_run in &token_runs {
                let shifted = clone_run_shifted(token_run, 0, token_run.glyphs.len(), cursor_x);
                cursor_x += shifted.width;
                output_runs.push(make_run_object(shifted));
            }
        }
    }
    make_line_from_runs(output_runs, state.string_range)
}

extern "C" fn line_create_justified(line: Id, justification_factor: f64, justification_width: f64) -> Id {
    let Some(state) = line_state(line) else {
        return 0;
    };
    let factor = justification_factor.clamp(0.0, 1.0);
    let visible_width = (state.width - state.trailing_whitespace).max(0.0);
    let extra = if factor > 0.0 && justification_width > visible_width {
        (justification_width - visible_width) * factor
    } else {
        0.0
    };
    let total_gaps = state.glyph_count.saturating_sub(1);
    let per_glyph_extra = if total_gaps > 0 { extra / total_gaps as f64 } else { 0.0 };
    let mut new_runs = Vec::with_capacity(state.runs.len());
    let mut cursor_x = 0.0;
    let mut emitted = 0usize;
    for &run in &state.runs {
        if let Some(source) = run_state(run) {
            let mut copy = clone_run_shifted(source, 0, source.glyphs.len(), cursor_x);
            let mut local_x = cursor_x;
            for i in 0..copy.glyphs.len() {
                copy.positions[i].x = local_x;
                let bonus = if emitted < total_gaps { per_glyph_extra } else { 0.0 };
                copy.advances[i].width += bonus;
                local_x += copy.advances[i].width;
                emitted += 1;
            }
            copy.width = local_x - cursor_x;
            cursor_x = local_x;
            new_runs.push(make_run_object(copy));
        }
    }
    make_line_from_runs(new_runs, state.string_range)
}

extern "C" fn line_get_glyph_count(line: Id) -> isize {
    line_state(line).map_or(0, |state| state.glyph_count as isize)
}

extern "C" fn line_get_glyph_runs(line: Id) -> Id {
    line_state(line).map_or(0, |state| state.runs_array)
}

extern "C" fn line_get_string_range(line: Id) -> CfRange {
    line_state(line).map_or(CfRange::default(), |state| state.string_range)
}

extern "C" fn line_get_pen_offset_for_flush(line: Id, flush_factor: f64, flush_width: f64) -> f64 {
    let Some(state) = line_state(line) else {
        return 0.0;
    };
    let visible = (state.width - state.trailing_whitespace).max(0.0);
    (flush_width - visible) * flush_factor.clamp(0.0, 1.0)
}

extern "C" fn line_draw(line: Id, context: Id) {
    if context == 0 {
        return;
    }
    let Some(state) = line_state(line) else {
        return;
    };
    let start_matrix = context_text_transform(context).map(|(_, text_matrix)| text_matrix);
    for &run in &state.runs {
        run_draw(run, context, CfRange::default());
    }
    if let Some(text_matrix) = start_matrix {
        set_context_text_position(
            context,
            Point {
                x: text_matrix.tx + state.width,
                y: text_matrix.ty,
            },
        );
    }
}

extern "C" fn line_get_typographic_bounds(line: Id, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64 {
    let Some(state) = line_state(line) else {
        return 0.0;
    };
    if !ascent.is_null() {
        unsafe { *ascent = state.ascent };
    }
    if !descent.is_null() {
        unsafe { *descent = state.descent };
    }
    if !leading.is_null() {
        unsafe { *leading = state.leading };
    }
    state.width
}

extern "C" fn line_get_bounds_with_options(line: Id, options: usize) -> Rect {
    let Some(state) = line_state(line) else {
        return Rect::default();
    };
    if options & (BOUNDS_USE_GLYPH_PATH | BOUNDS_USE_OPTICAL) != 0 {
        return line_get_image_bounds(line, 0);
    }
    let leading = if options & BOUNDS_EXCLUDE_LEADING != 0 {
        0.0
    } else {
        state.leading
    };
    Rect::new(0.0, -state.descent, state.width, state.ascent + state.descent + leading)
}

extern "C" fn line_get_trailing_whitespace_width(line: Id) -> f64 {
    line_state(line).map_or(0.0, |state| state.trailing_whitespace)
}

extern "C" fn line_get_image_bounds(line: Id, context: Id) -> Rect {
    let Some(state) = line_state(line) else {
        return Rect::default();
    };
    let mut combined = Rect::default();
    for &run in &state.runs {
        let rect = run_get_image_bounds(run, context, CfRange::default());
        combined = union_rect(combined, rect);
    }
    combined
}

extern "C" fn line_get_string_index_for_position(line: Id, position: Point) -> isize {
    let Some(state) = line_state(line) else {
        return -1;
    };
    if position.x <= 0.0 {
        return state.string_range.location;
    }
    for &run in &state.runs {
        if let Some(entry) = run_state(run) {
            for i in 0..entry.glyphs.len() {
                let start_x = entry.positions[i].x;
                let width = entry.advances[i].width;
                if position.x < start_x + width * 0.5 {
                    return entry.string_indices[i];
                }
                if position.x < start_x + width {
                    return entry.string_indices[i] + 1;
                }
            }
        }
    }
    state.string_range.location + state.string_range.length
}

extern "C" fn line_get_offset_for_string_index(line: Id, character_index: isize, secondary: *mut f64) -> f64 {
    let Some(state) = line_state(line) else {
        if !secondary.is_null() {
            unsafe { *secondary = 0.0 };
        }
        return 0.0;
    };
    let mut offset = 0.0;
    let range_end = state.string_range.location + state.string_range.length;
    if character_index >= range_end {
        offset = state.width;
    } else if character_index > state.string_range.location {
        'search: for &run in &state.runs {
            if let Some(entry) = run_state(run) {
                for i in 0..entry.glyphs.len() {
                    if entry.string_indices[i] >= character_index {
                        offset = entry.positions[i].x;
                        break 'search;
                    }
                    offset = entry.positions[i].x + entry.advances[i].width;
                }
            }
        }
    }
    if !secondary.is_null() {
        unsafe { *secondary = offset };
    }
    offset
}
