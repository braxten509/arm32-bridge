//! CoreFoundation `CFDictionary*` functions with both toll-free `NSDictionary` and custom callbacks.
//!
//! Used by `super::register` at startup, by `super::collections_bridge` for dispatching custom
//! dictionaries from `CFDictionaryGetValue`/`GetCount`/`GetKeysAndValues`, and by the 32-bit
//! bridge (`is_raw_dictionary_keys`, `is_raw_dictionary_values`) so raw pointer/integer
//! dictionaries never crash by treating non-object keys or values as Objective-C objects.
//!
//! Uses `super::callbacks`, `crate::apple::core_data::collections`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CustomDictionaryState`, `register`, public dispatch/query helpers,
//! custom-entry helpers, and `CFDictionary*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::callbacks::{is_standard_five_callbacks, is_standard_six_callbacks, FiveFieldCallBacks, SixFieldCallBacks};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

#[derive(Clone)]
struct CustomDictionaryState {
    key_callbacks: SixFieldCallBacks,
    value_callbacks: FiveFieldCallBacks,
    raw_keys: bool,
    raw_values: bool,
    entries: Vec<(usize, usize)>,
}

fn custom_dictionaries() -> &'static Mutex<HashMap<Id, CustomDictionaryState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, CustomDictionaryState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the 15 `CFDictionary*` creation, query, and mutation C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFDictionaryAddValue", cf_dictionary_add_value as usize);
    registry.function("CFDictionaryApplyFunction", cf_dictionary_apply_function as usize);
    registry.function("CFDictionaryContainsKey", cf_dictionary_contains_key as usize);
    registry.function("CFDictionaryContainsValue", cf_dictionary_contains_value as usize);
    registry.function("CFDictionaryCreate", cf_dictionary_create as usize);
    registry.function("CFDictionaryCreateCopy", cf_dictionary_create_copy as usize);
    registry.function("CFDictionaryCreateMutable", cf_dictionary_create_mutable as usize);
    registry.function(
        "CFDictionaryCreateMutableCopy",
        cf_dictionary_create_mutable_copy as usize,
    );
    registry.function("CFDictionaryGetCountOfKey", cf_dictionary_get_count_of_key as usize);
    registry.function("CFDictionaryGetCountOfValue", cf_dictionary_get_count_of_value as usize);
    registry.function(
        "CFDictionaryGetValueIfPresent",
        cf_dictionary_get_value_if_present as usize,
    );
    registry.function("CFDictionaryRemoveAllValues", cf_dictionary_remove_all_values as usize);
    registry.function("CFDictionaryRemoveValue", cf_dictionary_remove_value as usize);
    registry.function("CFDictionaryReplaceValue", cf_dictionary_replace_value as usize);
    registry.function("CFDictionarySetValue", cf_dictionary_set_value as usize);
}

/// Reports whether `dictionary` stores raw non-object keys (created with NULL or custom key callbacks).
pub fn is_raw_dictionary_keys(dictionary: Id) -> bool {
    custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .is_some_and(|state| state.raw_keys)
}

/// Reports whether `dictionary` stores raw non-object values (created with NULL or custom value callbacks).
pub fn is_raw_dictionary_values(dictionary: Id) -> bool {
    custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .is_some_and(|state| state.raw_values)
}

/// Returns the entry count if `dictionary` uses custom callbacks, or `None` for standard `NSDictionary`.
pub(super) fn custom_count(dictionary: Id) -> Option<isize> {
    custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .map(|state| state.entries.len() as isize)
}

/// Looks up `key` if `dictionary` uses custom callbacks, returning `Some(Some(value))` when found.
pub(super) fn custom_get(dictionary: Id, key: usize) -> Option<Option<usize>> {
    let state = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned()?;
    Some(
        state
            .entries
            .iter()
            .find(|&&(stored_key, _)| keys_equal_with(&state.key_callbacks, stored_key, key))
            .map(|&(_, value)| value),
    )
}

/// Returns all `(key, value)` pairs if `dictionary` uses custom callbacks.
pub(super) fn custom_pairs(dictionary: Id) -> Option<Vec<(usize, usize)>> {
    custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .map(|state| state.entries.clone())
}

fn keys_equal_with(callbacks: &SixFieldCallBacks, first: usize, second: usize) -> bool {
    match callbacks.equal {
        Some(equal) => equal(first, second),
        None => first == second,
    }
}

fn values_equal_with(callbacks: &FiveFieldCallBacks, first: usize, second: usize) -> bool {
    match callbacks.equal {
        Some(equal) => equal(first, second),
        None => first == second,
    }
}

fn empty_six() -> SixFieldCallBacks {
    SixFieldCallBacks {
        version: 0,
        retain: None,
        release: None,
        copy_description: None,
        equal: None,
        hash: None,
    }
}

fn empty_five() -> FiveFieldCallBacks {
    FiveFieldCallBacks {
        version: 0,
        retain: None,
        release: None,
        copy_description: None,
        equal: None,
    }
}

fn standard_values_equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) as u8 != 0)
}

fn create_dictionary(
    keys: &[usize],
    values: &[usize],
    key_callbacks: *const SixFieldCallBacks,
    value_callbacks: *const FiveFieldCallBacks,
    mutable: bool,
) -> Id {
    let standard_keys = is_standard_six_callbacks(key_callbacks);
    let standard_values = is_standard_five_callbacks(value_callbacks);
    if standard_keys && standard_values {
        let pairs: Vec<(Id, Id)> = keys.iter().copied().zip(values.iter().copied()).collect();
        let base = collections::dictionary_from(&pairs);
        return if mutable {
            runtime::send(base, "mutableCopy", &[])
        } else {
            base
        };
    }
    let key_table = if key_callbacks.is_null() {
        empty_six()
    } else {
        unsafe { *key_callbacks }
    };
    let value_table = if value_callbacks.is_null() {
        empty_five()
    } else {
        unsafe { *value_callbacks }
    };
    let class = if mutable {
        runtime::class_named("NSMutableDictionary")
    } else {
        runtime::class_named("NSDictionary")
    };
    let object = runtime::alloc_instance(class);
    let mut entries: Vec<(usize, usize)> = Vec::with_capacity(keys.len());
    for (&raw_key, &raw_value) in keys.iter().zip(values.iter()) {
        if let Some(position) = entries
            .iter()
            .position(|&(existing_key, _)| keys_equal_with(&key_table, existing_key, raw_key))
        {
            let retained_value = value_table.retain.map_or(raw_value, |retain| retain(0, raw_value));
            let old_value = std::mem::replace(&mut entries[position].1, retained_value);
            if let Some(release) = value_table.release {
                release(0, old_value);
            }
        } else {
            let retained_key = key_table.retain.map_or(raw_key, |retain| retain(0, raw_key));
            let retained_value = value_table.retain.map_or(raw_value, |retain| retain(0, raw_value));
            entries.push((retained_key, retained_value));
        }
    }
    custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            CustomDictionaryState {
                key_callbacks: key_table,
                value_callbacks: value_table,
                raw_keys: !standard_keys,
                raw_values: !standard_values,
                entries,
            },
        );
    object
}

extern "C" fn cf_dictionary_create(
    _allocator: usize,
    keys: *const usize,
    values: *const usize,
    count: isize,
    key_callbacks: *const SixFieldCallBacks,
    value_callbacks: *const FiveFieldCallBacks,
) -> Id {
    let (key_slice, value_slice) = if keys.is_null() || values.is_null() || count <= 0 {
        (&[][..], &[][..])
    } else {
        unsafe {
            (
                std::slice::from_raw_parts(keys, count as usize),
                std::slice::from_raw_parts(values, count as usize),
            )
        }
    };
    create_dictionary(key_slice, value_slice, key_callbacks, value_callbacks, false)
}

extern "C" fn cf_dictionary_create_mutable(
    _allocator: usize,
    _capacity: isize,
    key_callbacks: *const SixFieldCallBacks,
    value_callbacks: *const FiveFieldCallBacks,
) -> Id {
    create_dictionary(&[], &[], key_callbacks, value_callbacks, true)
}

extern "C" fn cf_dictionary_create_copy(_allocator: usize, dictionary: Id) -> Id {
    if dictionary == 0 {
        return 0;
    }
    let custom = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned();
    if let Some(state) = custom {
        let keys: Vec<usize> = state.entries.iter().map(|&(key, _)| key).collect();
        let values: Vec<usize> = state.entries.iter().map(|&(_, value)| value).collect();
        return create_dictionary(&keys, &values, &state.key_callbacks, &state.value_callbacks, false);
    }
    collections::dictionary_from(&collections::dictionary_pairs(dictionary))
}

extern "C" fn cf_dictionary_create_mutable_copy(_allocator: usize, _capacity: isize, dictionary: Id) -> Id {
    if dictionary == 0 {
        return runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
    }
    let custom = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned();
    if let Some(state) = custom {
        let keys: Vec<usize> = state.entries.iter().map(|&(key, _)| key).collect();
        let values: Vec<usize> = state.entries.iter().map(|&(_, value)| value).collect();
        return create_dictionary(&keys, &values, &state.key_callbacks, &state.value_callbacks, true);
    }
    let base = collections::dictionary_from(&collections::dictionary_pairs(dictionary));
    runtime::send(base, "mutableCopy", &[])
}

extern "C" fn cf_dictionary_add_value(dictionary: Id, key: usize, value: usize) {
    if dictionary == 0 || cf_dictionary_contains_key(dictionary, key) {
        return;
    }
    cf_dictionary_set_value(dictionary, key, value);
}

extern "C" fn cf_dictionary_apply_function(
    dictionary: Id,
    applier: Option<extern "C" fn(usize, usize, usize)>,
    context: usize,
) {
    let Some(applier) = applier else {
        return;
    };
    if dictionary == 0 {
        return;
    }
    let pairs = custom_pairs(dictionary).unwrap_or_else(|| collections::dictionary_pairs(dictionary));
    for (key, value) in pairs {
        applier(key, value, context);
    }
}

extern "C" fn cf_dictionary_contains_key(dictionary: Id, key: usize) -> bool {
    cf_dictionary_get_value_if_present(dictionary, key, std::ptr::null_mut())
}

extern "C" fn cf_dictionary_contains_value(dictionary: Id, value: usize) -> bool {
    cf_dictionary_get_count_of_value(dictionary, value) > 0
}

extern "C" fn cf_dictionary_get_count_of_key(dictionary: Id, key: usize) -> isize {
    isize::from(cf_dictionary_contains_key(dictionary, key))
}

extern "C" fn cf_dictionary_get_count_of_value(dictionary: Id, value: usize) -> isize {
    if dictionary == 0 {
        return 0;
    }
    let custom = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned();
    if let Some(state) = custom {
        return state
            .entries
            .iter()
            .filter(|&&(_, entry_value)| values_equal_with(&state.value_callbacks, entry_value, value))
            .count() as isize;
    }
    collections::dictionary_pairs(dictionary)
        .into_iter()
        .filter(|&(_, entry_value)| standard_values_equal(entry_value, value))
        .count() as isize
}

extern "C" fn cf_dictionary_get_value_if_present(dictionary: Id, key: usize, out_value: *mut usize) -> bool {
    if dictionary == 0 {
        return false;
    }
    if let Some(found) = custom_get(dictionary, key) {
        if let Some(value) = found {
            if !out_value.is_null() {
                unsafe { *out_value = value };
            }
            return true;
        }
        return false;
    }
    for (stored_key, stored_value) in collections::dictionary_pairs(dictionary) {
        if standard_values_equal(stored_key, key) {
            if !out_value.is_null() {
                unsafe { *out_value = stored_value };
            }
            return true;
        }
    }
    false
}

extern "C" fn cf_dictionary_remove_all_values(dictionary: Id) {
    if dictionary == 0 {
        return;
    }
    let removed = {
        let mut table = custom_dictionaries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&dictionary).map(|state| {
            (
                state.key_callbacks,
                state.value_callbacks,
                std::mem::take(&mut state.entries),
            )
        })
    };
    if let Some((key_callbacks, value_callbacks, entries)) = removed {
        for (key, value) in entries {
            if let Some(release) = key_callbacks.release {
                release(0, key);
            }
            if let Some(release) = value_callbacks.release {
                release(0, value);
            }
        }
        return;
    }
    runtime::send(dictionary, "removeAllObjects", &[]);
}

extern "C" fn cf_dictionary_remove_value(dictionary: Id, key: usize) {
    if dictionary == 0 {
        return;
    }
    let snapshot = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned();
    if let Some(state) = snapshot {
        let index = state
            .entries
            .iter()
            .position(|&(stored_key, _)| keys_equal_with(&state.key_callbacks, stored_key, key));
        if let Some(position) = index {
            let removed = {
                let mut table = custom_dictionaries()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                table.get_mut(&dictionary).and_then(|entry| {
                    if position < entry.entries.len() {
                        Some(entry.entries.remove(position))
                    } else {
                        None
                    }
                })
            };
            if let Some((old_key, old_value)) = removed {
                if let Some(release) = state.key_callbacks.release {
                    release(0, old_key);
                }
                if let Some(release) = state.value_callbacks.release {
                    release(0, old_value);
                }
            }
        }
        return;
    }
    if key != 0 {
        runtime::send(dictionary, "removeObjectForKey:", &[key]);
    }
}

extern "C" fn cf_dictionary_replace_value(dictionary: Id, key: usize, value: usize) {
    if dictionary == 0 || !cf_dictionary_contains_key(dictionary, key) {
        return;
    }
    cf_dictionary_set_value(dictionary, key, value);
}

extern "C" fn cf_dictionary_set_value(dictionary: Id, key: usize, value: usize) {
    if dictionary == 0 {
        return;
    }
    let snapshot = custom_dictionaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&dictionary)
        .cloned();
    if let Some(state) = snapshot {
        let position = state
            .entries
            .iter()
            .position(|&(stored_key, _)| keys_equal_with(&state.key_callbacks, stored_key, key));
        let retained_value = state.value_callbacks.retain.map_or(value, |retain| retain(0, value));
        let old_value = if let Some(index) = position {
            let mut table = custom_dictionaries()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            table
                .get_mut(&dictionary)
                .filter(|entry| index < entry.entries.len())
                .map(|entry| std::mem::replace(&mut entry.entries[index].1, retained_value))
        } else {
            let retained_key = state.key_callbacks.retain.map_or(key, |retain| retain(0, key));
            let mut table = custom_dictionaries()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = table.get_mut(&dictionary) {
                entry.entries.push((retained_key, retained_value));
            }
            None
        };
        if let Some(replaced) = old_value {
            if let Some(release) = state.value_callbacks.release {
                release(0, replaced);
            }
        }
        return;
    }
    if key != 0 && value != 0 {
        counted::keep(key);
        counted::keep(value);
        runtime::send(dictionary, "setObject:forKey:", &[value, key]);
    }
}
