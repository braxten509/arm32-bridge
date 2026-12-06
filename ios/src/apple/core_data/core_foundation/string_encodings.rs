//! CoreFoundation string encoding metadata, Pascal string codecs, and `CFShow` helpers.
//!
//! Used by `super::register` at startup to complement `super::strings_extras` with IANA/Windows
//! codepage conversions, external representations, Pascal strings, and debug logging.
//!
//! Uses `super::{allocator_frees, encodings, strings, strings_extras, CFRange}`,
//! `crate::apple::core_data::{data, string}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: codepage constants and available-encodings table, `register`, Pascal
//! helpers, and encoding/Pascal/`CFShow*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::encodings::{
    decoded, encoded, CF_ASCII, CF_INVALID, CF_ISO_LATIN1, CF_MAC_ROMAN, CF_NON_LOSSY_ASCII, CF_UTF16, CF_UTF16_BE,
    CF_UTF16_LE, CF_UTF32, CF_UTF32_BE, CF_UTF32_LE, CF_UTF8, CF_WINDOWS_LATIN1,
};
use super::strings::cf_string_get_bytes;
use super::strings_extras::utf16_units;
use super::{allocator_frees, CFRange};
use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const MAX_PASCAL_STRING_LENGTH: usize = 255;
const WINDOWS_CP_MAC_ROMAN: u32 = 10000;
const WINDOWS_CP_LATIN1: u32 = 1252;
const WINDOWS_CP_ISO_LATIN1: u32 = 28591;
const WINDOWS_CP_ASCII: u32 = 20127;
const WINDOWS_CP_UTF8: u32 = 65001;
const WINDOWS_CP_UTF16_LE: u32 = 1200;
const WINDOWS_CP_UTF16_BE: u32 = 1201;
const WINDOWS_CP_UTF32_LE: u32 = 12000;
const WINDOWS_CP_UTF32_BE: u32 = 12001;
const INVALID_WINDOWS_CODEPAGE: u32 = 0xFFFF_FFFF;

static AVAILABLE_ENCODINGS: [u32; 13] = [
    CF_UTF8,
    CF_UTF16,
    CF_UTF16_LE,
    CF_UTF16_BE,
    CF_UTF32,
    CF_UTF32_LE,
    CF_UTF32_BE,
    CF_ASCII,
    CF_ISO_LATIN1,
    CF_MAC_ROMAN,
    CF_WINDOWS_LATIN1,
    CF_NON_LOSSY_ASCII,
    CF_INVALID,
];

/// Registers the 18 encoding metadata, Pascal string, and `CFShow*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFShow", cf_show as usize);
    registry.function("CFShowStr", cf_show_string as usize);
    registry.function("CFStringAppendPascalString", cf_string_append_pascal_string as usize);
    registry.function(
        "CFStringConvertEncodingToIANACharSetName",
        cf_string_convert_encoding_to_iana as usize,
    );
    registry.function(
        "CFStringConvertEncodingToWindowsCodepage",
        cf_string_convert_encoding_to_windows_codepage as usize,
    );
    registry.function(
        "CFStringConvertWindowsCodepageToEncoding",
        cf_string_convert_windows_codepage_to_encoding as usize,
    );
    registry.function(
        "CFStringCreateExternalRepresentation",
        cf_string_create_external_representation as usize,
    );
    registry.function(
        "CFStringCreateFromExternalRepresentation",
        cf_string_create_from_external_representation as usize,
    );
    registry.function(
        "CFStringCreateWithPascalString",
        cf_string_create_with_pascal_string as usize,
    );
    registry.function(
        "CFStringCreateWithPascalStringNoCopy",
        cf_string_create_with_pascal_string_no_copy as usize,
    );
    registry.function(
        "CFStringGetListOfAvailableEncodings",
        cf_string_get_list_of_available_encodings as usize,
    );
    registry.function(
        "CFStringGetMostCompatibleMacStringEncoding",
        cf_string_get_most_compatible_mac_encoding as usize,
    );
    registry.function("CFStringGetNameOfEncoding", cf_string_get_name_of_encoding as usize);
    registry.function("CFStringGetPascalString", cf_string_get_pascal_string as usize);
    registry.function(
        "CFStringGetPascalStringPtr",
        cf_string_get_pascal_string_pointer as usize,
    );
    registry.function("CFStringGetSmallestEncoding", cf_string_get_smallest_encoding as usize);
    registry.function("CFStringGetSystemEncoding", cf_string_get_system_encoding as usize);
    registry.function("CFStringIsEncodingAvailable", cf_string_is_encoding_available as usize);
}

fn pascal_cache() -> &'static Mutex<HashMap<(Id, u32), Box<[u8]>>> {
    static TABLE: OnceLock<Mutex<HashMap<(Id, u32), Box<[u8]>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pascal_bytes(pointer: *const u8) -> Option<&'static [u8]> {
    if pointer.is_null() {
        return None;
    }
    let length = unsafe { *pointer } as usize;
    Some(unsafe { std::slice::from_raw_parts(pointer.add(1), length) })
}

extern "C" fn cf_show(object: Id) {
    crate::log!("CFShow: {}", string::describe(object));
}

extern "C" fn cf_show_string(text: Id) {
    if text == 0 {
        crate::log!("CFShowStr: (null)");
        return;
    }
    let content = string::get(text);
    crate::log!(
        "CFShowStr: Length {} Contents \"{}\"",
        content.encode_utf16().count(),
        content
    );
}

extern "C" fn cf_string_append_pascal_string(text: Id, pascal: *const u8, encoding: u32) {
    if text == 0 {
        return;
    }
    let Some(bytes) = pascal_bytes(pascal) else {
        return;
    };
    if let Some(units) = decoded(bytes, encoding, false) {
        let more = string::make(&String::from_utf16_lossy(&units));
        runtime::send(text, "appendString:", &[more]);
    }
}

extern "C" fn cf_string_convert_encoding_to_iana(encoding: u32) -> Id {
    let name = match encoding {
        CF_UTF8 => "UTF-8",
        CF_UTF16 => "UTF-16",
        CF_UTF16_BE => "UTF-16BE",
        CF_UTF16_LE => "UTF-16LE",
        CF_UTF32 => "UTF-32",
        CF_UTF32_BE => "UTF-32BE",
        CF_UTF32_LE => "UTF-32LE",
        CF_ASCII => "US-ASCII",
        CF_ISO_LATIN1 => "ISO-8859-1",
        CF_MAC_ROMAN => "macintosh",
        CF_WINDOWS_LATIN1 => "windows-1252",
        _ => return 0,
    };
    string::make(name)
}

extern "C" fn cf_string_convert_encoding_to_windows_codepage(encoding: u32) -> u32 {
    match encoding {
        CF_MAC_ROMAN => WINDOWS_CP_MAC_ROMAN,
        CF_WINDOWS_LATIN1 => WINDOWS_CP_LATIN1,
        CF_ISO_LATIN1 => WINDOWS_CP_ISO_LATIN1,
        CF_ASCII => WINDOWS_CP_ASCII,
        CF_UTF8 => WINDOWS_CP_UTF8,
        CF_UTF16 | CF_UTF16_LE => WINDOWS_CP_UTF16_LE,
        CF_UTF16_BE => WINDOWS_CP_UTF16_BE,
        CF_UTF32 | CF_UTF32_LE => WINDOWS_CP_UTF32_LE,
        CF_UTF32_BE => WINDOWS_CP_UTF32_BE,
        _ => INVALID_WINDOWS_CODEPAGE,
    }
}

extern "C" fn cf_string_convert_windows_codepage_to_encoding(codepage: u32) -> u32 {
    match codepage {
        WINDOWS_CP_MAC_ROMAN => CF_MAC_ROMAN,
        WINDOWS_CP_LATIN1 => CF_WINDOWS_LATIN1,
        WINDOWS_CP_ISO_LATIN1 => CF_ISO_LATIN1,
        WINDOWS_CP_ASCII => CF_ASCII,
        WINDOWS_CP_UTF8 => CF_UTF8,
        WINDOWS_CP_UTF16_LE => CF_UTF16_LE,
        WINDOWS_CP_UTF16_BE => CF_UTF16_BE,
        WINDOWS_CP_UTF32_LE => CF_UTF32_LE,
        WINDOWS_CP_UTF32_BE => CF_UTF32_BE,
        _ => CF_INVALID,
    }
}

extern "C" fn cf_string_create_external_representation(
    _allocator: usize,
    text: Id,
    encoding: u32,
    loss_byte: u8,
) -> Id {
    if text == 0 {
        return 0;
    }
    let units = utf16_units(text);
    let range = CFRange {
        location: 0,
        length: units.len() as isize,
    };
    let mut byte_count = 0isize;
    let converted = cf_string_get_bytes(
        text,
        range,
        encoding,
        loss_byte,
        true,
        std::ptr::null_mut(),
        0,
        &mut byte_count,
    );
    if converted < units.len() as isize {
        return 0;
    }
    let mut buffer = vec![0u8; byte_count.max(0) as usize];
    cf_string_get_bytes(
        text,
        range,
        encoding,
        loss_byte,
        true,
        buffer.as_mut_ptr(),
        buffer.len() as isize,
        &mut byte_count,
    );
    data::make(&buffer[..byte_count.max(0) as usize])
}

extern "C" fn cf_string_create_from_external_representation(_allocator: usize, payload: Id, encoding: u32) -> Id {
    if payload == 0 {
        return 0;
    }
    let bytes = data::bytes(payload);
    match decoded(&bytes, encoding, true) {
        Some(units) => string::make(&String::from_utf16_lossy(&units)),
        None => 0,
    }
}

extern "C" fn cf_string_create_with_pascal_string(_allocator: usize, pascal: *const u8, encoding: u32) -> Id {
    let Some(bytes) = pascal_bytes(pascal) else {
        return 0;
    };
    match decoded(bytes, encoding, false) {
        Some(units) => string::make(&String::from_utf16_lossy(&units)),
        None => 0,
    }
}

extern "C" fn cf_string_create_with_pascal_string_no_copy(
    allocator: usize,
    pascal: *const u8,
    encoding: u32,
    deallocator: Id,
) -> Id {
    let created = cf_string_create_with_pascal_string(allocator, pascal, encoding);
    if created != 0 && !pascal.is_null() && allocator_frees(deallocator, "CFStringCreateWithPascalStringNoCopy") {
        data::game_free()(pascal as *mut u8);
    }
    created
}

extern "C" fn cf_string_get_list_of_available_encodings() -> *const u32 {
    AVAILABLE_ENCODINGS.as_ptr()
}

extern "C" fn cf_string_get_most_compatible_mac_encoding(encoding: u32) -> u32 {
    if encoding == CF_INVALID {
        CF_INVALID
    } else {
        CF_MAC_ROMAN
    }
}

extern "C" fn cf_string_get_name_of_encoding(encoding: u32) -> Id {
    let name = match encoding {
        CF_UTF8 => "Unicode (UTF-8)",
        CF_UTF16 => "Unicode (UTF-16)",
        CF_UTF16_BE => "Unicode (UTF-16BE)",
        CF_UTF16_LE => "Unicode (UTF-16LE)",
        CF_UTF32 => "Unicode (UTF-32)",
        CF_UTF32_BE => "Unicode (UTF-32BE)",
        CF_UTF32_LE => "Unicode (UTF-32LE)",
        CF_ASCII => "Western (ASCII)",
        CF_ISO_LATIN1 => "Western (ISO Latin 1)",
        CF_MAC_ROMAN => "Western (Mac OS Roman)",
        CF_WINDOWS_LATIN1 => "Western (Windows Latin 1)",
        CF_NON_LOSSY_ASCII => "Non-lossy ASCII",
        _ => return 0,
    };
    string::make(name)
}

extern "C" fn cf_string_get_pascal_string(text: Id, buffer: *mut u8, buffer_size: isize, encoding: u32) -> bool {
    if text == 0 || buffer.is_null() || buffer_size <= 0 {
        return false;
    }
    let Some(bytes) = encoded(text, encoding) else {
        return false;
    };
    if bytes.len() > MAX_PASCAL_STRING_LENGTH || bytes.len() + 1 > buffer_size as usize {
        return false;
    }
    unsafe {
        *buffer = bytes.len() as u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.add(1), bytes.len());
    }
    true
}

extern "C" fn cf_string_get_pascal_string_pointer(text: Id, encoding: u32) -> *const u8 {
    if text == 0 {
        return std::ptr::null();
    }
    let Some(bytes) = encoded(text, encoding) else {
        return std::ptr::null();
    };
    if bytes.len() > MAX_PASCAL_STRING_LENGTH {
        return std::ptr::null();
    }
    let mut stored = Vec::with_capacity(bytes.len() + 1);
    stored.push(bytes.len() as u8);
    stored.extend_from_slice(&bytes);
    let mut cache = pascal_cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = cache
        .entry((text, encoding))
        .or_insert_with(|| stored.into_boxed_slice());
    entry.as_ptr()
}

extern "C" fn cf_string_get_smallest_encoding(text: Id) -> u32 {
    if text == 0 {
        return CF_ASCII;
    }
    let content = string::get(text);
    if content.is_ascii() {
        CF_ASCII
    } else if content.chars().all(|character| (character as u32) <= 0xFF) {
        CF_ISO_LATIN1
    } else {
        CF_UTF16
    }
}

extern "C" fn cf_string_get_system_encoding() -> u32 {
    CF_UTF8
}

extern "C" fn cf_string_is_encoding_available(encoding: u32) -> bool {
    AVAILABLE_ENCODINGS
        .iter()
        .any(|&item| item != CF_INVALID && item == encoding)
}
