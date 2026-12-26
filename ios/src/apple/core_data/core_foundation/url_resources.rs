//! CoreFoundation URL resource properties, bookmarks, `CFURLAccess`, and `CFURLEnumerator`.
//!
//! Used by `super::register` at startup to provide filesystem metadata queries on `CFURL`,
//! plist-encoded bookmark data creation/resolution, legacy `CFURLAccess` read/write/delete
//! helpers, and directory/volume `CFURLEnumerator` iteration.
//!
//! Uses `super::urls`, `crate::apple::core_data::{collections, data, plist, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: enumerator/error constants and state tables, `register`, filesystem
//! resource property helpers, `CFURL` resource/bookmark calls, `CFURLAccess*`, and
//! `CFURLEnumerator*` C entry points.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use super::urls::{file_path_of, make_file_url};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const URL_UNKNOWN_ERROR: i32 = -10;
const URL_RESOURCE_ACCESS_VIOLATION: i32 = -13;
const POSIX_ENOENT: isize = 2;
const SECONDS_BETWEEN_1970_AND_2001: f64 = 978_307_200.0;
const MODE_BITS_MASK: u32 = 0o7777;

fn resource_cache() -> &'static Mutex<HashMap<Id, HashMap<String, Id>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HashMap<String, Id>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CFURL` resource/bookmark calls, `CFURLAccess*`, and `CFURLEnumerator*`.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFURLClearResourcePropertyCache",
        cf_url_clear_resource_property_cache as usize,
    );
    registry.function(
        "CFURLClearResourcePropertyCacheForKey",
        cf_url_clear_resource_property_cache_for_key as usize,
    );
    registry.function(
        "CFURLCopyResourcePropertiesForKeys",
        cf_url_copy_resource_properties_for_keys as usize,
    );
    registry.function(
        "CFURLCopyResourcePropertyForKey",
        cf_url_copy_resource_property_for_key as usize,
    );
    registry.function("CFURLResourceIsReachable", cf_url_resource_is_reachable as usize);
    registry.function(
        "CFURLSetResourcePropertiesForKeys",
        cf_url_set_resource_properties_for_keys as usize,
    );
    registry.function(
        "CFURLSetResourcePropertyForKey",
        cf_url_set_resource_property_for_key as usize,
    );
    registry.function(
        "CFURLSetTemporaryResourcePropertyForKey",
        cf_url_set_temporary_resource_property_for_key as usize,
    );
    registry.function(
        "CFURLStartAccessingSecurityScopedResource",
        cf_url_start_accessing_security_scoped_resource as usize,
    );
    registry.function(
        "CFURLStopAccessingSecurityScopedResource",
        cf_url_stop_accessing_security_scoped_resource as usize,
    );

    registry.function(
        "CFURLCreateDataAndPropertiesFromResource",
        cf_url_create_data_and_properties_from_resource as usize,
    );
    registry.function(
        "CFURLCreatePropertyFromResource",
        cf_url_create_property_from_resource as usize,
    );
    registry.function("CFURLDestroyResource", cf_url_destroy_resource as usize);
    registry.function(
        "CFURLWriteDataAndPropertiesToResource",
        cf_url_write_data_and_properties_to_resource as usize,
    );
}

pub(super) fn set_not_found_error(error_out: *mut Id, path: &str) {
    if !error_out.is_null() {
        let error = extras::error("NSPOSIXErrorDomain", POSIX_ENOENT, &format!("No such file: {path}"));
        unsafe { *error_out = error };
    }
}

fn system_time_to_absolute(time: std::time::SystemTime) -> f64 {
    let since_1970 = time
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64());
    since_1970 - SECONDS_BETWEEN_1970_AND_2001
}

pub(super) fn compute_resource_property(path: &str, key: &str) -> Option<Id> {
    let logical_path = Path::new(path);
    let host_path = paths::host_path_string(path);
    let file_path = Path::new(&host_path);
    let metadata = std::fs::symlink_metadata(file_path).ok()?;
    let value = match key {
        "NSURLNameKey" | "NSURLLocalizedNameKey" => logical_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(string::make)?,
        "_NSURLPathKey" => string::make(path),
        "NSURLIsDirectoryKey" => collections::number_bool(metadata.is_dir()),
        "NSURLIsRegularFileKey" => collections::number_bool(metadata.is_file()),
        "NSURLIsSymbolicLinkKey" => collections::number_bool(metadata.file_type().is_symlink()),
        "NSURLIsHiddenKey" => {
            let hidden = logical_path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with('.'));
            collections::number_bool(hidden)
        }
        "NSURLIsReadableKey" => collections::number_bool(metadata.mode() & 0o444 != 0),
        "NSURLIsWritableKey" => collections::number_bool(metadata.mode() & 0o222 != 0),
        "NSURLIsExecutableKey" => collections::number_bool(metadata.mode() & 0o111 != 0),
        "NSURLFileSizeKey" | "NSURLTotalFileSizeKey" | "kCFURLFileLength" => {
            collections::number_int(metadata.len() as i64)
        }
        "NSURLFileAllocatedSizeKey" | "NSURLTotalFileAllocatedSizeKey" => {
            collections::number_int((metadata.blocks() * 512) as i64)
        }
        "NSURLDirectoryEntryCountKey" => {
            let inside = std::fs::read_dir(logical_path).ok()?.count();
            collections::number_int(inside as i64)
        }
        "NSURLLinkCountKey" => collections::number_int(metadata.nlink() as i64),
        "NSURLParentDirectoryURLKey" => logical_path
            .parent()
            .and_then(|parent| parent.to_str())
            .map(|parent| make_file_url(parent, true))?,
        "NSURLContentModificationDateKey" | "NSURLAttributeModificationDateKey" | "kCFURLFileLastModificationTime" => {
            let modified = metadata.modified().ok()?;
            extras::date(system_time_to_absolute(modified))
        }
        "NSURLCreationDateKey" => {
            let created = metadata.created().or_else(|_| metadata.modified()).ok()?;
            extras::date(system_time_to_absolute(created))
        }
        "NSURLContentAccessDateKey" => {
            let accessed = metadata.accessed().or_else(|_| metadata.modified()).ok()?;
            extras::date(system_time_to_absolute(accessed))
        }
        "NSURLFileResourceTypeKey" => {
            let kind = if metadata.is_dir() {
                "NSURLFileResourceTypeDirectory"
            } else if metadata.file_type().is_symlink() {
                "NSURLFileResourceTypeSymbolicLink"
            } else if metadata.is_file() {
                "NSURLFileResourceTypeRegular"
            } else {
                "NSURLFileResourceTypeUnknown"
            };
            string::make(kind)
        }
        "kCFURLFileExists" => collections::number_bool(true),
        "kCFURLFilePOSIXMode" => collections::number_int((metadata.mode() & MODE_BITS_MASK) as i64),
        "kCFURLFileOwnerID" => collections::number_int(metadata.uid() as i64),
        "NSURLIsExcludedFromBackupKey" | "NSURLIsAliasFileKey" | "NSURLIsPackageKey" | "NSURLIsVolumeKey" => {
            collections::number_bool(false)
        }
        "kCFURLFileDirectoryContents" if metadata.is_dir() => {
            let entries: Vec<Id> = std::fs::read_dir(file_path)
                .ok()?
                .filter_map(|entry| {
                    let entry = entry.ok()?;
                    let entry_path = entry.path().to_str()?.to_string();
                    let is_directory = entry.file_type().ok().is_some_and(|kind| kind.is_dir());
                    Some(make_file_url(&entry_path, is_directory))
                })
                .collect();
            collections::array_from(&entries)
        }
        _ => return None,
    };
    Some(value)
}

extern "C" fn cf_url_clear_resource_property_cache(url: Id) {
    resource_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&url);
}

extern "C" fn cf_url_clear_resource_property_cache_for_key(url: Id, key: Id) {
    if key == 0 {
        return;
    }
    let key_name = string::get(key);
    if let Some(map) = resource_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&url)
    {
        map.remove(&key_name);
    }
}

extern "C" fn cf_url_copy_resource_property_for_key(url: Id, key: Id, out_value: *mut Id, error_out: *mut Id) -> bool {
    if url == 0 || key == 0 {
        return false;
    }
    let key_name = string::get(key);
    if let Some(cached) = resource_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&url)
        .and_then(|map| map.get(&key_name).copied())
    {
        if !out_value.is_null() {
            counted::retain(cached);
            unsafe { *out_value = cached };
        }
        return true;
    }
    let Some(path) = file_path_of(url) else {
        set_not_found_error(error_out, "");
        return false;
    };
    let host_path = paths::host_path_string(&path);
    if !Path::new(&host_path).exists() {
        set_not_found_error(error_out, &path);
        return false;
    }
    let value = compute_resource_property(&path, &key_name).unwrap_or(0);
    if value != 0 {
        counted::keep(value);
        resource_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(url)
            .or_default()
            .insert(key_name, value);
    }
    if !out_value.is_null() {
        unsafe { *out_value = value };
    }
    true
}

extern "C" fn cf_url_copy_resource_properties_for_keys(url: Id, keys: Id, error_out: *mut Id) -> Id {
    if url == 0 {
        return 0;
    }
    let mut pairs: Vec<(Id, Id)> = Vec::new();
    for key in collections::array_items(keys) {
        let mut value = 0usize;
        if !cf_url_copy_resource_property_for_key(url, key, &mut value, error_out) {
            return 0;
        }
        if value != 0 {
            pairs.push((key, value));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_url_resource_is_reachable(url: Id, error_out: *mut Id) -> bool {
    let Some(path) = file_path_of(url) else {
        set_not_found_error(error_out, "");
        return false;
    };
    let host_path = paths::host_path_string(&path);
    if Path::new(&host_path).exists() {
        true
    } else {
        set_not_found_error(error_out, &path);
        false
    }
}

extern "C" fn cf_url_set_resource_property_for_key(url: Id, key: Id, value: Id, _error_out: *mut Id) -> bool {
    if url == 0 || key == 0 {
        return false;
    }
    cf_url_set_temporary_resource_property_for_key(url, key, value);
    true
}

extern "C" fn cf_url_set_resource_properties_for_keys(url: Id, keyed_values: Id, error_out: *mut Id) -> bool {
    if url == 0 {
        return false;
    }
    for (key, value) in collections::dictionary_pairs(keyed_values) {
        if !cf_url_set_resource_property_for_key(url, key, value, error_out) {
            return false;
        }
    }
    true
}

extern "C" fn cf_url_set_temporary_resource_property_for_key(url: Id, key: Id, value: Id) {
    if url == 0 || key == 0 {
        return;
    }
    if value != 0 {
        counted::keep(value);
    }
    let key_name = string::get(key);
    let mut cache = resource_cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = cache.entry(url).or_default();
    if value == 0 {
        map.remove(&key_name);
    } else {
        map.insert(key_name, value);
    }
}

extern "C" fn cf_url_start_accessing_security_scoped_resource(url: Id) -> bool {
    url != 0
}

extern "C" fn cf_url_stop_accessing_security_scoped_resource(_url: Id) {}

extern "C" fn cf_url_create_data_and_properties_from_resource(
    _allocator: usize,
    url: Id,
    resource_data_out: *mut Id,
    properties_out: *mut Id,
    desired_properties: Id,
    error_code_out: *mut i32,
) -> bool {
    let Some(path) = file_path_of(url) else {
        if !error_code_out.is_null() {
            unsafe { *error_code_out = URL_UNKNOWN_ERROR };
        }
        return false;
    };
    if !resource_data_out.is_null() {
        match std::fs::read(paths::host_path_string(&path)) {
            Ok(bytes) => unsafe { *resource_data_out = data::make(&bytes) },
            Err(_) => {
                if !error_code_out.is_null() {
                    unsafe { *error_code_out = URL_RESOURCE_ACCESS_VIOLATION };
                }
                return false;
            }
        }
    }
    if !properties_out.is_null() {
        let mut pairs = Vec::new();
        for key in collections::array_items(desired_properties) {
            let key_name = string::get(key);
            if let Some(value) = compute_resource_property(&path, &key_name) {
                pairs.push((key, value));
            }
        }
        unsafe { *properties_out = collections::dictionary_from(&pairs) };
    }
    if !error_code_out.is_null() {
        unsafe { *error_code_out = 0 };
    }
    true
}

extern "C" fn cf_url_create_property_from_resource(
    _allocator: usize,
    url: Id,
    property: Id,
    error_code_out: *mut i32,
) -> Id {
    let Some(path) = file_path_of(url) else {
        if !error_code_out.is_null() {
            unsafe { *error_code_out = URL_UNKNOWN_ERROR };
        }
        return 0;
    };
    let key_name = string::get(property);
    match compute_resource_property(&path, &key_name) {
        Some(value) => {
            if !error_code_out.is_null() {
                unsafe { *error_code_out = 0 };
            }
            value
        }
        None => {
            if !error_code_out.is_null() {
                unsafe { *error_code_out = URL_UNKNOWN_ERROR };
            }
            0
        }
    }
}

extern "C" fn cf_url_destroy_resource(url: Id, error_code_out: *mut i32) -> bool {
    let Some(path) = file_path_of(url) else {
        if !error_code_out.is_null() {
            unsafe { *error_code_out = URL_UNKNOWN_ERROR };
        }
        return false;
    };
    let file_path = Path::new(&path);
    let result = if file_path.is_dir() {
        std::fs::remove_dir(file_path)
    } else {
        std::fs::remove_file(file_path)
    };
    match result {
        Ok(()) => {
            if !error_code_out.is_null() {
                unsafe { *error_code_out = 0 };
            }
            true
        }
        Err(_) => {
            if !error_code_out.is_null() {
                unsafe { *error_code_out = URL_RESOURCE_ACCESS_VIOLATION };
            }
            false
        }
    }
}

extern "C" fn cf_url_write_data_and_properties_to_resource(
    url: Id,
    data_to_write: Id,
    _properties: Id,
    error_code_out: *mut i32,
) -> bool {
    let Some(path) = file_path_of(url) else {
        if !error_code_out.is_null() {
            unsafe { *error_code_out = URL_UNKNOWN_ERROR };
        }
        return false;
    };
    let ok = if data_to_write == 0 {
        true
    } else {
        std::fs::write(&path, data::bytes(data_to_write)).is_ok()
    };
    if !error_code_out.is_null() {
        unsafe { *error_code_out = if ok { 0 } else { URL_RESOURCE_ACCESS_VIOLATION } };
    }
    ok
}
