//! CoreText `CTTypesetter`, `CTFramesetter`, and `CTFrame` multi-line text layout and drawing.
//!
//! Used by `core_text::register` to break attributed strings into lines respecting word and
//! cluster boundaries, measure constrained multi-line text frames, lay out line origins inside
//! a `CGPath` bounding box, and draw frames onto a `CGContext`.
//!
//! Uses `super::{line, run, setting}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: state types for typesetter/framesetter/frame, layout helpers, `register()`,
//! and C entry points for `CTTypesetter*`, `CTFramesetter*`, and `CTFrame*`.

use std::sync::OnceLock;

use super::line::{draw_line_on_context, line_create_justified, line_of, line_state, LineState};
use super::run::run_state;
use super::setting::SetText;
use super::{clamp_range, define_counted_class, make_counted_object, object_state, CfRange};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{
    clip_path_in, context_text_transform, path_bounds, path_copy, path_points, restore_state, save_state,
    set_context_text_position,
};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

/// Wider or higher than this is as good as endless.
const ENDLESS: f64 = 1e7;
/// Lines that fit exactly do fit.
const ROUNDING: f64 = 0.01;
// NSTextAlignment
const CENTER: isize = 1;
const RIGHT: isize = 2;
const JUSTIFIED: isize = 3;
const NATURAL: isize = 4;
// Line break modes; from clipping on a paragraph stays on one line.
const CHARACTER_WRAP: isize = 1;
const CLIPS: isize = 2;

struct TypesetterState {
    text: SetText,
    options: Id,
}

impl Drop for TypesetterState {
    fn drop(&mut self) {
        if self.options != 0 {
            counted::release(self.options);
        }
    }
}

struct FramesetterState {
    typesetter: Id,
}

impl Drop for FramesetterState {
    fn drop(&mut self) {
        if self.typesetter != 0 {
            counted::release(self.typesetter);
        }
    }
}

struct FrameState {
    string_range: CfRange,
    visible_range: CfRange,
    path: Id,
    path_origin: Point,
    frame_attributes: Id,
    lines: Vec<Id>,
    lines_array: Id,
    origins: Vec<Point>,
}

impl Drop for FrameState {
    fn drop(&mut self) {
        if self.path != 0 {
            counted::release(self.path);
        }
        for &line in &self.lines {
            counted::release(line);
        }
        if self.frame_attributes != 0 {
            counted::release(self.frame_attributes);
        }
    }
}

static TYPESETTER_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static FRAMESETTER_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static FRAME_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 9 `CTTypesetter*`, 5 `CTFramesetter*`, and 8 `CTFrame*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_typesetter_class();
    ensure_framesetter_class();
    ensure_frame_class();
    for (name, function) in [
        ("CTTypesetterGetTypeID", typesetter_get_type_id as usize),
        (
            "CTTypesetterCreateWithAttributedString",
            typesetter_create_with_attributed as usize,
        ),
        (
            "CTTypesetterCreateWithAttributedStringAndOptions",
            typesetter_create_with_attributed_and_options as usize,
        ),
        (
            "CTTypesetterCreateLineWithOffset",
            typesetter_create_line_with_offset as usize,
        ),
        ("CTTypesetterCreateLine", typesetter_create_line as usize),
        (
            "CTTypesetterSuggestLineBreakWithOffset",
            typesetter_suggest_line_break_with_offset as usize,
        ),
        ("CTTypesetterSuggestLineBreak", typesetter_suggest_line_break as usize),
        (
            "CTTypesetterSuggestClusterBreakWithOffset",
            typesetter_suggest_cluster_break_with_offset as usize,
        ),
        (
            "CTTypesetterSuggestClusterBreak",
            typesetter_suggest_cluster_break as usize,
        ),
        ("CTFramesetterGetTypeID", framesetter_get_type_id as usize),
        (
            "CTFramesetterCreateWithAttributedString",
            framesetter_create_with_attributed as usize,
        ),
        ("CTFramesetterCreateFrame", framesetter_create_frame as usize),
        ("CTFramesetterGetTypesetter", framesetter_get_typesetter as usize),
        (
            "CTFramesetterSuggestFrameSizeWithConstraints",
            framesetter_suggest_frame_size as usize,
        ),
        ("CTFrameGetTypeID", frame_get_type_id as usize),
        ("CTFrameGetStringRange", frame_get_string_range as usize),
        ("CTFrameGetVisibleStringRange", frame_get_visible_string_range as usize),
        ("CTFrameGetPath", frame_get_path as usize),
        ("CTFrameGetFrameAttributes", frame_get_frame_attributes as usize),
        ("CTFrameGetLines", frame_get_lines as usize),
        ("CTFrameGetLineOrigins", frame_get_line_origins as usize),
        ("CTFrameDraw", frame_draw as usize),
    ] {
        registry.function(name, function);
    }
}

fn ensure_typesetter_class() -> (Class, usize) {
    *TYPESETTER_CLASS.get_or_init(|| define_counted_class("CTTypesetter"))
}

fn ensure_framesetter_class() -> (Class, usize) {
    *FRAMESETTER_CLASS.get_or_init(|| define_counted_class("CTFramesetter"))
}

fn ensure_frame_class() -> (Class, usize) {
    *FRAME_CLASS.get_or_init(|| define_counted_class("CTFrame"))
}

fn typesetter_state(typesetter: Id) -> Option<&'static TypesetterState> {
    let (class, _) = ensure_typesetter_class();
    object_state::<TypesetterState>(typesetter, class)
}

fn framesetter_state(framesetter: Id) -> Option<&'static FramesetterState> {
    let (class, _) = ensure_framesetter_class();
    object_state::<FramesetterState>(framesetter, class)
}

fn frame_state(frame: Id) -> Option<&'static FrameState> {
    let (class, _) = ensure_frame_class();
    object_state::<FrameState>(frame, class)
}

fn suggest_break_length(typesetter: Id, start_index: isize, width: f64, anywhere: bool) -> isize {
    match typesetter_state(typesetter) {
        Some(state) if start_index >= 0 => state.text.fitting(start_index as usize, width, anywhere) as isize,
        _ => 0,
    }
}

/// Lines in a box: where each begins (from the box's lower left corner), what they show, and how big they are.
struct Filled {
    lines: Vec<Id>,
    origins: Vec<Point>,
    visible: CfRange,
    size: Size,
}

/// How far a line reaches above and below what it stands on, and the gap after it: in whole points, as Apple adds
/// them up. Three old fonts get more room above.
fn line_reach(line: &LineState) -> (f64, f64, f64) {
    const ROOMIER: [&str; 2] = ["Helvetica", "Courier"];
    const MORE: f64 = 0.2;
    let mut reach = (0.0f64, 0.0f64, 0.0f64);
    let runs = line.runs.iter().filter_map(|&run| run_state(run));
    let mut add = |up: f64, down: f64, gap: f64, family: &str| {
        let more = if ROOMIER.contains(&family) {
            ((up + down) * MORE).ceil()
        } else {
            0.0
        };
        reach = (
            reach.0.max(up.round() + more),
            reach.1.max(down.round()),
            reach.2.max(gap.round()),
        );
    };
    for run in runs {
        let family = run.font.name.split('-').next().unwrap_or_default();
        add(
            run.ascent,
            run.descent,
            run.leading,
            if run.is_delegate { "" } else { family },
        );
    }
    if line.runs.is_empty() {
        add(line.ascent, line.descent, line.leading, "Helvetica");
    }
    reach
}

/// The free part of a line inside `path`, from the left edge of its box, `top` and `bottom` counted down from there.
fn free_part(shape: Option<&(Vec<Vec<Point>>, Rect)>, top: f64, bottom: f64, width: f64) -> (f64, f64) {
    let Some((figures, bounds)) = shape else {
        return (0.0, width);
    };
    let highest = bounds.origin.y + bounds.size.height;
    let mut part = (0.0f64, width);
    // The narrowest of three places: at the top of the line, its middle and its bottom.
    for share in [0.02, 0.5, 0.98] {
        let height = highest - (top + (bottom - top) * share);
        let mut edges: Vec<f64> = Vec::new();
        for figure in figures {
            let next = figure.iter().skip(1).chain(figure.first());
            for (one, other) in figure.iter().zip(next) {
                if (one.y > height) != (other.y > height) {
                    edges.push(one.x + (other.x - one.x) * (height - one.y) / (other.y - one.y));
                }
            }
        }
        edges.sort_by(f64::total_cmp);
        let widest = edges
            .chunks_exact(2)
            .max_by(|one, other| (one[1] - one[0]).total_cmp(&(other[1] - other[0])));
        let (left, right) = widest.map_or((0.0, 0.0), |pair| {
            (pair[0] - bounds.origin.x, pair[1] - bounds.origin.x)
        });
        part = (part.0.max(left), part.1.min(right));
    }
    part
}

/// The outline text has to stay inside, if it is not simply a box.
fn shape_of(path: Id) -> Option<(Vec<Vec<Point>>, Rect)> {
    let (figures, bounds) = (path_points(path), path_bounds(path));
    let at_corner = |point: &Point| {
        let near =
            |place: f64, start: f64, length: f64| (place - start).abs() < 0.01 || (place - start - length).abs() < 0.01;
        near(point.x, bounds.origin.x, bounds.size.width) && near(point.y, bounds.origin.y, bounds.size.height)
    };
    let is_box = figures.len() <= 1 && figures.iter().flatten().all(at_corner);
    (!is_box).then_some((figures, bounds))
}

fn fill(typesetter: Id, range: CfRange, size: Size, shape: Option<(Vec<Vec<Point>>, Rect)>) -> Filled {
    /// How far a line without any room goes down to try again.
    const STEP: f64 = 1.0;
    let mut filled = Filled {
        lines: Vec::new(),
        origins: Vec::new(),
        visible: CfRange::default(),
        size: Size::default(),
    };
    let Some(state) = typesetter_state(typesetter) else {
        return filled;
    };
    let text = &state.text;
    let (start, end) = clamp_range(range, text.count(), true);
    let open = |side: f64| {
        if side > 0.0 && side < ENDLESS {
            side
        } else {
            f64::INFINITY
        }
    };
    let (width, height) = (open(size.width), open(size.height));
    let (mut at, mut top, mut lowest) = (start, 0.0f64, 0.0f64);
    while at < end {
        let paragraph = text.paragraph(at);
        let style = paragraph.style();
        let is_first = at == paragraph.units().start;
        let indent = if is_first { style.first_indent } else { style.indent };
        // Free shapes need the line's height first, which its fonts tell.
        let around = shape.as_ref().map(|shape| {
            let probe = line_of(text, at..at + 1, 0.0);
            let (up, down, _) = line_state(probe).map_or((0.0, 0.0, 0.0), line_reach);
            counted::release(probe);
            free_part(Some(shape), top, top + up + down, width)
        });
        let (from, to) = around.unwrap_or((0.0, width));
        let right = if style.tail > 0.0 {
            from + style.tail
        } else {
            to + style.tail
        };
        let left = from + indent;
        if around.is_some() && right - left <= STEP {
            top += STEP;
            if top > height {
                break;
            }
            continue;
        }
        let cuts = matches!(style.line_break, CLIPS..);
        let count = match cuts {
            true => paragraph.units().end - at,
            false => text
                .fitting(at, right - left, style.line_break == CHARACTER_WRAP)
                .max(1),
        };
        let line_end = (at + count).min(end);
        let line = line_of(text, at..line_end, 0.0);
        let Some(shown) = line_state(line) else { break };
        let (up, down, gap) = line_reach(shown);
        let natural = up + down + gap;
        let mut step = if style.multiple > 0.0 {
            natural * style.multiple
        } else {
            natural
        };
        step = step.max(style.lowest);
        if style.highest > 0.0 {
            step = step.min(style.highest);
        }
        let before = if is_first && at > start {
            style.space_before
        } else {
            0.0
        };
        // What a line gets beyond its own height goes above its letters.
        let baseline = top + before + up + (step - natural);
        if baseline + shown.descent > height + ROUNDING {
            counted::release(line);
            break;
        }
        let seen = shown.width - shown.trailing_whitespace;
        let room = if right.is_finite() {
            (right - left - seen).max(0.0)
        } else {
            0.0
        };
        let mut shift = match style.alignment {
            CENTER => room / 2.0,
            RIGHT => room,
            NATURAL if paragraph.is_backward() => room,
            _ => 0.0,
        };
        if paragraph.is_backward() {
            // Spaces at the end stand at the left of the letters, outside of the line.
            shift -= shown.trailing_whitespace;
        }
        let ends = line_end == paragraph.units().end;
        let line = match style.alignment == JUSTIFIED && !ends && right.is_finite() {
            true => {
                let made = line_create_justified(line, 1.0, right - left);
                counted::release(line);
                made
            }
            false => line,
        };
        let height_of = |down: f64| if height.is_finite() { height - down } else { -down };
        filled.lines.push(line);
        filled.origins.push(Point {
            x: left + shift,
            y: height_of(baseline),
        });
        filled.size.width = filled.size.width.max(seen + indent);
        lowest = baseline + line_state(line).map_or(0.0, |line| line.descent);
        top += before + step + style.line_spacing + if ends { style.space_after } else { 0.0 };
        at = line_end;
    }
    filled.size.height = lowest.ceil();
    filled.visible = CfRange {
        location: start as isize,
        length: (at - start) as isize,
    };
    filled
}

extern "C" fn typesetter_get_type_id() -> usize {
    ensure_typesetter_class().1
}

extern "C" fn typesetter_create_with_attributed(attributed_string: Id) -> Id {
    typesetter_create_with_attributed_and_options(attributed_string, 0)
}

extern "C" fn typesetter_create_with_attributed_and_options(attributed_string: Id, options: Id) -> Id {
    let copied_options = if options != 0 && collections::is_dictionary(options) {
        let dictionary = collections::dictionary_from(&collections::dictionary_pairs(options));
        counted::retain(dictionary);
        dictionary
    } else {
        0
    };
    let (class, _) = ensure_typesetter_class();
    make_counted_object(
        class,
        TypesetterState {
            text: SetText::of(attributed_string),
            options: copied_options,
        },
    )
}

extern "C" fn typesetter_create_line_with_offset(typesetter: Id, string_range: CfRange, offset: f64) -> Id {
    let Some(state) = typesetter_state(typesetter) else {
        return 0;
    };
    let (start, end) = clamp_range(string_range, state.text.count(), true);
    line_of(&state.text, start..end, offset)
}

extern "C" fn typesetter_create_line(typesetter: Id, string_range: CfRange) -> Id {
    typesetter_create_line_with_offset(typesetter, string_range, 0.0)
}

extern "C" fn typesetter_suggest_line_break_with_offset(
    typesetter: Id,
    start_index: isize,
    width: f64,
    offset: f64,
) -> isize {
    suggest_break_length(typesetter, start_index, width - offset, false)
}

extern "C" fn typesetter_suggest_line_break(typesetter: Id, start_index: isize, width: f64) -> isize {
    typesetter_suggest_line_break_with_offset(typesetter, start_index, width, 0.0)
}

extern "C" fn typesetter_suggest_cluster_break_with_offset(
    typesetter: Id,
    start_index: isize,
    width: f64,
    offset: f64,
) -> isize {
    suggest_break_length(typesetter, start_index, width - offset, true)
}

extern "C" fn typesetter_suggest_cluster_break(typesetter: Id, start_index: isize, width: f64) -> isize {
    typesetter_suggest_cluster_break_with_offset(typesetter, start_index, width, 0.0)
}

extern "C" fn framesetter_get_type_id() -> usize {
    ensure_framesetter_class().1
}

extern "C" fn framesetter_create_with_attributed(attributed_string: Id) -> Id {
    let typesetter = typesetter_create_with_attributed(attributed_string);
    let (class, _) = ensure_framesetter_class();
    make_counted_object(class, FramesetterState { typesetter })
}

extern "C" fn framesetter_get_typesetter(framesetter: Id) -> Id {
    framesetter_state(framesetter).map_or(0, |state| state.typesetter)
}

extern "C" fn framesetter_create_frame(framesetter: Id, string_range: CfRange, path: Id, frame_attributes: Id) -> Id {
    let Some(state) = framesetter_state(framesetter) else {
        return 0;
    };
    let bounds = path_bounds(path);
    let copied_path = if path != 0 { path_copy(path) } else { 0 };
    let Filled {
        lines,
        origins,
        visible,
        ..
    } = fill(state.typesetter, string_range, bounds.size, shape_of(path));
    let lines_array = collections::array_from_unretained(&lines);
    let copied_attributes = if frame_attributes != 0 && collections::is_dictionary(frame_attributes) {
        let dictionary = collections::dictionary_from(&collections::dictionary_pairs(frame_attributes));
        counted::retain(dictionary);
        dictionary
    } else {
        0
    };
    let (class, _) = ensure_frame_class();
    make_counted_object(
        class,
        FrameState {
            string_range,
            visible_range: visible,
            path: copied_path,
            path_origin: bounds.origin,
            frame_attributes: copied_attributes,
            lines,
            lines_array,
            origins,
        },
    )
}

extern "C" fn framesetter_suggest_frame_size(
    framesetter: Id,
    string_range: CfRange,
    _frame_attributes: Id,
    constraints: Size,
    fit_range: *mut CfRange,
) -> Size {
    let Some(state) = framesetter_state(framesetter) else {
        if !fit_range.is_null() {
            unsafe { *fit_range = CfRange::default() };
        }
        return Size::default();
    };
    let filled = fill(state.typesetter, string_range, constraints, None);
    for line in filled.lines {
        counted::release(line);
    }
    if !fit_range.is_null() {
        unsafe { *fit_range = filled.visible };
    }
    filled.size
}

extern "C" fn frame_get_type_id() -> usize {
    ensure_frame_class().1
}

extern "C" fn frame_get_string_range(frame: Id) -> CfRange {
    frame_state(frame).map_or(CfRange::default(), |state| state.string_range)
}

extern "C" fn frame_get_visible_string_range(frame: Id) -> CfRange {
    frame_state(frame).map_or(CfRange::default(), |state| state.visible_range)
}

extern "C" fn frame_get_path(frame: Id) -> Id {
    frame_state(frame).map_or(0, |state| state.path)
}

extern "C" fn frame_get_frame_attributes(frame: Id) -> Id {
    frame_state(frame).map_or(0, |state| state.frame_attributes)
}

extern "C" fn frame_get_lines(frame: Id) -> Id {
    frame_state(frame).map_or(0, |state| state.lines_array)
}

extern "C" fn frame_get_line_origins(frame: Id, range: CfRange, origins: *mut Point) {
    if origins.is_null() {
        return;
    }
    let Some(state) = frame_state(frame) else {
        return;
    };
    let (start, end) = clamp_range(range, state.origins.len(), true);
    let count = end.saturating_sub(start);
    if count > 0 {
        unsafe { std::ptr::copy_nonoverlapping(state.origins.as_ptr().add(start), origins, count) };
    }
}

extern "C" fn frame_draw(frame: Id, context: Id) {
    if context == 0 {
        return;
    }
    let Some(state) = frame_state(frame) else {
        return;
    };
    let saved_position = context_text_transform(context).map(|(_, text_matrix)| Point {
        x: text_matrix.tx,
        y: text_matrix.ty,
    });
    save_state(context);
    if state.path != 0 {
        clip_path_in(context, state.path, false);
    }
    for (index, &line) in state.lines.iter().enumerate() {
        if let Some(&origin) = state.origins.get(index) {
            set_context_text_position(
                context,
                Point {
                    x: state.path_origin.x + origin.x,
                    y: state.path_origin.y + origin.y,
                },
            );
            draw_line_on_context(line, context);
        }
    }
    restore_state(context);
    if let Some(position) = saved_position {
        set_context_text_position(context, position);
    }
}
