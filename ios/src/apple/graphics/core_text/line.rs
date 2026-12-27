//! CoreText `CTLine` line creation, truncation, justification, bounds, hit-testing, and drawing.
//!
//! Used by `core_text::register` and `core_text::frame` to build lines from attributed strings,
//! truncate or justify runs, compute typographic and image bounds, map hit coordinates to string
//! indices, and draw lines into a `CGContext`.
//!
//! Uses `super::{font, font_metrics, run, setting}`, `crate::apple::core_data::collections`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: truncation/bounds constants, `LineState` type, sibling line-building and
//! attributed-string helpers, `register()`, and all 15 `CTLine*` C entry points.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use super::font::default_font_state;
use super::font_metrics::font_metrics_tuple;
use super::run::{clone_run_shifted, make_run_object, run_draw, run_get_image_bounds, run_state, union_rect, RunState};
use super::setting::SetText;
use super::{define_counted_class, make_counted_object, object_state, CfRange};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{
    context_text_style, context_text_transform, is_pdf_context, letter_at, letters_between, record_pdf_text,
    set_context_text_position, Letter,
};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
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
    /// Its letters from left to right within each run.
    letters: Vec<Letter>,
    shown: Shown,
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

/// Builds a `CTLineRef` of the letters `units` of `text`, which begins at `offset`.
pub(super) fn line_of(text: &SetText, units: Range<usize>, offset: f64) -> Id {
    let range = CfRange {
        location: units.start as isize,
        length: units.len() as isize,
    };
    let backward = units.start < text.count() && text.paragraph(units.start).is_backward();
    let (runs, trailing) = text.runs(units, offset);
    let runs = runs.into_iter().filter(|run| !run.glyphs.is_empty());
    let shown = Shown {
        units: text.units.clone(),
        backward,
    };
    make_line(runs.map(make_run_object).collect(), range, trailing, shown)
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

/// The text a line shows part of.
#[derive(Clone)]
struct Shown {
    units: Arc<Vec<u16>>,
    /// Whether the line runs from right to left as a whole.
    backward: bool,
}

/// `trailing`: how much of the line's width spaces at its end take.
fn make_line(runs: Vec<Id>, string_range: CfRange, trailing: f64, shown: Shown) -> Id {
    let mut reach: Option<(f64, f64, f64)> = None;
    let mut width = 0.0f64;
    let mut glyph_count = 0usize;
    let mut letters = Vec::new();
    for state in runs.iter().filter_map(|&run| run_state(run)) {
        let (up, down, gap) = reach.unwrap_or((state.ascent, state.descent, state.leading));
        reach = Some((up.max(state.ascent), down.max(state.descent), gap.max(state.leading)));
        width += state.width;
        glyph_count += state.glyphs.len();
        let glyphs = state.string_indices.iter().zip(&state.advances);
        let glyphs = glyphs.map(|(&unit, advance)| (unit as usize, advance.width));
        let end = (state.string_range.location + state.string_range.length) as usize;
        letters.extend(letters_between(glyphs, state.left, end, state.backward, &shown.units));
    }
    let (ascent, descent, leading) = reach.unwrap_or_else(|| font_metrics_tuple(&default_font_state()));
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
            trailing_whitespace: trailing,
            glyph_count,
            letters,
            shown,
        },
    )
}

extern "C" fn line_get_type_id() -> usize {
    ensure_line_class().1
}

extern "C" fn line_create_with_attributed(attributed_string: Id) -> Id {
    let text = SetText::of(attributed_string);
    let count = text.count();
    line_of(&text, 0..count, 0.0)
}

/// Copies glyphs `from..to` of a line, counted through all its runs, so that they begin at `left`; and how wide they are.
fn copied_runs(state: &LineState, from: usize, to: usize, left: f64) -> (Vec<Id>, f64) {
    let (mut made, mut width, mut before) = (Vec::new(), 0.0, 0);
    for source in state.runs.iter().filter_map(|&run| run_state(run)) {
        let count = source.glyphs.len();
        let (start, end) = (
            from.clamp(before, before + count) - before,
            to.clamp(before, before + count) - before,
        );
        if start < end {
            let copy = clone_run_shifted(source, start, end, left + width);
            width += copy.width;
            made.push(make_run_object(copy));
        }
        before += count;
    }
    (made, width)
}

extern "C" fn line_create_truncated(line: Id, width: f64, truncation_type: u32, truncation_token: Id) -> Id {
    let Some(state) = line_state(line) else {
        return 0;
    };
    let count = state.glyph_count;
    if state.width <= width {
        let (runs, _) = copied_runs(state, 0, count, 0.0);
        return make_line(runs, state.string_range, state.trailing_whitespace, state.shown.clone());
    }
    let token = line_state(truncation_token);
    let budget = width - token.map_or(0.0, |token| token.width);
    if budget < 0.0 {
        return 0;
    }
    let runs = state.runs.iter().filter_map(|&run| run_state(run));
    let wide: Vec<f64> = runs
        .flat_map(|run| run.advances.iter().map(|advance| advance.width))
        .collect();
    let fitting = |widths: &mut dyn Iterator<Item = &f64>, room: f64| {
        let mut used = 0.0;
        widths
            .take_while(|&&wide| (used + wide <= room).then(|| used += wide).is_some())
            .count()
    };
    let (front, back) = match truncation_type {
        TRUNCATION_START => (0, fitting(&mut wide.iter().rev(), budget)),
        TRUNCATION_MIDDLE => {
            let front = fitting(&mut wide.iter(), budget * 0.5);
            let used: f64 = wide[..front].iter().sum();
            (front, fitting(&mut wide[front..].iter().rev(), budget - used))
        }
        // `kCTLineTruncationEnd` and anything else.
        _ => (fitting(&mut wide.iter(), budget), 0),
    };
    let (mut runs, mut left) = copied_runs(state, 0, front, 0.0);
    if let Some(token) = token {
        let (made, wide) = copied_runs(token, 0, token.glyph_count, left);
        runs.extend(made);
        left += wide;
    }
    runs.extend(copied_runs(state, count - back, count, left).0);
    make_line(runs, state.string_range, 0.0, state.shown.clone())
}

pub(super) extern "C" fn line_create_justified(line: Id, justification_factor: f64, justification_width: f64) -> Id {
    let Some(state) = line_state(line) else {
        return 0;
    };
    let factor = justification_factor.clamp(0.0, 1.0);
    let extra = (justification_width - (state.width - state.trailing_whitespace)) * factor;
    let spaces_from = state.letters.iter().rev().find(|letter| !is_space(state, letter));
    let last = spaces_from.map_or(0, |letter| letter.units.start as isize);
    let stretches = |run: &RunState, at: usize| {
        let unit = run.string_indices[at];
        unit < last && state.shown.units.get(unit as usize) == Some(&0x20)
    };
    let runs = || state.runs.iter().filter_map(|&run| run_state(run));
    let spaces: usize = runs()
        .map(|run| (0..run.glyphs.len()).filter(|&at| stretches(run, at)).count())
        .sum();
    // A line without spaces is spread between all its letters.
    let gaps = if spaces > 0 {
        spaces
    } else {
        state.glyph_count.saturating_sub(1)
    };
    let each = if gaps > 0 && extra > 0.0 {
        extra / gaps as f64
    } else {
        0.0
    };
    let (mut made, mut left, mut seen) = (Vec::new(), 0.0, 0);
    for source in runs() {
        let mut copy = clone_run_shifted(source, 0, source.glyphs.len(), left);
        let mut added = 0.0;
        for at in 0..copy.glyphs.len() {
            copy.positions[at].x += added;
            seen += 1;
            if (spaces > 0 && stretches(source, at)) || (spaces == 0 && seen <= gaps) {
                copy.advances[at].width += each;
                added += each;
            }
        }
        copy.width += added;
        left += copy.width;
        made.push(make_run_object(copy));
    }
    make_line(made, state.string_range, state.trailing_whitespace, state.shown.clone())
}

fn is_space(state: &LineState, letter: &Letter) -> bool {
    let unit = state.shown.units.get(letter.units.start);
    unit.is_none_or(|unit| matches!(unit, 0x09..=0x0D | 0x20 | 0x85 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x3000))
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
    if is_pdf_context(context) {
        if let Some((ctm, text_matrix, default_fill)) = context_text_style(context) {
            let start = state.string_range.location.max(0) as usize;
            let end = (start + state.string_range.length.max(0) as usize).min(state.shown.units.len());
            let text = String::from_utf16_lossy(&state.shown.units[start..end]);
            let font_size = state
                .runs
                .first()
                .and_then(|&run| run_state(run))
                .map_or(12.0, |run| run.font.size);
            if record_pdf_text(context, &text, font_size, default_fill, ctm, text_matrix) {
                set_context_text_position(
                    context,
                    Point {
                        x: text_matrix.tx + state.width,
                        y: text_matrix.ty,
                    },
                );
                return;
            }
        }
    }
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
    match letter_at(&state.letters, position.x) {
        Some((at, share)) if share < 0.5 => state.letters[at].units.start as isize,
        Some((at, _)) => state.letters[at].units.end as isize,
        None => state.string_range.location,
    }
}

extern "C" fn line_get_offset_for_string_index(line: Id, character_index: isize, secondary: *mut f64) -> f64 {
    let offset = line_state(line).map_or(0.0, |state| {
        let unit = character_index.max(state.string_range.location) as usize;
        let letter = state.letters.iter().find(|letter| letter.units.contains(&unit));
        match letter {
            Some(letter) if letter.units.start == unit => letter.start(),
            // Inside of a letter made of several: behind it.
            Some(letter) => letter.end(),
            None if state.shown.backward => 0.0,
            None => state.width,
        }
    });
    if !secondary.is_null() {
        unsafe { *secondary = offset };
    }
    offset
}
