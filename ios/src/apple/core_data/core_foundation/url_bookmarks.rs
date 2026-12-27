//! CoreFoundation `CFURL` plist-backed bookmarks and `CFURLEnumerator` directory traversal.
//!
//! Used by `super::register` at startup to complement `super::url_resources` with bookmark data
//! creation/resolution/persistence and recursive directory or mounted-volume enumeration.
//!
//! Uses `super::{url_resources, urls}`,
//! `crate::apple::core_data::{collections, data, plist, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: enumerator/bookmark constants and state tables, `register`, cleanup and
//! directory-scan helpers, bookmark calls, and `CFURLEnumerator*` C entry points.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use super::url_resources::{compute_resource_property, set_not_found_error};
use super::urls::{file_path_of, make_file_url};
use crate::apple::core_data::{collections, data, plist, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const ENUMERATOR_INSTANCE_SIZE: usize = 8;
const ENUMERATOR_DESCEND_RECURSIVELY: usize = 1 << 0;
const ENUMERATOR_SKIP_INVISIBLES: usize = 1 << 1;
const ENUMERATOR_RESULT_SUCCESS: isize = 1;
const ENUMERATOR_RESULT_END: isize = 2;
const BOOKMARK_PATH_KEY: &str = "_NSURLPathKey";
const BOOKMARK_IS_DIRECTORY_KEY: &str = "NSURLIsDirectoryKey";

struct EnumeratorEntry {
    path: String,
    is_directory: bool,
    level: isize,
}

struct EnumeratorState {
    stack: Vec<EnumeratorEntry>,
    recursive: bool,
    skip_invisibles: bool,
    current_level: isize,
    skip_descendents_of: Option<String>,
}

static ENUMERATOR_CLASS: OnceLock<Class> = OnceLock::new();
static ENUMERATOR_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn enumerators() -> &'static Mutex<HashMap<Id, EnumeratorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, EnumeratorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers bookmark `CFURL*` functions and `__CFURLEnumerator` with its 7 C functions.
pub(super) fn register(registry: &mut Registry) {
    let enumerator_class = object::define_class("__CFURLEnumerator", "NSObject", ENUMERATOR_INSTANCE_SIZE);
    let enumerator_type_id = type_ids::bind_counted_class(enumerator_class);
    ENUMERATOR_CLASS.set(enumerator_class).ok();
    ENUMERATOR_TYPE_ID.set(enumerator_type_id).ok();

    registry.function("CFURLCreateBookmarkData", cf_url_create_bookmark_data as usize);
    registry.function(
        "CFURLCreateBookmarkDataFromFile",
        cf_url_create_bookmark_data_from_file as usize,
    );
    registry.function(
        "CFURLCreateByResolvingBookmarkData",
        cf_url_create_by_resolving_bookmark_data as usize,
    );
    registry.function(
        "CFURLCreateResourcePropertiesForKeysFromBookmarkData",
        cf_url_create_resource_properties_from_bookmark as usize,
    );
    registry.function(
        "CFURLCreateResourcePropertyForKeyFromBookmarkData",
        cf_url_create_resource_property_from_bookmark as usize,
    );
    registry.function(
        "CFURLWriteBookmarkDataToFile",
        cf_url_write_bookmark_data_to_file as usize,
    );
    registry.function(
        "CFURLEnumeratorCreateForDirectoryURL",
        cf_url_enumerator_create_for_directory as usize,
    );
    registry.function(
        "CFURLEnumeratorCreateForMountedVolumes",
        cf_url_enumerator_create_for_mounted_volumes as usize,
    );
    registry.function(
        "CFURLEnumeratorGetDescendentLevel",
        cf_url_enumerator_get_descendent_level as usize,
    );
    registry.function("CFURLEnumeratorGetNextURL", cf_url_enumerator_get_next_url as usize);
    registry.function(
        "CFURLEnumeratorGetSourceDidChange",
        cf_url_enumerator_get_source_did_change as usize,
    );
    registry.function("CFURLEnumeratorGetTypeID", cf_url_enumerator_get_type_id as usize);
    registry.function(
        "CFURLEnumeratorSkipDescendents",
        cf_url_enumerator_skip_descendents as usize,
    );
}

fn clean_up_enumerator(object_id: Id) {
    enumerators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn read_directory_children(directory: &str, level: isize, skip_invisibles: bool) -> Vec<EnumeratorEntry> {
    let mut entries: Vec<EnumeratorEntry> = std::fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_str()?.to_string();
            if skip_invisibles && name.starts_with('.') {
                return None;
            }
            let entry_path = entry.path().to_str()?.to_string();
            let is_directory = entry.file_type().ok().is_some_and(|kind| kind.is_dir());
            Some(EnumeratorEntry {
                path: entry_path,
                is_directory,
                level,
            })
        })
        .collect();
    entries.sort_by(|left, right| right.path.cmp(&left.path));
    entries
}

extern "C" fn cf_url_create_bookmark_data(
    _allocator: usize,
    url: Id,
    _options: usize,
    property_keys: Id,
    _relative_to: Id,
    error_out: *mut Id,
) -> Id {
    let Some(path) = file_path_of(url) else {
        set_not_found_error(error_out, "");
        return 0;
    };
    let mut entries = vec![
        (BOOKMARK_PATH_KEY.to_string(), plist::Value::String(path.clone())),
        (
            BOOKMARK_IS_DIRECTORY_KEY.to_string(),
            plist::Value::Bool(Path::new(&path).is_dir()),
        ),
    ];
    for key in collections::array_items(property_keys) {
        let key_name = string::get(key);
        if let Some(value) = compute_resource_property(&path, &key_name) {
            if let Some(plist_value) = plist::from_object(value) {
                entries.push((key_name, plist_value));
            }
        }
    }
    let encoded = plist::to_binary(&plist::Value::Dict(entries));
    data::make(&encoded)
}

extern "C" fn cf_url_create_bookmark_data_from_file(_allocator: usize, file_url: Id, error_out: *mut Id) -> Id {
    let Some(path) = file_path_of(file_url) else {
        set_not_found_error(error_out, "");
        return 0;
    };
    match std::fs::read(&path) {
        Ok(bytes) => data::make(&bytes),
        Err(_) => {
            set_not_found_error(error_out, &path);
            0
        }
    }
}

extern "C" fn cf_url_create_by_resolving_bookmark_data(
    _allocator: usize,
    bookmark: Id,
    _options: usize,
    _relative_to: Id,
    _property_keys: Id,
    is_stale_out: *mut bool,
    error_out: *mut Id,
) -> Id {
    if !is_stale_out.is_null() {
        unsafe { *is_stale_out = false };
    }
    let Some(plist::Value::Dict(entries)) = plist::parse(&data::bytes(bookmark)) else {
        set_not_found_error(error_out, "bookmark");
        return 0;
    };
    let path = entries
        .iter()
        .find(|(key, _)| key == BOOKMARK_PATH_KEY)
        .and_then(|(_, value)| match value {
            plist::Value::String(text) => Some(text.as_str()),
            _ => None,
        });
    let Some(path) = path else {
        set_not_found_error(error_out, "bookmark");
        return 0;
    };
    let is_directory = entries
        .iter()
        .find(|(key, _)| key == BOOKMARK_IS_DIRECTORY_KEY)
        .and_then(|(_, value)| match value {
            plist::Value::Bool(flag) => Some(*flag),
            _ => None,
        })
        .unwrap_or_else(|| Path::new(path).is_dir());
    make_file_url(path, is_directory)
}

extern "C" fn cf_url_create_resource_properties_from_bookmark(_allocator: usize, keys: Id, bookmark: Id) -> Id {
    let Some(plist::Value::Dict(entries)) = plist::parse(&data::bytes(bookmark)) else {
        return 0;
    };
    let mut pairs = Vec::new();
    for key in collections::array_items(keys) {
        let key_name = string::get(key);
        if let Some((_, value)) = entries.iter().find(|(entry_key, _)| *entry_key == key_name) {
            pairs.push((key, crate::apple::shared::counted::autorelease(plist::to_object(value))));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_url_create_resource_property_from_bookmark(_allocator: usize, key: Id, bookmark: Id) -> Id {
    let Some(plist::Value::Dict(entries)) = plist::parse(&data::bytes(bookmark)) else {
        return 0;
    };
    let key_name = string::get(key);
    entries
        .iter()
        .find(|(entry_key, _)| *entry_key == key_name)
        .map_or(0, |(_, value)| plist::to_object(value))
}

extern "C" fn cf_url_write_bookmark_data_to_file(
    bookmark: Id,
    file_url: Id,
    _options: usize,
    error_out: *mut Id,
) -> bool {
    let Some(path) = file_path_of(file_url) else {
        set_not_found_error(error_out, "");
        return false;
    };
    match std::fs::write(&path, data::bytes(bookmark)) {
        Ok(()) => true,
        Err(_) => {
            set_not_found_error(error_out, &path);
            false
        }
    }
}

extern "C" fn cf_url_enumerator_create_for_directory(
    _allocator: usize,
    directory_url: Id,
    options: usize,
    _property_keys: Id,
) -> Id {
    let Some(&class) = ENUMERATOR_CLASS.get() else {
        return 0;
    };
    let recursive = options & ENUMERATOR_DESCEND_RECURSIVELY != 0;
    let skip_invisibles = options & ENUMERATOR_SKIP_INVISIBLES != 0;
    let stack = file_path_of(directory_url)
        .map(|directory| read_directory_children(&directory, 1, skip_invisibles))
        .unwrap_or_default();
    let object_id = runtime::alloc_instance(class);
    enumerators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            EnumeratorState {
                stack,
                recursive,
                skip_invisibles,
                current_level: 0,
                skip_descendents_of: None,
            },
        );
    counted::track(object_id, clean_up_enumerator);
    object_id
}

extern "C" fn cf_url_enumerator_create_for_mounted_volumes(
    _allocator: usize,
    _options: usize,
    _property_keys: Id,
) -> Id {
    let Some(&class) = ENUMERATOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    enumerators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            EnumeratorState {
                stack: vec![EnumeratorEntry {
                    path: "/".to_string(),
                    is_directory: true,
                    level: 1,
                }],
                recursive: false,
                skip_invisibles: false,
                current_level: 0,
                skip_descendents_of: None,
            },
        );
    counted::track(object_id, clean_up_enumerator);
    object_id
}

extern "C" fn cf_url_enumerator_get_descendent_level(enumerator: Id) -> isize {
    enumerators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&enumerator)
        .map_or(0, |state| state.current_level)
}

extern "C" fn cf_url_enumerator_get_next_url(enumerator: Id, url_out: *mut Id, _error_out: *mut Id) -> isize {
    let mut table = enumerators().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&enumerator) else {
        return ENUMERATOR_RESULT_END;
    };
    let Some(entry) = state.stack.pop() else {
        return ENUMERATOR_RESULT_END;
    };
    state.current_level = entry.level;
    let should_skip = state
        .skip_descendents_of
        .as_deref()
        .is_some_and(|prefix| entry.path.starts_with(prefix));
    if entry.is_directory && state.recursive && !should_skip {
        let children = read_directory_children(&entry.path, entry.level + 1, state.skip_invisibles);
        state.stack.extend(children);
    }
    drop(table);
    let url = make_file_url(&entry.path, entry.is_directory);
    if !url_out.is_null() {
        unsafe { *url_out = url };
    }
    ENUMERATOR_RESULT_SUCCESS
}

extern "C" fn cf_url_enumerator_get_source_did_change(_enumerator: Id) -> bool {
    false
}

extern "C" fn cf_url_enumerator_get_type_id() -> usize {
    *ENUMERATOR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_url_enumerator_skip_descendents(enumerator: Id) {
    let mut table = enumerators().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&enumerator) {
        let level = state.current_level;
        while state.stack.last().is_some_and(|entry| entry.level > level) {
            state.stack.pop();
        }
        state.skip_descendents_of = None;
    }
}
