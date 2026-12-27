//! TextKit 2 `NSTextLayoutManager` segment enumeration, editing, and rendering attributes.
//!
//! Used by `super::text_kit_two_layout`. Holds `enumerateTextSegmentsInRange:type:options:usingBlock:`,
//! content replacement helpers, and rendering-attribute storage for `NSTextLayoutManager`.
//!
//! Uses `super::{text_kit_two_content, text_kit_two_fragments, text_kit_two_layout,
//! text_kit_two_lines}`, `crate::apple::core_data`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: rendering-attribute table, segment enumeration, content replacement,
//! and rendering-attribute methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::text_kit_two_content::{make_text_range, storage_backing_attributed, text_range_offsets};
use super::text_kit_two_fragments::layout_fragments;
use super::text_kit_two_layout::{
    container_metrics, ensure_fragments, layout_manager_content_manager, layout_manager_text_container,
    DEFAULT_LINE_HEIGHT,
};
use super::text_kit_two_lines::{line_character_range, line_letters, line_record, line_typographic_bounds};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

fn rendering_attributes() -> &'static Mutex<HashMap<Id, Vec<(usize, usize, HashMap<String, Id>)>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<(usize, usize, HashMap<String, Id>)>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) extern "C" fn layout_manager_enumerate_segments(
    this: Id,
    _: Sel,
    range: Id,
    segment_type: isize,
    _options: usize,
    block: usize,
) {
    if block == 0 {
        return;
    }
    let (wanted_start, wanted_end) = text_range_offsets(range);
    let fragments = ensure_fragments(this);
    let container = layout_manager_text_container(this, 0);
    let metrics = container_metrics(this);
    let invoke: extern "C" fn(usize, Id, Rect, f64, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };

    if fragments.is_empty() {
        let empty_rect = Rect::new(metrics.padding, 0.0, 0.0, DEFAULT_LINE_HEIGHT);
        let _ = invoke(block, make_text_range(0, 0), empty_rect, 11.04, container);
        return;
    }

    let table = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let records: Vec<(Rect, (usize, usize), Vec<Id>)> = fragments
        .iter()
        .filter_map(|fragment| {
            table.get(fragment).map(|record| {
                (
                    record.frame,
                    text_range_offsets(record.range_in_element),
                    record.lines.clone(),
                )
            })
        })
        .collect();
    drop(table);

    for (frame, (fragment_start, _fragment_end), lines) in records {
        for line in lines {
            let local_range = line_character_range(line, 0);
            let line_start = fragment_start + local_range.location;
            let line_end = line_start + local_range.length;
            if line_end <= wanted_start || line_start >= wanted_end {
                continue;
            }
            let clipped_start = line_start.max(wanted_start);
            let clipped_end = line_end.min(wanted_end);
            let bounds = line_typographic_bounds(line, 0);
            let Some(record) = line_record(line) else { continue };
            let letters = line_letters(&record);
            let local_start = clipped_start - fragment_start;
            let local_end = clipped_end - fragment_start;
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            for letter in &letters {
                if letter.units.end > local_start && letter.units.start < local_end {
                    min_x = min_x.min(letter.left);
                    max_x = max_x.max(letter.right);
                }
            }
            let (segment_x, mut segment_width) = if min_x.is_finite() && max_x.is_finite() {
                (frame.origin.x + bounds.origin.x + min_x, (max_x - min_x).max(0.0))
            } else {
                (frame.origin.x + bounds.origin.x, bounds.size.width)
            };
            let ends_with_newline =
                local_range.length > 0 && record.units.get(local_end.saturating_sub(1)) == Some(&(b'\n' as u16));
            if segment_type > 0 && (clipped_end < wanted_end || (wanted_end == line_end && ends_with_newline)) {
                let right_edge = (metrics.width - metrics.padding).max(segment_x + segment_width);
                segment_width = (right_edge - segment_x).max(segment_width);
            }
            let segment_rect = Rect::new(
                segment_x,
                frame.origin.y + bounds.origin.y,
                segment_width,
                bounds.size.height,
            );
            if !invoke(
                block,
                make_text_range(clipped_start, clipped_end),
                segment_rect,
                record.glyph_origin.y,
                container,
            ) {
                return;
            }
        }
    }
}

pub(super) extern "C" fn layout_manager_replace_elements(this: Id, _: Sel, range: Id, elements: Id) {
    let mut combined = String::new();
    for element in collections::array_items(elements) {
        if runtime::responds(element, "attributedString") {
            let attributed = runtime::send(element, "attributedString", &[]);
            combined.push_str(&string::get(runtime::send(attributed, "string", &[])));
        }
    }
    let attributed = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSAttributedString")),
        "initWithString:",
        &[string::hand_out(&combined)],
    );
    layout_manager_replace_attributed(this, 0, range, attributed);
    counted::release(attributed);
}

pub(super) extern "C" fn layout_manager_replace_attributed(this: Id, _: Sel, range: Id, replacement: Id) {
    let content_manager = layout_manager_content_manager(this, 0);
    if content_manager == 0 {
        return;
    }
    let backing = storage_backing_attributed(content_manager);
    if backing == 0 || !runtime::responds(backing, "replaceCharactersInRange:withAttributedString:") {
        return;
    }
    let (start, end) = text_range_offsets(range);
    let character_range = Range {
        location: start,
        length: end.saturating_sub(start),
    };
    let selector = runtime::sel("replaceCharactersInRange:withAttributedString:");
    if let Some(implementation) = runtime::imp_for(backing, selector) {
        let method: extern "C" fn(Id, Sel, Range, Id) = unsafe { std::mem::transmute(implementation) };
        method(backing, selector, character_range, replacement);
    }
}

pub(super) extern "C" fn layout_manager_link_attributes_for(_this: Id, _: Sel, _link: Id, _location: Id) -> Id {
    collections::dictionary_from(&[])
}

pub(super) extern "C" fn layout_manager_enumerate_rendering_attributes(
    this: Id,
    _: Sel,
    _location: Id,
    _reverse: bool,
    block: usize,
) {
    if block == 0 {
        return;
    }
    let entries = rendering_attributes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .cloned()
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, Id, Id, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (start, end, map) in entries {
        let pairs: Vec<(Id, Id)> = map.iter().map(|(key, &value)| (string::make(key), value)).collect();
        let dictionary = collections::dictionary_from(&pairs);
        let range = make_text_range(start, end);
        if !invoke(block, this, dictionary, range) {
            break;
        }
    }
}

pub(super) extern "C" fn layout_manager_set_rendering_attributes(this: Id, _: Sel, attributes: Id, range: Id) {
    let (start, end) = text_range_offsets(range);
    let mut map = HashMap::new();
    if attributes != 0 {
        for (key, value) in collections::dictionary_pairs(attributes) {
            map.insert(string::get(key), value);
        }
    }
    rendering_attributes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .push((start, end, map));
}

pub(super) extern "C" fn layout_manager_add_rendering_attribute(this: Id, _: Sel, name: Id, value: Id, range: Id) {
    let (start, end) = text_range_offsets(range);
    let mut map = HashMap::new();
    map.insert(string::get(name), value);
    rendering_attributes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .push((start, end, map));
}

pub(super) extern "C" fn layout_manager_remove_rendering_attribute(this: Id, _: Sel, name: Id, range: Id) {
    let (start, end) = text_range_offsets(range);
    let key = string::get(name);
    if let Some(entries) = rendering_attributes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        for (entry_start, entry_end, map) in entries.iter_mut() {
            if *entry_end >= start && *entry_start <= end {
                map.remove(&key);
            }
        }
    }
}

pub(super) extern "C" fn layout_manager_invalidate_rendering_attributes(this: Id, _: Sel, range: Id) {
    let (start, end) = text_range_offsets(range);
    if let Some(entries) = rendering_attributes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        entries.retain(|(entry_start, entry_end, _)| *entry_end < start || *entry_start > end);
    }
}
