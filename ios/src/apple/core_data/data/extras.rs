//! Extended `NSData` and `NSMutableData` URL I/O, search, Base64 decoding, and byte-range helpers.
//!
//! Companion module to `methods` invoked from `methods::register_methods`. Adds URL-based read and
//! write methods with error reporting, `rangeOfData:options:range:`, legacy `getBytes:`, full
//! Base64 encode/decode variants, `replaceBytesInRange:withBytes:`, and `resetBytesInRange:`.
//!
//! Uses `super::{bytes, make, methods, new_object, store}`, `super::super::{plist, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime` and `crate::apple_system::mach` blocks.
//!
//! Main parts, in order: search and decoding option constants, `register_methods`, URL I/O
//! handlers, search/Base64 handlers, and mutable byte-range handlers.

use super::super::files::give;
use super::super::string::Range;
use super::super::{plist, string};
use super::methods::{
    data_init_with_contents_of_file_options, data_with_contents_of_file_options, data_write_to_file,
    data_write_to_file_options, file_url_path,
};
use super::{bytes, make, new_object, store};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const SEARCH_BACKWARDS: usize = 1;
const SEARCH_ANCHORED: usize = 2;
const BASE64_IGNORE_UNKNOWN: usize = 1;
const NOT_FOUND: usize = isize::MAX as usize;
const URL_ERROR_NOT_CONNECTED: isize = -1009;
const COCOA_WRITE_UNKNOWN_ERROR: isize = 512;

/// Registers extended `NSData` and `NSMutableData` methods.
pub(super) fn register_methods(data_class: Class, mutable_data_class: Class) {
    class_methods(
        data_class,
        &[(
            "dataWithContentsOfURL:options:error:",
            data_with_contents_of_url_options as usize,
        )],
    );
    methods(
        data_class,
        &[
            (
                "initWithContentsOfURL:options:error:",
                data_init_with_contents_of_url_options as usize,
            ),
            ("writeToURL:atomically:", data_write_to_url as usize),
            ("writeToURL:options:error:", data_write_to_url_options as usize),
            ("getBytes:", data_get_bytes as usize),
            ("rangeOfData:options:range:", data_range_of_data as usize),
            ("enumerateByteRangesUsingBlock:", data_enumerate_byte_ranges as usize),
            ("base64Encoding", data_base64_legacy as usize),
            ("initWithBase64Encoding:", data_init_base64_legacy as usize),
            ("initWithBase64EncodedString:options:", data_init_base64_string as usize),
            ("base64EncodedDataWithOptions:", data_base64_encoded_data as usize),
            ("initWithBase64EncodedData:options:", data_init_base64_data as usize),
        ],
    );
    methods(
        mutable_data_class,
        &[
            (
                "replaceBytesInRange:withBytes:",
                data_replace_bytes_same_length as usize,
            ),
            ("resetBytesInRange:", data_reset_bytes as usize),
        ],
    );
}

fn offline_read_error(error: *mut Id) {
    give(
        error,
        extras::error(
            "NSURLErrorDomain",
            URL_ERROR_NOT_CONNECTED,
            "The Internet connection appears to be offline.",
        ),
    );
}

fn decode_base64_checked(text: &str, ignore_unknown: bool) -> Option<Vec<u8>> {
    if !ignore_unknown {
        let mut padding_seen = false;
        let mut data_chars = 0usize;
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' if !padding_seen => data_chars += 1,
                b'=' => {
                    padding_seen = true;
                    data_chars += 1;
                }
                _ => return None,
            }
        }
        if !data_chars.is_multiple_of(4) {
            return None;
        }
    }
    Some(plist::base64_decode(text))
}

extern "C" fn data_with_contents_of_url_options(
    class: Class,
    selector: Sel,
    url: Id,
    options: usize,
    error: *mut Id,
) -> Id {
    match file_url_path(url) {
        0 => {
            if url != 0 && gamebridge_offline::is_global_active() {
                let text = string::get(crate::apple_objects::runtime::send(url, "absoluteString", &[]));
                if let Some(fetched) = crate::apple::media::web::fetch_url_bytes(&text) {
                    let object = new_object(class);
                    store(object).set(&fetched);
                    return counted::autorelease(object);
                }
            }
            offline_read_error(error);
            0
        }
        path => data_with_contents_of_file_options(class, selector, path, options, error),
    }
}

extern "C" fn data_init_with_contents_of_url_options(
    this: Id,
    selector: Sel,
    url: Id,
    options: usize,
    error: *mut Id,
) -> Id {
    match file_url_path(url) {
        0 => {
            if url != 0 && gamebridge_offline::is_global_active() {
                let text = string::get(crate::apple_objects::runtime::send(url, "absoluteString", &[]));
                if let Some(fetched) = crate::apple::media::web::fetch_url_bytes(&text) {
                    store(this).set(&fetched);
                    return this;
                }
            }
            offline_read_error(error);
            counted::release(this);
            0
        }
        path => {
            let result = data_init_with_contents_of_file_options(this, selector, path, options, error);
            if result == 0 {
                counted::release(this);
            }
            result
        }
    }
}

extern "C" fn data_write_to_url(this: Id, selector: Sel, url: Id, atomically: bool) -> bool {
    let path = file_url_path(url);
    path != 0 && data_write_to_file(this, selector, path, atomically)
}

extern "C" fn data_write_to_url_options(this: Id, selector: Sel, url: Id, options: usize, error: *mut Id) -> bool {
    let path = file_url_path(url);
    if path == 0 {
        give(
            error,
            extras::error(
                "NSCocoaErrorDomain",
                COCOA_WRITE_UNKNOWN_ERROR,
                "The URL is not a writable file URL.",
            ),
        );
        return false;
    }
    data_write_to_file_options(this, selector, path, options, error)
}

extern "C" fn data_get_bytes(this: Id, _: Sel, buffer: *mut u8) {
    let all = store(this);
    if !buffer.is_null() && !all.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(all.as_slice().as_ptr(), buffer, all.len()) };
    }
}

extern "C" fn data_range_of_data(this: Id, _: Sel, target: Id, options: usize, range: string::Range) -> string::Range {
    let not_found = string::Range {
        location: NOT_FOUND,
        length: 0,
    };
    let haystack = store(this).as_slice();
    let needle = bytes(target);
    let end = range.location.saturating_add(range.length).min(haystack.len());
    let start = range.location.min(end);
    if needle.is_empty() || needle.len() > end - start {
        return not_found;
    }
    let backwards = options & SEARCH_BACKWARDS != 0;
    let anchored = options & SEARCH_ANCHORED != 0;
    let last = end - needle.len();
    let matched = match (backwards, anchored) {
        (false, true) => (haystack[start..start + needle.len()] == needle[..]).then_some(start),
        (true, true) => (haystack[last..last + needle.len()] == needle[..]).then_some(last),
        (false, false) => (start..=last).find(|&at| haystack[at..at + needle.len()] == needle[..]),
        (true, false) => (start..=last)
            .rev()
            .find(|&at| haystack[at..at + needle.len()] == needle[..]),
    };
    matched.map_or(not_found, |location| string::Range {
        location,
        length: needle.len(),
    })
}

extern "C" fn data_base64_legacy(this: Id, _: Sel) -> Id {
    string::make(&plist::base64_encode(store(this).as_slice()))
}

extern "C" fn data_init_base64_legacy(this: Id, _: Sel, text: Id) -> Id {
    let decoded = plist::base64_decode(&string::get(text));
    store(this).set(&decoded);
    this
}

extern "C" fn data_init_base64_string(this: Id, _: Sel, text: Id, options: usize) -> Id {
    let raw = string::get(text);
    match decode_base64_checked(&raw, options & BASE64_IGNORE_UNKNOWN != 0) {
        Some(decoded) => {
            store(this).set(&decoded);
            this
        }
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn data_base64_encoded_data(this: Id, _: Sel, _options: usize) -> Id {
    let encoded = plist::base64_encode(store(this).as_slice());
    counted::autorelease(make(encoded.as_bytes()))
}

extern "C" fn data_init_base64_data(this: Id, _: Sel, raw_data: Id, options: usize) -> Id {
    let raw = bytes(raw_data);
    let text = String::from_utf8_lossy(&raw);
    match decode_base64_checked(&text, options & BASE64_IGNORE_UNKNOWN != 0) {
        Some(decoded) => {
            store(this).set(&decoded);
            this
        }
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn data_replace_bytes_same_length(this: Id, _: Sel, range: string::Range, raw_bytes: *const u8) {
    // Copy the source bytes before growing storage so pointers aliasing `mutableBytes` stay valid.
    let slice_copy: Vec<u8> = if range.length == 0 {
        Vec::new()
    } else if raw_bytes.is_null() {
        vec![0; range.length]
    } else {
        unsafe { std::slice::from_raw_parts(raw_bytes, range.length) }.to_vec()
    };
    let all = store(this);
    let end = range.location.saturating_add(range.length);
    if end > all.len() {
        all.resize(end);
    }
    if range.length == 0 {
        return;
    }
    let mut updated = all.as_slice().to_vec();
    updated[range.location..end].copy_from_slice(&slice_copy);
    all.set(&updated);
}

extern "C" fn data_reset_bytes(this: Id, _: Sel, range: string::Range) {
    let all = store(this);
    let end = range.location.saturating_add(range.length);
    if end > all.len() {
        all.resize(end);
    }
    if range.length == 0 {
        return;
    }
    let mut updated = all.as_slice().to_vec();
    updated[range.location..end].fill(0);
    all.set(&updated);
}

/// Our bytes are always in one piece, so the block is called once.
extern "C" fn data_enumerate_byte_ranges(this: Id, _: Sel, block: usize) {
    let length = runtime::send(this, "length", &[]);
    if length == 0 || block == 0 {
        return;
    }
    let bytes = runtime::send(this, "bytes", &[]);
    let whole = Range { location: 0, length };
    let header = block as *const BlockHeader;
    let visit: extern "C" fn(usize, usize, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    visit(block, bytes, whole, &mut 0);
}
