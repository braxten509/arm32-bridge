//! CoreFoundation `CFBag` multiset collection with custom and standard `CFType` callbacks.
//!
//! Used by `super::register` at startup and by the 32-bit bridge (`is_raw_bag`) so bags created
//! with NULL or custom callbacks keep raw pointer/integer values without mis-bridging objects.
//!
//! Uses `super::callbacks`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `BagState` and table, `register`, public `is_raw_bag`, internal helpers,
//! and all 17 `CFBag*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::callbacks::{is_standard_six_callbacks, SixFieldCallBacks};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const CONTAINER_INSTANCE_SIZE: usize = 8;

#[derive(Clone)]
struct BagState {
    callbacks: SixFieldCallBacks,
    raw_values: bool,
    entries: Vec<(usize, usize)>,
}

static BAG_CLASS: OnceLock<Class> = OnceLock::new();
static BAG_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn bags() -> &'static Mutex<HashMap<Id, BagState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, BagState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFBag` and all 17 `CFBag*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let bag_class = object::define_class("__CFBag", "NSObject", CONTAINER_INSTANCE_SIZE);
    let bag_type_id = type_ids::bind_counted_class(bag_class);
    BAG_CLASS.set(bag_class).ok();
    BAG_TYPE_ID.set(bag_type_id).ok();

    registry.function("CFBagAddValue", cf_bag_add_value as usize);
    registry.function("CFBagApplyFunction", cf_bag_apply_function as usize);
    registry.function("CFBagContainsValue", cf_bag_contains_value as usize);
    registry.function("CFBagCreate", cf_bag_create as usize);
    registry.function("CFBagCreateCopy", cf_bag_create_copy as usize);
    registry.function("CFBagCreateMutable", cf_bag_create_mutable as usize);
    registry.function("CFBagCreateMutableCopy", cf_bag_create_mutable_copy as usize);
    registry.function("CFBagGetCount", cf_bag_get_count as usize);
    registry.function("CFBagGetCountOfValue", cf_bag_get_count_of_value as usize);
    registry.function("CFBagGetTypeID", cf_bag_get_type_id as usize);
    registry.function("CFBagGetValue", cf_bag_get_value as usize);
    registry.function("CFBagGetValueIfPresent", cf_bag_get_value_if_present as usize);
    registry.function("CFBagGetValues", cf_bag_get_values as usize);
    registry.function("CFBagRemoveAllValues", cf_bag_remove_all_values as usize);
    registry.function("CFBagRemoveValue", cf_bag_remove_value as usize);
    registry.function("CFBagReplaceValue", cf_bag_replace_value as usize);
    registry.function("CFBagSetValue", cf_bag_set_value as usize);
}

/// Reports whether `bag` stores raw non-object values (created with NULL or custom callbacks).
pub fn is_raw_bag(bag: Id) -> bool {
    bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .is_some_and(|state| state.raw_values)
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

fn equal_with(callbacks: &SixFieldCallBacks, first: usize, second: usize) -> bool {
    match callbacks.equal {
        Some(equal) => equal(first, second),
        None => first == second,
    }
}

fn clean_up_bag(object_id: Id) {
    let removed = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if let Some(release) = state.callbacks.release {
            for (value, _count) in state.entries {
                release(0, value);
            }
        }
    }
    runtime::object_finished(object_id);
}

fn create_bag_with_kind(values: &[(usize, usize)], table: SixFieldCallBacks, raw_values: bool) -> Id {
    let Some(&class) = BAG_CLASS.get() else {
        return 0;
    };
    let mut entries: Vec<(usize, usize)> = Vec::new();
    for &(value, multiplicity) in values {
        if multiplicity == 0 {
            continue;
        }
        if let Some(existing) = entries
            .iter_mut()
            .find(|(stored, _)| equal_with(&table, *stored, value))
        {
            existing.1 = existing.1.saturating_add(multiplicity);
        } else {
            let retained = table.retain.map_or(value, |retain| retain(0, value));
            entries.push((retained, multiplicity));
        }
    }
    let object_id = runtime::alloc_instance(class);
    bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object_id,
        BagState {
            callbacks: table,
            raw_values,
            entries,
        },
    );
    counted::track(object_id, clean_up_bag);
    object_id
}

fn create_bag(values: &[usize], callbacks: *const SixFieldCallBacks) -> Id {
    let table = if callbacks.is_null() {
        empty_six()
    } else {
        unsafe { *callbacks }
    };
    let raw_values = !is_standard_six_callbacks(callbacks);
    let pairs: Vec<(usize, usize)> = values.iter().map(|&value| (value, 1)).collect();
    create_bag_with_kind(&pairs, table, raw_values)
}

extern "C" fn cf_bag_get_type_id() -> usize {
    *BAG_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_bag_create(
    _allocator: usize,
    values: *const usize,
    count: isize,
    callbacks: *const SixFieldCallBacks,
) -> Id {
    let slice = if values.is_null() || count <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(values, count as usize) }
    };
    create_bag(slice, callbacks)
}

extern "C" fn cf_bag_create_mutable(_allocator: usize, _capacity: isize, callbacks: *const SixFieldCallBacks) -> Id {
    create_bag(&[], callbacks)
}

extern "C" fn cf_bag_create_copy(_allocator: usize, bag: Id) -> Id {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return 0;
    };
    create_bag_with_kind(&state.entries, state.callbacks, state.raw_values)
}

extern "C" fn cf_bag_create_mutable_copy(allocator: usize, _capacity: isize, bag: Id) -> Id {
    cf_bag_create_copy(allocator, bag)
}

extern "C" fn cf_bag_add_value(bag: Id, value: usize) {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return;
    };
    let found = state
        .entries
        .iter()
        .position(|&(stored, _)| equal_with(&state.callbacks, stored, value));
    if let Some(index) = found {
        let incremented = {
            let mut table = bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            table
                .get_mut(&bag)
                .and_then(|entry| entry.entries.get_mut(index))
                .is_some_and(|item| {
                    item.1 = item.1.saturating_add(1);
                    true
                })
        };
        if incremented {
            return;
        }
    }
    let retained = state.callbacks.retain.map_or(value, |retain| retain(0, value));
    let inserted = {
        let mut table = bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = table.get_mut(&bag) {
            entry.entries.push((retained, 1));
            true
        } else {
            false
        }
    };
    if !inserted {
        if let Some(release) = state.callbacks.release {
            release(0, retained);
        }
    }
}

extern "C" fn cf_bag_apply_function(bag: Id, applier: Option<extern "C" fn(usize, usize)>, context: usize) {
    let Some(applier) = applier else {
        return;
    };
    let entries = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .map(|state| state.entries.clone())
        .unwrap_or_default();
    for (value, count) in entries {
        for _ in 0..count {
            applier(value, context);
        }
    }
}

extern "C" fn cf_bag_contains_value(bag: Id, value: usize) -> bool {
    cf_bag_get_count_of_value(bag, value) > 0
}

extern "C" fn cf_bag_get_count(bag: Id) -> isize {
    bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .map_or(0, |state| {
            state.entries.iter().map(|&(_, count)| count).sum::<usize>() as isize
        })
}

extern "C" fn cf_bag_get_count_of_value(bag: Id, value: usize) -> isize {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return 0;
    };
    state
        .entries
        .iter()
        .find(|&&(stored, _)| equal_with(&state.callbacks, stored, value))
        .map_or(0, |&(_, count)| count as isize)
}

extern "C" fn cf_bag_get_value(bag: Id, value: usize) -> usize {
    let mut out = 0usize;
    if cf_bag_get_value_if_present(bag, value, &mut out) {
        out
    } else {
        0
    }
}

extern "C" fn cf_bag_get_value_if_present(bag: Id, candidate: usize, out_value: *mut usize) -> bool {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return false;
    };
    if let Some(&(stored, _)) = state
        .entries
        .iter()
        .find(|&&(stored, _)| equal_with(&state.callbacks, stored, candidate))
    {
        if !out_value.is_null() {
            unsafe { *out_value = stored };
        }
        return true;
    }
    false
}

extern "C" fn cf_bag_get_values(bag: Id, values: *mut usize) {
    if values.is_null() {
        return;
    }
    let entries = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .map(|state| state.entries.clone())
        .unwrap_or_default();
    let mut index = 0usize;
    for (value, count) in entries {
        for _ in 0..count {
            unsafe { *values.add(index) = value };
            index += 1;
        }
    }
}

extern "C" fn cf_bag_remove_all_values(bag: Id) {
    let removed = {
        let mut table = bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&bag)
            .map(|state| (state.callbacks, std::mem::take(&mut state.entries)))
    };
    if let Some((callbacks, entries)) = removed {
        if let Some(release) = callbacks.release {
            for (value, _count) in entries {
                release(0, value);
            }
        }
    }
}

extern "C" fn cf_bag_remove_value(bag: Id, value: usize) {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return;
    };
    let Some(position) = state
        .entries
        .iter()
        .position(|&(stored, _)| equal_with(&state.callbacks, stored, value))
    else {
        return;
    };
    let removed = {
        let mut table = bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&bag).and_then(|entry| {
            let item = entry.entries.get_mut(position)?;
            if item.1 > 1 {
                item.1 -= 1;
                None
            } else {
                Some(entry.entries.remove(position).0)
            }
        })
    };
    if let (Some(stored), Some(release)) = (removed, state.callbacks.release) {
        release(0, stored);
    }
}

extern "C" fn cf_bag_replace_value(bag: Id, value: usize) {
    let snapshot = bags()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&bag)
        .cloned();
    let Some(state) = snapshot else {
        return;
    };
    let Some(position) = state
        .entries
        .iter()
        .position(|&(stored, _)| equal_with(&state.callbacks, stored, value))
    else {
        return;
    };
    let retained = state.callbacks.retain.map_or(value, |retain| retain(0, value));
    let old = {
        let mut table = bags().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&bag)
            .filter(|entry| position < entry.entries.len())
            .map(|entry| std::mem::replace(&mut entry.entries[position].0, retained))
    };
    if let (Some(old_value), Some(release)) = (old, state.callbacks.release) {
        release(0, old_value);
    }
}

extern "C" fn cf_bag_set_value(bag: Id, value: usize) {
    if cf_bag_contains_value(bag, value) {
        cf_bag_replace_value(bag, value);
    } else {
        cf_bag_add_value(bag, value);
    }
}
