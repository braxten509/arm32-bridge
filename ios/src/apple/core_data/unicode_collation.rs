//! Unified ICU collation (`ucol_*`) and collation elements (`ucol_*Elements`) backend selector.
//!
//! Used by `super::unicode` and `super::unicode_search` so every `UCollator*`, `UCollationElements*`,
//! and `UStringSearch*` shares a single backend on both PC and Android without mixing handles.
//! Uses `super::{unicode, unicode_calendar, unicode_resources, unicode_search}`.
//!
//! On PC (full ICU 72), all `ucol_*`, `ucol_*Elements`, and `usearch_*` bind directly to the host.
//! On Android (where `libicu.so` omits `usearch_*`, `ucol_openElements`, `ucol_getRules`, and
//! `ucol_getVersion`), every handle belongs to `RustCollator`, delegating `ucol_strcoll` and
//! `ucol_getSortKey` to Android 13+'s private host collator when available.
//!
//! Main parts, in order: host binding table (PC path), `RustCollator`, `RustCollationElements`,
//! and `register`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::ptr;
use std::sync::OnceLock;

use super::unicode::{HostIcu, DEFAULT_LOCALE};
use super::unicode_calendar::{read_cstr, read_utf16, read_utf16_slice, status_failed};
use super::unicode_resources::make_enumeration;
use super::{unicode_collation_elements, unicode_search};
use crate::loader::symbols::Registry;

const UCOL_DEFAULT: i32 = -1;
const UCOL_SECONDARY: i32 = 1;
const UCOL_TERTIARY: i32 = 2;
const UCOL_ALTERNATE_HANDLING: i32 = 1;
const UCOL_STRENGTH: i32 = 5;
const UCOL_SHIFTED: i32 = 20;
const UCOL_REORDER_CODE_PUNCTUATION: i32 = 0x1001;

type HostColOpen = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
type HostColOpenRules = unsafe extern "C" fn(*const u16, i32, i32, i32, *mut c_void, *mut i32) -> *mut c_void;
type HostColClone = unsafe extern "C" fn(*const c_void, *mut i32) -> *mut c_void;
type HostColClose = unsafe extern "C" fn(*mut c_void);
type HostColStrcoll = unsafe extern "C" fn(*const c_void, *const u16, i32, *const u16, i32) -> i32;
type HostColStrcollUtf8 = unsafe extern "C" fn(*const c_void, *const c_char, i32, *const c_char, i32, *mut i32) -> i32;
type HostColSortKey = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u8, i32) -> i32;
type HostColSetAttr = unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32);
type HostColSetStrength = unsafe extern "C" fn(*mut c_void, i32);
type HostColSetMaxVar = unsafe extern "C" fn(*mut c_void, i32, *mut i32);

struct HostCollationCalls {
    open: HostColOpen,
    open_rules: Option<HostColOpenRules>,
    clone: Option<HostColClone>,
    close: HostColClose,
    strcoll: HostColStrcoll,
    strcoll_utf8: Option<HostColStrcollUtf8>,
    sort_key: Option<HostColSortKey>,
    set_attribute: Option<HostColSetAttr>,
    set_strength: Option<HostColSetStrength>,
    set_max_variable: Option<HostColSetMaxVar>,
}

static HOST_COL: OnceLock<HostCollationCalls> = OnceLock::new();

const HOST_FULL_DIRECT: &str = "\
    ucol_clone ucol_close ucol_closeElements ucol_countAvailable ucol_getAttribute ucol_getAvailable \
    ucol_getDisplayName ucol_getEquivalentReorderCodes ucol_getFunctionalEquivalent ucol_getKeywordValues \
    ucol_getKeywordValuesForLocale ucol_getKeywords ucol_getMaxExpansion ucol_getMaxVariable \
    ucol_getOffset ucol_getReorderCodes ucol_getRules ucol_getSortKey ucol_getStrength \
    ucol_getUCAVersion ucol_getVersion ucol_mergeSortkeys ucol_next ucol_openAvailableLocales \
    ucol_openElements ucol_openRules ucol_previous ucol_primaryOrder ucol_reset ucol_secondaryOrder \
    ucol_setAttribute ucol_setMaxVariable ucol_setOffset ucol_setReorderCodes ucol_setStrength \
    ucol_setText ucol_strcoll ucol_strcollUTF8 ucol_tertiaryOrder usearch_close usearch_first \
    usearch_following usearch_getAttribute usearch_getBreakIterator usearch_getCollator \
    usearch_getMatchedLength usearch_getMatchedStart usearch_getMatchedText usearch_getOffset \
    usearch_getPattern usearch_getText usearch_last usearch_next usearch_openFromCollator \
    usearch_preceding usearch_previous usearch_reset usearch_setAttribute usearch_setBreakIterator \
    usearch_setCollator usearch_setOffset usearch_setPattern usearch_setText";

fn host_has_full_collation(host: &HostIcu) -> bool {
    host.address("ucol_open").is_some()
        && host.address("ucol_openElements").is_some()
        && host.address("ucol_getRules").is_some()
        && host.address("ucol_getVersion").is_some()
        && host.address("usearch_openFromCollator").is_some()
}

// ----- Host wrappers (PC path) -----

unsafe extern "C" fn host_ucol_open(locale: *const c_char, status: *mut i32) -> *mut c_void {
    let locale = if locale.is_null() {
        DEFAULT_LOCALE.as_ptr()
    } else {
        locale
    };
    HOST_COL
        .get()
        .map_or(ptr::null_mut(), |calls| (calls.open)(locale, status))
}

unsafe extern "C" fn host_ucol_safe_clone(
    collator: *const c_void,
    _stack_buffer: *mut c_void,
    buffer_size: *mut i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    if !buffer_size.is_null() && *buffer_size == 0 {
        *buffer_size = 512;
        return ptr::null_mut();
    }
    HOST_COL
        .get()
        .and_then(|calls| calls.clone)
        .map_or(ptr::null_mut(), |clone| clone(collator, status))
}

unsafe extern "C" fn host_ucol_set_variable_top(
    collator: *mut c_void,
    _top: *const u16,
    _length: i32,
    status: *mut i32,
) -> u32 {
    if !status_failed(status) && !collator.is_null() {
        if let Some(set_max) = HOST_COL.get().and_then(|calls| calls.set_max_variable) {
            set_max(collator, UCOL_REORDER_CODE_PUNCTUATION, status);
        }
    }
    0
}

// ----- Unified Rust collator and collation elements (Android / fallback path) -----

pub(super) struct RustCollator {
    locale: String,
    rules: Vec<u16>,
    strength: i32,
    max_variable: i32,
    attributes: HashMap<i32, i32>,
    /// Private Android 13+ host collator (never returned to the guest).
    host_inner: *mut c_void,
}

impl Drop for RustCollator {
    fn drop(&mut self) {
        if !self.host_inner.is_null() {
            if let Some(calls) = HOST_COL.get() {
                unsafe { (calls.close)(self.host_inner) };
            }
        }
    }
}

impl RustCollator {
    pub(super) fn is_shifted(&self) -> bool {
        self.attributes.get(&UCOL_ALTERNATE_HANDLING).copied() == Some(UCOL_SHIFTED)
    }

    pub(super) fn strength(&self) -> i32 {
        self.strength
    }

    pub(super) fn compare_units(&self, left: &[u16], right: &[u16]) -> i32 {
        if !self.host_inner.is_null() {
            if let Some(calls) = HOST_COL.get() {
                return unsafe {
                    (calls.strcoll)(
                        self.host_inner,
                        left.as_ptr(),
                        left.len() as i32,
                        right.as_ptr(),
                        right.len() as i32,
                    )
                };
            }
        }
        let left_key = collation_elements_for(&String::from_utf16_lossy(left), self.strength, self.is_shifted());
        let right_key = collation_elements_for(&String::from_utf16_lossy(right), self.strength, self.is_shifted());
        match left_key.cmp(&right_key) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }
    }

    fn clone_state(&self) -> RustCollator {
        let host_inner = if !self.host_inner.is_null() {
            HOST_COL
                .get()
                .and_then(|calls| calls.clone)
                .map(|clone| {
                    let mut error = 0;
                    let cloned = unsafe { clone(self.host_inner, &mut error) };
                    if error > 0 {
                        ptr::null_mut()
                    } else {
                        cloned
                    }
                })
                .unwrap_or(ptr::null_mut())
        } else {
            ptr::null_mut()
        };
        RustCollator {
            locale: self.locale.clone(),
            rules: self.rules.clone(),
            strength: self.strength,
            max_variable: self.max_variable,
            attributes: self.attributes.clone(),
            host_inner,
        }
    }
}

fn char_weight(character: char, strength: i32, shifted: bool) -> Option<i32> {
    if shifted && (character.is_ascii_punctuation() || character.is_whitespace()) {
        return None;
    }
    let lowered = character.to_lowercase().next().unwrap_or(character);
    let primary = (lowered as u32).min(0xFFFF);
    let secondary = if strength >= UCOL_SECONDARY {
        u32::from(character != lowered) + 1
    } else {
        0
    };
    let tertiary = if strength >= UCOL_TERTIARY {
        if character.is_uppercase() {
            8
        } else {
            2
        }
    } else {
        0
    };
    Some(((primary << 16) | ((secondary & 0xFF) << 8) | (tertiary & 0xFF)) as i32)
}

pub(super) fn collation_elements_for(text: &str, strength: i32, shifted: bool) -> Vec<(i32, usize)> {
    let mut elements = Vec::new();
    let mut utf16_offset = 0usize;
    for character in text.chars() {
        let unit_len = character.len_utf16();
        if let Some(weight) = char_weight(character, strength, shifted) {
            elements.push((weight, utf16_offset + unit_len));
        }
        utf16_offset += unit_len;
    }
    elements
}

pub(super) unsafe extern "C" fn rust_ucol_open(locale: *const c_char, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let locale_cstr = CString::new(locale_id.as_str()).unwrap_or_else(|_| CString::new("en_US").unwrap());
    let host_inner = HOST_COL
        .get()
        .map(|calls| {
            let mut inner_status = 0;
            let handle = (calls.open)(locale_cstr.as_ptr(), &mut inner_status);
            if inner_status > 0 {
                ptr::null_mut()
            } else {
                handle
            }
        })
        .unwrap_or(ptr::null_mut());
    Box::into_raw(Box::new(RustCollator {
        locale: locale_id,
        rules: vec![0],
        strength: UCOL_TERTIARY,
        max_variable: UCOL_REORDER_CODE_PUNCTUATION,
        attributes: HashMap::new(),
        host_inner,
    })) as *mut c_void
}

unsafe extern "C" fn rust_ucol_open_rules(
    rules: *const u16,
    rules_len: i32,
    normalization: i32,
    strength: i32,
    parse_error: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let mut rule_units: Vec<u16> = read_utf16_slice(rules, rules_len).to_vec();
    rule_units.push(0);
    let host_inner = HOST_COL
        .get()
        .and_then(|calls| calls.open_rules)
        .map(|open_rules| {
            let mut inner_status = 0;
            let handle = open_rules(
                rules,
                rules_len,
                normalization,
                strength,
                parse_error,
                &mut inner_status,
            );
            if inner_status > 0 {
                ptr::null_mut()
            } else {
                handle
            }
        })
        .unwrap_or(ptr::null_mut());
    let effective_strength = if strength == UCOL_DEFAULT {
        UCOL_TERTIARY
    } else {
        strength
    };
    Box::into_raw(Box::new(RustCollator {
        locale: "en_US".to_string(),
        rules: rule_units,
        strength: effective_strength,
        max_variable: UCOL_REORDER_CODE_PUNCTUATION,
        attributes: HashMap::new(),
        host_inner,
    })) as *mut c_void
}

unsafe extern "C" fn rust_ucol_close(collator: *mut c_void) {
    if !collator.is_null() {
        drop(Box::from_raw(collator as *mut RustCollator));
    }
}

unsafe extern "C" fn rust_ucol_clone(collator: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) || collator.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new((*(collator as *const RustCollator)).clone_state())) as *mut c_void
}

unsafe extern "C" fn rust_ucol_safe_clone(
    collator: *const c_void,
    _stack_buffer: *mut c_void,
    buffer_size: *mut i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    if !buffer_size.is_null() && *buffer_size == 0 {
        *buffer_size = 512;
        return ptr::null_mut();
    }
    rust_ucol_clone(collator, status)
}

unsafe extern "C" fn rust_ucol_strcoll(
    collator: *const c_void,
    left: *const u16,
    left_len: i32,
    right: *const u16,
    right_len: i32,
) -> i32 {
    if collator.is_null() {
        return 0;
    }
    let left_units = read_utf16_slice(left, left_len);
    let right_units = read_utf16_slice(right, right_len);
    (*(collator as *const RustCollator)).compare_units(left_units, right_units)
}

unsafe extern "C" fn rust_ucol_strcoll_utf8(
    collator: *const c_void,
    left: *const c_char,
    left_len: i32,
    right: *const c_char,
    right_len: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || collator.is_null() {
        return 0;
    }
    let state = &*(collator as *const RustCollator);
    if !state.host_inner.is_null() {
        if let Some(call) = HOST_COL.get().and_then(|calls| calls.strcoll_utf8) {
            return call(state.host_inner, left, left_len, right, right_len, status);
        }
    }
    let read_utf8 = |source: *const c_char, len: i32| -> Vec<u16> {
        if source.is_null() {
            return Vec::new();
        }
        let bytes = if len < 0 {
            std::ffi::CStr::from_ptr(source).to_bytes()
        } else {
            std::slice::from_raw_parts(source as *const u8, len as usize)
        };
        String::from_utf8_lossy(bytes).encode_utf16().collect()
    };
    state.compare_units(&read_utf8(left, left_len), &read_utf8(right, right_len))
}

unsafe extern "C" fn rust_ucol_get_sort_key(
    collator: *const c_void,
    source: *const u16,
    source_len: i32,
    result: *mut u8,
    capacity: i32,
) -> i32 {
    if collator.is_null() {
        return 0;
    }
    let state = &*(collator as *const RustCollator);
    if !state.host_inner.is_null() {
        if let Some(call) = HOST_COL.get().and_then(|calls| calls.sort_key) {
            return call(state.host_inner, source, source_len, result, capacity);
        }
    }
    let text = read_utf16(source, source_len);
    let mut key = Vec::new();
    for (weight, _) in collation_elements_for(&text, state.strength, state.is_shifted()) {
        for byte in (weight as u32).to_be_bytes() {
            key.push(byte.max(1));
        }
    }
    key.push(0);
    let needed = key.len() as i32;
    if !result.is_null() && capacity > 0 {
        let copy_len = key.len().min(capacity as usize);
        ptr::copy_nonoverlapping(key.as_ptr(), result, copy_len);
    }
    needed
}

unsafe extern "C" fn rust_ucol_get_strength(collator: *const c_void) -> i32 {
    if collator.is_null() {
        UCOL_TERTIARY
    } else {
        (*(collator as *const RustCollator)).strength
    }
}

unsafe extern "C" fn rust_ucol_set_strength(collator: *mut c_void, strength: i32) {
    if collator.is_null() {
        return;
    }
    let state = &mut *(collator as *mut RustCollator);
    state.strength = strength;
    if !state.host_inner.is_null() {
        if let Some(call) = HOST_COL.get().and_then(|calls| calls.set_strength) {
            call(state.host_inner, strength);
        }
    }
}

unsafe extern "C" fn rust_ucol_get_attribute(collator: *const c_void, attribute: i32, status: *mut i32) -> i32 {
    if status_failed(status) || collator.is_null() {
        return UCOL_DEFAULT;
    }
    let state = &*(collator as *const RustCollator);
    if attribute == UCOL_STRENGTH {
        return state.strength;
    }
    state.attributes.get(&attribute).copied().unwrap_or(UCOL_DEFAULT)
}

unsafe extern "C" fn rust_ucol_set_attribute(collator: *mut c_void, attribute: i32, value: i32, status: *mut i32) {
    if status_failed(status) || collator.is_null() {
        return;
    }
    let state = &mut *(collator as *mut RustCollator);
    if attribute == UCOL_STRENGTH {
        state.strength = if value == UCOL_DEFAULT { UCOL_TERTIARY } else { value };
    } else {
        state.attributes.insert(attribute, value);
    }
    if !state.host_inner.is_null() {
        if let Some(call) = HOST_COL.get().and_then(|calls| calls.set_attribute) {
            call(state.host_inner, attribute, value, status);
        }
    }
}

unsafe extern "C" fn rust_ucol_get_max_variable(collator: *const c_void) -> i32 {
    if collator.is_null() {
        UCOL_REORDER_CODE_PUNCTUATION
    } else {
        (*(collator as *const RustCollator)).max_variable
    }
}

unsafe extern "C" fn rust_ucol_set_max_variable(collator: *mut c_void, group: i32, status: *mut i32) {
    if status_failed(status) || collator.is_null() {
        return;
    }
    let state = &mut *(collator as *mut RustCollator);
    state.max_variable = group;
    if !state.host_inner.is_null() {
        if let Some(call) = HOST_COL.get().and_then(|calls| calls.set_max_variable) {
            call(state.host_inner, group, status);
        }
    }
}

unsafe extern "C" fn rust_ucol_set_variable_top(
    collator: *mut c_void,
    _top: *const u16,
    _length: i32,
    status: *mut i32,
) -> u32 {
    rust_ucol_set_max_variable(collator, UCOL_REORDER_CODE_PUNCTUATION, status);
    0
}

unsafe extern "C" fn rust_ucol_get_rules(collator: *const c_void, length: *mut i32) -> *const u16 {
    if collator.is_null() {
        if !length.is_null() {
            *length = 0;
        }
        return ptr::null();
    }
    let state = &*(collator as *const RustCollator);
    if !length.is_null() {
        *length = state.rules.len().saturating_sub(1) as i32;
    }
    state.rules.as_ptr()
}

unsafe extern "C" fn rust_ucol_get_version(_collator: *const c_void, info: *mut u8) {
    if !info.is_null() {
        let bytes = [153u8, 120, 0, 0];
        ptr::copy_nonoverlapping(bytes.as_ptr(), info, bytes.len());
    }
}

unsafe extern "C" fn rust_ucol_open_available_locales(status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    make_enumeration(vec!["en_US".to_string(), "en_GB".to_string()])
}

/// Registers all `ucol_*`, `ucol_*Elements`, and `usearch_*` symbols from a single consistent backend.
pub(super) fn register(registry: &mut Registry, host: Option<&HostIcu>) {
    if let Some(icu) = host {
        if let (Some(open), Some(close), Some(strcoll)) = (
            icu.address("ucol_open"),
            icu.address("ucol_close"),
            icu.address("ucol_strcoll"),
        ) {
            let _ = HOST_COL.set(unsafe {
                HostCollationCalls {
                    open: std::mem::transmute::<usize, HostColOpen>(open),
                    open_rules: icu
                        .address("ucol_openRules")
                        .map(|addr| std::mem::transmute::<usize, HostColOpenRules>(addr)),
                    clone: icu
                        .address("ucol_clone")
                        .map(|addr| std::mem::transmute::<usize, HostColClone>(addr)),
                    close: std::mem::transmute::<usize, HostColClose>(close),
                    strcoll: std::mem::transmute::<usize, HostColStrcoll>(strcoll),
                    strcoll_utf8: icu
                        .address("ucol_strcollUTF8")
                        .map(|addr| std::mem::transmute::<usize, HostColStrcollUtf8>(addr)),
                    sort_key: icu
                        .address("ucol_getSortKey")
                        .map(|addr| std::mem::transmute::<usize, HostColSortKey>(addr)),
                    set_attribute: icu
                        .address("ucol_setAttribute")
                        .map(|addr| std::mem::transmute::<usize, HostColSetAttr>(addr)),
                    set_strength: icu
                        .address("ucol_setStrength")
                        .map(|addr| std::mem::transmute::<usize, HostColSetStrength>(addr)),
                    set_max_variable: icu
                        .address("ucol_setMaxVariable")
                        .map(|addr| std::mem::transmute::<usize, HostColSetMaxVar>(addr)),
                }
            });
        }
        if host_has_full_collation(icu) {
            for name in HOST_FULL_DIRECT.split_whitespace() {
                if let Some(address) = icu.address(name) {
                    registry.function(name, address);
                }
            }
            registry.function("ucol_open", host_ucol_open as usize);
            registry.function(
                "ucol_safeClone",
                icu.address("ucol_safeClone").unwrap_or(host_ucol_safe_clone as usize),
            );
            registry.function(
                "ucol_setVariableTop",
                icu.address("ucol_setVariableTop")
                    .unwrap_or(host_ucol_set_variable_top as usize),
            );
            unicode_search::register_host_search_wrappers(registry, icu);
            return;
        }
    }

    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "ucol_open" => rust_ucol_open, "ucol_openRules" => rust_ucol_open_rules,
        "ucol_close" => rust_ucol_close, "ucol_clone" => rust_ucol_clone,
        "ucol_safeClone" => rust_ucol_safe_clone, "ucol_strcoll" => rust_ucol_strcoll,
        "ucol_strcollUTF8" => rust_ucol_strcoll_utf8, "ucol_getSortKey" => rust_ucol_get_sort_key,
        "ucol_getStrength" => rust_ucol_get_strength, "ucol_setStrength" => rust_ucol_set_strength,
        "ucol_getAttribute" => rust_ucol_get_attribute, "ucol_setAttribute" => rust_ucol_set_attribute,
        "ucol_getMaxVariable" => rust_ucol_get_max_variable, "ucol_setMaxVariable" => rust_ucol_set_max_variable,
        "ucol_setVariableTop" => rust_ucol_set_variable_top, "ucol_getRules" => rust_ucol_get_rules,
        "ucol_getVersion" => rust_ucol_get_version,
        "ucol_openAvailableLocales" => rust_ucol_open_available_locales,
    );
    unicode_collation_elements::register_rust_elements(registry);
    unicode_search::register_rust_search(registry, host);
}
