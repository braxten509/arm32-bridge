//! Extended `NSURL` resource-value lookup, bookmark encoding, and path-variant methods.
//!
//! Companion module called by `super::urls::register` so `urls.rs` stays under the file-size
//! limit while exposing Apple's iOS 6.1 `NSURL` resource and bookmark selectors.
//!
//! Uses `super::{dates, error, urls}`, `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::shared::{counted, object, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: epoch/error constants and resource cache, `register`, filesystem resource
//! lookup helper, and Objective-C resource, security-scope, and bookmark handlers.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use super::urls::{file_url, url, url_is_file, url_path, url_text};
use super::{dates, error};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const APPLE_EPOCH_OFFSET_SECONDS: f64 = 978_307_200.0;
const FILE_NO_SUCH_FILE_ERROR: isize = 260;

static RESOURCE_VALUES: Mutex<Option<HashMap<(String, String), Id>>> = Mutex::new(None);

/// Attaches extended `NSURL` resource-value, security-scope, and bookmark methods.
pub(super) fn register(url_class: Class) {
    class_methods(
        url_class,
        &[
            (
                "URLByResolvingBookmarkData:options:relativeToURL:bookmarkDataIsStale:error:",
                url_by_resolving_bookmark as usize,
            ),
            (
                "resourceValuesForKeys:fromBookmarkData:",
                url_resources_from_bookmark as usize,
            ),
            ("writeBookmarkData:toURL:options:error:", url_write_bookmark as usize),
            ("bookmarkDataWithContentsOfURL:error:", url_bookmark_contents as usize),
        ],
    );
    methods(
        url_class,
        &[
            (
                "initByResolvingBookmarkData:options:relativeToURL:bookmarkDataIsStale:error:",
                url_init_resolving_bookmark as usize,
            ),
            ("checkResourceIsReachableAndReturnError:", url_check_reachable as usize),
            ("fileSystemRepresentation", url_file_text as usize),
            ("getFileSystemRepresentation:maxLength:", url_copy_file_text as usize),
            ("getResourceValue:forKey:error:", url_get_resource_value as usize),
            ("resourceValuesForKeys:error:", url_resource_values as usize),
            ("setResourceValue:forKey:error:", url_set_resource_value as usize),
            ("setResourceValues:error:", url_set_resource_values as usize),
            (
                "startAccessingSecurityScopedResource",
                url_start_security_scope as usize,
            ),
            ("stopAccessingSecurityScopedResource", stubs::return_nothing as usize),
            (
                "bookmarkDataWithOptions:includingResourceValuesForKeys:relativeToURL:error:",
                url_bookmark_data as usize,
            ),
        ],
    );
}

/// The path as C text, for the file calls.
extern "C" fn url_file_text(this: Id, _: Sel) -> usize {
    match runtime::send(this, "path", &[]) {
        0 => 0,
        path => runtime::send(path, "fileSystemRepresentation", &[]),
    }
}

extern "C" fn url_copy_file_text(this: Id, _: Sel, out: usize, room: usize) -> bool {
    let path = runtime::send(this, "path", &[]);
    path != 0 && runtime::send(path, "getFileSystemRepresentation:maxLength:", &[out, room]) & 0xFF != 0
}

fn missing_error(error_out: *mut Id, message: &str) {
    if !error_out.is_null() {
        unsafe { *error_out = error("NSCocoaErrorDomain", FILE_NO_SUCH_FILE_ERROR, message) };
    }
}

fn resource_value_for(this: Id, key_name: &str) -> Option<Id> {
    // A base link may be the game's own class, so its text is asked for before taking the lock.
    let cache_key = (url_text(this), key_name.to_string());
    if let Some(cached) = RESOURCE_VALUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&cache_key).copied())
    {
        return Some(cached);
    }
    if !url_is_file(this, 0) {
        return None;
    }
    let path_text = string::get(url_path(this, 0));
    let path = Path::new(&path_text);
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let to_date = |time: std::time::SystemTime| -> Id {
        let unix = time
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs_f64())
            .unwrap_or(0.0);
        dates::date(unix - APPLE_EPOCH_OFFSET_SECONDS)
    };
    let access_ok = |mode: libc::c_int| -> bool {
        std::ffi::CString::new(path_text.as_str())
            .is_ok_and(|cstring| unsafe { libc::access(cstring.as_ptr(), mode) == 0 })
    };
    match key_name {
        "NSURLIsDirectoryKey" => Some(collections::number_bool(metadata.is_dir())),
        "NSURLIsRegularFileKey" => Some(collections::number_bool(metadata.is_file())),
        "NSURLIsSymbolicLinkKey" => Some(collections::number_bool(metadata.file_type().is_symlink())),
        "NSURLFileSizeKey" => Some(collections::number_int(metadata.len() as i64)),
        "NSURLDirectoryEntryCountKey" => {
            let inside = std::fs::read_dir(path).ok()?.count();
            Some(collections::number_int(inside as i64))
        }
        "NSURLContentModificationDateKey" => metadata.modified().ok().map(to_date),
        "NSURLCreationDateKey" => metadata.created().or_else(|_| metadata.modified()).ok().map(to_date),
        "NSURLNameKey" | "NSURLLocalizedNameKey" => path.file_name().map(|name| string::make(&name.to_string_lossy())),
        "NSURLIsHiddenKey" => Some(collections::number_bool(
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.')),
        )),
        "NSURLIsReadableKey" => Some(collections::number_bool(access_ok(libc::R_OK))),
        "NSURLIsWritableKey" => Some(collections::number_bool(access_ok(libc::W_OK))),
        "NSURLIsExecutableKey" => Some(collections::number_bool(access_ok(libc::X_OK))),
        "NSURLParentDirectoryURLKey" => path
            .parent()
            .map(|parent| file_url(&parent.to_string_lossy(), Some(true))),
        "NSURLIsUbiquitousItemKey" | "NSURLIsExcludedFromBackupKey" => Some(collections::number_bool(false)),
        _ => None,
    }
}

extern "C" fn url_set_resource_value(this: Id, _: Sel, value: Id, key: Id, _error: *mut Id) -> bool {
    if key == 0 {
        return false;
    }
    let cache_key = (url_text(this), string::get(key));
    if value != 0 {
        counted::keep(value);
    }
    let previous = {
        let mut guard = RESOURCE_VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if value != 0 {
            table.insert(cache_key, value)
        } else {
            table.remove(&cache_key)
        }
    };
    if let Some(old) = previous {
        if old != 0 {
            counted::release(old);
        }
    }
    true
}

pub(super) extern "C" fn url_check_reachable(this: Id, _: Sel, error_out: *mut Id) -> bool {
    let reachable = url_is_file(this, 0) && Path::new(&string::get(url_path(this, 0))).exists();
    if !reachable {
        missing_error(error_out, &format!("resource not reachable: {}", url_text(this)));
    }
    reachable
}

extern "C" fn url_get_resource_value(this: Id, _: Sel, value_out: *mut Id, key: Id, error_out: *mut Id) -> bool {
    if key == 0 {
        return false;
    }
    let key_name = string::get(key);
    if url_is_file(this, 0) && !Path::new(&string::get(url_path(this, 0))).exists() {
        missing_error(error_out, &format!("missing file for {key_name}"));
        return false;
    }
    if !value_out.is_null() {
        unsafe { *value_out = resource_value_for(this, &key_name).unwrap_or(0) };
    }
    true
}

pub(super) extern "C" fn url_resource_values(this: Id, _: Sel, keys: Id, error_out: *mut Id) -> Id {
    if url_is_file(this, 0) && !Path::new(&string::get(url_path(this, 0))).exists() {
        missing_error(error_out, "missing file for resourceValuesForKeys:");
        return 0;
    }
    let mut pairs = Vec::new();
    for key in collections::array_items(keys) {
        if let Some(value) = resource_value_for(this, &string::get(key)) {
            pairs.push((key, value));
        }
    }
    collections::dictionary_from(&pairs)
}

/// Remembers a value only for this run, without touching the file.
pub(super) extern "C" fn url_set_value(this: Id, selector: Sel, value: Id, key: Id) {
    url_set_resource_value(this, selector, value, key, std::ptr::null_mut());
}

pub(super) extern "C" fn forget_value(this: Id, selector: Sel, key: Id) {
    url_set_value(this, selector, 0, key);
}

/// Forgets every value remembered for this link.
pub(super) extern "C" fn forget_values(this: Id, _: Sel) {
    let link = url_text(this);
    let forgotten: Vec<Id> = {
        let mut guard = RESOURCE_VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else { return };
        let keys: Vec<_> = table.keys().filter(|(text, _)| *text == link).cloned().collect();
        keys.iter().filter_map(|key| table.remove(key)).collect()
    };
    forgotten.into_iter().for_each(counted::release);
}

extern "C" fn url_set_resource_values(this: Id, _: Sel, values: Id, error_out: *mut Id) -> bool {
    for (key, value) in collections::dictionary_pairs(values) {
        if !url_set_resource_value(this, 0, value, key, error_out) {
            return false;
        }
    }
    true
}

extern "C" fn url_start_security_scope(this: Id, _: Sel) -> bool {
    url_is_file(this, 0)
}

extern "C" fn url_bookmark_data(
    this: Id,
    _: Sel,
    _options: usize,
    _keys: Id,
    _relative_to: Id,
    _error_out: *mut Id,
) -> Id {
    counted::autorelease(data::make(url_text(this).as_bytes()))
}

extern "C" fn url_by_resolving_bookmark(
    _: Class,
    _: Sel,
    bookmark: Id,
    _options: usize,
    _relative_to: Id,
    is_stale: *mut u8,
    error_out: *mut Id,
) -> Id {
    if !is_stale.is_null() {
        unsafe { *is_stale = 0 };
    }
    let raw = data::bytes(bookmark);
    match std::str::from_utf8(&raw) {
        Ok(text) if !text.is_empty() => url(text),
        _ => {
            missing_error(error_out, "invalid bookmark data");
            0
        }
    }
}

extern "C" fn url_init_resolving_bookmark(
    _this: Id,
    selector: Sel,
    bookmark: Id,
    options: usize,
    relative_to: Id,
    is_stale: *mut u8,
    error_out: *mut Id,
) -> Id {
    url_by_resolving_bookmark(0, selector, bookmark, options, relative_to, is_stale, error_out)
}

extern "C" fn url_resources_from_bookmark(_: Class, _: Sel, keys: Id, bookmark: Id) -> Id {
    let resolved = url_by_resolving_bookmark(0, 0, bookmark, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
    if resolved == 0 {
        0
    } else {
        url_resource_values(resolved, 0, keys, std::ptr::null_mut())
    }
}

extern "C" fn url_write_bookmark(
    _: Class,
    _: Sel,
    bookmark: Id,
    destination: Id,
    _options: usize,
    error_out: *mut Id,
) -> bool {
    if destination == 0 || !url_is_file(destination, 0) {
        return false;
    }
    match std::fs::write(string::get(url_path(destination, 0)), data::bytes(bookmark)) {
        Ok(()) => true,
        Err(io_error) => {
            missing_error(error_out, &io_error.to_string());
            false
        }
    }
}

extern "C" fn url_bookmark_contents(_: Class, _: Sel, source: Id, error_out: *mut Id) -> Id {
    if source == 0 || !url_is_file(source, 0) {
        return 0;
    }
    match std::fs::read(string::get(url_path(source, 0))) {
        Ok(bytes) => counted::autorelease(data::make(&bytes)),
        Err(io_error) => {
            missing_error(error_out, &io_error.to_string());
            0
        }
    }
}
