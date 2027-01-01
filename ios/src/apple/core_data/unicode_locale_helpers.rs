//! Stateless ICU string/locale helpers and host-backed `ubrk_openRules` / `ubrk_safeClone`.
//!
//! Used by `super::unicode` so .NET 6–10 (`FOR_ALL_ICU_FUNCTIONS`) and Hermes find every required
//! string, locale, measurement, and break-iterator entry point on both PC and Android without ever
//! mixing host and Rust `UBreakIterator` handles. Uses `super::{language_data, unicode, unicode_calendar}`.
//!
//! Main parts, in order: host function slots, ASCII/UTF-16 string helpers (`u_charsToUChars` and
//! companions), locale/CLDR helpers (`uloc_getLCID`, `uloc_getParent`, `ulocdata_*`), host-backed
//! `ubrk_openRules`/`ubrk_safeClone`, and `register`.

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::OnceLock;

use super::language_data;
use super::unicode::{HostIcu, DEFAULT_LOCALE};
use super::unicode_calendar::{
    read_cstr, set_status, status_failed, ICU_BUFFER_OVERFLOW_ERROR, ICU_ILLEGAL_ARGUMENT_ERROR,
    ICU_STRING_NOT_TERMINATED_WARNING,
};
use crate::loader::symbols::Registry;

type HostBreakOpen = unsafe extern "C" fn(i32, *const c_char, *const u16, i32, *mut i32) -> *mut c_void;
type HostBreakClone = unsafe extern "C" fn(*const c_void, *mut i32) -> *mut c_void;

static HOST_BREAK_OPEN: OnceLock<HostBreakOpen> = OnceLock::new();
static HOST_BREAK_CLONE: OnceLock<HostBreakClone> = OnceLock::new();

// ----- Stateless invariant ASCII <-> UTF-16 helpers -----

unsafe extern "C" fn chars_to_utf16(source: *const c_char, destination: *mut u16, length: i32) {
    if source.is_null() || destination.is_null() || length <= 0 {
        return;
    }
    for index in 0..length as usize {
        *destination.add(index) = u16::from(*source.add(index) as u8);
    }
}

unsafe extern "C" fn utf16_to_chars(source: *const u16, destination: *mut c_char, length: i32) {
    if source.is_null() || destination.is_null() || length <= 0 {
        return;
    }
    for index in 0..length as usize {
        *destination.add(index) = (*source.add(index) & 0xFF) as u8 as c_char;
    }
}

unsafe extern "C" fn ascii_to_utf16_copy(destination: *mut u16, source: *const c_char) -> *mut u16 {
    if destination.is_null() || source.is_null() {
        return destination;
    }
    let mut index = 0usize;
    loop {
        let byte = *source.add(index) as u8;
        *destination.add(index) = u16::from(byte);
        if byte == 0 {
            break;
        }
        index += 1;
    }
    destination
}

unsafe extern "C" fn ascii_to_utf16_bounded(destination: *mut u16, source: *const c_char, limit: i32) -> *mut u16 {
    if destination.is_null() || source.is_null() || limit <= 0 {
        return destination;
    }
    let mut index = 0usize;
    let max = limit as usize;
    while index < max {
        let byte = *source.add(index) as u8;
        *destination.add(index) = u16::from(byte);
        index += 1;
        if byte == 0 {
            break;
        }
    }
    while index < max {
        *destination.add(index) = 0;
        index += 1;
    }
    destination
}

unsafe extern "C" fn utf16_to_ascii_copy(destination: *mut c_char, source: *const u16) -> *mut c_char {
    if destination.is_null() || source.is_null() {
        return destination;
    }
    let mut index = 0usize;
    loop {
        let unit = *source.add(index);
        *destination.add(index) = (unit & 0xFF) as u8 as c_char;
        if unit == 0 {
            break;
        }
        index += 1;
    }
    destination
}

unsafe extern "C" fn utf16_to_ascii_bounded(destination: *mut c_char, source: *const u16, limit: i32) -> *mut c_char {
    if destination.is_null() || source.is_null() || limit <= 0 {
        return destination;
    }
    let mut index = 0usize;
    let max = limit as usize;
    while index < max {
        let unit = *source.add(index);
        *destination.add(index) = (unit & 0xFF) as u8 as c_char;
        index += 1;
        if unit == 0 {
            break;
        }
    }
    while index < max {
        *destination.add(index) = 0;
        index += 1;
    }
    destination
}

// ----- Locale LCID, parent, and CLDR measurement/paper helpers -----

const LOCALE_LCIDS: &[(&str, u32)] = &[
    ("ar_sa", 0x0401),
    ("ar_eg", 0x0C01),
    ("ar", 0x0001),
    ("bg_bg", 0x0402),
    ("ca_es", 0x0403),
    ("cs_cz", 0x0405),
    ("da_dk", 0x0406),
    ("de_de", 0x0407),
    ("de_ch", 0x0807),
    ("de_at", 0x0C07),
    ("de", 0x0007),
    ("el_gr", 0x0408),
    ("en_us", 0x0409),
    ("en_gb", 0x0809),
    ("en_au", 0x0C09),
    ("en_ca", 0x1009),
    ("en_nz", 0x1409),
    ("en_ie", 0x1809),
    ("en_za", 0x1C09),
    ("en_in", 0x4009),
    ("en", 0x0009),
    ("es_es", 0x0C0A),
    ("es_mx", 0x080A),
    ("es_us", 0x540A),
    ("es", 0x000A),
    ("fi_fi", 0x040B),
    ("fr_fr", 0x040C),
    ("fr_be", 0x080C),
    ("fr_ca", 0x0C0C),
    ("fr_ch", 0x100C),
    ("fr", 0x000C),
    ("he_il", 0x040D),
    ("hu_hu", 0x040E),
    ("is_is", 0x040F),
    ("it_it", 0x0410),
    ("it_ch", 0x0810),
    ("it", 0x0010),
    ("ja_jp", 0x0411),
    ("ja", 0x0011),
    ("ko_kr", 0x0412),
    ("ko", 0x0012),
    ("nl_nl", 0x0413),
    ("nl_be", 0x0813),
    ("nb_no", 0x0414),
    ("nn_no", 0x0814),
    ("pl_pl", 0x0415),
    ("pt_br", 0x0416),
    ("pt_pt", 0x0816),
    ("pt", 0x0016),
    ("ro_ro", 0x0418),
    ("ru_ru", 0x0419),
    ("ru", 0x0019),
    ("hr_hr", 0x041A),
    ("sr_latn_rs", 0x241A),
    ("sr_cyrl_rs", 0x281A),
    ("sk_sk", 0x041B),
    ("sv_se", 0x041D),
    ("th_th", 0x041E),
    ("tr_tr", 0x041F),
    ("id_id", 0x0421),
    ("uk_ua", 0x0422),
    ("vi_vn", 0x042A),
    ("hi_in", 0x0439),
    ("ms_my", 0x043E),
    ("zh_tw", 0x0404),
    ("zh_hant_tw", 0x0404),
    ("zh_cn", 0x0804),
    ("zh_hans_cn", 0x0804),
    ("zh_hk", 0x0C04),
    ("zh_hant_hk", 0x0C04),
    ("zh_sg", 0x1004),
    ("zh_hans", 0x0004),
    ("zh_hant", 0x7C04),
    ("zh", 0x0004),
];

unsafe extern "C" fn uloc_get_lcid(locale_id: *const c_char) -> u32 {
    let raw = read_cstr(locale_id, "");
    let base = raw.split('@').next().unwrap_or("");
    let normalized = base.replace('-', "_").to_ascii_lowercase();
    if normalized.is_empty() || normalized == "root" {
        return 0;
    }
    if let Some(&(_, lcid)) = LOCALE_LCIDS.iter().find(|&&(key, _)| key == normalized) {
        return lcid;
    }
    let parts = language_data::split_locale(base);
    if let Some(region) = parts.region.as_deref() {
        let lang_region = format!(
            "{}_{}",
            parts.language.to_ascii_lowercase(),
            region.to_ascii_lowercase()
        );
        if let Some(&(_, lcid)) = LOCALE_LCIDS.iter().find(|&&(key, _)| key == lang_region) {
            return lcid;
        }
    }
    let lang = parts.language.to_ascii_lowercase();
    LOCALE_LCIDS
        .iter()
        .find(|&&(key, _)| key == lang)
        .map_or(0, |&(_, lcid)| lcid)
}

unsafe fn write_cstr_icu(text: &str, destination: *mut c_char, capacity: i32, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    if capacity < 0 || (capacity > 0 && destination.is_null()) {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return 0;
    }
    let bytes = text.as_bytes();
    let needed = bytes.len() as i32;
    if needed > capacity {
        if !destination.is_null() && capacity > 0 {
            ptr::copy_nonoverlapping(bytes.as_ptr(), destination as *mut u8, capacity as usize);
        }
        set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
        return needed;
    }
    if !destination.is_null() && needed > 0 {
        ptr::copy_nonoverlapping(bytes.as_ptr(), destination as *mut u8, bytes.len());
    }
    if needed < capacity && !destination.is_null() {
        *destination.add(bytes.len()) = 0;
    } else if needed == capacity {
        set_status(status, ICU_STRING_NOT_TERMINATED_WARNING);
    }
    needed
}

unsafe extern "C" fn uloc_get_parent(
    locale_id: *const c_char,
    parent: *mut c_char,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let raw = read_cstr(locale_id, "");
    let base = raw.split('@').next().unwrap_or("");
    let normalized = base.replace('-', "_");
    let parent_name = match normalized.rsplit_once('_') {
        Some((prefix, _)) => prefix,
        None => "",
    };
    write_cstr_icu(parent_name, parent, capacity, status)
}

unsafe extern "C" fn ulocdata_get_measurement_system(locale_id: *const c_char, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let raw = read_cstr(locale_id, "en_US");
    let parts = language_data::split_locale(&raw);
    match parts.region.as_deref() {
        Some("US" | "LR" | "MM") => 1, // UMS_US
        Some("GB") => 2,               // UMS_UK
        _ => 0,                        // UMS_SI
    }
}

unsafe extern "C" fn ulocdata_get_paper_size(
    locale_id: *const c_char,
    height: *mut i32,
    width: *mut i32,
    status: *mut i32,
) {
    if status_failed(status) {
        return;
    }
    let raw = read_cstr(locale_id, "en_US");
    let parts = language_data::split_locale(&raw);
    let (h, w) = match parts.region.as_deref() {
        Some("US" | "CA" | "MX" | "BZ" | "CL" | "CO" | "CR" | "GT" | "NI" | "PA" | "PH" | "PR" | "SV" | "VE") => {
            (279, 216)
        }
        _ => (297, 210),
    };
    if !height.is_null() {
        *height = h;
    }
    if !width.is_null() {
        *width = w;
    }
}

unsafe extern "C" fn ulocdata_get_cldr_version_fallback(version: *mut u8, status: *mut i32) {
    if status_failed(status) || version.is_null() {
        return;
    }
    let bytes = [44u8, 0, 0, 0];
    ptr::copy_nonoverlapping(bytes.as_ptr(), version, bytes.len());
}

// ----- Host-backed `ubrk_openRules` and `ubrk_safeClone` -----

/// Fallback for Android `libicu.so` (which omits `ubrk_openRules`): opens a genuine host character
/// `UBreakIterator` so `ubrk_close`, `ubrk_isBoundary`, and `usearch_openFromCollator` stay on one backend.
unsafe extern "C" fn ubrk_open_rules_fallback(
    _rules: *const u16,
    _rules_length: i32,
    text: *const u16,
    text_length: i32,
    _parse_error: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    const UBRK_CHARACTER: i32 = 0;
    match HOST_BREAK_OPEN.get() {
        Some(open) => open(UBRK_CHARACTER, DEFAULT_LOCALE.as_ptr(), text, text_length, status),
        None => ptr::null_mut(),
    }
}

/// Forwards deprecated `ubrk_safeClone` to host `ubrk_clone` on the same `UBreakIterator` backend.
unsafe extern "C" fn ubrk_safe_clone_fallback(
    breaker: *const c_void,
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
    match HOST_BREAK_CLONE.get() {
        Some(clone) => clone(breaker, status),
        None => ptr::null_mut(),
    }
}

fn bind_or_fallback(registry: &mut Registry, host: Option<&HostIcu>, name: &str, fallback: usize) {
    let address = host.and_then(|icu| icu.address(name)).unwrap_or(fallback);
    registry.function(name, address);
}

/// Registers stateless string/locale helpers and host-consistent `ubrk_openRules` / `ubrk_safeClone`.
pub(super) fn register(registry: &mut Registry, host: Option<&HostIcu>) {
    bind_or_fallback(registry, host, "u_charsToUChars", chars_to_utf16 as usize);
    bind_or_fallback(registry, host, "u_UCharsToChars", utf16_to_chars as usize);
    bind_or_fallback(registry, host, "u_uastrcpy", ascii_to_utf16_copy as usize);
    bind_or_fallback(registry, host, "u_uastrncpy", ascii_to_utf16_bounded as usize);
    bind_or_fallback(registry, host, "u_austrcpy", utf16_to_ascii_copy as usize);
    bind_or_fallback(registry, host, "u_austrncpy", utf16_to_ascii_bounded as usize);
    bind_or_fallback(registry, host, "uloc_getLCID", uloc_get_lcid as usize);
    bind_or_fallback(registry, host, "uloc_getParent", uloc_get_parent as usize);
    bind_or_fallback(
        registry,
        host,
        "ulocdata_getMeasurementSystem",
        ulocdata_get_measurement_system as usize,
    );
    bind_or_fallback(
        registry,
        host,
        "ulocdata_getPaperSize",
        ulocdata_get_paper_size as usize,
    );
    bind_or_fallback(
        registry,
        host,
        "ulocdata_getCLDRVersion",
        ulocdata_get_cldr_version_fallback as usize,
    );

    if let Some(icu) = host {
        if let Some(open) = icu.address("ubrk_open") {
            let _ = HOST_BREAK_OPEN.set(unsafe { std::mem::transmute::<usize, HostBreakOpen>(open) });
        }
        if let Some(clone) = icu.address("ubrk_clone") {
            let _ = HOST_BREAK_CLONE.set(unsafe { std::mem::transmute::<usize, HostBreakClone>(clone) });
        }
        bind_or_fallback(registry, Some(icu), "ubrk_openRules", ubrk_open_rules_fallback as usize);
        bind_or_fallback(registry, Some(icu), "ubrk_safeClone", ubrk_safe_clone_fallback as usize);
    }
}
