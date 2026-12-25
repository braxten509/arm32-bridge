//! Extended `NSString` URL file I/O, legacy C-string accessors, and encoding metadata.
//!
//! Companion module to `encoding` wired by `encoding::register_methods`. Keeps URL-based text
//! loading/saving, deprecated single-byte C-string methods, ranged byte export, and encoding
//! inspection queries separate so both files stay well below the 600-line limit.
//!
//! Uses `super::encoding`, `super::{make, make_in, string_class_for, units, Range}`,
//! `crate::apple::shared::object::{class_methods, methods}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: encoding table constant, `register_methods`, URL file helpers, legacy
//! C-string accessors, and encoding capability queries.

use super::encoding::{
    can_encode, cstring_using, decode, detected_text, encode, get_cstring, init_with_contents_encoding,
    init_with_contents_used, write_to_file_encoding, NS_ASCII, NS_ISO_LATIN1, NS_MAC_ROMAN, NS_UTF16, NS_UTF16_LE,
    NS_UTF32, NS_UTF32_LE, NS_UTF8, NS_WINDOWS_LATIN1,
};
use super::{make, make_in, make_units, string_class_for, units, Range};
use crate::apple::core_data::files::{file_error, give, Doing};
use crate::apple::core_data::{collections, data};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const AVAILABLE_ENCODINGS: [usize; 9] = [
    NS_ASCII,
    NS_UTF8,
    NS_ISO_LATIN1,
    NS_WINDOWS_LATIN1,
    NS_MAC_ROMAN,
    NS_UTF16,
    NS_UTF16_LE,
    NS_UTF32,
    0,
];

/// `NSStringEncodingDetectionSuggestedEncodingsKey`.
const SUGGESTED_ENCODINGS: &str = "NSStringEncodingDetectionSuggestedEncodingsKey";

/// Registers extended URL reading/writing, legacy C-string, and encoding metadata selectors.
pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("initWithContentsOfFile:", init_with_contents_file as usize),
            ("initWithContentsOfURL:", init_with_contents_url as usize),
            (
                "initWithContentsOfURL:encoding:error:",
                init_with_contents_url_encoding as usize,
            ),
            (
                "initWithContentsOfURL:usedEncoding:error:",
                init_with_contents_url_used as usize,
            ),
            ("writeToURL:atomically:encoding:error:", write_to_url_encoding as usize),
            ("writeToURL:atomically:", write_to_url as usize),
            ("cString", legacy_cstring as usize),
            ("lossyCString", legacy_cstring as usize),
            ("cStringLength", legacy_cstring_length as usize),
            ("getCString:", get_legacy_cstring as usize),
            ("getCString:maxLength:", get_legacy_cstring_max as usize),
            (
                "getCString:maxLength:range:remainingRange:",
                get_legacy_cstring_range as usize,
            ),
            (
                "getBytes:maxLength:usedLength:encoding:options:range:remainingRange:",
                get_bytes_range as usize,
            ),
            (
                "getFileSystemRepresentation:maxLength:",
                get_file_system_representation as usize,
            ),
            ("canBeConvertedToEncoding:", can_be_converted as usize),
            ("fastestEncoding", fastest_encoding as usize),
            ("smallestEncoding", smallest_encoding as usize),
            ("maximumLengthOfBytesUsingEncoding:", maximum_length_of_bytes as usize),
        ],
    );
    class_methods(
        string,
        &[
            ("availableStringEncodings", available_string_encodings as usize),
            ("localizedNameOfStringEncoding:", localized_name_of_encoding as usize),
            ("stringWithContentsOfURL:", with_contents_url as usize),
            (
                "stringEncodingForData:encodingOptions:convertedString:usedLossyConversion:",
                encoding_for_data as usize,
            ),
            (
                "stringWithContentsOfURL:encoding:error:",
                with_contents_url_encoding as usize,
            ),
            (
                "stringWithContentsOfURL:usedEncoding:error:",
                with_contents_url_used as usize,
            ),
        ],
    );
}

/// Finds out how bytes are to be read as text. Of the options only the suggested encodings count.
extern "C" fn encoding_for_data(
    _class: Class,
    _: Sel,
    bytes: Id,
    options: Id,
    converted: *mut Id,
    is_lossy: *mut bool,
) -> usize {
    let bytes = data::bytes(bytes);
    let marked = [&[0xFF, 0xFE][..], &[0xFE, 0xFF], &[0xEF, 0xBB, 0xBF]]
        .iter()
        .any(|mark| bytes.starts_with(mark));
    let suggested = match options {
        0 => 0,
        options => collections::dictionary_get(options, make(SUGGESTED_ENCODINGS)),
    };
    let suggested = if suggested == 0 || marked {
        Vec::new()
    } else {
        collections::array_items(suggested)
    };
    let found = suggested
        .into_iter()
        .map(|number| collections::number_as_i64(number) as usize)
        .find_map(|encoding| Some((decode(&bytes, encoding)?, encoding)))
        .or_else(|| detected_text(&bytes));
    if !is_lossy.is_null() {
        unsafe { *is_lossy = false };
    }
    let (text, encoding) = found.map_or((0, 0), |(text, encoding)| {
        (counted::autorelease(make_units(text)), encoding)
    });
    give(converted, text);
    encoding
}

fn file_url_path(url: Id) -> Id {
    if url == 0 || !runtime::responds(url, "isFileURL") || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return 0;
    }
    runtime::send(url, "path", &[])
}

extern "C" fn available_string_encodings(_class: Class, _: Sel) -> *const usize {
    AVAILABLE_ENCODINGS.as_ptr()
}

extern "C" fn localized_name_of_encoding(_class: Class, _: Sel, encoding: usize) -> Id {
    let label = match encoding {
        NS_ASCII => "Western (ASCII)",
        NS_UTF8 => "Unicode (UTF-8)",
        NS_ISO_LATIN1 => "Western (ISO Latin 1)",
        NS_WINDOWS_LATIN1 => "Western (Windows Latin 1)",
        NS_MAC_ROMAN => "Western (Mac OS Roman)",
        NS_UTF16 | NS_UTF16_LE => "Unicode (UTF-16)",
        NS_UTF32 | NS_UTF32_LE => "Unicode (UTF-32)",
        _ => "Unicode",
    };
    make(label)
}

extern "C" fn init_with_contents_file(this: Id, selector: Sel, path: Id) -> Id {
    init_with_contents_used(this, selector, path, std::ptr::null_mut(), std::ptr::null_mut())
}

/// The error for a link that leads to no file.
fn no_file() -> Id {
    file_error(Doing::Reading, "", &std::io::ErrorKind::NotFound.into())
}

extern "C" fn init_with_contents_url(this: Id, selector: Sel, url: Id) -> Id {
    let path = file_url_path(url);
    if path == 0 {
        return 0;
    }
    init_with_contents_file(this, selector, path)
}

extern "C" fn init_with_contents_url_encoding(this: Id, selector: Sel, url: Id, encoding: usize, error: *mut Id) -> Id {
    let path = file_url_path(url);
    if path == 0 {
        give(error, no_file());
        return 0;
    }
    init_with_contents_encoding(this, selector, path, encoding, error)
}

extern "C" fn init_with_contents_url_used(this: Id, selector: Sel, url: Id, used: *mut usize, error: *mut Id) -> Id {
    let path = file_url_path(url);
    if path == 0 {
        give(error, no_file());
        return 0;
    }
    init_with_contents_used(this, selector, path, used, error)
}

extern "C" fn with_contents_url(class: Class, selector: Sel, url: Id) -> Id {
    init_with_contents_url(make_in(string_class_for(class), ""), selector, url)
}

extern "C" fn with_contents_url_encoding(class: Class, selector: Sel, url: Id, encoding: usize, error: *mut Id) -> Id {
    init_with_contents_url_encoding(make_in(string_class_for(class), ""), selector, url, encoding, error)
}

extern "C" fn with_contents_url_used(class: Class, selector: Sel, url: Id, used: *mut usize, error: *mut Id) -> Id {
    init_with_contents_url_used(make_in(string_class_for(class), ""), selector, url, used, error)
}

extern "C" fn write_to_url_encoding(
    this: Id,
    selector: Sel,
    url: Id,
    atomically: u8,
    encoding: usize,
    error: *mut Id,
) -> bool {
    let path = file_url_path(url);
    path != 0 && write_to_file_encoding(this, selector, path, atomically, encoding, error)
}

extern "C" fn write_to_url(this: Id, selector: Sel, url: Id, atomically: u8) -> bool {
    write_to_url_encoding(this, selector, url, atomically, NS_UTF8, std::ptr::null_mut())
}

extern "C" fn legacy_cstring(this: Id, selector: Sel) -> usize {
    cstring_using(this, selector, NS_MAC_ROMAN)
}

extern "C" fn legacy_cstring_length(this: Id, _: Sel) -> usize {
    encode(&units(this), NS_MAC_ROMAN).len()
}

extern "C" fn get_legacy_cstring(this: Id, _: Sel, buffer: *mut u8) {
    if buffer.is_null() {
        return;
    }
    let bytes = encode(&units(this), NS_MAC_ROMAN);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
}

extern "C" fn get_legacy_cstring_max(this: Id, _: Sel, buffer: *mut u8, max_length: usize) {
    if buffer.is_null() {
        return;
    }
    let bytes = encode(&units(this), NS_MAC_ROMAN);
    let copy = bytes.len().min(max_length);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, copy);
        *buffer.add(copy) = 0;
    }
}

extern "C" fn get_legacy_cstring_range(
    this: Id,
    _: Sel,
    buffer: *mut u8,
    max_length: usize,
    range: Range,
    remaining: *mut Range,
) {
    let all = units(this);
    let end = range.location.saturating_add(range.length).min(all.len());
    let start = range.location.min(end);
    let bytes = encode(&all[start..end], NS_MAC_ROMAN);
    let copy = bytes.len().min(max_length);
    if !buffer.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, copy);
            *buffer.add(copy) = 0;
        }
    }
    if !remaining.is_null() {
        let consumed = copy.min(end - start);
        unsafe {
            *remaining = Range {
                location: start + consumed,
                length: (end - start) - consumed,
            };
        }
    }
}

#[allow(clippy::too_many_arguments)]
extern "C" fn get_bytes_range(
    this: Id,
    _: Sel,
    buffer: *mut u8,
    max_length: usize,
    used_length: *mut usize,
    encoding: usize,
    _options: usize,
    range: Range,
    remaining: *mut Range,
) -> bool {
    let all = units(this);
    let end = range.location.saturating_add(range.length).min(all.len());
    let start = range.location.min(end);
    let mut consumed = 0usize;
    let mut encoded = Vec::new();
    let mut index = start;
    while index < end {
        let width = if (0xD800..0xDC00).contains(&all[index])
            && index + 1 < end
            && (0xDC00..0xE000).contains(&all[index + 1])
        {
            2
        } else {
            1
        };
        let step = encode(&all[index..index + width], encoding);
        if !buffer.is_null() && encoded.len() + step.len() > max_length {
            break;
        }
        encoded.extend_from_slice(&step);
        consumed += width;
        index += width;
    }
    if !buffer.is_null() && !encoded.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(encoded.as_ptr(), buffer, encoded.len()) };
    }
    if !used_length.is_null() {
        unsafe { *used_length = encoded.len() };
    }
    if !remaining.is_null() {
        unsafe {
            *remaining = Range {
                location: start + consumed,
                length: (end - start) - consumed,
            };
        }
    }
    consumed > 0 || start == end
}

extern "C" fn get_file_system_representation(this: Id, selector: Sel, buffer: *mut u8, max_length: usize) -> bool {
    if buffer.is_null() || max_length == 0 {
        return false;
    }
    get_cstring(this, selector, buffer, max_length, NS_UTF8)
}

extern "C" fn can_be_converted(this: Id, _: Sel, encoding: usize) -> bool {
    can_encode(&units(this), encoding)
}

extern "C" fn fastest_encoding(_this: Id, _: Sel) -> usize {
    NS_UTF16
}

extern "C" fn smallest_encoding(this: Id, _: Sel) -> usize {
    if units(this).iter().all(|&unit| unit <= 0x7F) {
        NS_ASCII
    } else {
        NS_UTF16
    }
}

extern "C" fn maximum_length_of_bytes(this: Id, _: Sel, encoding: usize) -> usize {
    let count = units(this).len();
    match encoding {
        NS_ASCII | NS_ISO_LATIN1 | NS_WINDOWS_LATIN1 | NS_MAC_ROMAN => count,
        NS_UTF16 | NS_UTF16_LE => count.saturating_mul(2),
        NS_UTF32 | NS_UTF32_LE => count.saturating_mul(4),
        _ => count.saturating_mul(3),
    }
}
