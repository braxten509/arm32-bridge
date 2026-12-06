//! CoreText `CTTypesetter`, `CTFramesetter`, and `CTFrame` multi-line text layout and drawing.
//!
//! Used by `core_text::register` to break attributed strings into lines respecting word and
//! cluster boundaries, measure constrained multi-line text frames, lay out line origins inside
//! a `CGPath` bounding box, and draw frames onto a `CGContext`.
//!
//! Uses `super::{constants, font_metrics, line, paragraph}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: state types for typesetter/framesetter/frame, layout helpers, `register()`,
//! and C entry points for `CTTypesetter*`, `CTFramesetter*`, and `CTFrame*`.

use std::sync::OnceLock;

use super::constants::{KEY_ATTRIBUTE_KERN, KEY_ATTRIBUTE_PARAGRAPH_STYLE, KEY_ATTRIBUTE_RUN_DELEGATE};
use super::font_metrics::{glyph_advance, glyph_for_character};
use super::line::{
    attributed_dictionary, attributed_plain_text, attributed_run_at, create_line_for_slice, draw_line_on_context,
    line_state, resolve_font_attribute,
};
use super::paragraph::{
    paragraph_style_state, run_delegate_metrics, ParagraphStyleState, ALIGNMENT_CENTER, ALIGNMENT_RIGHT,
};
use super::{
    clamp_range, define_counted_class, dictionary_entry, dictionary_f64, make_counted_object, object_state, CfRange,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{
    clip_path_in, context_text_transform, path_bounds, path_copy, restore_state, save_state, set_context_text_position,
};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

const PARAGRAPH_SEPARATOR: char = '\u{2029}';
const LINE_SEPARATOR: char = '\u{2028}';

struct TypesetterState {
    attributed_string: Id,
    options: Id,
}

impl Drop for TypesetterState {
    fn drop(&mut self) {
        if self.attributed_string != 0 {
            counted::release(self.attributed_string);
        }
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

fn suggest_break_length(
    attributed_string: Id,
    start_index: isize,
    width: f64,
    offset: f64,
    word_boundary: bool,
) -> isize {
    let text = attributed_plain_text(attributed_string);
    let units: Vec<u16> = text.encode_utf16().collect();
    if start_index < 0 || (start_index as usize) >= units.len() {
        return 0;
    }
    let start = start_index as usize;
    let available = (width - offset).max(0.0);

    let mut cursor = start;
    let mut accumulated = 0.0;
    let mut last_word_break: Option<usize> = None;
    let mut run_end = start;
    let mut run_font = resolve_font_attribute(0);
    let mut run_kern = 0.0;
    let mut run_delegate_width: Option<f64> = None;

    while cursor < units.len() {
        if cursor >= run_end {
            let (attributes, next_end) = attributed_run_at(attributed_string, cursor, units.len());
            run_end = next_end;
            run_font = resolve_font_attribute(attributes);
            run_kern = dictionary_f64(attributes, KEY_ATTRIBUTE_KERN).unwrap_or(0.0);
            run_delegate_width =
                run_delegate_metrics(dictionary_entry(attributes, KEY_ATTRIBUTE_RUN_DELEGATE)).map(|(_, _, w)| w);
        }
        let unit = units[cursor];
        let (character, consumed) = if (0xD800..=0xDBFF).contains(&unit)
            && cursor + 1 < units.len()
            && (0xDC00..=0xDFFF).contains(&units[cursor + 1])
        {
            let high = u32::from(unit - 0xD800);
            let low = u32::from(units[cursor + 1] - 0xDC00);
            (char::from_u32(0x1_0000 + ((high << 10) | low)).unwrap_or('\u{FFFD}'), 2)
        } else {
            (char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'), 1)
        };
        if character == '\n' || character == LINE_SEPARATOR || character == PARAGRAPH_SEPARATOR {
            return (cursor + consumed - start) as isize;
        }
        if character == '\r' {
            let next = cursor + consumed;
            if next < units.len() && units[next] == b'\n' as u16 {
                return (next + 1 - start) as isize;
            }
            return (next - start) as isize;
        }
        let advance = match run_delegate_width {
            Some(delegate_width) => delegate_width + run_kern,
            None => {
                let glyph = glyph_for_character(&run_font, character);
                glyph_advance(&run_font, glyph) + run_kern
            }
        };
        let is_space = character.is_whitespace();
        if !is_space && accumulated > 0.0 && accumulated + advance > available {
            if word_boundary {
                if let Some(break_end) = last_word_break {
                    return (break_end - start) as isize;
                }
            }
            return if cursor > start {
                (cursor - start) as isize
            } else {
                consumed as isize
            };
        }
        accumulated += advance;
        cursor += consumed;
        if is_space {
            last_word_break = Some(cursor);
        }
    }
    (cursor - start) as isize
}

fn effective_line_step(ascent: f64, descent: f64, leading: f64, style: &ParagraphStyleState) -> f64 {
    let base = ascent + descent + leading;
    let multiplied = if style.line_height_multiple > 0.0 {
        base * style.line_height_multiple
    } else {
        base
    };
    let clamped_min = if style.minimum_line_height > 0.0 {
        multiplied.max(style.minimum_line_height)
    } else {
        multiplied
    };
    let clamped_max = if style.maximum_line_height > 0.0 {
        clamped_min.min(style.maximum_line_height)
    } else {
        clamped_min
    };
    let spacing = if style.line_spacing > 0.0 {
        style.line_spacing
    } else if style.minimum_line_spacing > 0.0 {
        style.minimum_line_spacing
    } else {
        0.0
    };
    (clamped_max + spacing + style.line_spacing_adjustment).max(1.0)
}

fn lay_out_lines_in_box(
    typesetter: Id,
    string_range: CfRange,
    box_width: f64,
    box_height: f64,
) -> (Vec<Id>, Vec<Point>, CfRange, Size) {
    let Some(state) = typesetter_state(typesetter) else {
        return (Vec::new(), Vec::new(), CfRange::default(), Size::default());
    };
    let text = attributed_plain_text(state.attributed_string);
    let total_units = text.encode_utf16().count();
    let (range_start, range_end) = clamp_range(string_range, total_units, true);
    let attributes = attributed_dictionary(state.attributed_string);
    let style = paragraph_style_state(dictionary_entry(attributes, KEY_ATTRIBUTE_PARAGRAPH_STYLE));

    let width_limit = if box_width > 0.0 && box_width.is_finite() {
        box_width
    } else {
        f64::INFINITY
    };
    let height_limit = if box_height > 0.0 && box_height.is_finite() {
        box_height
    } else {
        f64::INFINITY
    };

    let mut lines = Vec::new();
    let mut origins = Vec::new();
    let mut cursor = range_start;
    let mut used_height = 0.0f64;
    let mut max_line_width = 0.0f64;

    while cursor < range_end {
        let indent = if lines.is_empty() {
            style.first_line_head_indent
        } else {
            style.head_indent
        };
        let line_width_limit = if width_limit.is_finite() {
            (width_limit - indent).max(1.0)
        } else {
            f64::INFINITY
        };
        let count =
            suggest_break_length(state.attributed_string, cursor as isize, line_width_limit, 0.0, true).max(1) as usize;
        let line_end = cursor.saturating_add(count).min(range_end);
        let line = create_line_for_slice(state.attributed_string, cursor, line_end, 0.0);
        let (ascent, descent, leading, line_width, trailing) =
            line_state(line).map_or((0.0, 0.0, 0.0, 0.0, 0.0), |entry| {
                (
                    entry.ascent,
                    entry.descent,
                    entry.leading,
                    entry.width,
                    entry.trailing_whitespace,
                )
            });
        let step = effective_line_step(ascent, descent, leading, &style);
        let needed_height = if lines.is_empty() {
            ascent + descent
        } else {
            used_height + step
        };
        if height_limit.is_finite() && !lines.is_empty() && needed_height > height_limit {
            counted::release(line);
            break;
        }
        if height_limit.is_finite() && lines.is_empty() && (ascent + descent) > height_limit {
            counted::release(line);
            break;
        }
        let baseline_from_top = if lines.is_empty() { ascent } else { used_height + ascent };
        let origin_y = if height_limit.is_finite() {
            height_limit - baseline_from_top
        } else {
            -baseline_from_top
        };
        let visible_width = (line_width - trailing).max(0.0);
        let flush_x = if width_limit.is_finite() {
            match style.alignment {
                ALIGNMENT_CENTER => indent + ((width_limit - indent - visible_width) * 0.5).max(0.0),
                ALIGNMENT_RIGHT => indent + (width_limit - indent - visible_width).max(0.0),
                _ => indent,
            }
        } else {
            indent
        };
        lines.push(line);
        origins.push(Point {
            x: flush_x,
            y: origin_y,
        });
        max_line_width = max_line_width.max(visible_width + indent);
        used_height += step;
        cursor = line_end;
    }

    let visible_range = CfRange {
        location: range_start as isize,
        length: (cursor - range_start) as isize,
    };
    let suggested = Size {
        width: max_line_width.ceil(),
        height: used_height.ceil(),
    };
    (lines, origins, visible_range, suggested)
}

extern "C" fn typesetter_get_type_id() -> usize {
    ensure_typesetter_class().1
}

extern "C" fn typesetter_create_with_attributed(attributed_string: Id) -> Id {
    typesetter_create_with_attributed_and_options(attributed_string, 0)
}

extern "C" fn typesetter_create_with_attributed_and_options(attributed_string: Id, options: Id) -> Id {
    if attributed_string != 0 {
        counted::retain(attributed_string);
    }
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
            attributed_string,
            options: copied_options,
        },
    )
}

extern "C" fn typesetter_create_line_with_offset(typesetter: Id, string_range: CfRange, offset: f64) -> Id {
    let Some(state) = typesetter_state(typesetter) else {
        return 0;
    };
    let total = attributed_plain_text(state.attributed_string).encode_utf16().count();
    let (start, end) = clamp_range(string_range, total, true);
    create_line_for_slice(state.attributed_string, start, end, offset)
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
    let Some(state) = typesetter_state(typesetter) else {
        return 0;
    };
    suggest_break_length(state.attributed_string, start_index, width, offset, true)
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
    let Some(state) = typesetter_state(typesetter) else {
        return 0;
    };
    suggest_break_length(state.attributed_string, start_index, width, offset, false)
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
    let (lines, origins, visible_range, _) =
        lay_out_lines_in_box(state.typesetter, string_range, bounds.size.width, bounds.size.height);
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
            visible_range,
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
    let (lines, _, visible_range, suggested) =
        lay_out_lines_in_box(state.typesetter, string_range, constraints.width, constraints.height);
    for line in lines {
        counted::release(line);
    }
    if !fit_range.is_null() {
        unsafe { *fit_range = visible_range };
    }
    suggested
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
