//! Extended `NSURL` resource-value lookup, bookmark encoding, and path-variant methods.
//!
//! Companion module called by `super::urls::register` so `urls.rs` stays under the file-size
//! limit while exposing Apple's iOS 6.1 `NSURL` resource and bookmark selectors.
//!
//! Uses `super::{error_autoreleased, urls}`, `crate::apple::core_data::{collections, data, files, string}`,
//! `crate::apple::shared::{counted, object, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: epoch/error constants and resource cache, `register`, filesystem resource
//! lookup helper, and Objective-C resource, security-scope, and bookmark handlers.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use super::error_autoreleased;
use super::urls::{url, url_is_file, url_path, url_text};
use crate::apple::core_data::files::{self, file_facts};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::paths;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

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
        unsafe { *error_out = error_autoreleased("NSCocoaErrorDomain", FILE_NO_SUCH_FILE_ERROR, message) };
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
    file_facts::fact(&string::get(url_path(this, 0)), key_name)
}

/// Changes the file; the new value is asked from the file again, and a refusal says why.
extern "C" fn url_set_resource_value(this: Id, _: Sel, value: Id, key: Id, error_out: *mut Id) -> bool {
    if key == 0 {
        return false;
    }
    if !url_is_file(this, 0) {
        return true;
    }
    let path = string::get(url_path(this, 0));
    match file_facts::change(&path, &string::get(key), value) {
        Ok(()) => {
            url_set_value(this, 0, 0, key);
            true
        }
        Err(problem) => {
            files::give(error_out, files::file_error(files::Doing::Saving, &path, &problem));
            false
        }
    }
}

/// The error for a file that isn't there, if it is not.
fn missing(this: Id) -> Option<Id> {
    if !url_is_file(this, 0) {
        return None;
    }
    let path = string::get(url_path(this, 0));
    let problem = std::fs::symlink_metadata(paths::host_path_string(&path)).err()?;
    Some(files::file_error(files::Doing::Reading, &path, &problem))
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
    // Only this fact has an answer for a file that isn't there.
    let value = resource_value_for(this, &key_name);
    let tells_nothing = key_name != file_facts::NOT_BACKED_UP || value.is_none();
    if let Some(error) = tells_nothing.then(|| missing(this)).flatten() {
        files::give(error_out, error);
        return false;
    }
    if !value_out.is_null() {
        unsafe { *value_out = value.unwrap_or(0) };
    }
    true
}

pub(super) extern "C" fn url_resource_values(this: Id, _: Sel, keys: Id, error_out: *mut Id) -> Id {
    if let Some(error) = missing(this) {
        files::give(error_out, error);
        return 0;
    }
    let mut pairs = Vec::new();
    for key in collections::array_items(keys) {
        if let Some(value) = resource_value_for(this, &string::get(key)) {
            pairs.push((key, value));
        }
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

/// Remembers a value only for this run, without touching the file; nil forgets it.
pub(super) extern "C" fn url_set_value(this: Id, _: Sel, value: Id, key: Id) {
    let place = (url_text(this), string::get(key));
    if value != 0 {
        counted::keep(value);
    }
    let previous = {
        let mut guard = RESOURCE_VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if value == 0 {
            table.remove(&place)
        } else {
            table.insert(place, value)
        }
    };
    previous.into_iter().for_each(counted::release);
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
