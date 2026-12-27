//! Apple Archive field key sets (`AAFieldKeySet*`).
//!
//! Used by `super::register`, `super::archive_streams`, `super::path_lists` and
//! `super::directory_archive`. Uses `super::text_from_pointer` and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, the key set, and its C entry points.

use super::{text_from_pointer, STATUS_ERROR, STATUS_OK};
use crate::loader::symbols::Registry;

/// Registers all `AAFieldKeySet*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAFieldKeySetCreate", key_set_create as usize);
    registry.function("AAFieldKeySetCreateWithString", key_set_create_with_string as usize);
    registry.function("AAFieldKeySetClone", key_set_clone as usize);
    registry.function("AAFieldKeySetDestroy", key_set_destroy as usize);
    registry.function("AAFieldKeySetGetKeyCount", key_set_get_key_count as usize);
    registry.function("AAFieldKeySetGetKey", key_set_get_key as usize);
    registry.function("AAFieldKeySetClear", key_set_clear as usize);
    registry.function("AAFieldKeySetContainsKey", key_set_contains_key as usize);
    registry.function("AAFieldKeySetInsertKey", key_set_insert_key as usize);
    registry.function("AAFieldKeySetRemoveKey", key_set_remove_key as usize);
    registry.function("AAFieldKeySetInsertKeySet", key_set_insert_set as usize);
    registry.function("AAFieldKeySetRemoveKeySet", key_set_remove_set as usize);
    registry.function("AAFieldKeySetSelectKeySet", key_set_select_set as usize);
    registry.function("AAFieldKeySetSerialize", key_set_serialize as usize);
}

#[derive(Clone, Debug, Default)]
pub(super) struct FieldKeySetData {
    /// In the order of the keys' numbers, as Apple's sets give them back.
    pub(super) keys: Vec<u32>,
}

impl FieldKeySetData {
    /// Returns whether `key` is present in this set.
    pub(super) fn contains(&self, key: u32) -> bool {
        self.keys.binary_search(&key).is_ok()
    }

    pub(super) fn insert(&mut self, key: u32) {
        if key == 0 {
            return;
        }
        if let Err(place) = self.keys.binary_search(&key) {
            self.keys.insert(place, key);
        }
    }
}

unsafe extern "C" fn key_set_create() -> *mut FieldKeySetData {
    Box::into_raw(Box::new(FieldKeySetData::default()))
}

unsafe extern "C" fn key_set_create_with_string(text: *const libc::c_char) -> *mut FieldKeySetData {
    let Some(list) = text_from_pointer(text) else {
        return std::ptr::null_mut();
    };
    let mut key_set = FieldKeySetData::default();
    for token in list.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut code = 0u32;
        for (position, byte) in trimmed.as_bytes().iter().take(3).enumerate() {
            code |= u32::from(*byte) << (8 * position);
        }
        key_set.insert(code);
    }
    Box::into_raw(Box::new(key_set))
}

unsafe extern "C" fn key_set_clone(key_set: *const FieldKeySetData) -> *mut FieldKeySetData {
    if key_set.is_null() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new((*key_set).clone()))
}

unsafe extern "C" fn key_set_destroy(key_set: *mut FieldKeySetData) {
    if !key_set.is_null() {
        drop(Box::from_raw(key_set));
    }
}

unsafe extern "C" fn key_set_get_key_count(key_set: *const FieldKeySetData) -> u32 {
    if key_set.is_null() {
        return 0;
    }
    (*key_set).keys.len() as u32
}

unsafe extern "C" fn key_set_get_key(key_set: *const FieldKeySetData, index: u32) -> u32 {
    let Some(key_set) = key_set.as_ref() else {
        return 0;
    };
    key_set.keys.get(index as usize).copied().unwrap_or(0)
}

unsafe extern "C" fn key_set_clear(key_set: *mut FieldKeySetData) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).keys.clear();
    STATUS_OK
}

unsafe extern "C" fn key_set_insert_key(key_set: *mut FieldKeySetData, key: u32) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).insert(key);
    STATUS_OK
}

unsafe extern "C" fn key_set_remove_key(key_set: *mut FieldKeySetData, key: u32) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).keys.retain(|existing| *existing != key);
    STATUS_OK
}

unsafe extern "C" fn key_set_contains_key(key_set: *const FieldKeySetData, key: u32) -> i32 {
    key_set
        .as_ref()
        .map_or(STATUS_ERROR, |key_set| i32::from(key_set.contains(key)))
}

/// Changes a set by another, which may be the same one.
unsafe fn with_both(
    key_set: *mut FieldKeySetData,
    other: *const FieldKeySetData,
    change: impl FnOnce(&mut FieldKeySetData, &FieldKeySetData),
) -> i32 {
    let Some(other) = other.as_ref().cloned() else {
        return STATUS_ERROR;
    };
    let Some(key_set) = key_set.as_mut() else {
        return STATUS_ERROR;
    };
    change(key_set, &other);
    STATUS_OK
}

unsafe extern "C" fn key_set_insert_set(key_set: *mut FieldKeySetData, other: *const FieldKeySetData) -> i32 {
    with_both(key_set, other, |key_set, other| {
        other.keys.iter().for_each(|&key| key_set.insert(key));
    })
}

unsafe extern "C" fn key_set_remove_set(key_set: *mut FieldKeySetData, other: *const FieldKeySetData) -> i32 {
    with_both(key_set, other, |key_set, other| {
        key_set.keys.retain(|&key| !other.contains(key));
    })
}

unsafe extern "C" fn key_set_select_set(key_set: *mut FieldKeySetData, other: *const FieldKeySetData) -> i32 {
    with_both(key_set, other, |key_set, other| {
        key_set.keys.retain(|&key| other.contains(key));
    })
}

/// Writes the keys as `AAFieldKeySetCreateWithString` takes them, in room for four bytes a key.
unsafe extern "C" fn key_set_serialize(
    key_set: *const FieldKeySetData,
    capacity: usize,
    text: *mut libc::c_char,
) -> i32 {
    let Some(key_set) = key_set.as_ref() else {
        return STATUS_ERROR;
    };
    if text.is_null() || capacity < (4 * key_set.keys.len()).max(1) {
        return STATUS_ERROR;
    }
    let names: Vec<Vec<u8>> = key_set
        .keys
        .iter()
        .map(|key| {
            key.to_le_bytes()[..3]
                .iter()
                .copied()
                .take_while(|&byte| byte != 0)
                .collect()
        })
        .collect();
    let joined = names.join(&b',');
    std::ptr::copy_nonoverlapping(joined.as_ptr(), text.cast::<u8>(), joined.len());
    *text.add(joined.len()) = 0;
    STATUS_OK
}
