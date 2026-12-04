//! CoreFoundation string (`CFString*`) and URL (`CFURL*`) C bridge functions.
//!
//! Used by `super::register` at startup and exercised by `super::core_foundation_tests`. Uses
//! `super::encodings`, `super::{allocator_frees, send_word, CFRange}`, `crate::apple::core_data`,
//! `crate::apple_objects::runtime`, `crate::apple_system::libc`, and `crate::loader::symbols`.
//!
//! Main parts, in order: variadic `CFStringAppendFormat` trampoline, `register`, test-visible
//! `CFStringGetBytes`/`CFStringCreateWithBytes` entry points, and remaining `CFString`/`CFURL`
//! C functions.

use super::encodings::{
    decoded, encode_character, encoded, CF_ASCII, CF_ISO_LATIN1, CF_MAC_ROMAN, CF_UTF16, CF_UTF32, CF_UTF8,
    CF_WINDOWS_LATIN1,
};
use super::{allocator_frees, send_word, CFRange};
use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

// `CFStringAppendFormat(string, format_options, format, ...)` variadic entry trampoline.
crate::apple_system::libc::variadic!(ios_cf_string_append_format, 3, ios_cf_string_append_format_impl);

/// Registers all `CFString*` and `CFURL*` bridge C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFStringCompare", cf_string_compare as usize);
    registry.function("CFURLCopyPathExtension", cf_url_copy_path_extension as usize);
    registry.function("CFURLCopyFileSystemPath", cf_url_copy_file_system_path as usize);
    registry.function("CFStringAppendCharacters", cf_string_append_characters as usize);
    registry.function("CFStringGetCString", cf_string_get_cstring as usize);
    registry.function("CFStringGetCStringPtr", cf_string_get_cstring_pointer as usize);
    registry.function(
        "CFStringCreateWithCharacters",
        cf_string_create_with_characters as usize,
    );
    registry.function("CFStringGetLength", cf_string_get_length as usize);
    registry.function("CFStringCreateMutable", cf_string_create_mutable as usize);
    registry.function("CFStringLowercase", cf_string_lowercase as usize);
    registry.function("CFStringAppendFormat", ios_cf_string_append_format as usize);
    registry.function("CFStringGetBytes", cf_string_get_bytes as usize);
    registry.function("CFStringCreateWithBytes", cf_string_create_with_bytes as usize);
    registry.function(
        "CFStringCreateWithBytesNoCopy",
        cf_string_create_with_bytes_no_copy as usize,
    );
}

/// Converts a UTF-16 range character by character into `encoding` (`CFStringGetBytes`).
///
/// Stops before any character that cannot fit in `room` or lacks an encoding without `loss_byte`.
/// Returns the count of converted UTF-16 units and writes the byte count to `used`.
#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn cf_string_get_bytes(
    text: Id,
    range: CFRange,
    encoding: u32,
    loss_byte: u8,
    external: bool,
    buffer: *mut u8,
    room: isize,
    used: *mut isize,
) -> isize {
    let units: Vec<u16> = if string::is_string(text) {
        unsafe { (*string::text(text)).units.clone() }
    } else {
        string::get(text).encode_utf16().collect()
    };
    let start = (range.location.max(0) as usize).min(units.len());
    let end = (start + range.length.max(0) as usize).min(units.len());
    let room = if buffer.is_null() {
        usize::MAX
    } else {
        room.max(0) as usize
    };
    let mut out = Vec::new();
    // External UTF-16/UTF-32 representations start with a BOM; without room for it, convert nothing.
    if external && matches!(encoding, CF_UTF16 | CF_UTF32) {
        out.extend(if encoding == CF_UTF16 {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFF, 0xFE, 0, 0]
        });
        if out.len() > room {
            if !used.is_null() {
                unsafe { *used = 0 };
            }
            return 0;
        }
    }
    let mut offset = start;
    while offset < end {
        let pair = (0xD800..0xDC00).contains(&units[offset])
            && offset + 1 < end
            && (0xDC00..0xE000).contains(&units[offset + 1]);
        let take = if pair { 2 } else { 1 };
        let bytes = match encode_character(&units[offset..offset + take], encoding) {
            Some(bytes) => bytes,
            None if loss_byte != 0 => vec![loss_byte],
            None => break,
        };
        if out.len() + bytes.len() > room {
            break;
        }
        out.extend(bytes);
        offset += take;
    }
    if !buffer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(out.as_ptr(), buffer, out.len()) };
    }
    if !used.is_null() {
        unsafe { *used = out.len() as isize };
    }
    (offset - start) as isize
}

/// Creates a new `CFString` by decoding raw `bytes` in `encoding`, or returns `0` if invalid.
pub(super) extern "C" fn cf_string_create_with_bytes(
    _allocator: usize,
    bytes: *const u8,
    length: isize,
    encoding: u32,
    external: bool,
) -> Id {
    let bytes = if bytes.is_null() || length <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length as usize) }
    };
    match decoded(bytes, encoding, external) {
        Some(units) => string::make(&String::from_utf16_lossy(&units)),
        None => 0,
    }
}

extern "C" fn cf_string_get_cstring(object: Id, buffer: *mut u8, size: isize, encoding: u32) -> bool {
    if object == 0 || buffer.is_null() || size <= 0 {
        return false;
    }
    let Some(bytes) = encoded(object, encoding) else {
        return false;
    };
    if bytes.len() + 1 > size as usize {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
    true
}

/// Returns a direct C-string pointer when `encoding` matches the string's UTF-8/ASCII storage.
extern "C" fn cf_string_get_cstring_pointer(object: Id, encoding: u32) -> usize {
    if object == 0 {
        return 0;
    }
    let ascii_compatible = matches!(encoding, CF_ASCII | CF_ISO_LATIN1 | CF_WINDOWS_LATIN1 | CF_MAC_ROMAN);
    if encoding == CF_UTF8 || (ascii_compatible && string::get(object).is_ascii()) {
        return runtime::send(object, "UTF8String", &[]);
    }
    0
}

extern "C" fn cf_string_create_with_characters(_allocator: usize, characters: *const u16, count: isize) -> Id {
    if characters.is_null() || count <= 0 {
        return string::make("");
    }
    let units = unsafe { std::slice::from_raw_parts(characters, count as usize) };
    string::make(&String::from_utf16_lossy(units))
}

extern "C" fn cf_string_get_length(text: Id) -> isize {
    send_word(text, "length") as isize
}

/// Creates an empty `CFMutableString` (`max_length` is treated as a hint).
extern "C" fn cf_string_create_mutable(_allocator: usize, _max_length: isize) -> Id {
    runtime::send(runtime::class_named("NSMutableString"), "string", &[])
}

extern "C" fn cf_string_lowercase(text: Id, _locale: Id) {
    if text != 0 {
        let lower = runtime::send(text, "lowercaseString", &[]);
        runtime::send(text, "setString:", &[lower]);
    }
}

#[no_mangle]
extern "C" fn ios_cf_string_append_format_impl(text: Id, _options: Id, format: Id, variadic_arguments: *const u64) {
    if text != 0 && format != 0 {
        let more = string::make(&string::format_object(format, variadic_arguments));
        runtime::send(text, "appendString:", &[more]);
    }
}

/// Copies the decoded string and immediately frees `bytes` when `deallocator` owns them.
extern "C" fn cf_string_create_with_bytes_no_copy(
    allocator: usize,
    bytes: *const u8,
    length: isize,
    encoding: u32,
    external: bool,
    deallocator: Id,
) -> Id {
    let made = cf_string_create_with_bytes(allocator, bytes, length, encoding, external);
    if made != 0 && !bytes.is_null() && allocator_frees(deallocator, "CFStringCreateWithBytesNoCopy") {
        data::game_free()(bytes as *mut u8);
    }
    made
}

/// Compares two strings using `CFStringCompareFlags` (matching `NSStringCompareOptions`).
extern "C" fn cf_string_compare(left: Id, right: Id, flags: usize) -> isize {
    runtime::send(left, "compare:options:", &[right, flags]) as isize
}

extern "C" fn cf_string_append_characters(text: Id, characters: *const u16, count: isize) {
    if characters.is_null() || count <= 0 {
        return;
    }
    let units = unsafe { std::slice::from_raw_parts(characters, count as usize) };
    let more = string::make(&String::from_utf16_lossy(units));
    runtime::send(text, "appendString:", &[more]);
}

/// Returns a newly owned path extension string, or `0` when the URL has no extension.
extern "C" fn cf_url_copy_path_extension(url: Id) -> Id {
    let extension = runtime::send(url, "pathExtension", &[]);
    if extension == 0 || string::get(extension).is_empty() {
        return 0;
    }
    string::make(&string::get(extension))
}

/// Converts a file URL's path into POSIX (`0`), HFS (`1`), or Windows (`2`) style.
extern "C" fn cf_url_copy_file_system_path(url: Id, style: i32) -> Id {
    if url == 0 || runtime::send(url, "isFileURL", &[]) as u8 == 0 {
        return 0;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    match style {
        0 => string::make(&path),
        1 => string::make(&path.trim_start_matches('/').replace('/', ":")),
        2 => string::make(&path.replace('/', "\\")),
        _ => 0,
    }
}
