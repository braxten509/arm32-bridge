//! IME composing text, selection control, and thread-safe text snapshots for Android keyboards.
//!
//! Used by `super::typing`, `super::typing_editing`, `controls::text_protocol::marked`, and
//! `crate::loader::java_text`.
//!
//! Bridges Android `InputConnection` composing operations to `UITextInput`
//! (`setMarkedText:selectedRange:` / `unmarkText`) while keeping plain `insertText:` / `deleteBackward`
//! for `UIKeyInput`-only responders.
//!
//! Uses `super::{accepts_keyboard, controls, kind_of, type_text, with_keyboard_responder}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::counted`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `ResponderSnapshot` and thread-safe cache, IME composing and selection
//! entry points, `UIKeyInput`-only composing fallback, and `UITextInput` query helpers.

use std::cell::RefCell;
use std::sync::Mutex;

use super::{accepts_keyboard, controls, kind_of, type_text, with_keyboard_responder};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// Cached view of the active keyboard responder read atomically by Android's `InputConnection`.
#[derive(Clone, Default)]
pub struct ResponderSnapshot {
    pub text: Vec<u16>,
    pub selection_start: usize,
    pub selection_end: usize,
    pub marked_start: i32,
    pub marked_end: i32,
    pub supports_text_input: bool,
    pub secure: bool,
    pub multiline: bool,
    pub known: bool,
    pub keyboard_type: i32,
    pub autocorrection_type: i32,
    pub spell_checking_type: i32,
    pub autocapitalization_type: i32,
    pub return_key_type: i32,
    pub content_type: String,
}

static SNAPSHOT: Mutex<ResponderSnapshot> = Mutex::new(ResponderSnapshot {
    text: Vec::new(),
    selection_start: 0,
    selection_end: 0,
    marked_start: -1,
    marked_end: -1,
    supports_text_input: false,
    secure: false,
    multiline: false,
    known: false,
    keyboard_type: 0,
    autocorrection_type: 0,
    spell_checking_type: 0,
    autocapitalization_type: 0,
    return_key_type: 0,
    content_type: String::new(),
});

thread_local! {
    /// Held-back composing text for responders implementing `UIKeyInput` without `UITextInput`.
    static FALLBACK_COMPOSING: RefCell<(Id, String)> = const { RefCell::new((0, String::new())) };
}

/// Returns the latest cached responder text, selection, and keyboard traits atomically.
pub fn snapshot() -> ResponderSnapshot {
    SNAPSHOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Clears the cached snapshot and fallback composing state when keyboard focus ends.
pub(super) fn clear_snapshot() {
    FALLBACK_COMPOSING.with(|state| *state.borrow_mut() = (0, String::new()));
    *SNAPSHOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = ResponderSnapshot::default();
}

/// Refreshes the cached snapshot from `object` on the iOS main thread.
///
/// For secure fields (`isSecureTextEntry`), text, length, selection, and marked range are left empty
/// so password contents never leave the process.
pub(crate) fn refresh_snapshot(object: Id) {
    if object == 0 || !accepts_keyboard(object) {
        clear_snapshot();
        return;
    }
    let supports_text_input = has_text_input(object);
    let secure =
        runtime::responds(object, "isSecureTextEntry") && runtime::send(object, "isSecureTextEntry", &[]) & 0xFF != 0;
    let multiline = kind_of(object).is_some_and(|kind| !kind.field);
    let keyboard_type = read_trait_int(object, "keyboardType");
    let autocorrection_type = read_trait_int(object, "autocorrectionType");
    let spell_checking_type = read_trait_int(object, "spellCheckingType");
    let autocapitalization_type = read_trait_int(object, "autocapitalizationType");
    let return_key_type = read_trait_int(object, "returnKeyType");
    let content_type = read_content_type(object);
    let next = if !secure {
        if let Some((text, selection_start, selection_end, marked_start, marked_end)) = read_text_state(object) {
            ResponderSnapshot {
                text,
                selection_start,
                selection_end,
                marked_start,
                marked_end,
                supports_text_input,
                secure,
                multiline,
                known: true,
                keyboard_type,
                autocorrection_type,
                spell_checking_type,
                autocapitalization_type,
                return_key_type,
                content_type,
            }
        } else {
            ResponderSnapshot {
                supports_text_input,
                secure,
                multiline,
                known: false,
                marked_start: -1,
                marked_end: -1,
                keyboard_type,
                autocorrection_type,
                spell_checking_type,
                autocapitalization_type,
                return_key_type,
                content_type,
                ..ResponderSnapshot::default()
            }
        }
    } else {
        ResponderSnapshot {
            supports_text_input,
            secure: true,
            multiline,
            known: false,
            marked_start: -1,
            marked_end: -1,
            keyboard_type,
            autocorrection_type,
            spell_checking_type,
            autocapitalization_type,
            return_key_type,
            content_type,
            ..ResponderSnapshot::default()
        }
    };
    *SNAPSHOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
}

/// Clears fallback composing state when a direct non-IME edit happens on a `UIKeyInput`-only responder.
pub(super) fn clear_fallback_if_other(object: Id) {
    FALLBACK_COMPOSING.with(|state| {
        let mut guard = state.borrow_mut();
        if guard.0 != object {
            *guard = (object, String::new());
        }
    });
}

/// Commits UTF-16 text from Android's `InputConnection.commitText`.
pub fn commit_java_text(units: &[u16], new_cursor_position: i32) {
    let text = String::from_utf16_lossy(units);
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) {
            return;
        }
        if has_text_input(object) {
            if text.is_empty() {
                if has_marked_text(object) {
                    let empty = string::make("");
                    runtime::send(object, "setMarkedText:selectedRange:", &[empty, 0, 0]);
                    counted::release(empty);
                }
            } else {
                let inserted_length = units.len();
                type_text(&text);
                if new_cursor_position != 1 {
                    adjust_cursor_after_insert(object, inserted_length, new_cursor_position);
                }
            }
        } else {
            clear_fallback_composing(object);
            if !text.is_empty() {
                type_text(&text);
            }
        }
        refresh_snapshot(object);
    });
}

/// Updates composing (marked) text from Android's `InputConnection.setComposingText`.
pub fn set_composing_java_text(units: &[u16], new_cursor_position: i32) {
    let text = String::from_utf16_lossy(units);
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) {
            return;
        }
        if has_text_input(object) {
            let caret = if new_cursor_position > 0 { units.len() } else { 0 };
            let marked = string::make(&text);
            runtime::send(object, "setMarkedText:selectedRange:", &[marked, caret, 0]);
            counted::release(marked);
            if !(0..=1).contains(&new_cursor_position) {
                let delta = if new_cursor_position > 1 {
                    (new_cursor_position - 1) as isize
                } else {
                    new_cursor_position as isize
                };
                shift_selection(object, delta);
            }
        } else {
            hold_fallback_composing(object, text);
        }
        refresh_snapshot(object);
    });
}

/// Settles any active composing text from Android's `InputConnection.finishComposingText`.
pub fn finish_composing_java_text() {
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) {
            return;
        }
        if has_text_input(object) {
            runtime::send(object, "unmarkText", &[]);
        } else {
            let settled = take_fallback_composing(object);
            if !settled.is_empty() {
                type_text(&settled);
            }
        }
        refresh_snapshot(object);
    });
}

/// Updates the responder's selection range from Android's `InputConnection.setSelection`.
pub fn set_java_selection(start: i32, end: i32) {
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) {
            return;
        }
        let Some(total) = document_length(object) else {
            return;
        };
        let from = start.max(0) as usize;
        let to = end.max(0) as usize;
        let low = from.min(to).min(total);
        let high = from.max(to).min(total);
        set_selection_offsets(object, low, high);
        refresh_snapshot(object);
    });
}

/// Marks an existing UTF-16 subrange as composing from Android's `InputConnection.setComposingRegion`.
pub fn set_java_composing_region(start: i32, end: i32) {
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) || !has_text_input(object) {
            return;
        }
        let Some(total) = document_length(object) else {
            return;
        };
        let from = start.max(0) as usize;
        let to = end.max(0) as usize;
        let low = from.min(to).min(total);
        let high = from.max(to).min(total);
        if low == high {
            runtime::send(object, "unmarkText", &[]);
            refresh_snapshot(object);
            return;
        }
        if kind_of(object).is_some() {
            controls::set_marked_region(object, low..high);
            return;
        }
        let current =
            read_text_state(object).map(|(_, selection_start, selection_end, _, _)| (selection_start, selection_end));
        let Some(region_range) = make_text_range(object, low, high) else {
            return;
        };
        let region_text = runtime::send(object, "textInRange:", &[region_range]);
        if region_text == 0 {
            return;
        }
        counted::keep(region_text);
        runtime::send(object, "unmarkText", &[]);
        runtime::send(object, "setSelectedTextRange:", &[region_range]);
        let (relative_start, relative_length) = match current {
            Some((selection_start, selection_end)) => {
                let clamped_start = selection_start.clamp(low, high) - low;
                let clamped_end = selection_end.clamp(low, high) - low;
                (clamped_start, clamped_end.saturating_sub(clamped_start))
            }
            None => (high - low, 0),
        };
        runtime::send(
            object,
            "setMarkedText:selectedRange:",
            &[region_text, relative_start, relative_length],
        );
        counted::release(region_text);
        refresh_snapshot(object);
    });
}

/// Deletes surrounding text on custom `UITextInput` responders that are not `UITextField`/`UITextView`.
pub(super) fn delete_custom_surrounding(object: Id, before: usize, after: usize, by_code_point: bool) {
    if before == 1 && after == 0 && !by_code_point {
        runtime::send(object, "deleteBackward", &[]);
        return;
    }
    if runtime::responds(object, "replaceRange:withText:") {
        if let Some((units, selection_start, selection_end, _, _)) = read_text_state(object) {
            let (delete_start, delete_end) = if selection_start < selection_end {
                (selection_start, selection_end)
            } else {
                let before_units = if by_code_point {
                    count_code_point_units(&units[..selection_start], before, true)
                } else {
                    before
                };
                let after_units = if by_code_point {
                    count_code_point_units(&units[selection_end..], after, false)
                } else {
                    after
                };
                (
                    selection_start.saturating_sub(before_units),
                    selection_end.saturating_add(after_units).min(units.len()),
                )
            };
            if delete_start < delete_end {
                if let Some(range) = make_text_range(object, delete_start, delete_end) {
                    let empty = string::make("");
                    runtime::send(object, "replaceRange:withText:", &[range, empty]);
                    counted::release(empty);
                    return;
                }
            }
        }
    }
    for _ in 0..before.min(64) {
        runtime::send(object, "deleteBackward", &[]);
    }
}

fn has_text_input(object: Id) -> bool {
    object != 0 && runtime::responds(object, "setMarkedText:selectedRange:") && runtime::responds(object, "unmarkText")
}

fn has_marked_text(object: Id) -> bool {
    runtime::responds(object, "markedTextRange") && runtime::send(object, "markedTextRange", &[]) != 0
}

fn read_trait_int(object: Id, selector: &str) -> i32 {
    if runtime::responds(object, selector) {
        runtime::send(object, selector, &[]) as isize as i32
    } else {
        0
    }
}

fn read_content_type(object: Id) -> String {
    if !runtime::responds(object, "textContentType") {
        return String::new();
    }
    let value = runtime::send(object, "textContentType", &[]);
    if value == 0 {
        String::new()
    } else {
        string::get(value)
    }
}

fn hold_fallback_composing(object: Id, next: String) {
    FALLBACK_COMPOSING.with(|state| *state.borrow_mut() = (object, next));
}

fn clear_fallback_composing(object: Id) {
    FALLBACK_COMPOSING.with(|state| *state.borrow_mut() = (object, String::new()));
}

fn take_fallback_composing(object: Id) -> String {
    FALLBACK_COMPOSING.with(|state| {
        let mut guard = state.borrow_mut();
        if guard.0 == object {
            std::mem::take(&mut guard.1)
        } else {
            *guard = (object, String::new());
            String::new()
        }
    })
}

fn document_length(object: Id) -> Option<usize> {
    if !runtime::responds(object, "beginningOfDocument")
        || !runtime::responds(object, "endOfDocument")
        || !runtime::responds(object, "offsetFromPosition:toPosition:")
    {
        return None;
    }
    let begin = runtime::send(object, "beginningOfDocument", &[]);
    let end = runtime::send(object, "endOfDocument", &[]);
    if begin == 0 || end == 0 {
        return None;
    }
    let length = runtime::send(object, "offsetFromPosition:toPosition:", &[begin, end]) as isize;
    (length >= 0).then_some(length as usize)
}

fn make_text_range(object: Id, start: usize, end: usize) -> Option<Id> {
    if !runtime::responds(object, "beginningOfDocument")
        || !runtime::responds(object, "positionFromPosition:offset:")
        || !runtime::responds(object, "textRangeFromPosition:toPosition:")
    {
        return None;
    }
    let begin = runtime::send(object, "beginningOfDocument", &[]);
    if begin == 0 {
        return None;
    }
    let start_position = runtime::send(object, "positionFromPosition:offset:", &[begin, start]);
    let end_position = runtime::send(object, "positionFromPosition:offset:", &[begin, end]);
    if start_position == 0 || end_position == 0 {
        return None;
    }
    let range = runtime::send(
        object,
        "textRangeFromPosition:toPosition:",
        &[start_position, end_position],
    );
    (range != 0).then_some(range)
}

fn set_selection_offsets(object: Id, start: usize, end: usize) {
    if !runtime::responds(object, "setSelectedTextRange:") {
        return;
    }
    if let Some(range) = make_text_range(object, start, end) {
        runtime::send(object, "setSelectedTextRange:", &[range]);
    }
}

fn adjust_cursor_after_insert(object: Id, inserted_length: usize, new_cursor_position: i32) {
    let delta = if new_cursor_position > 1 {
        (new_cursor_position - 1) as isize
    } else {
        -(inserted_length as isize) + (new_cursor_position as isize)
    };
    shift_selection(object, delta);
}

fn shift_selection(object: Id, delta: isize) {
    if delta == 0 {
        return;
    }
    let Some((units, selection_start, _, _, _)) = read_text_state(object) else {
        return;
    };
    let target = (selection_start as isize + delta).clamp(0, units.len() as isize) as usize;
    set_selection_offsets(object, target, target);
}

fn read_text_state(object: Id) -> Option<(Vec<u16>, usize, usize, i32, i32)> {
    if !runtime::responds(object, "beginningOfDocument")
        || !runtime::responds(object, "endOfDocument")
        || !runtime::responds(object, "textRangeFromPosition:toPosition:")
        || !runtime::responds(object, "textInRange:")
        || !runtime::responds(object, "offsetFromPosition:toPosition:")
    {
        return None;
    }
    let begin = runtime::send(object, "beginningOfDocument", &[]);
    let end = runtime::send(object, "endOfDocument", &[]);
    if begin == 0 || end == 0 {
        return None;
    }
    let whole_range = runtime::send(object, "textRangeFromPosition:toPosition:", &[begin, end]);
    let text_object = if whole_range != 0 {
        runtime::send(object, "textInRange:", &[whole_range])
    } else {
        0
    };
    let units = if text_object != 0 {
        string::units(text_object)
    } else {
        Vec::new()
    };
    let total = units.len();
    let (selection_start, selection_end) =
        range_offsets(object, begin, total, "selectedTextRange").unwrap_or((total, total));
    let (marked_start, marked_end) = match range_offsets(object, begin, total, "markedTextRange") {
        Some((start, end)) if start < end => (start as i32, end as i32),
        _ => (-1, -1),
    };
    Some((units, selection_start, selection_end, marked_start, marked_end))
}

fn range_offsets(object: Id, begin: Id, total: usize, selector: &str) -> Option<(usize, usize)> {
    if !runtime::responds(object, selector) {
        return None;
    }
    let range = runtime::send(object, selector, &[]);
    if range == 0 {
        return None;
    }
    let start_position = runtime::send(range, "start", &[]);
    let end_position = runtime::send(range, "end", &[]);
    if start_position == 0 || end_position == 0 {
        return None;
    }
    let start = runtime::send(object, "offsetFromPosition:toPosition:", &[begin, start_position]) as isize;
    let end = runtime::send(object, "offsetFromPosition:toPosition:", &[begin, end_position]) as isize;
    let low = start.max(0).min(total as isize) as usize;
    let high = end.max(low as isize).min(total as isize) as usize;
    Some((low, high))
}

fn count_code_point_units(slice: &[u16], count: usize, backwards: bool) -> usize {
    let mut width = 0;
    if backwards {
        let mut cursor = slice.len();
        for _ in 0..count {
            if cursor == 0 {
                break;
            }
            let unit = slice[cursor - 1];
            cursor -= 1;
            width += 1;
            if (0xdc00..=0xdfff).contains(&unit) && cursor > 0 && (0xd800..=0xdbff).contains(&slice[cursor - 1]) {
                cursor -= 1;
                width += 1;
            }
        }
    } else {
        let mut cursor = 0;
        for _ in 0..count {
            if cursor >= slice.len() {
                break;
            }
            let unit = slice[cursor];
            cursor += 1;
            width += 1;
            if (0xd800..=0xdbff).contains(&unit) && cursor < slice.len() && (0xdc00..=0xdfff).contains(&slice[cursor]) {
                cursor += 1;
                width += 1;
            }
        }
    }
    width
}
