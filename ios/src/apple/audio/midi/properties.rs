//! Setting, reading, listing and removing the properties of CoreMIDI objects.
//!
//! Used by `super::register`. Uses the object table and notifications of `super`, and
//! `crate::apple::core_data::{collections, data, string}`.
//!
//! Main parts, in order: text, number, data and dictionary properties, all properties of an object,
//! removal, and finding an object by its unique ID.

use super::{
    canonical_property_key, notify_property_changed, state, OBJECT_NOT_FOUND, STATUS_OK, UNKNOWN_PROPERTY,
    WRONG_PROPERTY_TYPE,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

pub(super) unsafe extern "C" fn set_string_property(object: u32, property_name: Id, value: Id) -> i32 {
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let text = if value == 0 { String::new() } else { string::get(value) };
    let kind = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get_mut(&object) else {
            return OBJECT_NOT_FOUND;
        };
        item.strings.insert(key, text);
        item.kind
    };
    notify_property_changed(object, kind, property_name);
    STATUS_OK
}

pub(super) unsafe extern "C" fn get_string_property(object: u32, property_name: Id, out_value: *mut Id) -> i32 {
    if out_value.is_null() {
        return UNKNOWN_PROPERTY;
    }
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let found = {
        let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get(&object) else {
            return OBJECT_NOT_FOUND;
        };
        if let Some(value) = item.strings.get(&key) {
            Some(value.clone())
        } else if item.integers.contains_key(&key)
            || item.blobs.contains_key(&key)
            || item.dictionaries.contains_key(&key)
        {
            return WRONG_PROPERTY_TYPE;
        } else {
            None
        }
    };
    let Some(text) = found else {
        return UNKNOWN_PROPERTY;
    };
    *out_value = string::make(&text);
    STATUS_OK
}

pub(super) unsafe extern "C" fn set_integer_property(object: u32, property_name: Id, value: i32) -> i32 {
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let kind = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get_mut(&object) else {
            return OBJECT_NOT_FOUND;
        };
        if key == "uniqueID" {
            item.unique_id = value;
        }
        item.integers.insert(key, value);
        item.kind
    };
    notify_property_changed(object, kind, property_name);
    STATUS_OK
}

pub(super) unsafe extern "C" fn get_integer_property(object: u32, property_name: Id, out_value: *mut i32) -> i32 {
    if out_value.is_null() {
        return UNKNOWN_PROPERTY;
    }
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(item) = guard.objects.get(&object) else {
        return OBJECT_NOT_FOUND;
    };
    if let Some(&value) = item.integers.get(&key) {
        *out_value = value;
        return STATUS_OK;
    }
    if item.strings.contains_key(&key) || item.blobs.contains_key(&key) || item.dictionaries.contains_key(&key) {
        return WRONG_PROPERTY_TYPE;
    }
    UNKNOWN_PROPERTY
}

pub(super) unsafe extern "C" fn set_data_property(object: u32, property_name: Id, value: Id) -> i32 {
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let bytes = if value == 0 { Vec::new() } else { data::bytes(value) };
    let kind = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get_mut(&object) else {
            return OBJECT_NOT_FOUND;
        };
        item.blobs.insert(key, bytes);
        item.kind
    };
    notify_property_changed(object, kind, property_name);
    STATUS_OK
}

pub(super) unsafe extern "C" fn get_data_property(object: u32, property_name: Id, out_value: *mut Id) -> i32 {
    if out_value.is_null() {
        return UNKNOWN_PROPERTY;
    }
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let bytes = {
        let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get(&object) else {
            return OBJECT_NOT_FOUND;
        };
        if let Some(found) = item.blobs.get(&key) {
            found.clone()
        } else if item.strings.contains_key(&key)
            || item.integers.contains_key(&key)
            || item.dictionaries.contains_key(&key)
        {
            return WRONG_PROPERTY_TYPE;
        } else {
            return UNKNOWN_PROPERTY;
        }
    };
    *out_value = data::make(&bytes);
    STATUS_OK
}

pub(super) unsafe extern "C" fn set_dictionary_property(object: u32, property_name: Id, value: Id) -> i32 {
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let (previous, kind) = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get_mut(&object) else {
            return OBJECT_NOT_FOUND;
        };
        let retained = if value != 0 { counted::retain(value) } else { 0 };
        let previous = item.dictionaries.insert(key, retained);
        (previous, item.kind)
    };
    if let Some(old) = previous {
        if old != 0 {
            counted::release(old);
        }
    }
    notify_property_changed(object, kind, property_name);
    STATUS_OK
}

pub(super) unsafe extern "C" fn get_dictionary_property(object: u32, property_name: Id, out_value: *mut Id) -> i32 {
    if out_value.is_null() {
        return UNKNOWN_PROPERTY;
    }
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(item) = guard.objects.get(&object) else {
        return OBJECT_NOT_FOUND;
    };
    if let Some(&dictionary) = item.dictionaries.get(&key) {
        *out_value = if dictionary != 0 {
            counted::retain(dictionary)
        } else {
            0
        };
        return STATUS_OK;
    }
    if item.strings.contains_key(&key) || item.integers.contains_key(&key) || item.blobs.contains_key(&key) {
        return WRONG_PROPERTY_TYPE;
    }
    UNKNOWN_PROPERTY
}

pub(super) unsafe extern "C" fn get_properties(object: u32, out_properties: *mut Id, _deep: u8) -> i32 {
    if out_properties.is_null() {
        return UNKNOWN_PROPERTY;
    }
    let entries: Vec<(String, Id)> = {
        let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(item) = guard.objects.get(&object) else {
            return OBJECT_NOT_FOUND;
        };
        let mut collected = Vec::new();
        for (key, value) in &item.strings {
            collected.push((key.clone(), string::make(value)));
        }
        for (key, &value) in &item.integers {
            collected.push((key.clone(), collections::number_int(i64::from(value))));
        }
        for (key, bytes) in &item.blobs {
            collected.push((key.clone(), data::make(bytes)));
        }
        for (key, &dictionary) in &item.dictionaries {
            if dictionary != 0 {
                collected.push((key.clone(), counted::retain(dictionary)));
            }
        }
        collected
    };
    let pairs: Vec<(Id, Id)> = entries
        .into_iter()
        .map(|(key, value)| (string::make(&key), value))
        .collect();
    *out_properties = collections::dictionary_from(&pairs);
    // The dictionary holds its own references.
    for (key, value) in pairs {
        counted::release(key);
        counted::release(value);
    }
    STATUS_OK
}

pub(super) unsafe extern "C" fn remove_property(object: u32, property_name: Id) -> i32 {
    let Some(key) = canonical_property_key(property_name) else {
        return UNKNOWN_PROPERTY;
    };
    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(item) = guard.objects.get_mut(&object) else {
        return OBJECT_NOT_FOUND;
    };
    let removed_string = item.strings.remove(&key).is_some();
    let removed_int = item.integers.remove(&key).is_some();
    let removed_blob = item.blobs.remove(&key).is_some();
    let removed_dict = item.dictionaries.remove(&key);
    if let Some(old) = removed_dict {
        if old != 0 {
            counted::release(old);
        }
    }
    if removed_string || removed_int || removed_blob || removed_dict.is_some() {
        STATUS_OK
    } else {
        UNKNOWN_PROPERTY
    }
}

pub(super) unsafe extern "C" fn find_by_unique_id(unique_id: i32, out_object: *mut u32, out_type: *mut i32) -> i32 {
    let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (&handle, item) in &guard.objects {
        if item.unique_id == unique_id {
            if !out_object.is_null() {
                *out_object = handle;
            }
            if !out_type.is_null() {
                *out_type = item.kind.midi_object_type();
            }
            return STATUS_OK;
        }
    }
    OBJECT_NOT_FOUND
}
