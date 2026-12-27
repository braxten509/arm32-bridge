//! Moving through a text by direction, comparing positions, writing direction, and the smaller text input methods.
//!
//! Used by `super::register`. Uses `screens::typing`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, positions and directions, writing direction, what is kept, styles, and
//! dictation and attributed text.

use std::ops::Range;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::typing::{self, offset_of, position_at, range_of};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UITextLayoutDirection` and the forward of `UITextStorageDirection`.
const BACKWARD_STORAGE: isize = 1;
const LEFT: isize = 3;
const UP: isize = 4;
const DOWN: isize = 5;
/// `NSWritingDirection`
const LEFT_TO_RIGHT: isize = 0;
const RIGHT_TO_LEFT: isize = 1;

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("comparePosition:toPosition:", compare as usize),
            (
                "positionFromPosition:inDirection:offset:",
                position_in_direction as usize,
            ),
            ("positionWithinRange:farthestInDirection:", farthest as usize),
            ("characterRangeByExtendingPosition:inDirection:", extending as usize),
            ("positionWithinRange:atCharacterOffset:", at_offset as usize),
            ("characterOffsetOfPosition:withinRange:", offset_within as usize),
            ("baseWritingDirectionForPosition:inDirection:", direction as usize),
            ("setBaseWritingDirection:forRange:", set_direction as usize),
            ("inputDelegate", input_delegate as usize),
            ("setInputDelegate:", set_input_delegate as usize),
            ("tokenizer", tokenizer as usize),
            ("selectionAffinity", affinity as usize),
            ("setSelectionAffinity:", set_affinity as usize),
            ("textStylingAtPosition:inDirection:", styling as usize),
            ("shouldChangeTextInRange:replacementText:", should_change as usize),
            ("insertDictationResult:", insert_dictation as usize),
            ("insertText:alternatives:style:", insert_with_alternatives as usize),
            ("attributedTextInRange:", attributed_in as usize),
            ("insertAttributedText:", insert_attributed as usize),
            ("replaceRange:withAttributedText:", replace_attributed as usize),
        ],
    );
}

fn units_of(object: Id) -> Vec<u16> {
    string::units(runtime::send(object, "text", &[])).to_vec()
}

fn text_range(object: Id, range: Range<usize>) -> Id {
    let (start, end) = (position_at(range.start), position_at(range.end));
    runtime::send(object, "textRangeFromPosition:toPosition:", &[start, end])
}

// ----- Positions and directions -----

extern "C" fn compare(_: Id, _: Sel, first: Id, second: Id) -> isize {
    // `NSComparisonResult`: ascending, same, descending.
    offset_of(first).cmp(&offset_of(second)) as isize
}

/// The offset `steps` whole letters on from `offset`, or nothing past either end.
fn stepped(units: &[u16], offset: usize, steps: isize) -> Option<usize> {
    let mut at = offset.min(units.len());
    for _ in 0..steps.unsigned_abs() {
        at = match steps > 0 {
            true if at < units.len() => string::character_bounds(units, at).1,
            false if at > 0 => string::character_bounds(units, at - 1).0,
            _ => return None,
        };
    }
    Some(at)
}

/// The position `steps` lines below `offset`, found through where the carets are.
fn lines_on(object: Id, offset: usize, steps: isize) -> Option<usize> {
    let caret = |offset: usize| {
        let selector = runtime::sel("caretRectForPosition:");
        let found = runtime::imp_for(object, selector)?;
        // `-caretRectForPosition:` takes a position and answers a box.
        let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
        Some(ask(object, selector, position_at(offset)))
    };
    let nearest = |point: Point| {
        let selector = runtime::sel("closestPositionToPoint:");
        let found = runtime::imp_for(object, selector)?;
        // `-closestPositionToPoint:` takes a point and answers a position.
        let ask: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(found) };
        offset_of(ask(object, selector, point))
    };
    let mut at = offset;
    for _ in 0..steps.unsigned_abs() {
        let from = caret(at)?;
        let middle = from.origin.y + from.size.height / 2.0;
        let down = match steps > 0 {
            true => from.size.height,
            false => -from.size.height,
        };
        let next = nearest(Point {
            x: from.origin.x + 1.0,
            y: middle + down,
        })?;
        // The same line again means there is no further one.
        if (caret(next)?.origin.y - from.origin.y).abs() < 1.0 {
            return None;
        }
        at = next;
    }
    Some(at)
}

extern "C" fn position_in_direction(object: Id, _: Sel, position: Id, direction: isize, offset: isize) -> Id {
    let Some(from) = offset_of(position) else {
        return 0;
    };
    let units = units_of(object);
    let found = match direction {
        UP => lines_on(object, from, -offset),
        DOWN => lines_on(object, from, offset),
        LEFT | BACKWARD_STORAGE => stepped(&units, from, -offset),
        _ => stepped(&units, from, offset),
    };
    found.map_or(0, position_at)
}

fn is_backward(direction: isize) -> bool {
    matches!(direction, LEFT | UP | BACKWARD_STORAGE)
}

extern "C" fn farthest(object: Id, _: Sel, range: Id, direction: isize) -> Id {
    range_of(object, range).map_or(0, |units| {
        position_at(if is_backward(direction) { units.start } else { units.end })
    })
}

/// The line or document that `offset` is in, as far as the direction goes.
extern "C" fn extending(object: Id, _: Sel, position: Id, direction: isize) -> Id {
    let Some(offset) = offset_of(position) else {
        return 0;
    };
    let units = units_of(object);
    let offset = offset.min(units.len());
    let ends = |unit: &u16| matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029);
    let found = match direction {
        UP => 0..offset,
        DOWN => offset..units.len(),
        LEFT => units[..offset].iter().rposition(ends).map_or(0, |at| at + 1)..offset,
        _ => {
            offset
                ..units[offset..]
                    .iter()
                    .position(ends)
                    .map_or(units.len(), |at| offset + at)
        }
    };
    text_range(object, found)
}

extern "C" fn at_offset(object: Id, _: Sel, range: Id, offset: usize) -> Id {
    match range_of(object, range) {
        Some(units) if offset <= units.len() => position_at(units.start + offset),
        _ => 0,
    }
}

extern "C" fn offset_within(object: Id, _: Sel, position: Id, range: Id) -> isize {
    match (offset_of(position), range_of(object, range)) {
        (Some(offset), Some(units)) => offset as isize - units.start as isize,
        _ => 0,
    }
}

// ----- Writing direction -----

/// Which way the first letter with a way of its own goes, in the paragraph around `offset`.
fn found_direction(units: &[u16], offset: usize) -> isize {
    let ends = |unit: &u16| matches!(unit, 0x0A | 0x2029);
    let offset = offset.min(units.len());
    let start = units[..offset].iter().rposition(ends).map_or(0, |at| at + 1);
    let text = String::from_utf16_lossy(&units[start..]);
    for letter in text.chars() {
        // Hebrew, Arabic and the alphabets written like them.
        if matches!(letter as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF) {
            return RIGHT_TO_LEFT;
        }
        if letter.is_alphabetic() {
            break;
        }
    }
    LEFT_TO_RIGHT
}

extern "C" fn direction(object: Id, _: Sel, position: Id, _storage_direction: isize) -> isize {
    if let Some(chosen) = property_get(object, "baseWritingDirection") {
        return chosen as isize;
    }
    found_direction(&units_of(object), offset_of(position).unwrap_or(0))
}

extern "C" fn set_direction(object: Id, _: Sel, direction: isize, range: Id) {
    property_set(object, "baseWritingDirection", direction as u64);
    if !runtime::is_kind_of(object, runtime::class_named("UITextView")) {
        return;
    }
    let Some(units) = range_of(object, range) else {
        return;
    };
    let store = runtime::send(object, "textStorage", &[]);
    let style = runtime::send(runtime::class_named("NSMutableParagraphStyle"), "new", &[]);
    runtime::send(style, "setBaseWritingDirection:", &[direction as usize]);
    let key = string::hand_out("NSParagraphStyle");
    runtime::send(
        store,
        "addAttribute:value:range:",
        &[key, style, units.start, units.len()],
    );
    counted::release(style);
    runtime::send(object, "setNeedsLayout", &[]);
}

// ----- What is kept -----

extern "C" fn input_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "inputDelegate").unwrap_or(0) as Id
}

extern "C" fn set_input_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "inputDelegate", delegate as u64);
}

extern "C" fn tokenizer(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "tokenizer").filter(|&known| known != 0) {
        return known as Id;
    }
    let made = runtime::send(runtime::class_named("UITextInputStringTokenizer"), "alloc", &[]);
    let made = runtime::send(made, "initWithTextInput:", &[this]);
    property_set_object(this, "tokenizer", made);
    counted::release(made);
    made
}

extern "C" fn affinity(this: Id, _: Sel) -> isize {
    property_get(this, "selectionAffinity").unwrap_or(0) as isize
}

extern "C" fn set_affinity(this: Id, _: Sel, affinity: isize) {
    property_set(this, "selectionAffinity", affinity as u64);
}

// ----- Styles -----

extern "C" fn styling(object: Id, _: Sel, position: Id, direction: isize) -> Id {
    let count = units_of(object).len();
    let mut offset = offset_of(position).unwrap_or(0).min(count);
    if (direction == BACKWARD_STORAGE && offset > 0) || offset == count {
        offset = offset.saturating_sub(1);
    }
    if count > 0 && runtime::is_kind_of(object, runtime::class_named("UITextView")) {
        let store = runtime::send(object, "textStorage", &[]);
        return runtime::send(store, "attributesAtIndex:effectiveRange:", &[offset, 0]);
    }
    let mut pairs = Vec::new();
    for (key, getter) in [("NSFont", "font"), ("NSColor", "textColor")] {
        let value = runtime::send(object, getter, &[]);
        if value != 0 {
            pairs.push((string::hand_out(key), value));
        }
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

/// Asks the delegate whether letters may be put in, as typing them would.
extern "C" fn should_change(object: Id, _: Sel, range: Id, replacement: Id) -> bool {
    let delegate = runtime::send(object, "delegate", &[]);
    let is_view = runtime::is_kind_of(object, runtime::class_named("UITextView"));
    let name = match is_view {
        true => "textView:shouldChangeTextInRange:replacementText:",
        false => "textField:shouldChangeCharactersInRange:replacementString:",
    };
    let Some(units) = range_of(object, range) else {
        return false;
    };
    delegate == 0
        || !runtime::responds(delegate, name)
        || runtime::send(delegate, name, &[object, units.start, units.len(), replacement]) & 0xFF != 0
}

// ----- Dictation and attributed text -----

/// Dictation arrives as phrases, each with its text.
extern "C" fn insert_dictation(this: Id, _: Sel, phrases: Id) {
    let text: String = match phrases {
        0 => String::new(),
        phrases => collections::array_items(phrases)
            .into_iter()
            .map(|phrase| string::get(runtime::send(phrase, "text", &[])))
            .collect(),
    };
    if !text.is_empty() {
        runtime::send(this, "insertText:", &[string::hand_out(&text)]);
    }
}

/// The other readings are only for the player to pick from; the first is what was said.
extern "C" fn insert_with_alternatives(this: Id, _: Sel, text: Id, _alternatives: Id, _style: isize) {
    runtime::send(this, "insertText:", &[text]);
}

extern "C" fn attributed_in(object: Id, _: Sel, range: Id) -> Id {
    let Some(units) = range_of(object, range) else {
        return 0;
    };
    let is_view = runtime::is_kind_of(object, runtime::class_named("UITextView"));
    let whole = runtime::send(object, if is_view { "textStorage" } else { "attributedText" }, &[]);
    let count: usize = match whole {
        0 => 0,
        whole => ask(whole, "length"),
    };
    if units.end > count {
        return 0;
    }
    runtime::send(whole, "attributedSubstringFromRange:", &[units.start, units.len()])
}

fn put_attributed(object: Id, units: Range<usize>, attributed: Id) {
    let plain = runtime::send(attributed, "string", &[]);
    typing::store_selection(object, units.clone());
    runtime::send(object, "insertText:", &[plain]);
    let length: usize = ask(attributed, "length");
    if runtime::is_kind_of(object, runtime::class_named("UITextView")) && units.start + length <= units_of(object).len()
    {
        let store = runtime::send(object, "textStorage", &[]);
        let parts = [units.start, length, attributed];
        runtime::send(store, "replaceCharactersInRange:withAttributedString:", &parts);
    }
}

extern "C" fn insert_attributed(this: Id, _: Sel, attributed: Id) {
    if attributed != 0 {
        put_attributed(this, typing::selection(this, &units_of(this)), attributed);
    }
}

extern "C" fn replace_attributed(this: Id, _: Sel, range: Id, attributed: Id) {
    if let Some(units) = range_of(this, range).filter(|_| attributed != 0) {
        put_attributed(this, units, attributed);
    }
}
