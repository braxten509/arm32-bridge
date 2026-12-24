//! Extended CoreFoundation string creation, mutation, encoding, and formatting functions.
//!
//! Used by `super::register` at startup to complement `super::strings` with C/Pascal/UTF-16/
//! filesystem-representation codecs, external-character mutable strings, format builders,
//! numeric parsing, and encoding metadata lookups.
//!
//! Uses `super::encodings`, `super::strings`, `super::{allocator_frees, CFRange}`,
//! `crate::apple::core_data::{data, string}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::libc`, and `crate::loader::symbols`.
//!
//! Main parts, in order: encoding tables and constants, variadic `CFStringCreateWithFormat`,
//! `register`, internal helpers, and `CFString*`/`CFShow*` C entry points.

use std::ffi::{c_char, CStr};

use super::encodings::{decoded, CF_UTF16, CF_UTF16_BE, CF_UTF16_LE, CF_UTF32, CF_UTF32_BE, CF_UTF32_LE};
use super::{allocator_frees, CFRange};
use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const FILESYSTEM_EXPANSION_FACTOR: isize = 3;
const NULL_TERMINATOR_BYTES: isize = 1;
const UTF16_ELEMENT_BYTES: isize = 2;
const UTF32_ELEMENT_BYTES: isize = 4;
// `CFStringCreateWithFormat(allocator, format_options, format, ...)` variadic trampoline.
crate::apple_system::libc::variadic!(
    ios_cf_string_create_with_format,
    3,
    ios_cf_string_create_with_format_impl
);

/// Registers extended `CFString*` creation, mutation, encoding, and debug-printing calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFStringAppend", cf_string_append as usize);
    registry.function("CFStringAppendCString", cf_string_append_cstring as usize);
    registry.function(
        "CFStringAppendFormatAndArguments",
        cf_string_append_format_and_arguments as usize,
    );
    registry.function("CFStringCapitalize", cf_string_capitalize as usize);
    registry.function("CFStringCreateCopy", cf_string_create_copy as usize);
    registry.function("CFStringCreateMutableCopy", cf_string_create_mutable_copy as usize);
    registry.function(
        "CFStringCreateMutableWithExternalCharactersNoCopy",
        cf_string_create_mutable_external as usize,
    );
    registry.function("CFStringCreateWithCString", cf_string_create_with_cstring as usize);
    registry.function(
        "CFStringCreateWithCStringNoCopy",
        cf_string_create_with_cstring_no_copy as usize,
    );
    registry.function(
        "CFStringCreateWithCharactersNoCopy",
        cf_string_create_with_characters_no_copy as usize,
    );
    registry.function(
        "CFStringCreateWithFileSystemRepresentation",
        cf_string_create_with_filesystem_representation as usize,
    );
    registry.function("CFStringCreateWithFormat", ios_cf_string_create_with_format as usize);
    registry.function(
        "CFStringCreateWithFormatAndArguments",
        cf_string_create_with_format_and_arguments as usize,
    );
    registry.function("CFStringCreateWithSubstring", cf_string_create_with_substring as usize);
    registry.function("CFStringDelete", cf_string_delete as usize);
    registry.function("CFStringGetCharacterAtIndex", cf_string_get_character_at_index as usize);
    registry.function("CFStringGetCharacters", cf_string_get_characters as usize);
    registry.function("CFStringGetCharactersPtr", cf_string_get_characters_pointer as usize);
    registry.function("CFStringGetDoubleValue", cf_string_get_double_value as usize);
    registry.function(
        "CFStringGetFileSystemRepresentation",
        cf_string_get_filesystem_representation as usize,
    );
    registry.function("CFStringGetIntValue", cf_string_get_int_value as usize);
    registry.function(
        "CFStringGetMaximumSizeOfFileSystemRepresentation",
        cf_string_get_maximum_size_of_filesystem_representation as usize,
    );
    registry.function("CFStringInsert", cf_string_insert as usize);
    registry.function("CFStringReplace", cf_string_replace as usize);
    registry.function("CFStringReplaceAll", cf_string_replace_all as usize);
    registry.function(
        "CFStringSetExternalCharactersNoCopy",
        cf_string_set_external_characters_no_copy as usize,
    );
    registry.function("CFStringUppercase", cf_string_uppercase as usize);
}

/// Returns the UTF-16 code units backing any `CFString`/`NSString` object.
pub(super) fn utf16_units(text: Id) -> Vec<u16> {
    if text == 0 {
        return Vec::new();
    }
    if string::is_string(text) {
        string::units(text)
    } else {
        string::get(text).encode_utf16().collect()
    }
}

/// Replaces the contents of a mutable `CFString` with `units`.
pub(super) fn set_mutable_units(text: Id, units: &[u16]) {
    if text == 0 {
        return;
    }
    let replacement = string::make(&String::from_utf16_lossy(units));
    runtime::send(text, "setString:", &[replacement]);
}

/// Clamps a `CFRange` into valid `[start, end]` indices for `length`.
pub(super) fn clamp_range(length: usize, range: CFRange) -> (usize, usize) {
    let start = range.location.max(0) as usize;
    let count = range.length.max(0) as usize;
    let clamped_start = start.min(length);
    let clamped_end = clamped_start.saturating_add(count).min(length);
    (clamped_start, clamped_end)
}

fn cstring_bytes(pointer: *const c_char, encoding: u32) -> Option<Vec<u8>> {
    if pointer.is_null() {
        return None;
    }
    match encoding {
        CF_UTF16 | CF_UTF16_LE | CF_UTF16_BE => {
            let units = pointer as *const u16;
            let mut count = 0usize;
            while unsafe { *units.add(count) } != 0 {
                count += 1;
            }
            let raw = unsafe { std::slice::from_raw_parts(pointer as *const u8, count * UTF16_ELEMENT_BYTES as usize) };
            Some(raw.to_vec())
        }
        CF_UTF32 | CF_UTF32_LE | CF_UTF32_BE => {
            let units = pointer as *const u32;
            let mut count = 0usize;
            while unsafe { *units.add(count) } != 0 {
                count += 1;
            }
            let raw = unsafe { std::slice::from_raw_parts(pointer as *const u8, count * UTF32_ELEMENT_BYTES as usize) };
            Some(raw.to_vec())
        }
        _ => Some(unsafe { CStr::from_ptr(pointer) }.to_bytes().to_vec()),
    }
}

#[no_mangle]
extern "C" fn ios_cf_string_create_with_format_impl(
    _allocator: usize,
    _options: Id,
    format: Id,
    arguments: *const u64,
) -> Id {
    if format == 0 {
        return 0;
    }
    string::make(&string::format_object(format, arguments))
}

extern "C" fn cf_string_append(text: Id, appended: Id) {
    if text != 0 && appended != 0 {
        runtime::send(text, "appendString:", &[appended]);
    }
}

extern "C" fn cf_string_append_cstring(text: Id, raw_text: *const c_char, encoding: u32) {
    if text == 0 {
        return;
    }
    let Some(bytes) = cstring_bytes(raw_text, encoding) else {
        return;
    };
    if let Some(units) = decoded(&bytes, encoding, false) {
        let more = string::make(&String::from_utf16_lossy(&units));
        runtime::send(text, "appendString:", &[more]);
    }
}

extern "C" fn cf_string_append_format_and_arguments(text: Id, _options: Id, format: Id, arguments: *const u64) {
    if text != 0 && format != 0 {
        let more = string::make(&string::format_object(format, arguments));
        runtime::send(text, "appendString:", &[more]);
    }
}

extern "C" fn cf_string_capitalize(text: Id, _locale: Id) {
    if text != 0 {
        let capitalized = runtime::send(text, "capitalizedString", &[]);
        runtime::send(text, "setString:", &[capitalized]);
    }
}

extern "C" fn cf_string_create_copy(_allocator: usize, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    string::make(&string::get(text))
}

extern "C" fn cf_string_create_mutable_copy(_allocator: usize, _max_length: isize, text: Id) -> Id {
    let mutable = runtime::send(runtime::class_named("NSMutableString"), "string", &[]);
    if text != 0 {
        runtime::send(mutable, "setString:", &[text]);
    }
    mutable
}

extern "C" fn cf_string_create_mutable_external(
    _allocator: usize,
    characters: *mut u16,
    count: isize,
    _capacity: isize,
    _external_allocator: Id,
) -> Id {
    let mutable = runtime::send(runtime::class_named("NSMutableString"), "string", &[]);
    if !characters.is_null() && count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(characters, count as usize) };
        set_mutable_units(mutable, slice);
    }
    mutable
}

extern "C" fn cf_string_create_with_cstring(_allocator: usize, raw_text: *const c_char, encoding: u32) -> Id {
    let Some(bytes) = cstring_bytes(raw_text, encoding) else {
        return 0;
    };
    match decoded(&bytes, encoding, false) {
        Some(units) => string::make(&String::from_utf16_lossy(&units)),
        None => 0,
    }
}

extern "C" fn cf_string_create_with_cstring_no_copy(
    allocator: usize,
    raw_text: *const c_char,
    encoding: u32,
    deallocator: Id,
) -> Id {
    let created = cf_string_create_with_cstring(allocator, raw_text, encoding);
    if created != 0 && !raw_text.is_null() && allocator_frees(deallocator, "CFStringCreateWithCStringNoCopy") {
        data::game_free()(raw_text as *mut u8);
    }
    created
}

extern "C" fn cf_string_create_with_characters_no_copy(
    _allocator: usize,
    characters: *const u16,
    count: isize,
    deallocator: Id,
) -> Id {
    let created = if characters.is_null() || count <= 0 {
        string::make("")
    } else {
        let slice = unsafe { std::slice::from_raw_parts(characters, count as usize) };
        string::make(&String::from_utf16_lossy(slice))
    };
    if created != 0 && !characters.is_null() && allocator_frees(deallocator, "CFStringCreateWithCharactersNoCopy") {
        data::game_free()(characters as *mut u8);
    }
    created
}

extern "C" fn cf_string_create_with_filesystem_representation(_allocator: usize, buffer: *const c_char) -> Id {
    if buffer.is_null() {
        return 0;
    }
    let text = unsafe { CStr::from_ptr(buffer) }.to_string_lossy();
    string::make(&text)
}

extern "C" fn cf_string_create_with_format_and_arguments(
    allocator: usize,
    options: Id,
    format: Id,
    arguments: *const u64,
) -> Id {
    ios_cf_string_create_with_format_impl(allocator, options, format, arguments)
}

extern "C" fn cf_string_create_with_substring(_allocator: usize, text: Id, range: CFRange) -> Id {
    if text == 0 {
        return 0;
    }
    let units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    string::make(&String::from_utf16_lossy(&units[start..end]))
}

extern "C" fn cf_string_delete(text: Id, range: CFRange) {
    if text == 0 {
        return;
    }
    let mut units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    units.drain(start..end);
    set_mutable_units(text, &units);
}

extern "C" fn cf_string_get_character_at_index(text: Id, index: isize) -> u16 {
    if text == 0 || index < 0 {
        return 0;
    }
    utf16_units(text).get(index as usize).copied().unwrap_or(0)
}

extern "C" fn cf_string_get_characters(text: Id, range: CFRange, buffer: *mut u16) {
    if text == 0 || buffer.is_null() {
        return;
    }
    let units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    unsafe { std::ptr::copy_nonoverlapping(units[start..end].as_ptr(), buffer, end - start) };
}

extern "C" fn cf_string_get_characters_pointer(text: Id) -> *const u16 {
    if text == 0 || !string::is_string(text) {
        return std::ptr::null();
    }
    // Null means "ask for a copy", as Apple answers for text it does not hold itself.
    string::units_pointer(text).unwrap_or(std::ptr::null())
}

extern "C" fn cf_string_get_double_value(text: Id) -> f64 {
    if text == 0 {
        return 0.0;
    }
    let trimmed = string::get(text);
    let trimmed = trimmed.trim_start();
    let mut end = 0usize;
    let bytes = trimmed.as_bytes();
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end += 1;
    }
    let mut seen_dot = false;
    while end < bytes.len() {
        match bytes[end] {
            b'0'..=b'9' => end += 1,
            b'.' if !seen_dot => {
                seen_dot = true;
                end += 1;
            }
            b'e' | b'E' => {
                let mut exponent = end + 1;
                if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
                    exponent += 1;
                }
                let digits_start = exponent;
                while matches!(bytes.get(exponent), Some(b'0'..=b'9')) {
                    exponent += 1;
                }
                if exponent > digits_start {
                    end = exponent;
                }
                break;
            }
            _ => break,
        }
    }
    trimmed[..end].parse::<f64>().unwrap_or(0.0)
}

extern "C" fn cf_string_get_filesystem_representation(text: Id, buffer: *mut c_char, max_length: isize) -> bool {
    if text == 0 || buffer.is_null() || max_length <= 0 {
        return false;
    }
    let content = string::get(text);
    let bytes = content.as_bytes();
    if bytes.len() + 1 > max_length as usize {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer as *mut u8, bytes.len());
        *(buffer as *mut u8).add(bytes.len()) = 0;
    }
    true
}

extern "C" fn cf_string_get_int_value(text: Id) -> i32 {
    if text == 0 {
        return 0;
    }
    let content = string::get(text);
    let trimmed = content.trim_start();
    let mut end = 0usize;
    let bytes = trimmed.as_bytes();
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end += 1;
    }
    while matches!(bytes.get(end), Some(b'0'..=b'9')) {
        end += 1;
    }
    if end == 0 || (end == 1 && matches!(bytes[0], b'+' | b'-')) {
        return 0;
    }
    match trimmed[..end].parse::<i64>() {
        Ok(value) => value.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        Err(_) if bytes[0] == b'-' => i32::MIN,
        Err(_) => i32::MAX,
    }
}

extern "C" fn cf_string_get_maximum_size_of_filesystem_representation(text: Id) -> isize {
    if text == 0 {
        return NULL_TERMINATOR_BYTES;
    }
    let utf16_len = utf16_units(text).len() as isize;
    utf16_len.saturating_mul(FILESYSTEM_EXPANSION_FACTOR) + NULL_TERMINATOR_BYTES
}

extern "C" fn cf_string_insert(text: Id, index: isize, inserted: Id) {
    if text == 0 || inserted == 0 {
        return;
    }
    let mut units = utf16_units(text);
    let offset = (index.max(0) as usize).min(units.len());
    let more = utf16_units(inserted);
    units.splice(offset..offset, more);
    set_mutable_units(text, &units);
}

extern "C" fn cf_string_replace(text: Id, range: CFRange, replacement: Id) {
    if text == 0 {
        return;
    }
    let mut units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    let more = if replacement == 0 {
        Vec::new()
    } else {
        utf16_units(replacement)
    };
    units.splice(start..end, more);
    set_mutable_units(text, &units);
}

extern "C" fn cf_string_replace_all(text: Id, replacement: Id) {
    if text == 0 {
        return;
    }
    let more = if replacement == 0 {
        string::make("")
    } else {
        replacement
    };
    runtime::send(text, "setString:", &[more]);
}

extern "C" fn cf_string_set_external_characters_no_copy(
    text: Id,
    characters: *mut u16,
    length: isize,
    _capacity: isize,
) {
    if text == 0 {
        return;
    }
    let units = if characters.is_null() || length <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(characters, length as usize) }
    };
    set_mutable_units(text, units);
}

extern "C" fn cf_string_uppercase(text: Id, _locale: Id) {
    if text != 0 {
        let upper = runtime::send(text, "uppercaseString", &[]);
        runtime::send(text, "setString:", &[upper]);
    }
}
