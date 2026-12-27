//! CoreFoundation string encoding metadata, Pascal string codecs, and `CFShow` helpers.
//!
//! Used by `super::register` at startup to complement `super::strings_extras` with IANA/Windows
//! codepage conversions, external representations, Pascal strings, and debug logging.
//!
//! Uses `super::{allocator_frees, encodings, strings, strings_extras, CFRange}`,
//! `crate::apple::core_data::{data, string, text_encodings}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, Pascal
//! helpers, and encoding/Pascal/`CFShow*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::encodings::{
    decoded, encoded, CF_ASCII, CF_INVALID, CF_ISO_LATIN1, CF_NON_LOSSY_ASCII, CF_UTF16, CF_UTF16_BE, CF_UTF16_LE,
    CF_UTF32, CF_UTF32_BE, CF_UTF32_LE, CF_UTF7, CF_UTF8,
};
use super::strings::cf_string_get_bytes;
use super::strings_extras::utf16_units;
use super::{allocator_frees, CFRange};
use crate::apple::core_data::{data, string, text_encodings};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const MAX_PASCAL_STRING_LENGTH: usize = 255;
const NO_WINDOWS_PAGE: u32 = 0xFFFF_FFFF;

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
    if let Some(name) = text_encodings::internet_name(encoding) {
        return string::make(name);
    }
    // Apple computes ISO-8859-N names dynamically for any encoding in the 0x0200 family.
    if encoding & 0x0F00 == 0x0200 && (encoding & 0xFF) != 0 {
        return string::make(&format!("iso-8859-{}", encoding & 0xFF));
    }
    0
}

extern "C" fn cf_string_convert_encoding_to_windows_codepage(encoding: u32) -> u32 {
    if let Some(page) = text_encodings::windows_page(encoding) {
        return page;
    }
    if encoding & 0x0F00 == 0x0200 && (encoding & 0xFF) != 0 {
        return 28_590 + (encoding & 0xFF);
    }
    NO_WINDOWS_PAGE
}

extern "C" fn cf_string_convert_windows_codepage_to_encoding(page: u32) -> u32 {
    text_encodings::encoding_of_page(page).unwrap_or(CF_INVALID)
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
    static ALL: OnceLock<Vec<u32>> = OnceLock::new();
    ALL.get_or_init(|| text_encodings::all().chain([CF_INVALID]).collect())
        .as_ptr()
}

/// iOS has no such encodings, and says so for all.
extern "C" fn cf_string_get_most_compatible_mac_encoding(_encoding: u32) -> u32 {
    CF_INVALID
}

/// The names Apple has for people to read, which are few.
pub fn name_of_encoding(encoding: u32) -> Option<&'static str> {
    Some(match encoding {
        CF_UTF8 => "Unicode (UTF-8)",
        CF_UTF16 => "Unicode (UTF-16)",
        CF_UTF16_BE => "Unicode (UTF-16BE)",
        CF_UTF16_LE => "Unicode (UTF-16LE)",
        CF_UTF32 => "Unicode (UTF-32)",
        CF_UTF32_BE => "Unicode (UTF-32BE)",
        CF_UTF32_LE => "Unicode (UTF-32LE)",
        CF_UTF7 => "Unicode (UTF-7)",
        CF_NON_LOSSY_ASCII => "Non-lossy ASCII",
        _ => return None,
    })
}

extern "C" fn cf_string_get_name_of_encoding(encoding: u32) -> Id {
    name_of_encoding(encoding).map_or(0, string::make)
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
    text_encodings::all().any(|known| known == encoding)
}
