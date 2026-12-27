//! TextKit 2 `NSTextSelectionNavigation` movement, granularity, hit testing, and deletion.
//!
//! Used by `super::register`. Navigates character, word, line, sentence, paragraph, container,
//! and document boundaries over laid-out TextKit 2 lines (including right-to-left lines).
//!
//! Uses `super::{text_kit_two_content, text_kit_two_fragments, text_kit_two_layout,
//! text_kit_two_lines, text_kit_two_selection_value}`, `crate::apple::core_data`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: direction/destination constants, `register`, laid-out line navigation
//! helpers, and `NSTextSelectionNavigation` methods.

use super::text_kit_two_content::{make_location, make_text_range, text_range_offsets};
use super::text_kit_two_fragments::layout_fragments;
use super::text_kit_two_layout::ensure_fragments;
use super::text_kit_two_lines::{
    line_character_index_for_point, line_character_range, line_is_rtl, line_location_for_character, line_record,
    line_typographic_bounds,
};
use super::text_kit_two_selection_value::{
    first_selection_offsets, make_selection, AFFINITY_DOWNSTREAM, AFFINITY_UPSTREAM,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

const DIRECTION_FORWARD: isize = 0;
const DIRECTION_BACKWARD: isize = 1;
const DIRECTION_RIGHT: isize = 2;
const DIRECTION_LEFT: isize = 3;
const DIRECTION_UP: isize = 4;
const DIRECTION_DOWN: isize = 5;

const DESTINATION_CHARACTER: isize = 0;
const DESTINATION_WORD: isize = 1;
const DESTINATION_LINE: isize = 2;
const DESTINATION_SENTENCE: isize = 3;
const DESTINATION_PARAGRAPH: isize = 4;
const DESTINATION_CONTAINER: isize = 5;
const DESTINATION_DOCUMENT: isize = 6;

/// Registers `NSTextSelectionNavigation`.
pub(super) fn register() {
    let navigation = define_class("NSTextSelectionNavigation", "NSObject", INSTANCE_SIZE);
    methods(
        navigation,
        &[
            ("initWithDataSource:", navigation_init as usize),
            ("textSelectionDataSource", navigation_data_source as usize),
            ("allowsNonContiguousRanges", navigation_allows_non_contiguous as usize),
            (
                "setAllowsNonContiguousRanges:",
                navigation_set_allows_non_contiguous as usize,
            ),
            (
                "rotatesCoordinateSystemForLayoutOrientation",
                navigation_rotates as usize,
            ),
            (
                "setRotatesCoordinateSystemForLayoutOrientation:",
                navigation_set_rotates as usize,
            ),
            ("flushLayoutCache", navigation_flush as usize),
            (
                "destinationSelectionForTextSelection:direction:destination:extending:confined:",
                navigation_destination_selection as usize,
            ),
            (
                "textSelectionsInteractingAtPoint:inContainerAtLocation:anchors:modifiers:selecting:bounds:",
                navigation_interacting_at_point as usize,
            ),
            (
                "textSelectionForSelectionGranularity:enclosingPoint:inContainerAtLocation:",
                navigation_for_point as usize,
            ),
            (
                "textSelectionForSelectionGranularity:enclosingTextSelection:",
                navigation_for_selection as usize,
            ),
            (
                "resolvedInsertionLocationForTextSelection:writingDirection:",
                navigation_insertion_location as usize,
            ),
            (
                "deletionRangesForTextSelection:direction:destination:allowsDecomposition:",
                navigation_deletion_ranges as usize,
            ),
        ],
    );
}

// ----- Laid-out visual lines & word/paragraph boundaries -----

struct VisualLine {
    line_id: Id,
    fragment_start: usize,
    start: usize,
    end: usize,
    frame: Rect,
    rtl: bool,
}

fn visual_lines(navigation: Id) -> Vec<VisualLine> {
    let data_source = navigation_data_source(navigation, 0);
    if data_source == 0 {
        return Vec::new();
    }
    let fragments = ensure_fragments(data_source);
    let table = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output = Vec::new();
    for fragment in fragments {
        let Some(record) = table.get(&fragment) else { continue };
        let (fragment_start, _) = text_range_offsets(record.range_in_element);
        for &line_id in &record.lines {
            let local_range = line_character_range(line_id, 0);
            let bounds = line_typographic_bounds(line_id, 0);
            let rtl = line_record(line_id).is_some_and(|item| line_is_rtl(&item));
            output.push(VisualLine {
                line_id,
                fragment_start,
                start: fragment_start + local_range.location,
                end: fragment_start + local_range.location + local_range.length,
                frame: Rect::new(
                    record.frame.origin.x + bounds.origin.x,
                    record.frame.origin.y + bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                ),
                rtl,
            });
        }
    }
    output
}

fn source_text_units(navigation: Id) -> Vec<u16> {
    let data_source = navigation_data_source(navigation, 0);
    if data_source == 0 {
        return Vec::new();
    }
    let content_manager = if runtime::responds(data_source, "textContentManager") {
        runtime::send(data_source, "textContentManager", &[])
    } else {
        data_source
    };
    if content_manager == 0 || !runtime::responds(content_manager, "attributedString") {
        return Vec::new();
    }
    let attributed = runtime::send(content_manager, "attributedString", &[]);
    if attributed == 0 {
        return Vec::new();
    }
    string::get(runtime::send(attributed, "string", &[]))
        .encode_utf16()
        .collect()
}

fn is_word_unit(unit: u16) -> bool {
    char::from_u32(unit as u32).is_some_and(|character| character.is_alphanumeric() || character == '_')
}

fn line_index_for_offset(lines: &[VisualLine], offset: usize) -> Option<usize> {
    for (index, line) in lines.iter().enumerate() {
        if offset >= line.start && (offset < line.end || index + 1 == lines.len()) {
            return Some(index);
        }
    }
    lines.len().checked_sub(1)
}

fn paragraph_bounds(units: &[u16], offset: usize) -> (usize, usize, usize) {
    let total = units.len();
    let clamped = offset.min(total);
    let mut start = clamped;
    while start > 0 && units[start - 1] != b'\n' as u16 {
        start -= 1;
    }
    let mut content_end = clamped;
    while content_end < total && units[content_end] != b'\n' as u16 {
        content_end += 1;
    }
    let full_end = if content_end < total {
        content_end + 1
    } else {
        content_end
    };
    (start, content_end, full_end)
}

fn word_bounds(units: &[u16], offset: usize) -> (usize, usize) {
    let total = units.len();
    if total == 0 {
        return (0, 0);
    }
    let probe = offset.min(total - 1);
    if is_word_unit(units[probe]) {
        let mut start = probe;
        while start > 0 && is_word_unit(units[start - 1]) {
            start -= 1;
        }
        let mut end = probe + 1;
        while end < total && is_word_unit(units[end]) {
            end += 1;
        }
        (start, end)
    } else {
        (probe, (probe + 1).min(total))
    }
}

fn hit_line_offset(lines: &[VisualLine], point: Point) -> Option<(usize, isize)> {
    if lines.is_empty() {
        return None;
    }
    let chosen = lines
        .iter()
        .find(|line| point.y >= line.frame.origin.y && point.y < line.frame.origin.y + line.frame.size.height)
        .unwrap_or_else(|| {
            if point.y < lines[0].frame.origin.y {
                &lines[0]
            } else {
                &lines[lines.len() - 1]
            }
        });
    let local_x = point.x - chosen.frame.origin.x;
    let line_end_non_newline = if chosen.end > chosen.start {
        let raw_end = chosen.end;
        if line_record(chosen.line_id).and_then(|record| record.units.get(raw_end - chosen.fragment_start - 1).copied())
            == Some(b'\n' as u16)
        {
            raw_end - 1
        } else {
            raw_end
        }
    } else {
        chosen.end
    };
    if local_x <= 0.0 {
        if chosen.rtl {
            return Some((line_end_non_newline, AFFINITY_UPSTREAM));
        }
        return Some((chosen.start, AFFINITY_DOWNSTREAM));
    }
    if local_x >= chosen.frame.size.width {
        if chosen.rtl {
            return Some((chosen.start, AFFINITY_DOWNSTREAM));
        }
        return Some((line_end_non_newline, AFFINITY_UPSTREAM));
    }
    let local_index = line_character_index_for_point(chosen.line_id, 0, Point { x: local_x, y: 0.0 });
    Some((chosen.fragment_start + local_index, AFFINITY_DOWNSTREAM))
}

// ----- NSTextSelectionNavigation -----

extern "C" fn navigation_init(this: Id, _: Sel, data_source: Id) -> Id {
    property_set(this, "tk2NavDataSource", data_source as u64);
    this
}

extern "C" fn navigation_data_source(this: Id, _: Sel) -> Id {
    property_get(this, "tk2NavDataSource").unwrap_or(0) as Id
}

extern "C" fn navigation_allows_non_contiguous(this: Id, _: Sel) -> bool {
    property_get(this, "tk2NavNonContig").unwrap_or(0) != 0
}

extern "C" fn navigation_set_allows_non_contiguous(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2NavNonContig", u64::from(value));
}

extern "C" fn navigation_rotates(this: Id, _: Sel) -> bool {
    property_get(this, "tk2NavRotates").unwrap_or(0) != 0
}

extern "C" fn navigation_set_rotates(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2NavRotates", u64::from(value));
}

extern "C" fn navigation_flush(_this: Id, _: Sel) {}

extern "C" fn navigation_destination_selection(
    this: Id,
    _: Sel,
    selection: Id,
    direction: isize,
    destination: isize,
    extending: bool,
    _confined: bool,
) -> Id {
    let units = source_text_units(this);
    let total = units.len();
    if total == 0 {
        return make_selection(0, 0, AFFINITY_DOWNSTREAM, 0);
    }
    let lines = visual_lines(this);
    let (start, end) = first_selection_offsets(selection);
    let line_index = line_index_for_offset(&lines, start);
    let is_rtl = line_index.is_some_and(|index| lines[index].rtl);
    let forward = match direction {
        DIRECTION_FORWARD | DIRECTION_DOWN => true,
        DIRECTION_BACKWARD | DIRECTION_UP => false,
        DIRECTION_RIGHT => !is_rtl,
        DIRECTION_LEFT => is_rtl,
        _ => true,
    };
    let anchor = if forward { end } else { start };
    let (target, caret_affinity) = compute_target(&units, &lines, line_index, anchor, direction, forward, destination);
    if extending {
        let low = start.min(target);
        let high = end.max(target);
        let extend_affinity = if target < start && direction != DIRECTION_UP {
            AFFINITY_UPSTREAM
        } else {
            AFFINITY_DOWNSTREAM
        };
        make_selection(low, high, extend_affinity, 0)
    } else {
        make_selection(target, target, caret_affinity, 0)
    }
}

fn compute_target(
    units: &[u16],
    lines: &[VisualLine],
    line_index: Option<usize>,
    anchor: usize,
    direction: isize,
    forward: bool,
    destination: isize,
) -> (usize, isize) {
    let total = units.len();
    if destination == DESTINATION_CHARACTER && matches!(direction, DIRECTION_UP | DIRECTION_DOWN) {
        if let Some(current_index) = line_index {
            if direction == DIRECTION_UP {
                if current_index == 0 {
                    return (0, AFFINITY_DOWNSTREAM);
                }
                let previous = &lines[current_index - 1];
                let current_x = line_location_for_character(
                    lines[current_index].line_id,
                    0,
                    anchor.saturating_sub(lines[current_index].fragment_start),
                )
                .x + lines[current_index].frame.origin.x;
                let local_x = (current_x - previous.frame.origin.x).clamp(0.0, previous.frame.size.width);
                let hit = line_character_index_for_point(previous.line_id, 0, Point { x: local_x, y: 0.0 });
                return ((previous.fragment_start + hit).min(total), AFFINITY_DOWNSTREAM);
            }
            if current_index + 1 >= lines.len() {
                return (total, AFFINITY_DOWNSTREAM);
            }
            let next = &lines[current_index + 1];
            let current_x = line_location_for_character(
                lines[current_index].line_id,
                0,
                anchor.saturating_sub(lines[current_index].fragment_start),
            )
            .x + lines[current_index].frame.origin.x;
            let local_x = (current_x - next.frame.origin.x).clamp(0.0, next.frame.size.width);
            let hit = line_character_index_for_point(next.line_id, 0, Point { x: local_x, y: 0.0 });
            return ((next.fragment_start + hit).min(total), AFFINITY_DOWNSTREAM);
        }
    }

    let (paragraph_start, paragraph_content_end, paragraph_full_end) = paragraph_bounds(units, anchor);
    match destination {
        DESTINATION_CHARACTER => {
            if forward {
                ((anchor + 1).min(total), AFFINITY_DOWNSTREAM)
            } else {
                (anchor.saturating_sub(1), AFFINITY_DOWNSTREAM)
            }
        }
        DESTINATION_WORD => {
            if forward {
                let mut cursor = anchor;
                while cursor < total && !is_word_unit(units[cursor]) {
                    cursor += 1;
                }
                while cursor < total && is_word_unit(units[cursor]) {
                    cursor += 1;
                }
                (cursor, AFFINITY_DOWNSTREAM)
            } else {
                let mut cursor = anchor;
                while cursor > 0 && !is_word_unit(units[cursor - 1]) {
                    cursor -= 1;
                }
                while cursor > 0 && is_word_unit(units[cursor - 1]) {
                    cursor -= 1;
                }
                (cursor, AFFINITY_DOWNSTREAM)
            }
        }
        DESTINATION_LINE => {
            if let Some(current_index) = line_index {
                let line = &lines[current_index];
                if forward {
                    let line_end = if line.end > line.start && units.get(line.end - 1) == Some(&(b'\n' as u16)) {
                        line.end - 1
                    } else {
                        line.end
                    };
                    (line_end, AFFINITY_UPSTREAM)
                } else {
                    (line.start, AFFINITY_DOWNSTREAM)
                }
            } else if forward {
                (paragraph_content_end, AFFINITY_UPSTREAM)
            } else {
                (paragraph_start, AFFINITY_DOWNSTREAM)
            }
        }
        DESTINATION_SENTENCE => {
            if forward {
                (paragraph_full_end, AFFINITY_DOWNSTREAM)
            } else {
                (paragraph_start, AFFINITY_DOWNSTREAM)
            }
        }
        DESTINATION_PARAGRAPH => {
            if forward {
                (paragraph_content_end, AFFINITY_DOWNSTREAM)
            } else {
                (paragraph_start, AFFINITY_DOWNSTREAM)
            }
        }
        DESTINATION_CONTAINER | DESTINATION_DOCUMENT => {
            if forward {
                (total, AFFINITY_DOWNSTREAM)
            } else {
                (0, AFFINITY_DOWNSTREAM)
            }
        }
        _ => (anchor, AFFINITY_DOWNSTREAM),
    }
}

extern "C" fn navigation_interacting_at_point(
    this: Id,
    _: Sel,
    point: Point,
    _location: Id,
    _anchors: Id,
    _modifiers: usize,
    _selecting: bool,
    _bounds: Rect,
) -> Id {
    let lines = visual_lines(this);
    let Some((offset, affinity)) = hit_line_offset(&lines, point) else {
        return collections::array_from(&[]);
    };
    collections::array_from(&[make_selection(offset, offset, affinity, 0)])
}

extern "C" fn navigation_for_point(this: Id, _: Sel, granularity: isize, point: Point, _location: Id) -> Id {
    let lines = visual_lines(this);
    let Some((offset, affinity)) = hit_line_offset(&lines, point) else {
        return 0;
    };
    let units = source_text_units(this);
    if units.is_empty() {
        return 0;
    }
    let clamped = offset.min(units.len().saturating_sub(1));
    let (low, high) = expand_granularity(&units, clamped, clamped, granularity, true);
    make_selection(low, high, affinity, granularity)
}

extern "C" fn navigation_for_selection(this: Id, _: Sel, granularity: isize, selection: Id) -> Id {
    let units = source_text_units(this);
    let (start, end) = first_selection_offsets(selection);
    if units.is_empty() {
        return make_selection(0, 0, AFFINITY_DOWNSTREAM, granularity);
    }
    let (low, high) = expand_granularity(&units, start, end, granularity, false);
    make_selection(low, high, AFFINITY_DOWNSTREAM, granularity)
}

fn expand_granularity(units: &[u16], start: usize, end: usize, granularity: isize, from_point: bool) -> (usize, usize) {
    let total = units.len();
    match granularity {
        0 => (start, (start + 1).min(total)),
        1 => word_bounds(units, start),
        2 | 4 => {
            let (paragraph_start, _, paragraph_full_end) = paragraph_bounds(units, start);
            (paragraph_start, paragraph_full_end)
        }
        3 => {
            if from_point {
                (start, (start + 1).min(total))
            } else {
                (start, end)
            }
        }
        _ => (start, end),
    }
}

extern "C" fn navigation_insertion_location(_this: Id, _: Sel, selection: Id, _writing_direction: isize) -> Id {
    let (start, _) = first_selection_offsets(selection);
    make_location(start)
}

extern "C" fn navigation_deletion_ranges(
    this: Id,
    _: Sel,
    selection: Id,
    direction: isize,
    destination: isize,
    _allows_decomposition: bool,
) -> Id {
    let (start, end) = first_selection_offsets(selection);
    if end > start {
        return collections::array_from(&[make_text_range(start, end)]);
    }
    let units = source_text_units(this);
    if units.is_empty() {
        return collections::array_from(&[make_text_range(0, 0)]);
    }
    let lines = visual_lines(this);
    let line_index = line_index_for_offset(&lines, start);
    let forward = matches!(direction, DIRECTION_FORWARD | DIRECTION_RIGHT | DIRECTION_DOWN);
    let (target, _) = compute_target(&units, &lines, line_index, start, direction, forward, destination);
    let low = start.min(target);
    let high = start.max(target);
    collections::array_from(&[make_text_range(low, high)])
}
