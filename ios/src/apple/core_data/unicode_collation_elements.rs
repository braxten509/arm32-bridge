//! Unified ICU collation elements iterator (`ucol_openElements` .. `ucol_closeElements`).
//!
//! Used by `super::unicode_collation` on Android (or any host lacking `ucol_openElements`) so
//! `UCollationElements*` works on our `RustCollator` without ever mixing host and Rust handles.
//! Uses `super::{unicode_calendar, unicode_collation}` and `crate::loader::symbols`.
//!
//! Main parts, in order: `RustCollationElements` state, `ucol_*Elements` C entry points, and
//! `register_rust_elements`.

use std::ffi::c_void;
use std::ptr;

use super::unicode_calendar::{read_utf16, status_failed};
use super::unicode_collation::{collation_elements_for, RustCollator};
use crate::loader::symbols::Registry;

const UCOL_NULLORDER: i32 = -1;

struct RustCollationElements {
    strength: i32,
    shifted: bool,
    elements: Vec<(i32, usize)>,
    cursor: usize,
}

unsafe extern "C" fn rust_ucol_open_elements(
    collator: *const c_void,
    text: *const u16,
    text_len: i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) || collator.is_null() {
        return ptr::null_mut();
    }
    let state = &*(collator as *const RustCollator);
    let content = read_utf16(text, text_len);
    let elements = collation_elements_for(&content, state.strength(), state.is_shifted());
    Box::into_raw(Box::new(RustCollationElements {
        strength: state.strength(),
        shifted: state.is_shifted(),
        elements,
        cursor: 0,
    })) as *mut c_void
}

unsafe extern "C" fn rust_ucol_close_elements(elements: *mut c_void) {
    if !elements.is_null() {
        drop(Box::from_raw(elements as *mut RustCollationElements));
    }
}

unsafe extern "C" fn rust_ucol_next(elements: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || elements.is_null() {
        return UCOL_NULLORDER;
    }
    let state = &mut *(elements as *mut RustCollationElements);
    if state.cursor >= state.elements.len() {
        return UCOL_NULLORDER;
    }
    let order = state.elements[state.cursor].0;
    state.cursor += 1;
    order
}

unsafe extern "C" fn rust_ucol_previous(elements: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || elements.is_null() {
        return UCOL_NULLORDER;
    }
    let state = &mut *(elements as *mut RustCollationElements);
    if state.cursor == 0 {
        return UCOL_NULLORDER;
    }
    state.cursor -= 1;
    state.elements[state.cursor].0
}

unsafe extern "C" fn rust_ucol_get_offset(elements: *const c_void) -> i32 {
    if elements.is_null() {
        return 0;
    }
    let state = &*(elements as *const RustCollationElements);
    if state.cursor == 0 {
        0
    } else {
        state
            .elements
            .get(state.cursor - 1)
            .map_or(0, |&(_, offset)| offset as i32)
    }
}

unsafe extern "C" fn rust_ucol_set_offset(elements: *mut c_void, offset: i32, status: *mut i32) {
    if status_failed(status) || elements.is_null() {
        return;
    }
    let state = &mut *(elements as *mut RustCollationElements);
    let wanted = offset.max(0) as usize;
    state.cursor = state
        .elements
        .iter()
        .position(|&(_, end)| end > wanted)
        .unwrap_or(state.elements.len());
}

unsafe extern "C" fn rust_ucol_set_text(elements: *mut c_void, text: *const u16, text_len: i32, status: *mut i32) {
    if status_failed(status) || elements.is_null() {
        return;
    }
    let state = &mut *(elements as *mut RustCollationElements);
    let content = read_utf16(text, text_len);
    state.elements = collation_elements_for(&content, state.strength, state.shifted);
    state.cursor = 0;
}

unsafe extern "C" fn rust_ucol_reset(elements: *mut c_void) {
    if !elements.is_null() {
        (*(elements as *mut RustCollationElements)).cursor = 0;
    }
}

extern "C" fn rust_ucol_primary_order(order: i32) -> i32 {
    ((order as u32) >> 16) as i32
}

extern "C" fn rust_ucol_secondary_order(order: i32) -> i32 {
    (((order as u32) >> 8) & 0xFF) as i32
}

extern "C" fn rust_ucol_tertiary_order(order: i32) -> i32 {
    ((order as u32) & 0xFF) as i32
}

extern "C" fn rust_ucol_get_max_expansion(_elements: *const c_void, _order: i32) -> i32 {
    1
}

/// Registers the unified Rust `ucol_*Elements` functions sharing `RustCollator`.
pub(super) fn register_rust_elements(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "ucol_openElements" => rust_ucol_open_elements,
        "ucol_closeElements" => rust_ucol_close_elements,
        "ucol_next" => rust_ucol_next,
        "ucol_previous" => rust_ucol_previous,
        "ucol_getOffset" => rust_ucol_get_offset,
        "ucol_setOffset" => rust_ucol_set_offset,
        "ucol_setText" => rust_ucol_set_text,
        "ucol_reset" => rust_ucol_reset,
        "ucol_primaryOrder" => rust_ucol_primary_order,
        "ucol_secondaryOrder" => rust_ucol_secondary_order,
        "ucol_tertiaryOrder" => rust_ucol_tertiary_order,
        "ucol_getMaxExpansion" => rust_ucol_get_max_expansion,
    );
}
