//! Objective-C class, initializer, reference-counting, and mutation methods for `NSData`.
//!
//! Used by `super::register` to wire `NSData` and `NSMutableData` selectors and by
//! `super::keeps_our_storage` to recognize our `-length` implementation. Uses sibling `plist` and
//! `string`, `apple::services::extras`, `apple::shared::{counted, object}`, `apple_objects::runtime`,
//! and `loader::report`.
//!
//! Main parts, in order: file-error and write-option constants, `register_methods`, `data_length`,
//! convenience constructors, initializers, reference counting, instance/mutable methods, and file
//! I/O helpers.

use super::super::{plist, string};
use super::storage::slice;
use super::{bytes, clean_up, game_free, is_data, make, mutable_class, new_object, store, take_over};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::report;

const WRITE_OPTION_ATOMIC: usize = 1;
const WRITE_OPTION_WITHOUT_OVERWRITING: usize = 2;
const COCOA_FILE_NO_SUCH_FILE_ERROR: isize = 4;
const COCOA_READ_UNKNOWN_ERROR: isize = 256;
const COCOA_READ_NO_PERMISSION_ERROR: isize = 257;
const COCOA_READ_NO_SUCH_FILE_ERROR: isize = 260;
const COCOA_WRITE_UNKNOWN_ERROR: isize = 512;
const COCOA_WRITE_NO_PERMISSION_ERROR: isize = 513;
const COCOA_WRITE_FILE_EXISTS_ERROR: isize = 516;

/// Registers all `NSData` and `NSMutableData` class and instance Objective-C methods.
pub(super) fn register_methods(data_class: Class, mutable_data_class: Class) {
    class_methods(
        data_class,
        &[
            ("alloc", data_alloc as usize),
            ("allocWithZone:", data_alloc_with_zone as usize),
            ("data", data_empty as usize),
            ("dataWithBytes:length:", data_with_bytes as usize),
            ("dataWithBytesNoCopy:length:", data_with_bytes_no_copy as usize),
            (
                "dataWithBytesNoCopy:length:freeWhenDone:",
                data_with_bytes_no_copy_free as usize,
            ),
            ("dataWithContentsOfFile:", data_with_contents_of_file as usize),
            // The old name: iOS maps the file, a plain read gives the same bytes.
            ("dataWithContentsOfMappedFile:", data_with_contents_of_file as usize),
            ("dataWithContentsOfURL:", data_with_contents_of_url as usize),
            ("dataWithData:", data_with_data as usize),
            (
                "dataWithContentsOfFile:options:error:",
                data_with_contents_of_file_options as usize,
            ),
        ],
    );
    methods(
        data_class,
        &[
            ("initWithBytes:length:", data_init_with_bytes as usize),
            ("initWithBytesNoCopy:length:", data_init_with_bytes_no_copy as usize),
            (
                "initWithBytesNoCopy:length:freeWhenDone:",
                data_init_with_bytes_no_copy_free as usize,
            ),
            ("initWithData:", data_init_with_data as usize),
            ("initWithContentsOfFile:", data_init_with_contents_of_file as usize),
            (
                "initWithContentsOfMappedFile:",
                data_init_with_contents_of_file as usize,
            ),
            ("initWithContentsOfURL:", data_init_with_contents_of_url as usize),
            ("retain", data_retain as usize),
            ("release", data_release as usize),
            ("autorelease", data_autorelease as usize),
            ("retainCount", data_retain_count as usize),
            ("dealloc", data_dealloc as usize),
            ("bytes", data_bytes as usize),
            ("length", data_length as usize),
            ("base64EncodedStringWithOptions:", data_base64 as usize),
            ("writeToFile:atomically:", data_write_to_file as usize),
            ("copyWithZone:", data_copy as usize),
            ("mutableCopyWithZone:", data_mutable_copy as usize),
            ("isEqual:", data_is_equal as usize),
            ("isEqualToData:", data_is_equal as usize),
            (
                "initWithContentsOfFile:options:error:",
                data_init_with_contents_of_file_options as usize,
            ),
            ("writeToFile:options:error:", data_write_to_file_options as usize),
            ("subdataWithRange:", data_subdata as usize),
            ("getBytes:length:", data_get_bytes_length as usize),
            ("getBytes:range:", data_get_bytes_range as usize),
        ],
    );
    class_methods(
        mutable_data_class,
        &[
            ("dataWithCapacity:", data_with_capacity as usize),
            ("dataWithLength:", data_with_length as usize),
        ],
    );
    methods(
        mutable_data_class,
        &[
            ("initWithCapacity:", data_init_with_capacity as usize),
            ("initWithLength:", data_init_with_length as usize),
            ("appendBytes:length:", data_append_bytes as usize),
            ("appendData:", data_append_data as usize),
            ("setLength:", data_set_length as usize),
            ("setData:", data_set_data as usize),
            ("mutableBytes", data_mutable_bytes as usize),
            ("increaseLengthBy:", data_increase_length as usize),
            ("replaceBytesInRange:withBytes:length:", data_replace_bytes as usize),
        ],
    );
    super::extras::register_methods(data_class, mutable_data_class);
}

pub(super) extern "C" fn data_length(this: Id, _: Sel) -> usize {
    store(this).len()
}

// ----- class methods: autoreleased, as on Apple -----

extern "C" fn data_empty(class: Class, _: Sel) -> Id {
    counted::autorelease(new_object(class))
}

extern "C" fn data_with_bytes(class: Class, _: Sel, raw_bytes: *const u8, length: usize) -> Id {
    let object = new_object(class);
    store(object).set(unsafe { slice(raw_bytes, length) });
    counted::autorelease(object)
}

/// Takes ownership of `raw_bytes`, freeing them on final release (`freeWhenDone:YES`).
extern "C" fn data_with_bytes_no_copy(class: Class, selector: Sel, raw_bytes: *const u8, length: usize) -> Id {
    data_with_bytes_no_copy_free(class, selector, raw_bytes, length, true)
}

extern "C" fn data_with_bytes_no_copy_free(
    class: Class,
    _: Sel,
    raw_bytes: *const u8,
    length: usize,
    free_when_done: bool,
) -> Id {
    let object = new_object(class);
    take_over(object, raw_bytes, length, free_when_done.then(game_free));
    counted::autorelease(object)
}

extern "C" fn data_with_contents_of_file(class: Class, _: Sel, path: Id) -> Id {
    match std::fs::read(paths::host_path_string(&string::get(path))) {
        Ok(file_bytes) => {
            let object = new_object(class);
            store(object).set(&file_bytes);
            counted::autorelease(object)
        }
        Err(_) => 0,
    }
}

/// Returns the local path for a file URL, or `0` for non-file URLs (offline device behavior).
pub(super) fn file_url_path(url: Id) -> Id {
    if url == 0 || !runtime::responds(url, "isFileURL") || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return 0;
    }
    runtime::send(url, "path", &[])
}

extern "C" fn data_with_contents_of_url(class: Class, selector: Sel, url: Id) -> Id {
    match file_url_path(url) {
        0 => {
            if url != 0 && gamebridge_offline::is_global_active() {
                let text = string::get(runtime::send(url, "absoluteString", &[]));
                if let Some(fetched) = crate::apple::media::web::fetch_url_bytes(&text) {
                    let object = new_object(class);
                    store(object).set(&fetched);
                    return counted::autorelease(object);
                }
            }
            0
        }
        path => data_with_contents_of_file(class, selector, path),
    }
}

extern "C" fn data_init_with_contents_of_url(this: Id, selector: Sel, url: Id) -> Id {
    match file_url_path(url) {
        0 => {
            if url != 0 && gamebridge_offline::is_global_active() {
                let text = string::get(runtime::send(url, "absoluteString", &[]));
                if let Some(fetched) = crate::apple::media::web::fetch_url_bytes(&text) {
                    store(this).set(&fetched);
                    return this;
                }
            }
            counted::release(this);
            0
        }
        path => data_init_with_contents_of_file(this, selector, path),
    }
}

extern "C" fn data_with_capacity(class: Class, _: Sel, capacity: usize) -> Id {
    let object = new_object(class);
    store(object).reserve(capacity);
    counted::autorelease(object)
}

extern "C" fn data_with_length(class: Class, _: Sel, length: usize) -> Id {
    let object = new_object(class);
    store(object).resize(length);
    counted::autorelease(object)
}

extern "C" fn data_with_data(class: Class, _: Sel, other: Id) -> Id {
    let object = new_object(class);
    store(object).set(&bytes(other));
    counted::autorelease(object)
}

/// Allocates a `+1` owned `NSData` or `NSMutableData` instance.
extern "C" fn data_alloc(class: Class, _: Sel) -> Id {
    new_object(class)
}

extern "C" fn data_alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    new_object(class)
}

// ----- initializers (on an alloc'd object; a failed one releases it) -----

extern "C" fn data_init_with_bytes(this: Id, _: Sel, raw_bytes: *const u8, length: usize) -> Id {
    store(this).set(unsafe { slice(raw_bytes, length) });
    this
}

extern "C" fn data_init_with_bytes_no_copy(this: Id, selector: Sel, raw_bytes: *const u8, length: usize) -> Id {
    data_init_with_bytes_no_copy_free(this, selector, raw_bytes, length, true)
}

extern "C" fn data_init_with_bytes_no_copy_free(
    this: Id,
    _: Sel,
    raw_bytes: *const u8,
    length: usize,
    free_when_done: bool,
) -> Id {
    take_over(this, raw_bytes, length, free_when_done.then(game_free));
    this
}

extern "C" fn data_init_with_contents_of_file(this: Id, _: Sel, path: Id) -> Id {
    match std::fs::read(paths::host_path_string(&string::get(path))) {
        Ok(file_bytes) => {
            store(this).set(&file_bytes);
            this
        }
        Err(_) => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn data_init_with_data(this: Id, _: Sel, other: Id) -> Id {
    let copy = bytes(other);
    store(this).set(&copy);
    this
}

extern "C" fn data_init_with_capacity(this: Id, _: Sel, capacity: usize) -> Id {
    store(this).reserve(capacity);
    this
}

extern "C" fn data_init_with_length(this: Id, _: Sel, length: usize) -> Id {
    store(this).resize(length);
    this
}

// ----- reference counting -----

extern "C" fn data_retain(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn data_release(this: Id, _: Sel) {
    counted::root_release(this)
}

extern "C" fn data_autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn data_retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

/// Frees backing bytes for game subclasses calling `[super dealloc]`.
extern "C" fn data_dealloc(this: Id, _: Sel) {
    if !counted::is_tracked(this) {
        clean_up(this);
    }
}

// ----- instance methods -----

extern "C" fn data_bytes(this: Id, _: Sel) -> *const u8 {
    store(this).pointer()
}

/// `-base64EncodedStringWithOptions:` (no line breaks; options ignored).
extern "C" fn data_base64(this: Id, _: Sel, _options: usize) -> Id {
    string::make(&plist::base64_encode(store(this).as_slice()))
}

pub(super) extern "C" fn data_write_to_file(this: Id, _: Sel, path: Id, _atomically: bool) -> bool {
    let path = string::get(path);
    let temporary = format!("{path}.part");
    std::fs::write(&temporary, store(this).as_slice())
        .and_then(|_| std::fs::rename(&temporary, &path))
        .is_ok()
}

extern "C" fn data_copy(this: Id, _: Sel, _zone: usize) -> Id {
    make(store(this).as_slice())
}

extern "C" fn data_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = new_object(mutable_class());
    store(object).set(store(this).as_slice());
    object
}

extern "C" fn data_is_equal(this: Id, _: Sel, other: Id) -> bool {
    is_data(other) && bytes(this) == bytes(other)
}

extern "C" fn data_append_bytes(this: Id, _: Sel, raw_bytes: *const u8, length: usize) {
    store(this).extend(unsafe { slice(raw_bytes, length) });
}

extern "C" fn data_append_data(this: Id, _: Sel, other: Id) {
    let extra = bytes(other);
    store(this).extend(&extra);
}

extern "C" fn data_set_length(this: Id, _: Sel, length: usize) {
    store(this).resize(length);
}

/// `-setData:`: replaces the receiver's bytes with a copy of `other`.
extern "C" fn data_set_data(this: Id, _: Sel, other: Id) {
    let replacement = bytes(other);
    let backing = store(this);
    backing.resize(0);
    backing.extend(&replacement);
}

extern "C" fn data_mutable_bytes(this: Id, _: Sel) -> *mut u8 {
    store(this).pointer()
}

extern "C" fn data_subdata(this: Id, _: Sel, range: string::Range) -> Id {
    let all = store(this);
    let end = range.location.saturating_add(range.length);
    if end > all.len() {
        crate::log!(
            "STOP: subdataWithRange: {}..{end} is past the end ({} bytes)",
            range.location,
            all.len()
        );
        report::finish(1);
    }
    make(&all.as_slice()[range.location..end])
}

extern "C" fn data_get_bytes_length(this: Id, _: Sel, buffer: *mut u8, length: usize) {
    let all = store(this);
    let count = length.min(all.len());
    if !buffer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(all.as_slice().as_ptr(), buffer, count) };
    }
}

extern "C" fn data_get_bytes_range(this: Id, _: Sel, buffer: *mut u8, range: string::Range) {
    let all = store(this);
    let start = range.location.min(all.len());
    let end = range.location.saturating_add(range.length).min(all.len());
    if !buffer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(all.as_slice()[start..end].as_ptr(), buffer, end - start) };
    }
}

extern "C" fn data_increase_length(this: Id, _: Sel, extra: usize) {
    let all = store(this);
    let Some(length) = all.len().checked_add(extra) else {
        // Apple raises: no data can be that long.
        crate::log!(
            "STOP: increaseLengthBy: {extra} more bytes than {} overflows the length",
            all.len()
        );
        report::finish(1);
    };
    all.resize(length);
}

/// Replaces `range` with `length` bytes from `raw_bytes`, growing or shrinking to fit.
extern "C" fn data_replace_bytes(this: Id, _: Sel, range: string::Range, raw_bytes: *const u8, length: usize) {
    let all = store(this);
    let start = range.location.min(all.len());
    let end = range.location.saturating_add(range.length);
    if end > all.len() {
        all.resize(end);
    }
    let replacement: Vec<u8> = if raw_bytes.is_null() {
        vec![0; length]
    } else {
        unsafe { std::slice::from_raw_parts(raw_bytes, length) }.to_vec()
    };
    let mut joined = all.as_slice()[..start].to_vec();
    joined.extend_from_slice(&replacement);
    joined.extend_from_slice(&all.as_slice()[end..]);
    all.set(&joined);
}

/// Translates a host I/O error into its Cocoa `NSCocoaErrorDomain` file error code.
pub(in crate::apple::core_data) fn file_error(error: &std::io::Error, path: &str, writing: bool) -> Id {
    let code = match (error.kind(), writing) {
        (std::io::ErrorKind::NotFound, false) => COCOA_READ_NO_SUCH_FILE_ERROR,
        (std::io::ErrorKind::PermissionDenied, false) => COCOA_READ_NO_PERMISSION_ERROR,
        (_, false) => COCOA_READ_UNKNOWN_ERROR,
        (std::io::ErrorKind::NotFound, true) => COCOA_FILE_NO_SUCH_FILE_ERROR,
        (std::io::ErrorKind::PermissionDenied, true) => COCOA_WRITE_NO_PERMISSION_ERROR,
        (_, true) => COCOA_WRITE_UNKNOWN_ERROR,
    };
    extras::error(
        "NSCocoaErrorDomain",
        code,
        &format!(
            "The file “{}” couldn’t be {}.",
            path.rsplit('/').next().unwrap_or(path),
            if writing { "saved" } else { "opened" }
        ),
    )
}

pub(super) fn set_error(output: *mut Id, error: Id) {
    if !output.is_null() {
        unsafe { *output = error };
    }
}

pub(super) extern "C" fn data_with_contents_of_file_options(
    class: Class,
    _: Sel,
    path: Id,
    _options: usize,
    error: *mut Id,
) -> Id {
    let text = string::get(path);
    match std::fs::read(paths::host_path_string(&text)) {
        Ok(file_bytes) => {
            let object = new_object(class);
            store(object).set(&file_bytes);
            counted::autorelease(object)
        }
        Err(io_error) => {
            set_error(error, file_error(&io_error, &text, false));
            0
        }
    }
}

pub(super) extern "C" fn data_init_with_contents_of_file_options(
    this: Id,
    _: Sel,
    path: Id,
    _options: usize,
    error: *mut Id,
) -> Id {
    let text = string::get(path);
    match std::fs::read(paths::host_path_string(&text)) {
        Ok(file_bytes) => {
            store(this).set(&file_bytes);
            this
        }
        Err(io_error) => {
            set_error(error, file_error(&io_error, &text, false));
            0
        }
    }
}

/// Writes data to `path`, honoring `NSDataWritingAtomic` (1) and `NSDataWritingWithoutOverwriting` (2).
pub(super) extern "C" fn data_write_to_file_options(
    this: Id,
    _: Sel,
    path: Id,
    options: usize,
    error: *mut Id,
) -> bool {
    let path = string::get(path);
    if options & WRITE_OPTION_WITHOUT_OVERWRITING != 0 && std::path::Path::new(&path).exists() {
        set_error(
            error,
            extras::error(
                "NSCocoaErrorDomain",
                COCOA_WRITE_FILE_EXISTS_ERROR,
                "The file already exists.",
            ),
        );
        return false;
    }
    let result = if options & WRITE_OPTION_ATOMIC != 0 {
        let temporary = format!("{path}.part");
        std::fs::write(&temporary, store(this).as_slice()).and_then(|_| std::fs::rename(&temporary, &path))
    } else {
        std::fs::write(&path, store(this).as_slice())
    };
    match result {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, file_error(&io_error, &path, true));
            false
        }
    }
}
