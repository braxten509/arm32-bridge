//! UTF-16 selections and whole-string editing for UIKit's built-in text inputs.
//!
//! Used by typing and the text input controls. Uses the shared string and object helpers.
//! Registers the editing methods, applies text changes, then bridges positions and ranges.

use std::ops::Range;

use super::{ask, controls, is_editing, kind_of, notify, tell, EDITING_CHANGED};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(crate) fn register_text_editing() {
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("insertText:", insert_text as usize),
                ("deleteBackward", delete_backward as usize),
                ("selectAll:", select_all as usize),
                ("selectedTextRange", selected_range as usize),
                ("setSelectedTextRange:", set_selected_range as usize),
                ("beginningOfDocument", beginning as usize),
                ("endOfDocument", end as usize),
                ("textRangeFromPosition:toPosition:", range_from_positions as usize),
                ("positionFromPosition:offset:", moved_position as usize),
                ("offsetFromPosition:toPosition:", offset_between as usize),
                ("textInRange:", text_in_range as usize),
                ("replaceRange:withText:", replace_range as usize),
            ],
        );
    }
}

pub(super) fn put_text(object: Id, text: &str) {
    let made = string::make(text);
    runtime::send(object, "setText:", &[made]);
    counted::release(made);
}

fn text(object: Id) -> Vec<u16> {
    string::units(runtime::send(object, "text", &[]))
}

pub(crate) fn selection(object: Id, units: &[u16]) -> Range<usize> {
    let start = property_get(object, "selectedRange").map_or(units.len(), |value| value as usize);
    let length = property_get(object, "selectedRange.length").unwrap_or(0) as usize;
    valid_range(units, start, start.saturating_add(length))
}

pub(crate) fn store_selection(object: Id, range: Range<usize>) {
    let (start, length) = (range.start as u64, range.len() as u64);
    let kept = (
        property_get(object, "selectedRange"),
        property_get(object, "selectedRange.length").unwrap_or(0),
    );
    property_set(object, "selectedRange", start);
    property_set(object, "selectedRange.length", length);
    if kept != (Some(start), length) && kind_of(object).is_some_and(|kind| !kind.field) {
        controls::selection_changed(object, range);
    }
    if kept != (Some(start), length) {
        controls::selection_left_marked(object, &(start as usize..(start + length) as usize));
        controls::text_selection_made(object, length == 0);
        controls::input_views::text_changed(object);
    }
    super::composing::refresh_snapshot(object);
}

/// Clamps untrusted offsets without splitting a UTF-16 surrogate pair.
fn valid_range(units: &[u16], start: usize, end: usize) -> Range<usize> {
    let boundary = |index: usize| {
        let index = index.min(units.len());
        if index > 0 && units.get(index).is_some_and(|unit| (0xdc00..=0xdfff).contains(unit)) {
            index - 1
        } else {
            index
        }
    };
    boundary(start)..boundary(end.max(start))
}

fn replace(object: Id, mut units: Vec<u16>, range: Range<usize>, inserted: &str) {
    if range.is_empty() && inserted.is_empty() {
        return;
    }
    let kind = kind_of(object).filter(|_| is_editing(object));
    if let Some(kind) = kind {
        let replacement = string::make(inserted);
        let accepted = ask(
            object,
            kind.should_change,
            &[object, range.start, range.len(), replacement],
        );
        counted::release(replacement);
        if !accepted || !is_editing(object) || text(object) != units {
            return;
        }
    }
    let cursor = range.start + inserted.encode_utf16().count();
    if kind_of(object).is_some_and(|kind| !kind.field) {
        controls::replace_typed(object, range, inserted);
    } else {
        units.splice(range, inserted.encode_utf16());
        put_text(object, &String::from_utf16_lossy(&units));
    }
    store_selection(object, cursor..cursor);
    // A text view tells of what the program itself puts in, too.
    if let Some(kind) = kind.or_else(|| kind_of(object).filter(|kind| !kind.field)) {
        if let Some(callback) = kind.did_change {
            tell(object, callback, &[object]);
        }
        if kind.field {
            controls::send_actions(object, EDITING_CHANGED, 0);
        }
        notify(kind.changed, object);
    }
}

extern "C" fn insert_text(object: Id, _: Sel, replacement: Id) {
    if replacement != 0 {
        controls::replaces_marked(object);
        let units = text(object);
        let range = selection(object, &units);
        replace(object, units, range, &string::get(replacement));
    }
}

extern "C" fn delete_backward(object: Id, _: Sel) {
    delete_surrounding(object, 1, 0, false);
}

fn code_point_width(units: impl Iterator<Item = u16>, count: usize, backwards: bool) -> usize {
    let mut units = units.peekable();
    let mut width = 0;
    let first = if backwards { 0xdc00..=0xdfff } else { 0xd800..=0xdbff };
    let second = if backwards { 0xd800..=0xdbff } else { 0xdc00..=0xdfff };
    for _ in 0..count {
        let Some(unit) = units.next() else { break };
        width += 1;
        if first.contains(&unit) && units.next_if(|unit| second.contains(unit)).is_some() {
            width += 1;
        }
    }
    width
}

pub(super) fn delete_surrounding(object: Id, before: usize, after: usize, by_code_point: bool) {
    let units = text(object);
    let selected = selection(object, &units);
    let range = if !selected.is_empty() {
        selected
    } else {
        let cursor = selected.start;
        let before = if by_code_point {
            code_point_width(units[..cursor].iter().rev().copied(), before, true)
        } else {
            before
        };
        let after = if by_code_point {
            code_point_width(units[cursor..].iter().copied(), after, false)
        } else {
            after
        };
        let start = cursor.saturating_sub(before);
        let end = cursor.saturating_add(after).min(units.len());
        if start == end {
            return;
        }
        string::character_bounds(&units, start).0..string::character_bounds(&units, end - 1).1
    };
    replace(object, units, range, "");
}

extern "C" fn select_all(object: Id, _: Sel, _: Id) {
    store_selection(object, 0..text(object).len());
}

/// A `UITextPosition`, autoreleased.
pub(crate) fn position_at(offset: usize) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UITextPosition"));
    property_set(made, "offset", offset as u64);
    counted::autorelease(made)
}

pub(crate) fn offset_of(object: Id) -> Option<usize> {
    property_get(object, "offset").map(|offset| offset as usize)
}

fn make_range(start: Id, end: Id) -> Id {
    let range = runtime::alloc_instance(runtime::class_named("UITextRange"));
    property_set_object(range, "start", start);
    property_set_object(range, "end", end);
    counted::autorelease(range)
}

/// The part of an input's text a `UITextRange` names.
pub(crate) fn range_of(object: Id, range: Id) -> Option<Range<usize>> {
    read_range(range, &text(object))
}

fn read_range(range: Id, units: &[u16]) -> Option<Range<usize>> {
    let start = offset_of(runtime::send(range, "start", &[]))?;
    let end = offset_of(runtime::send(range, "end", &[]))?;
    Some(valid_range(units, start.min(end), start.max(end)))
}

extern "C" fn selected_range(object: Id, _: Sel) -> Id {
    let selected = selection(object, &text(object));
    make_range(position_at(selected.start), position_at(selected.end))
}

extern "C" fn set_selected_range(object: Id, _: Sel, range: Id) {
    let units = text(object);
    let end = units.len();
    if let Some(selected) = if range == 0 {
        Some(end..end)
    } else {
        read_range(range, &units)
    } {
        store_selection(object, selected);
    }
}

extern "C" fn beginning(_: Id, _: Sel) -> Id {
    position_at(0)
}

extern "C" fn end(object: Id, _: Sel) -> Id {
    position_at(text(object).len())
}

extern "C" fn range_from_positions(_: Id, _: Sel, first: Id, second: Id) -> Id {
    match (offset_of(first), offset_of(second)) {
        (Some(start), Some(end)) if start <= end => make_range(first, second),
        (Some(_), Some(_)) => make_range(second, first),
        _ => 0,
    }
}

extern "C" fn moved_position(object: Id, _: Sel, origin: Id, distance: isize) -> Id {
    offset_of(origin)
        .and_then(|offset| offset.checked_add_signed(distance))
        .filter(|&offset| offset <= text(object).len())
        .map_or(0, position_at)
}

extern "C" fn offset_between(_: Id, _: Sel, first: Id, second: Id) -> isize {
    match (offset_of(first), offset_of(second)) {
        (Some(start), Some(end)) => (end as isize).saturating_sub(start as isize),
        _ => 0,
    }
}

extern "C" fn text_in_range(object: Id, _: Sel, range: Id) -> Id {
    let units = text(object);
    read_range(range, &units).map_or(0, |part| {
        counted::autorelease(string::make(&String::from_utf16_lossy(&units[part])))
    })
}

extern "C" fn replace_range(object: Id, _: Sel, range: Id, replacement: Id) {
    let units = text(object);
    if let Some(part) = read_range(range, &units) {
        replace(object, units, part, &string::get(replacement));
    }
}
