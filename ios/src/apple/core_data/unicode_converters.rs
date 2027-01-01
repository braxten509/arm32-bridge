//! Pure-Rust ICU character-set converters (`ucnv_*`) for `libicucore`.
//!
//! Used by `super::unicode` and `super::unicode_converter_stream` so iOS runtimes (.NET, Hermes,
//! SQLite/WebKit helpers) can convert between UTF-16 and UTF-8/UTF-16/UTF-32/ASCII/Latin-1 and
//! Core Foundation encodings on both PC and Android. Uses `super::{text_encodings, unicode_calendar}`.
//!
//! Main parts, in order: converter kind enum and state struct, encode/decode helpers, `ucnv_*`
//! C entry points, and `register`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::sync::Mutex;

use super::text_encodings;
use super::unicode_calendar::{
    read_cstr, read_utf16, set_status, status_failed, write_utf16, ICU_BUFFER_OVERFLOW_ERROR,
    ICU_ILLEGAL_ARGUMENT_ERROR, ICU_MISSING_RESOURCE_ERROR, ICU_STRING_NOT_TERMINATED_WARNING,
};
use super::unicode_converter_stream::ucnv_convert_ex;
use crate::loader::symbols::Registry;

const AVAILABLE_NAMES: [&str; 9] = [
    "UTF-8",
    "UTF-16",
    "UTF-16LE",
    "UTF-16BE",
    "UTF-32",
    "UTF-32LE",
    "UTF-32BE",
    "US-ASCII",
    "ISO-8859-1",
];

#[derive(Clone, Copy)]
pub(super) enum EncodingKind {
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
    Ascii,
    Latin1,
    CoreFoundation(u32),
}

pub(super) struct Converter {
    pub(super) name: CString,
    pub(super) kind: EncodingKind,
    /// Incomplete trailing source bytes saved between streaming calls when `flush == 0`.
    pub(super) pending_in: Vec<u8>,
    /// Encoded output bytes that did not fit into `target_limit` on the previous call.
    pub(super) pending_out: Vec<u8>,
    /// High UTF-16 surrogate held when the pivot buffer ended mid-pair.
    pub(super) pending_surrogate: Option<u16>,
}

static DEFAULT_CONVERTER: Mutex<Option<CString>> = Mutex::new(None);

fn resolve_encoding(raw: &str) -> Option<(&'static str, EncodingKind)> {
    let clean: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    match clean.as_str() {
        "" | "utf8" | "unicode11utf8" => Some(("UTF-8", EncodingKind::Utf8)),
        "utf16" | "utf16le" | "utf16platformendian" | "ucs2" => Some(("UTF-16LE", EncodingKind::Utf16Le)),
        "utf16be" | "utf16oppositeendian" => Some(("UTF-16BE", EncodingKind::Utf16Be)),
        "utf32" | "utf32le" | "utf32platformendian" | "ucs4" => Some(("UTF-32LE", EncodingKind::Utf32Le)),
        "utf32be" | "utf32oppositeendian" => Some(("UTF-32BE", EncodingKind::Utf32Be)),
        "usascii" | "ascii" | "ansix341968" | "iso646us" => Some(("US-ASCII", EncodingKind::Ascii)),
        "iso88591" | "latin1" | "l1" | "cp819" => Some(("ISO-8859-1", EncodingKind::Latin1)),
        _ => {
            let core_foundation_id = text_encodings::named(raw)?;
            let name = text_encodings::internet_name(core_foundation_id).unwrap_or("UTF-8");
            Some((name, EncodingKind::CoreFoundation(core_foundation_id)))
        }
    }
}

pub(super) fn encode_utf16(kind: EncodingKind, units: &[u16]) -> Vec<u8> {
    match kind {
        EncodingKind::Utf8 => String::from_utf16_lossy(units).into_bytes(),
        EncodingKind::Utf16Le => units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        EncodingKind::Utf16Be => units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
        EncodingKind::Utf32Le => String::from_utf16_lossy(units)
            .chars()
            .flat_map(|character| (character as u32).to_le_bytes())
            .collect(),
        EncodingKind::Utf32Be => String::from_utf16_lossy(units)
            .chars()
            .flat_map(|character| (character as u32).to_be_bytes())
            .collect(),
        EncodingKind::Ascii => String::from_utf16_lossy(units)
            .chars()
            .map(|character| {
                if (character as u32) < 0x80 {
                    character as u8
                } else {
                    b'?'
                }
            })
            .collect(),
        EncodingKind::Latin1 => String::from_utf16_lossy(units)
            .chars()
            .map(|character| {
                if (character as u32) <= 0xFF {
                    character as u8
                } else {
                    b'?'
                }
            })
            .collect(),
        EncodingKind::CoreFoundation(encoding) => {
            text_encodings::write(units, encoding, true).unwrap_or_else(|| String::from_utf16_lossy(units).into_bytes())
        }
    }
}

fn decode_to_utf16(kind: EncodingKind, bytes: &[u8]) -> String {
    match kind {
        EncodingKind::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        EncodingKind::Utf16Le => {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        EncodingKind::Utf16Be => {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        EncodingKind::Utf32Le => bytes
            .chunks_exact(4)
            .map(|quad| char::from_u32(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]])).unwrap_or('\u{FFFD}'))
            .collect(),
        EncodingKind::Utf32Be => bytes
            .chunks_exact(4)
            .map(|quad| char::from_u32(u32::from_be_bytes([quad[0], quad[1], quad[2], quad[3]])).unwrap_or('\u{FFFD}'))
            .collect(),
        EncodingKind::Ascii => bytes
            .iter()
            .map(|&byte| if byte < 0x80 { byte as char } else { '\u{FFFD}' })
            .collect(),
        EncodingKind::Latin1 => bytes.iter().map(|&byte| byte as char).collect(),
        EncodingKind::CoreFoundation(encoding) => text_encodings::read(bytes, encoding)
            .map(|units| String::from_utf16_lossy(&units))
            .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned()),
    }
}

unsafe fn write_bytes(bytes: &[u8], destination: *mut c_char, capacity: i32, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    if capacity < 0 || (capacity > 0 && destination.is_null()) {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return 0;
    }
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

unsafe extern "C" fn ucnv_open(name: *const c_char, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let requested = read_cstr(name, "UTF-8");
    let Some((canonical, kind)) = resolve_encoding(&requested) else {
        set_status(status, ICU_MISSING_RESOURCE_ERROR);
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Converter {
        name: CString::new(canonical).unwrap_or_else(|_| CString::new("UTF-8").unwrap()),
        kind,
        pending_in: Vec::new(),
        pending_out: Vec::new(),
        pending_surrogate: None,
    })) as *mut c_void
}

unsafe extern "C" fn ucnv_open_utf16(name: *const u16, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let requested = read_utf16(name, -1);
    let cstr = CString::new(requested).unwrap_or_else(|_| CString::new("UTF-8").unwrap());
    ucnv_open(cstr.as_ptr(), status)
}

unsafe extern "C" fn ucnv_close(converter: *mut c_void) {
    if !converter.is_null() {
        drop(Box::from_raw(converter as *mut Converter));
    }
}

unsafe extern "C" fn ucnv_reset(converter: *mut c_void) {
    if !converter.is_null() {
        let state = &mut *(converter as *mut Converter);
        state.pending_in.clear();
        state.pending_out.clear();
        state.pending_surrogate = None;
    }
}

unsafe extern "C" fn ucnv_reset_to_unicode(converter: *mut c_void) {
    if !converter.is_null() {
        (*(converter as *mut Converter)).pending_in.clear();
    }
}

unsafe extern "C" fn ucnv_reset_from_unicode(converter: *mut c_void) {
    if !converter.is_null() {
        let state = &mut *(converter as *mut Converter);
        state.pending_out.clear();
        state.pending_surrogate = None;
    }
}

unsafe extern "C" fn ucnv_get_max_char_size(converter: *const c_void) -> i8 {
    if converter.is_null() {
        return 1;
    }
    match (*(converter as *const Converter)).kind {
        EncodingKind::Ascii | EncodingKind::Latin1 => 1,
        EncodingKind::Utf16Le | EncodingKind::Utf16Be => 2,
        EncodingKind::Utf8 | EncodingKind::Utf32Le | EncodingKind::Utf32Be => 4,
        EncodingKind::CoreFoundation(_) => 4,
    }
}

unsafe extern "C" fn ucnv_get_min_char_size(converter: *const c_void) -> i8 {
    if converter.is_null() {
        return 1;
    }
    match (*(converter as *const Converter)).kind {
        EncodingKind::Utf16Le | EncodingKind::Utf16Be => 2,
        EncodingKind::Utf32Le | EncodingKind::Utf32Be => 4,
        _ => 1,
    }
}

unsafe extern "C" fn ucnv_get_name(converter: *const c_void, status: *mut i32) -> *const c_char {
    if status_failed(status) || converter.is_null() {
        return ptr::null();
    }
    (*(converter as *const Converter)).name.as_ptr()
}

unsafe extern "C" fn ucnv_from_uchars(
    converter: *mut c_void,
    destination: *mut c_char,
    capacity: i32,
    source: *const u16,
    source_len: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || converter.is_null() {
        return 0;
    }
    let units: Vec<u16> = read_utf16(source, source_len).encode_utf16().collect();
    let encoded = encode_utf16((*(converter as *const Converter)).kind, &units);
    write_bytes(&encoded, destination, capacity, status)
}

unsafe extern "C" fn ucnv_to_uchars(
    converter: *mut c_void,
    destination: *mut u16,
    capacity: i32,
    source: *const c_char,
    source_len: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || converter.is_null() || source.is_null() {
        return 0;
    }
    let bytes = if source_len < 0 {
        CStr::from_ptr(source).to_bytes()
    } else {
        std::slice::from_raw_parts(source as *const u8, source_len as usize)
    };
    let decoded = decode_to_utf16((*(converter as *const Converter)).kind, bytes);
    write_utf16(&decoded, destination, capacity, status)
}

extern "C" fn ucnv_count_available() -> i32 {
    AVAILABLE_NAMES.len() as i32
}

extern "C" fn ucnv_get_available_name(index: i32) -> *const c_char {
    static NAMES: [(&str, &CStr); 9] = [
        ("UTF-8", c"UTF-8"),
        ("UTF-16", c"UTF-16"),
        ("UTF-16LE", c"UTF-16LE"),
        ("UTF-16BE", c"UTF-16BE"),
        ("UTF-32", c"UTF-32"),
        ("UTF-32LE", c"UTF-32LE"),
        ("UTF-32BE", c"UTF-32BE"),
        ("US-ASCII", c"US-ASCII"),
        ("ISO-8859-1", c"ISO-8859-1"),
    ];
    NAMES.get(index as usize).map_or(ptr::null(), |(_, name)| name.as_ptr())
}

extern "C" fn ucnv_get_default_name() -> *const c_char {
    let guard = DEFAULT_CONVERTER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().map_or(c"UTF-8".as_ptr(), |name| name.as_ptr())
}

unsafe extern "C" fn ucnv_set_default_name(name: *const c_char) {
    if !name.is_null() {
        let text = read_cstr(name, "UTF-8");
        if let Ok(cstr) = CString::new(text) {
            *DEFAULT_CONVERTER
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(cstr);
        }
    }
}

unsafe extern "C" fn ucnv_get_standard_name(
    name: *const c_char,
    _standard: *const c_char,
    status: *mut i32,
) -> *const c_char {
    if status_failed(status) || name.is_null() {
        return ptr::null();
    }
    let requested = read_cstr(name, "");
    match resolve_encoding(&requested) {
        Some(("UTF-8", _)) => c"UTF-8".as_ptr(),
        Some(("UTF-16LE", _)) => c"UTF-16LE".as_ptr(),
        Some(("UTF-16BE", _)) => c"UTF-16BE".as_ptr(),
        Some(("UTF-32LE", _)) => c"UTF-32LE".as_ptr(),
        Some(("UTF-32BE", _)) => c"UTF-32BE".as_ptr(),
        Some(("US-ASCII", _)) => c"US-ASCII".as_ptr(),
        Some(("ISO-8859-1", _)) => c"ISO-8859-1".as_ptr(),
        _ => ptr::null(),
    }
}

/// Registers `ucnv_*` converter functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("ucnv_open", ucnv_open as usize);
    registry.function("ucnv_openU", ucnv_open_utf16 as usize);
    registry.function("ucnv_close", ucnv_close as usize);
    registry.function("ucnv_reset", ucnv_reset as usize);
    registry.function("ucnv_resetToUnicode", ucnv_reset_to_unicode as usize);
    registry.function("ucnv_resetFromUnicode", ucnv_reset_from_unicode as usize);
    registry.function("ucnv_getMaxCharSize", ucnv_get_max_char_size as usize);
    registry.function("ucnv_getMinCharSize", ucnv_get_min_char_size as usize);
    registry.function("ucnv_getName", ucnv_get_name as usize);
    registry.function("ucnv_fromUChars", ucnv_from_uchars as usize);
    registry.function("ucnv_toUChars", ucnv_to_uchars as usize);
    registry.function("ucnv_convertEx", ucnv_convert_ex as usize);
    registry.function("ucnv_countAvailable", ucnv_count_available as usize);
    registry.function("ucnv_getAvailableName", ucnv_get_available_name as usize);
    registry.function("ucnv_getDefaultName", ucnv_get_default_name as usize);
    registry.function("ucnv_setDefaultName", ucnv_set_default_name as usize);
    registry.function("ucnv_getStandardName", ucnv_get_standard_name as usize);
}
