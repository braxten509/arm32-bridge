//! Unified ICU string search (`usearch_*`) companion for `unicode_collation`.
//!
//! Used by `super::unicode_collation` on Android (or any host lacking `usearch_openFromCollator`)
//! so `usearch_*` operates directly on our `RustCollator` and the caller's host `UBreakIterator`
//! without ever mixing host and Rust handles. Uses `super::{unicode, unicode_calendar, unicode_collation}`.
//!
//! Main parts, in order: host break-iterator bridge, `RustStringSearch`, `usearch_*` C entry
//! points, and `register_rust_search`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::OnceLock;

use super::unicode::{HostIcu, DEFAULT_LOCALE};
use super::unicode_calendar::{read_utf16_slice, set_status, status_failed, write_utf16, ICU_ILLEGAL_ARGUMENT_ERROR};
use super::unicode_collation::{rust_ucol_open, RustCollator};
use crate::loader::symbols::Registry;

const USEARCH_DONE: i32 = -1;

type HostBreakSetText = unsafe extern "C" fn(*mut c_void, *const u16, i32, *mut i32);
type HostBreakIsBoundary = unsafe extern "C" fn(*mut c_void, i32) -> i8;
type HostSearchOpen =
    unsafe extern "C" fn(*const u16, i32, *const u16, i32, *const c_char, *mut c_void, *mut i32) -> *mut c_void;
type HostSearchBool = unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut i32, *mut i32) -> i8;

struct HostBreakCalls {
    set_text: HostBreakSetText,
    is_boundary: HostBreakIsBoundary,
}

static HOST_BREAK: OnceLock<HostBreakCalls> = OnceLock::new();
static HOST_SEARCH_OPEN: OnceLock<HostSearchOpen> = OnceLock::new();
static HOST_SEARCH_FWD: OnceLock<HostSearchBool> = OnceLock::new();
static HOST_SEARCH_BWD: OnceLock<HostSearchBool> = OnceLock::new();

unsafe extern "C" fn host_usearch_open(
    pattern: *const u16,
    pattern_len: i32,
    text: *const u16,
    text_len: i32,
    locale: *const c_char,
    breaker: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    let locale = if locale.is_null() {
        DEFAULT_LOCALE.as_ptr()
    } else {
        locale
    };
    HOST_SEARCH_OPEN.get().map_or(ptr::null_mut(), |open| {
        open(pattern, pattern_len, text, text_len, locale, breaker, status)
    })
}

unsafe extern "C" fn host_usearch_search(
    search: *mut c_void,
    start: i32,
    match_start: *mut i32,
    match_limit: *mut i32,
    status: *mut i32,
) -> i32 {
    HOST_SEARCH_FWD.get().map_or(0, |call| {
        i32::from(call(search, start, match_start, match_limit, status) != 0)
    })
}

unsafe extern "C" fn host_usearch_search_backwards(
    search: *mut c_void,
    start: i32,
    match_start: *mut i32,
    match_limit: *mut i32,
    status: *mut i32,
) -> i32 {
    HOST_SEARCH_BWD.get().map_or(0, |call| {
        i32::from(call(search, start, match_start, match_limit, status) != 0)
    })
}

/// Registers host `usearch_*` wrappers that apply the default locale or widen `UBool` returns.
pub(super) fn register_host_search_wrappers(registry: &mut Registry, icu: &HostIcu) {
    if let Some(open) = icu.address("usearch_open") {
        let _ = HOST_SEARCH_OPEN.set(unsafe { std::mem::transmute::<usize, HostSearchOpen>(open) });
        registry.function("usearch_open", host_usearch_open as usize);
    }
    if let Some(search) = icu.address("usearch_search") {
        let _ = HOST_SEARCH_FWD.set(unsafe { std::mem::transmute::<usize, HostSearchBool>(search) });
        registry.function("usearch_search", host_usearch_search as usize);
    }
    if let Some(search_bwd) = icu.address("usearch_searchBackwards") {
        let _ = HOST_SEARCH_BWD.set(unsafe { std::mem::transmute::<usize, HostSearchBool>(search_bwd) });
        registry.function("usearch_searchBackwards", host_usearch_search_backwards as usize);
    }
}

struct RustStringSearch {
    collator: *mut RustCollator,
    owns_collator: bool,
    break_iterator: *mut c_void,
    pattern: Vec<u16>,
    text: Vec<u16>,
    offset: usize,
    matched_start: i32,
    matched_length: i32,
    attributes: HashMap<i32, i32>,
}

impl Drop for RustStringSearch {
    fn drop(&mut self) {
        if self.owns_collator && !self.collator.is_null() {
            unsafe { drop(Box::from_raw(self.collator)) };
        }
    }
}

impl RustStringSearch {
    fn sync_break_iterator(&self) {
        if !self.break_iterator.is_null() {
            if let Some(calls) = HOST_BREAK.get() {
                let mut status = 0;
                unsafe {
                    (calls.set_text)(
                        self.break_iterator,
                        self.text.as_ptr(),
                        self.text.len() as i32,
                        &mut status,
                    )
                };
            }
        }
    }

    fn is_boundary(&self, index: usize) -> bool {
        if self.break_iterator.is_null() {
            return true;
        }
        HOST_BREAK
            .get()
            .is_none_or(|calls| unsafe { (calls.is_boundary)(self.break_iterator, index as i32) != 0 })
    }

    fn find_forward(&mut self, from: usize) -> i32 {
        if self.pattern.is_empty() || self.collator.is_null() {
            self.matched_start = USEARCH_DONE;
            self.matched_length = 0;
            return USEARCH_DONE;
        }
        self.sync_break_iterator();
        let collator = unsafe { &*self.collator };
        let text_len = self.text.len();
        let pattern_len = self.pattern.len();
        for start in from..=text_len {
            if !self.is_boundary(start) {
                continue;
            }
            let preferred = start + pattern_len;
            if preferred <= text_len
                && self.is_boundary(preferred)
                && collator.compare_units(&self.text[start..preferred], &self.pattern) == 0
            {
                self.matched_start = start as i32;
                self.matched_length = pattern_len as i32;
                self.offset = preferred;
                return start as i32;
            }
            let min_end = (start + 1).min(text_len);
            let max_end = (start + pattern_len + 4).min(text_len);
            for end in min_end..=max_end {
                if end == preferred || !self.is_boundary(end) {
                    continue;
                }
                if collator.compare_units(&self.text[start..end], &self.pattern) == 0 {
                    self.matched_start = start as i32;
                    self.matched_length = (end - start) as i32;
                    self.offset = end;
                    return start as i32;
                }
            }
        }
        self.matched_start = USEARCH_DONE;
        self.matched_length = 0;
        self.offset = text_len;
        USEARCH_DONE
    }

    fn find_backward(&mut self, limit: usize) -> i32 {
        if self.pattern.is_empty() || self.collator.is_null() {
            self.matched_start = USEARCH_DONE;
            self.matched_length = 0;
            return USEARCH_DONE;
        }
        self.sync_break_iterator();
        let collator = unsafe { &*self.collator };
        let ceiling = limit.min(self.text.len());
        let pattern_len = self.pattern.len();
        for start in (0..=ceiling).rev() {
            if !self.is_boundary(start) {
                continue;
            }
            let preferred = start + pattern_len;
            if preferred <= ceiling
                && self.is_boundary(preferred)
                && collator.compare_units(&self.text[start..preferred], &self.pattern) == 0
            {
                self.matched_start = start as i32;
                self.matched_length = pattern_len as i32;
                self.offset = start;
                return start as i32;
            }
            let max_end = (start + pattern_len + 4).min(ceiling);
            for end in (start + 1..=max_end).rev() {
                if end == preferred || !self.is_boundary(end) {
                    continue;
                }
                if collator.compare_units(&self.text[start..end], &self.pattern) == 0 {
                    self.matched_start = start as i32;
                    self.matched_length = (end - start) as i32;
                    self.offset = start;
                    return start as i32;
                }
            }
        }
        self.matched_start = USEARCH_DONE;
        self.matched_length = 0;
        self.offset = 0;
        USEARCH_DONE
    }
}

unsafe extern "C" fn rust_usearch_open_from_collator(
    pattern: *const u16,
    pattern_len: i32,
    text: *const u16,
    text_len: i32,
    collator: *const c_void,
    break_iterator: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    if collator.is_null() {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(RustStringSearch {
        collator: collator as *mut RustCollator,
        owns_collator: false,
        break_iterator,
        pattern: read_utf16_slice(pattern, pattern_len).to_vec(),
        text: read_utf16_slice(text, text_len).to_vec(),
        offset: 0,
        matched_start: USEARCH_DONE,
        matched_length: 0,
        attributes: HashMap::new(),
    })) as *mut c_void
}

unsafe extern "C" fn rust_usearch_open(
    pattern: *const u16,
    pattern_len: i32,
    text: *const u16,
    text_len: i32,
    locale: *const c_char,
    break_iterator: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let collator = rust_ucol_open(locale, status) as *mut RustCollator;
    if collator.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(RustStringSearch {
        collator,
        owns_collator: true,
        break_iterator,
        pattern: read_utf16_slice(pattern, pattern_len).to_vec(),
        text: read_utf16_slice(text, text_len).to_vec(),
        offset: 0,
        matched_start: USEARCH_DONE,
        matched_length: 0,
        attributes: HashMap::new(),
    })) as *mut c_void
}

unsafe extern "C" fn rust_usearch_close(search: *mut c_void) {
    if !search.is_null() {
        drop(Box::from_raw(search as *mut RustStringSearch));
    }
}

unsafe extern "C" fn rust_usearch_set_text(search: *mut c_void, text: *const u16, text_len: i32, status: *mut i32) {
    if status_failed(status) || search.is_null() {
        return;
    }
    let state = &mut *(search as *mut RustStringSearch);
    state.text = read_utf16_slice(text, text_len).to_vec();
    state.offset = 0;
    state.matched_start = USEARCH_DONE;
    state.matched_length = 0;
}

unsafe extern "C" fn rust_usearch_get_text(search: *const c_void, length: *mut i32) -> *const u16 {
    if search.is_null() {
        if !length.is_null() {
            *length = 0;
        }
        return ptr::null();
    }
    let state = &*(search as *const RustStringSearch);
    if !length.is_null() {
        *length = state.text.len() as i32;
    }
    state.text.as_ptr()
}

unsafe extern "C" fn rust_usearch_set_pattern(
    search: *mut c_void,
    pattern: *const u16,
    pattern_len: i32,
    status: *mut i32,
) {
    if status_failed(status) || search.is_null() {
        return;
    }
    let state = &mut *(search as *mut RustStringSearch);
    state.pattern = read_utf16_slice(pattern, pattern_len).to_vec();
    state.matched_start = USEARCH_DONE;
    state.matched_length = 0;
}

unsafe extern "C" fn rust_usearch_get_pattern(search: *const c_void, length: *mut i32) -> *const u16 {
    if search.is_null() {
        if !length.is_null() {
            *length = 0;
        }
        return ptr::null();
    }
    let state = &*(search as *const RustStringSearch);
    if !length.is_null() {
        *length = state.pattern.len() as i32;
    }
    state.pattern.as_ptr()
}

unsafe extern "C" fn rust_usearch_get_collator(search: *const c_void) -> *mut c_void {
    if search.is_null() {
        ptr::null_mut()
    } else {
        (*(search as *const RustStringSearch)).collator as *mut c_void
    }
}

unsafe extern "C" fn rust_usearch_set_collator(search: *mut c_void, collator: *const c_void, status: *mut i32) {
    if status_failed(status) || search.is_null() || collator.is_null() {
        return;
    }
    let state = &mut *(search as *mut RustStringSearch);
    if state.owns_collator && !state.collator.is_null() {
        drop(Box::from_raw(state.collator));
        state.owns_collator = false;
    }
    state.collator = collator as *mut RustCollator;
}

unsafe extern "C" fn rust_usearch_get_break_iterator(search: *const c_void) -> *const c_void {
    if search.is_null() {
        ptr::null()
    } else {
        (*(search as *const RustStringSearch)).break_iterator
    }
}

unsafe extern "C" fn rust_usearch_set_break_iterator(
    search: *mut c_void,
    break_iterator: *mut c_void,
    status: *mut i32,
) {
    if !status_failed(status) && !search.is_null() {
        (*(search as *mut RustStringSearch)).break_iterator = break_iterator;
    }
}

unsafe extern "C" fn rust_usearch_set_attribute(search: *mut c_void, attribute: i32, value: i32, status: *mut i32) {
    if !status_failed(status) && !search.is_null() {
        (*(search as *mut RustStringSearch)).attributes.insert(attribute, value);
    }
}

unsafe extern "C" fn rust_usearch_get_attribute(search: *const c_void, attribute: i32) -> i32 {
    if search.is_null() {
        -1
    } else {
        (*(search as *const RustStringSearch))
            .attributes
            .get(&attribute)
            .copied()
            .unwrap_or(-1)
    }
}

unsafe extern "C" fn rust_usearch_set_offset(search: *mut c_void, position: i32, status: *mut i32) {
    if status_failed(status) || search.is_null() {
        return;
    }
    let state = &mut *(search as *mut RustStringSearch);
    state.offset = (position.max(0) as usize).min(state.text.len());
}

unsafe extern "C" fn rust_usearch_get_offset(search: *const c_void) -> i32 {
    if search.is_null() {
        0
    } else {
        (*(search as *const RustStringSearch)).offset as i32
    }
}

unsafe extern "C" fn rust_usearch_first(search: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    (*(search as *mut RustStringSearch)).find_forward(0)
}

unsafe extern "C" fn rust_usearch_last(search: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    let state = &mut *(search as *mut RustStringSearch);
    let end = state.text.len();
    state.find_backward(end)
}

unsafe extern "C" fn rust_usearch_next(search: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    let state = &mut *(search as *mut RustStringSearch);
    let start = state.offset;
    state.find_forward(start)
}

unsafe extern "C" fn rust_usearch_previous(search: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    let state = &mut *(search as *mut RustStringSearch);
    let limit = state.offset;
    state.find_backward(limit)
}

unsafe extern "C" fn rust_usearch_following(search: *mut c_void, position: i32, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    (*(search as *mut RustStringSearch)).find_forward(position.max(0) as usize)
}

unsafe extern "C" fn rust_usearch_preceding(search: *mut c_void, position: i32, status: *mut i32) -> i32 {
    if status_failed(status) || search.is_null() {
        return USEARCH_DONE;
    }
    (*(search as *mut RustStringSearch)).find_backward(position.max(0) as usize)
}

unsafe extern "C" fn rust_usearch_search(
    search: *mut c_void,
    start: i32,
    match_start: *mut i32,
    match_limit: *mut i32,
    status: *mut i32,
) -> i32 {
    let found = rust_usearch_following(search, start, status);
    if found == USEARCH_DONE {
        return 0;
    }
    let state = &*(search as *const RustStringSearch);
    if !match_start.is_null() {
        *match_start = state.matched_start;
    }
    if !match_limit.is_null() {
        *match_limit = state.matched_start + state.matched_length;
    }
    1
}

unsafe extern "C" fn rust_usearch_search_backwards(
    search: *mut c_void,
    start: i32,
    match_start: *mut i32,
    match_limit: *mut i32,
    status: *mut i32,
) -> i32 {
    let found = rust_usearch_preceding(search, start, status);
    if found == USEARCH_DONE {
        return 0;
    }
    let state = &*(search as *const RustStringSearch);
    if !match_start.is_null() {
        *match_start = state.matched_start;
    }
    if !match_limit.is_null() {
        *match_limit = state.matched_start + state.matched_length;
    }
    1
}

unsafe extern "C" fn rust_usearch_get_matched_start(search: *const c_void) -> i32 {
    if search.is_null() {
        USEARCH_DONE
    } else {
        (*(search as *const RustStringSearch)).matched_start
    }
}

unsafe extern "C" fn rust_usearch_get_matched_length(search: *const c_void) -> i32 {
    if search.is_null() {
        0
    } else {
        (*(search as *const RustStringSearch)).matched_length
    }
}

unsafe extern "C" fn rust_usearch_get_matched_text(
    search: *const c_void,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || search.is_null() {
        return 0;
    }
    let state = &*(search as *const RustStringSearch);
    if state.matched_start < 0 || state.matched_length <= 0 {
        return write_utf16("", result, capacity, status);
    }
    let start = state.matched_start as usize;
    let end = (start + state.matched_length as usize).min(state.text.len());
    let text = String::from_utf16_lossy(&state.text[start..end]);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn rust_usearch_reset(search: *mut c_void) {
    if !search.is_null() {
        let state = &mut *(search as *mut RustStringSearch);
        state.offset = 0;
        state.matched_start = USEARCH_DONE;
        state.matched_length = 0;
    }
}

/// Registers the unified Rust `usearch_*` functions sharing `RustCollator` and host `UBreakIterator`.
pub(super) fn register_rust_search(registry: &mut Registry, host: Option<&HostIcu>) {
    if let Some(icu) = host {
        if let (Some(set_text), Some(is_boundary)) = (icu.address("ubrk_setText"), icu.address("ubrk_isBoundary")) {
            let _ = HOST_BREAK.set(unsafe {
                HostBreakCalls {
                    set_text: std::mem::transmute::<usize, HostBreakSetText>(set_text),
                    is_boundary: std::mem::transmute::<usize, HostBreakIsBoundary>(is_boundary),
                }
            });
        }
    }
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "usearch_open" => rust_usearch_open,
        "usearch_openFromCollator" => rust_usearch_open_from_collator,
        "usearch_close" => rust_usearch_close,
        "usearch_setText" => rust_usearch_set_text,
        "usearch_getText" => rust_usearch_get_text,
        "usearch_setPattern" => rust_usearch_set_pattern,
        "usearch_getPattern" => rust_usearch_get_pattern,
        "usearch_getCollator" => rust_usearch_get_collator,
        "usearch_setCollator" => rust_usearch_set_collator,
        "usearch_getBreakIterator" => rust_usearch_get_break_iterator,
        "usearch_setBreakIterator" => rust_usearch_set_break_iterator,
        "usearch_setAttribute" => rust_usearch_set_attribute,
        "usearch_getAttribute" => rust_usearch_get_attribute,
        "usearch_setOffset" => rust_usearch_set_offset,
        "usearch_getOffset" => rust_usearch_get_offset,
        "usearch_first" => rust_usearch_first,
        "usearch_last" => rust_usearch_last,
        "usearch_next" => rust_usearch_next,
        "usearch_previous" => rust_usearch_previous,
        "usearch_following" => rust_usearch_following,
        "usearch_preceding" => rust_usearch_preceding,
        "usearch_search" => rust_usearch_search,
        "usearch_searchBackwards" => rust_usearch_search_backwards,
        "usearch_getMatchedStart" => rust_usearch_get_matched_start,
        "usearch_getMatchedLength" => rust_usearch_get_matched_length,
        "usearch_getMatchedText" => rust_usearch_get_matched_text,
        "usearch_reset" => rust_usearch_reset,
    );
}
