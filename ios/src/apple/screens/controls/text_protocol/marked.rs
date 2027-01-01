//! Marked text: letters still being composed, shown underlined until they are settled.
//!
//! Used by `super::register`, `screens::typing` and `controls::field_looks`. Uses `screens::typing`, `core_data`,
//! `super::field_places` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, where the mark is, setting and dropping it, and what typing does to it.

use std::ops::Range;

use super::field_places;
use crate::apple::core_data::string;
use crate::apple::screens::typing;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Where the marked letters start, plus one; 0 while none are.
const START: &str = "markedStart";
const LENGTH: &str = "markedLength";

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("setMarkedText:selectedRange:", set_marked as usize),
            ("setAttributedMarkedText:selectedRange:", set_attributed as usize),
            ("unmarkText", unmark_text as usize),
            ("markedTextRange", marked_range as usize),
            ("markedTextStyle", style as usize),
            ("setMarkedTextStyle:", set_style as usize),
        ],
    );
}

fn units_of(object: Id) -> Vec<u16> {
    string::units(runtime::send(object, "text", &[])).to_vec()
}

fn is_view(object: Id) -> bool {
    runtime::is_kind_of(object, runtime::class_named("UITextView"))
}

/// The units that are marked now.
pub(in crate::apple::screens::controls) fn marked(object: Id) -> Option<Range<usize>> {
    let start = property_get(object, START)?.checked_sub(1)? as usize;
    let end = start + property_get(object, LENGTH).unwrap_or(0) as usize;
    (end <= units_of(object).len() && end > start).then_some(start..end)
}

fn redraw(object: Id) {
    runtime::send(object, "setNeedsDisplay", &[]);
    runtime::send(object, "setNeedsLayout", &[]);
}

/// Takes the mark off, leaving the letters and any user attributes intact.
fn drop_mark(object: Id) {
    if marked(object).is_none() {
        property_set(object, START, 0);
        return;
    }
    property_set(object, START, 0);
    redraw(object);
    typing::refresh_snapshot(object);
}

fn finish_marked(this: Id, made: Range<usize>, location: usize, length: usize) {
    let from = made.start + location.min(made.len());
    let to = from.saturating_add(length).min(made.end);
    property_set(this, START, made.start as u64 + 1);
    property_set(this, LENGTH, made.len() as u64);
    typing::store_selection(this, from..to);
    redraw(this);
    typing::refresh_snapshot(this);
}

/// Marks an existing UTF-16 subrange as composing text without altering the text or firing delegates.
pub(crate) fn set_marked_region(object: Id, range: Range<usize>) {
    let total = units_of(object).len();
    let start = range.start.min(total);
    let end = range.end.min(total);
    if start >= end {
        drop_mark(object);
        return;
    }
    property_set(object, START, start as u64 + 1);
    property_set(object, LENGTH, (end - start) as u64);
    redraw(object);
    typing::refresh_snapshot(object);
}

extern "C" fn set_marked(this: Id, _: Sel, text: Id, location: usize, length: usize) {
    let target = marked(this).unwrap_or_else(|| typing::selection(this, &units_of(this)));
    drop_mark(this);
    let new = if text == 0 { String::new() } else { string::get(text) };
    typing::store_selection(this, target.clone());
    if new.is_empty() {
        if !target.is_empty() {
            runtime::send(this, "deleteBackward", &[]);
        }
        return;
    }
    runtime::send(this, "insertText:", &[string::hand_out(&new)]);
    let wanted: Vec<u16> = new.encode_utf16().collect();
    let made = target.start..target.start + wanted.len();
    // A delegate may have refused the letters.
    if units_of(this).get(made.clone()) != Some(&wanted[..]) {
        return;
    }
    finish_marked(this, made, location, length);
}

extern "C" fn set_attributed(this: Id, selector: Sel, text: Id, location: usize, length: usize) {
    if text == 0 || !is_view(this) {
        let plain = match text {
            0 => 0,
            text => runtime::send(text, "string", &[]),
        };
        set_marked(this, selector, plain, location, length);
        return;
    }
    let target = marked(this).unwrap_or_else(|| typing::selection(this, &units_of(this)));
    drop_mark(this);
    let plain = runtime::send(text, "string", &[]);
    let new = if plain == 0 { String::new() } else { string::get(plain) };
    let wanted: Vec<u16> = new.encode_utf16().collect();
    if wanted.is_empty() {
        typing::store_selection(this, target.clone());
        if !target.is_empty() {
            runtime::send(this, "deleteBackward", &[]);
        }
        return;
    }
    let store = runtime::send(this, "textStorage", &[]);
    let units_len = units_of(this).len();
    let start = target.start.min(units_len);
    let end = target.end.min(units_len);
    runtime::send(
        store,
        "replaceCharactersInRange:withAttributedString:",
        &[start, end.saturating_sub(start), text],
    );
    let made = start..start + wanted.len();
    if units_of(this).get(made.clone()) != Some(&wanted[..]) {
        return;
    }
    finish_marked(this, made, location, length);
}

extern "C" fn unmark_text(this: Id, _: Sel) {
    drop_mark(this);
}

extern "C" fn marked_range(this: Id, _: Sel) -> Id {
    let Some(range) = marked(this) else {
        return 0;
    };
    let (start, end) = (typing::position_at(range.start), typing::position_at(range.end));
    runtime::send(this, "textRangeFromPosition:toPosition:", &[start, end])
}

extern "C" fn style(this: Id, _: Sel) -> Id {
    property_get(this, "markedTextStyle").unwrap_or(0) as Id
}

extern "C" fn set_style(this: Id, _: Sel, style: Id) {
    let copy = match style {
        0 => 0,
        style => runtime::send(style, "copy", &[]),
    };
    property_set_object(this, "markedTextStyle", copy);
    counted::release(copy);
}

/// Before new letters are typed: the marked ones are the ones they replace.
pub(crate) fn replaces_marked(object: Id) {
    if let Some(range) = marked(object) {
        drop_mark(object);
        typing::store_selection(object, range);
    }
}

/// Settles the marked letters once the caret leaves them.
pub(crate) fn selection_moved(object: Id, selection: &Range<usize>) {
    if let Some(range) = marked(object) {
        if selection.start < range.start || selection.end > range.end {
            drop_mark(object);
        }
    }
}

/// The line under a field's marked letters.
pub(in crate::apple::screens::controls) fn field_underline(
    field: Id,
) -> Option<crate::apple::graphics::geometry::Rect> {
    let line = field_places::boxed(field, marked(field)?)?;
    let below = line.origin.y + line.size.height - 1.0;
    Some(crate::apple::graphics::geometry::Rect::new(
        line.origin.x,
        below,
        line.size.width,
        1.0,
    ))
}
