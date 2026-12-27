//! PDFKit `PDFSelection`: multi-page text selection ranges, line splitting, and highlight drawing.
//!
//! Used by `super::register`, `super::document`, `super::page`, and `super::views`. Tracks
//! `(PDFPage, location, length)` spans, merges selections, extends boundaries, and highlights
//! active selections onto a `CGContext`.
//!
//! Uses `super::page`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: selection state table, `register`, `make_selection`, and `PDFSelection`
//! Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::page::{page_bounds_for_box, page_text};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::drawing::context_calls::{
    context_fill_rect, context_restore_gstate, context_save_gstate, context_set_rgb_fill_color, current_ui_context,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

#[derive(Default)]
struct SelectionRecord {
    document: Id,
    spans: Vec<(Id, usize, usize)>,
}

impl Drop for SelectionRecord {
    fn drop(&mut self) {
        for &(page_object, _, _) in &self.spans {
            counted::release(page_object);
        }
    }
}

fn selections() -> &'static Mutex<HashMap<Id, SelectionRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SelectionRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PDFSelection` and all its methods.
pub(super) fn register() {
    let class = define_class("PDFSelection", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithDocument:", selection_init_document as usize),
            ("pages", selection_pages as usize),
            ("color", selection_color as usize),
            ("setColor:", selection_set_color as usize),
            ("string", selection_string as usize),
            ("attributedString", selection_attributed_string as usize),
            ("boundsForPage:", selection_bounds_for_page as usize),
            ("numberOfTextRangesOnPage:", selection_range_count_on_page as usize),
            ("rangeAtIndex:onPage:", selection_range_at_index as usize),
            ("selectionsByLine", selection_by_line as usize),
            ("addSelection:", selection_add as usize),
            ("addSelections:", selection_add_many as usize),
            ("extendSelectionAtEnd:", selection_extend_end as usize),
            ("extendSelectionAtStart:", selection_extend_start as usize),
            ("extendSelectionForLineBoundaries", selection_extend_lines as usize),
            ("drawForPage:active:", selection_draw_active as usize),
            ("drawForPage:withBox:active:", selection_draw_box as usize),
            ("copyWithZone:", selection_copy as usize),
        ],
    );
}

fn clean_up_selection(object: Id) {
    let removed = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

/// Zeroes weak document pointers inside live selections when `document_id` is freed.
pub(super) fn forget_document(document_id: Id) {
    let mut table = selections().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for record in table.values_mut() {
        if record.document == document_id {
            record.document = 0;
        }
    }
}

/// Creates an autoreleased `PDFSelection` covering `spans` inside `document`.
pub(super) fn make_selection(document: Id, spans: Vec<(Id, usize, usize)>) -> Id {
    for &(page_object, _, _) in &spans {
        counted::keep(page_object);
    }
    let object = runtime::alloc_instance(runtime::class_named("PDFSelection"));
    counted::track(object, clean_up_selection);
    selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, SelectionRecord { document, spans });
    counted::autorelease(object)
}

extern "C" fn selection_init_document(this: Id, _: Sel, document: Id) -> Id {
    counted::track(this, clean_up_selection);
    selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            this,
            SelectionRecord {
                document,
                spans: Vec::new(),
            },
        );
    this
}

extern "C" fn selection_pages(this: Id, _: Sel) -> Id {
    let mut unique = Vec::new();
    let spans = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.spans.clone())
        .unwrap_or_default();
    for (page_object, _, _) in spans {
        if page_object != 0 && !unique.contains(&page_object) {
            unique.push(page_object);
        }
    }
    collections::array_from(&unique)
}

extern "C" fn selection_color(this: Id, _: Sel) -> Id {
    property_get(this, "pdfSelectionColor").unwrap_or(0) as Id
}

extern "C" fn selection_set_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "pdfSelectionColor", color);
}

extern "C" fn selection_string(this: Id, _: Sel) -> Id {
    let spans = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.spans.clone())
        .unwrap_or_default();
    let mut parts = Vec::new();
    for (page_object, start, length) in spans {
        let units: Vec<u16> = page_text(page_object).encode_utf16().collect();
        let begin = start.min(units.len());
        let end = begin.saturating_add(length).min(units.len());
        parts.push(String::from_utf16_lossy(&units[begin..end]));
    }
    string::hand_out(&parts.join("\n"))
}

extern "C" fn selection_attributed_string(this: Id, _: Sel) -> Id {
    let text = selection_string(this, 0);
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn selection_bounds_for_page(this: Id, _: Sel, page_object: Id) -> Rect {
    let spans: Vec<(usize, usize)> = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| {
            record
                .spans
                .iter()
                .filter(|&&(page_id, _, _)| page_id == page_object)
                .map(|&(_, start, len)| (start, len))
                .collect()
        })
        .unwrap_or_default();
    if spans.is_empty() || page_object == 0 {
        return Rect::default();
    }
    let page_box = page_bounds_for_box(page_object, 0, 0);
    Rect::new(
        page_box.origin.x,
        page_box.origin.y + page_box.size.height - 20.0,
        page_box.size.width.min(200.0),
        16.0,
    )
}

extern "C" fn selection_range_count_on_page(this: Id, _: Sel, page_object: Id) -> usize {
    selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| {
            record
                .spans
                .iter()
                .filter(|&&(page_id, _, _)| page_id == page_object)
                .count()
        })
}

extern "C" fn selection_range_at_index(this: Id, _: Sel, index: usize, page_object: Id) -> Range {
    selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| {
            record
                .spans
                .iter()
                .filter(|&&(page_id, _, _)| page_id == page_object)
                .nth(index)
                .map(|&(_, location, length)| Range { location, length })
        })
        .unwrap_or(Range {
            location: usize::MAX,
            length: 0,
        })
}

extern "C" fn selection_by_line(this: Id, _: Sel) -> Id {
    let (document, spans) = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| (record.document, record.spans.clone()))
        .unwrap_or_default();
    let mut lines = Vec::new();
    for (page_object, start, length) in spans {
        let units: Vec<u16> = page_text(page_object).encode_utf16().collect();
        let begin = start.min(units.len());
        let end = begin.saturating_add(length).min(units.len());
        let mut cursor = begin;
        for (offset, &unit) in units[begin..end].iter().enumerate() {
            if unit == b'\n' as u16 {
                let index = begin + offset;
                lines.push(make_selection(document, vec![(page_object, cursor, index - cursor)]));
                cursor = index + 1;
            }
        }
        if cursor <= end {
            lines.push(make_selection(document, vec![(page_object, cursor, end - cursor)]));
        }
    }
    collections::array_from(&lines)
}

extern "C" fn selection_add(this: Id, _: Sel, other: Id) {
    let added = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&other)
        .map(|record| record.spans.clone())
        .unwrap_or_default();
    if let Some(record) = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        for &(page_object, _, _) in &added {
            counted::keep(page_object);
        }
        record.spans.extend(added);
    }
}

extern "C" fn selection_add_many(this: Id, _: Sel, others: Id) {
    for other in collections::array_items(others) {
        selection_add(this, 0, other);
    }
}

extern "C" fn selection_extend_end(this: Id, _: Sel, delta: isize) {
    let mut table = selections().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(record) = table.get_mut(&this) {
        if let Some((_, _, length)) = record.spans.last_mut() {
            if delta >= 0 {
                *length = length.saturating_add(delta as usize);
            } else {
                *length = length.saturating_sub(delta.unsigned_abs());
            }
        }
    }
}

extern "C" fn selection_extend_start(this: Id, _: Sel, delta: isize) {
    let mut table = selections().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(record) = table.get_mut(&this) {
        if let Some((_, start, length)) = record.spans.first_mut() {
            if delta >= 0 {
                let shift = (delta as usize).min(*start);
                *start -= shift;
                *length += shift;
            } else {
                let shrink = delta.unsigned_abs().min(*length);
                *start += shrink;
                *length -= shrink;
            }
        }
    }
}

extern "C" fn selection_extend_lines(this: Id, _: Sel) {
    let spans = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.spans.clone())
        .unwrap_or_default();
    let extended: Vec<(Id, usize, usize)> = spans
        .into_iter()
        .map(|(page_object, start, length)| {
            let units: Vec<u16> = page_text(page_object).encode_utf16().collect();
            let mut begin = start.min(units.len());
            while begin > 0 && units[begin - 1] != b'\n' as u16 {
                begin -= 1;
            }
            let mut end = start.saturating_add(length).min(units.len());
            while end < units.len() && units[end] != b'\n' as u16 {
                end += 1;
            }
            (page_object, begin, end.saturating_sub(begin))
        })
        .collect();
    if let Some(record) = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.spans = extended;
    }
}

extern "C" fn selection_draw_active(this: Id, _: Sel, page_object: Id, active: bool) {
    selection_draw_box(this, 0, page_object, 0, active);
}

extern "C" fn selection_draw_box(this: Id, _: Sel, page_object: Id, _box_kind: i32, active: bool) {
    let context_id = current_ui_context();
    if context_id == 0 {
        return;
    }
    let bounds = selection_bounds_for_page(this, 0, page_object);
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return;
    }
    let color = selection_color(this, 0);
    let rgba = color_rgba(color).unwrap_or(if active {
        [0.2, 0.55, 1.0, 0.35]
    } else {
        [0.6, 0.6, 0.6, 0.3]
    });
    context_save_gstate(context_id);
    context_set_rgb_fill_color(context_id, rgba[0], rgba[1], rgba[2], rgba[3]);
    context_fill_rect(context_id, bounds);
    context_restore_gstate(context_id);
}

extern "C" fn selection_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let (document, spans) = selections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| (record.document, record.spans.clone()))
        .unwrap_or_default();
    let copy = make_selection(document, spans);
    counted::retain(copy)
}
