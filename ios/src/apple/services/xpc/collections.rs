//! XPC array and dictionary containers (`xpc_array_*`, `xpc_dictionary_*`).
//!
//! Used by `super::register` and `super::connections`. Uses `super::{allocate_object, values,
//! xpc_release, xpc_retain, xpc_store, XpcValue}`, `crate::apple_system::mach::BlockHeader`,
//! and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, XPC array calls, XPC dictionary calls, and typed dictionary
//! convenience helpers.

use super::values::{
    bool_create, bool_get_value, data_create, data_get_bytes_pointer, data_get_length, double_create, double_get_value,
    int64_create, int64_get_value, string_create, string_get_pointer, uint64_create, uint64_get_value,
};
use super::{allocate_object, xpc_release, xpc_retain, xpc_store, XpcValue};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;
use std::ffi::{CStr, CString};

const ARRAY_APPEND: usize = usize::MAX;

struct RetainedValues(Vec<Id>);

impl Drop for RetainedValues {
    fn drop(&mut self) {
        for item in self.0.drain(..) {
            xpc_release(item);
        }
    }
}

struct RetainedEntries(Vec<(CString, Id)>);

impl Drop for RetainedEntries {
    fn drop(&mut self) {
        for (_, value) in self.0.drain(..) {
            xpc_release(value);
        }
    }
}

/// Registers all `xpc_array_*` and `xpc_dictionary_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("xpc_array_create", array_create as usize);
    registry.function("xpc_array_get_count", array_get_count as usize);
    registry.function("xpc_array_get_value", array_get_value as usize);
    registry.function("xpc_array_set_value", array_set_value as usize);
    registry.function("xpc_array_append_value", array_append_value as usize);
    registry.function("xpc_array_apply", array_apply as usize);

    registry.function("xpc_dictionary_create", dictionary_create as usize);
    registry.function("xpc_dictionary_create_reply", dictionary_create_reply as usize);
    registry.function("xpc_dictionary_get_count", dictionary_get_count as usize);
    registry.function("xpc_dictionary_get_value", dictionary_get_value as usize);
    registry.function("xpc_dictionary_set_value", dictionary_set_value as usize);
    registry.function("xpc_dictionary_apply", dictionary_apply as usize);
    registry.function(
        "xpc_dictionary_get_remote_connection",
        dictionary_get_remote_connection as usize,
    );
    registry.function("xpc_dictionary_get_bool", dictionary_get_bool as usize);
    registry.function("xpc_dictionary_set_bool", dictionary_set_bool as usize);
    registry.function("xpc_dictionary_get_int64", dictionary_get_int64 as usize);
    registry.function("xpc_dictionary_set_int64", dictionary_set_int64 as usize);
    registry.function("xpc_dictionary_get_uint64", dictionary_get_uint64 as usize);
    registry.function("xpc_dictionary_set_uint64", dictionary_set_uint64 as usize);
    registry.function("xpc_dictionary_get_double", dictionary_get_double as usize);
    registry.function("xpc_dictionary_set_double", dictionary_set_double as usize);
    registry.function("xpc_dictionary_get_string", dictionary_get_string as usize);
    registry.function("xpc_dictionary_set_string", dictionary_set_string as usize);
    registry.function("xpc_dictionary_get_data", dictionary_get_data as usize);
    registry.function("xpc_dictionary_set_data", dictionary_set_data as usize);
}

unsafe extern "C" fn array_create(objects: *const Id, count: usize) -> Id {
    let mut items = Vec::with_capacity(count);
    if !objects.is_null() {
        for index in 0..count {
            let item = *objects.add(index);
            if item != 0 {
                xpc_retain(item);
                items.push(item);
            }
        }
    }
    allocate_object(XpcValue::Array(items))
}

extern "C" fn array_get_count(array: Id) -> usize {
    match xpc_store().lock().unwrap().get(&array) {
        Some(XpcValue::Array(items)) => items.len(),
        _ => 0,
    }
}

extern "C" fn array_get_value(array: Id, index: usize) -> Id {
    match xpc_store().lock().unwrap().get(&array) {
        Some(XpcValue::Array(items)) => items.get(index).copied().unwrap_or(0),
        _ => 0,
    }
}

extern "C" fn array_set_value(array: Id, index: usize, value: Id) {
    if array == 0 || value == 0 {
        return;
    }
    xpc_retain(value);
    let replaced = {
        let mut store = xpc_store().lock().unwrap();
        let Some(XpcValue::Array(items)) = store.get_mut(&array) else {
            drop(store);
            xpc_release(value);
            return;
        };
        if index == ARRAY_APPEND || index >= items.len() {
            items.push(value);
            None
        } else {
            Some(std::mem::replace(&mut items[index], value))
        }
    };
    if let Some(old) = replaced {
        xpc_release(old);
    }
}

extern "C" fn array_append_value(array: Id, value: Id) {
    array_set_value(array, ARRAY_APPEND, value);
}

unsafe extern "C" fn array_apply(array: Id, block: usize) -> bool {
    if array == 0 || block == 0 {
        return false;
    }
    let invoke = (*(block as *const BlockHeader)).invoke;
    if invoke == 0 {
        return false;
    }
    let snapshot = {
        let store = xpc_store().lock().unwrap();
        let Some(XpcValue::Array(items)) = store.get(&array) else {
            return false;
        };
        for &item in items {
            xpc_retain(item);
        }
        RetainedValues(items.clone())
    };
    let callback: extern "C" fn(usize, usize, Id) -> u8 = std::mem::transmute(invoke);
    for (index, &item) in snapshot.0.iter().enumerate() {
        if callback(block, index, item) == 0 {
            return false;
        }
    }
    true
}

unsafe extern "C" fn dictionary_create(keys: *const *const libc::c_char, values: *const Id, count: usize) -> Id {
    let mut entries = Vec::with_capacity(count);
    if !keys.is_null() && !values.is_null() {
        for index in 0..count {
            let key_pointer = *keys.add(index);
            let value = *values.add(index);
            if key_pointer.is_null() || value == 0 {
                continue;
            }
            let key = CStr::from_ptr(key_pointer).to_owned();
            xpc_retain(value);
            if let Some((_, existing)) = entries.iter_mut().find(|(name, _)| *name == key) {
                let old = std::mem::replace(existing, value);
                xpc_release(old);
            } else {
                entries.push((key, value));
            }
        }
    }
    allocate_object(XpcValue::Dictionary {
        entries,
        remote_connection: 0,
        request_token: None,
        reply_token: None,
    })
}

extern "C" fn dictionary_create_reply(original: Id) -> Id {
    let (remote, token) = match xpc_store().lock().unwrap().get(&original) {
        Some(XpcValue::Dictionary {
            remote_connection,
            request_token,
            ..
        }) if *remote_connection != 0 => (*remote_connection, *request_token),
        _ => return 0,
    };
    xpc_retain(remote);
    allocate_object(XpcValue::Dictionary {
        entries: Vec::new(),
        remote_connection: remote,
        request_token: None,
        reply_token: token,
    })
}

extern "C" fn dictionary_get_count(dictionary: Id) -> usize {
    match xpc_store().lock().unwrap().get(&dictionary) {
        Some(XpcValue::Dictionary { entries, .. }) => entries.len(),
        Some(XpcValue::Error { .. }) => 1,
        _ => 0,
    }
}

pub(super) unsafe extern "C" fn dictionary_get_value(dictionary: Id, key: *const libc::c_char) -> Id {
    if dictionary == 0 || key.is_null() {
        return 0;
    }
    let key_bytes = CStr::from_ptr(key).to_bytes();
    match xpc_store().lock().unwrap().get(&dictionary) {
        Some(XpcValue::Dictionary { entries, .. }) => entries
            .iter()
            .find(|(name, _)| name.as_bytes() == key_bytes)
            .map_or(0, |(_, value)| *value),
        Some(XpcValue::Error { description_object }) if key_bytes == b"XPCErrorDescription" => *description_object,
        _ => 0,
    }
}

pub(super) unsafe extern "C" fn dictionary_set_value(dictionary: Id, key: *const libc::c_char, value: Id) {
    if dictionary == 0 || key.is_null() {
        return;
    }
    let owned_key = CStr::from_ptr(key).to_owned();
    if value != 0 {
        xpc_retain(value);
    }
    let removed = {
        let mut store = xpc_store().lock().unwrap();
        let Some(XpcValue::Dictionary { entries, .. }) = store.get_mut(&dictionary) else {
            drop(store);
            if value != 0 {
                xpc_release(value);
            }
            return;
        };
        if value == 0 {
            entries
                .iter()
                .position(|(name, _)| *name == owned_key)
                .map(|position| entries.remove(position).1)
        } else if let Some((_, slot)) = entries.iter_mut().find(|(name, _)| *name == owned_key) {
            Some(std::mem::replace(slot, value))
        } else {
            entries.push((owned_key, value));
            None
        }
    };
    if let Some(old) = removed {
        xpc_release(old);
    }
}

unsafe extern "C" fn dictionary_apply(dictionary: Id, block: usize) -> bool {
    if dictionary == 0 || block == 0 {
        return false;
    }
    let invoke = (*(block as *const BlockHeader)).invoke;
    if invoke == 0 {
        return false;
    }
    let snapshot = {
        let store = xpc_store().lock().unwrap();
        let entries: Vec<(CString, Id)> = match store.get(&dictionary) {
            Some(XpcValue::Dictionary { entries, .. }) => entries.clone(),
            Some(XpcValue::Error { description_object }) => {
                vec![(
                    CString::new("XPCErrorDescription").unwrap_or_default(),
                    *description_object,
                )]
            }
            _ => return false,
        };
        for &(_, value) in &entries {
            xpc_retain(value);
        }
        RetainedEntries(entries)
    };
    let callback: extern "C" fn(usize, *const libc::c_char, Id) -> u8 = std::mem::transmute(invoke);
    for (key, value) in &snapshot.0 {
        if callback(block, key.as_ptr(), *value) == 0 {
            return false;
        }
    }
    true
}

extern "C" fn dictionary_get_remote_connection(dictionary: Id) -> Id {
    match xpc_store().lock().unwrap().get(&dictionary) {
        Some(XpcValue::Dictionary { remote_connection, .. }) => *remote_connection,
        _ => 0,
    }
}

/// Associates `connection` and an optional request token with a dictionary before peer delivery.
pub(super) fn prepare_dictionary_delivery(dictionary: Id, connection: Id, token: Option<u64>) -> bool {
    if dictionary == 0 || connection == 0 {
        return false;
    }
    xpc_retain(connection);
    let previous = {
        let mut store = xpc_store().lock().unwrap();
        match store.get_mut(&dictionary) {
            Some(XpcValue::Dictionary {
                remote_connection,
                request_token,
                reply_token,
                ..
            }) => {
                *request_token = token;
                *reply_token = None;
                Some(std::mem::replace(remote_connection, connection))
            }
            _ => None,
        }
    };
    match previous {
        Some(old) => {
            if old != 0 {
                xpc_release(old);
            }
            true
        }
        None => {
            xpc_release(connection);
            false
        }
    }
}

/// Returns the reply token attached by `xpc_dictionary_create_reply`, if this dictionary is a reply.
pub(super) fn dictionary_reply_token(dictionary: Id) -> Option<u64> {
    match xpc_store().lock().unwrap().get(&dictionary) {
        Some(XpcValue::Dictionary { reply_token, .. }) => *reply_token,
        _ => None,
    }
}

/// Clears the reply token once a reply dictionary has been routed to its waiting sender.
pub(super) fn clear_dictionary_reply_token(dictionary: Id) {
    if let Some(XpcValue::Dictionary { reply_token, .. }) = xpc_store().lock().unwrap().get_mut(&dictionary) {
        *reply_token = None;
    }
}

unsafe extern "C" fn dictionary_get_bool(dictionary: Id, key: *const libc::c_char) -> bool {
    bool_get_value(dictionary_get_value(dictionary, key))
}

unsafe extern "C" fn dictionary_set_bool(dictionary: Id, key: *const libc::c_char, value: bool) {
    dictionary_set_value(dictionary, key, bool_create(value));
}

unsafe extern "C" fn dictionary_get_int64(dictionary: Id, key: *const libc::c_char) -> i64 {
    int64_get_value(dictionary_get_value(dictionary, key))
}

unsafe extern "C" fn dictionary_set_int64(dictionary: Id, key: *const libc::c_char, value: i64) {
    let created = int64_create(value);
    dictionary_set_value(dictionary, key, created);
    xpc_release(created);
}

unsafe extern "C" fn dictionary_get_uint64(dictionary: Id, key: *const libc::c_char) -> u64 {
    uint64_get_value(dictionary_get_value(dictionary, key))
}

unsafe extern "C" fn dictionary_set_uint64(dictionary: Id, key: *const libc::c_char, value: u64) {
    let created = uint64_create(value);
    dictionary_set_value(dictionary, key, created);
    xpc_release(created);
}

unsafe extern "C" fn dictionary_get_double(dictionary: Id, key: *const libc::c_char) -> f64 {
    let value = dictionary_get_value(dictionary, key);
    if value == 0 {
        return 0.0;
    }
    double_get_value(value)
}

unsafe extern "C" fn dictionary_set_double(dictionary: Id, key: *const libc::c_char, value: f64) {
    let created = double_create(value);
    dictionary_set_value(dictionary, key, created);
    xpc_release(created);
}

unsafe extern "C" fn dictionary_get_string(dictionary: Id, key: *const libc::c_char) -> *const libc::c_char {
    string_get_pointer(dictionary_get_value(dictionary, key))
}

unsafe extern "C" fn dictionary_set_string(dictionary: Id, key: *const libc::c_char, value: *const libc::c_char) {
    let created = string_create(value);
    dictionary_set_value(dictionary, key, created);
    xpc_release(created);
}

unsafe extern "C" fn dictionary_get_data(
    dictionary: Id,
    key: *const libc::c_char,
    length_out: *mut usize,
) -> *const u8 {
    let value = dictionary_get_value(dictionary, key);
    if !length_out.is_null() {
        *length_out = data_get_length(value);
    }
    data_get_bytes_pointer(value)
}

unsafe extern "C" fn dictionary_set_data(dictionary: Id, key: *const libc::c_char, bytes: *const u8, length: usize) {
    let created = data_create(bytes, length);
    dictionary_set_value(dictionary, key, created);
    xpc_release(created);
}
