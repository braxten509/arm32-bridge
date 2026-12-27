//! CoreFoundation `CFSet` bridge supporting toll-free `NSSet` and custom-callback raw sets.
//!
//! Used by `super::register` at startup and by the 32-bit bridge (`is_raw_set`) to distinguish
//! raw pointer/integer sets from standard `CFType` object sets.
//!
//! Uses `super::{callbacks, places}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::{object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `CustomSetState` and table, `register`, public `is_raw_set`, callback
//! helpers, and all 17 `CFSet*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::callbacks::{is_standard_six_callbacks, SixFieldCallBacks};
use super::places::{Found, Places};
use crate::apple::core_data::collections;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const CONTAINER_INSTANCE_SIZE: usize = 8;

#[derive(Clone)]
struct CustomSetState {
    callbacks: SixFieldCallBacks,
    raw_values: bool,
    entries: Places<usize>,
}

static SET_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn custom_sets() -> &'static Mutex<HashMap<Id, CustomSetState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, CustomSetState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 17 `CFSet*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let set_class = runtime::class_named("NSSet");
    let set_type_id = if set_class != 0 {
        type_ids::register(set_class)
    } else {
        let fallback = object::define_class("__CFSet", "NSObject", CONTAINER_INSTANCE_SIZE);
        type_ids::bind_counted_class(fallback)
    };
    SET_TYPE_ID.set(set_type_id).ok();

    registry.function("CFSetAddValue", cf_set_add_value as usize);
    registry.function("CFSetApplyFunction", cf_set_apply_function as usize);
    registry.function("CFSetContainsValue", cf_set_contains_value as usize);
    registry.function("CFSetCreate", cf_set_create as usize);
    registry.function("CFSetCreateCopy", cf_set_create_copy as usize);
    registry.function("CFSetCreateMutable", cf_set_create_mutable as usize);
    registry.function("CFSetCreateMutableCopy", cf_set_create_mutable_copy as usize);
    registry.function("CFSetGetCount", cf_set_get_count as usize);
    registry.function("CFSetGetCountOfValue", cf_set_get_count_of_value as usize);
    registry.function("CFSetGetTypeID", cf_set_get_type_id as usize);
    registry.function("CFSetGetValue", cf_set_get_value as usize);
    registry.function("CFSetGetValueIfPresent", cf_set_get_value_if_present as usize);
    registry.function("CFSetGetValues", cf_set_get_values as usize);
    registry.function("CFSetRemoveAllValues", cf_set_remove_all_values as usize);
    registry.function("CFSetRemoveValue", cf_set_remove_value as usize);
    registry.function("CFSetReplaceValue", cf_set_replace_value as usize);
    registry.function("CFSetSetValue", cf_set_set_value as usize);
}

/// Reports whether `set` stores raw non-object values (created with NULL or custom callbacks).
pub fn is_raw_set(set: Id) -> bool {
    custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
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

/// Where `value` is in a set that uses custom callbacks, and those callbacks.
fn custom_place(set: Id, value: usize) -> Option<(Option<Found>, SixFieldCallBacks)> {
    let (search, callbacks) = {
        let table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.get(&set)?;
        (state.entries.search(value), state.callbacks)
    };
    Some((search.found(value), callbacks))
}

fn create_set(values: &[usize], callbacks: *const SixFieldCallBacks, mutable: bool) -> Id {
    if is_standard_six_callbacks(callbacks) {
        let class = if mutable {
            runtime::class_named("NSMutableSet")
        } else {
            runtime::class_named("NSSet")
        };
        // The caller's own set, as a `Create` call gives.
        let array = collections::array_from(values);
        let set = runtime::send(runtime::send(class, "alloc", &[]), "initWithArray:", &[array]);
        counted::release(array);
        return set;
    }
    let table = if callbacks.is_null() {
        empty_six()
    } else {
        unsafe { *callbacks }
    };
    let mut entries = Places::new(table.equal);
    for &value in values {
        if entries.search(value).found(value).is_none() {
            entries.push(table.retain.map_or(value, |retain| retain(0, value)));
        }
    }
    let class = if mutable {
        runtime::class_named("NSMutableSet")
    } else {
        runtime::class_named("NSSet")
    };
    let object_id = runtime::alloc_instance(class);
    custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            CustomSetState {
                callbacks: table,
                raw_values: true,
                entries,
            },
        );
    object_id
}

fn standard_set_items(set: Id) -> Vec<Id> {
    if set == 0 {
        return Vec::new();
    }
    let all = runtime::send(set, "allObjects", &[]);
    collections::array_items(all)
}

extern "C" fn cf_set_get_type_id() -> usize {
    *SET_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_set_create(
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
    create_set(slice, callbacks, false)
}

extern "C" fn cf_set_create_mutable(_allocator: usize, _capacity: isize, callbacks: *const SixFieldCallBacks) -> Id {
    create_set(&[], callbacks, true)
}

extern "C" fn cf_set_create_copy(_allocator: usize, set: Id) -> Id {
    if set == 0 {
        return 0;
    }
    let custom = custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .cloned();
    if let Some(state) = custom {
        return create_set(state.entries.all(), &state.callbacks, false);
    }
    runtime::send(set, "copyWithZone:", &[0])
}

extern "C" fn cf_set_create_mutable_copy(_allocator: usize, _capacity: isize, set: Id) -> Id {
    if set == 0 {
        return runtime::send(runtime::class_named("NSMutableSet"), "new", &[]);
    }
    let custom = custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .cloned();
    if let Some(state) = custom {
        return create_set(state.entries.all(), &state.callbacks, true);
    }
    runtime::send(set, "mutableCopyWithZone:", &[0])
}

extern "C" fn cf_set_add_value(set: Id, value: usize) {
    if set == 0 {
        return;
    }
    if let Some((place, callbacks)) = custom_place(set, value) {
        if place.is_none() {
            let retained = callbacks.retain.map_or(value, |retain| retain(0, value));
            let known = {
                let mut table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                table.get_mut(&set).and_then(|state| state.entries.push(retained))
            };
            if let Some((known, release)) = known.zip(callbacks.release) {
                release(0, known);
            }
        }
        return;
    }
    if value != 0 {
        runtime::send(set, "addObject:", &[value]);
    }
}

extern "C" fn cf_set_apply_function(set: Id, applier: Option<extern "C" fn(usize, usize)>, context: usize) {
    let Some(applier) = applier else {
        return;
    };
    if set == 0 {
        return;
    }
    let items = custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|state| state.entries.all().to_vec())
        .unwrap_or_else(|| standard_set_items(set));
    for item in items {
        applier(item, context);
    }
}

extern "C" fn cf_set_contains_value(set: Id, value: usize) -> bool {
    cf_set_get_value_if_present(set, value, std::ptr::null_mut())
}

extern "C" fn cf_set_get_count(set: Id) -> isize {
    if set == 0 {
        return 0;
    }
    if let Some(count) = custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|state| state.entries.all().len() as isize)
    {
        return count;
    }
    runtime::send(set, "count", &[]) as isize
}

extern "C" fn cf_set_get_count_of_value(set: Id, value: usize) -> isize {
    isize::from(cf_set_contains_value(set, value))
}

extern "C" fn cf_set_get_value(set: Id, value: usize) -> usize {
    let mut out = 0usize;
    if cf_set_get_value_if_present(set, value, &mut out) {
        out
    } else {
        0
    }
}

extern "C" fn cf_set_get_value_if_present(set: Id, candidate: usize, out_value: *mut usize) -> bool {
    if set == 0 {
        return false;
    }
    if let Some((place, _)) = custom_place(set, candidate) {
        let stored = place.and_then(|place| {
            let table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            table.get(&set)?.entries.get(place)
        });
        if let Some(stored) = stored.filter(|_| !out_value.is_null()) {
            unsafe { *out_value = stored };
        }
        return stored.is_some();
    }
    let member = runtime::send(set, "member:", &[candidate]);
    if member != 0 {
        if !out_value.is_null() {
            unsafe { *out_value = member };
        }
        true
    } else {
        false
    }
}

extern "C" fn cf_set_get_values(set: Id, values: *mut usize) {
    if set == 0 || values.is_null() {
        return;
    }
    let items = custom_sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|state| state.entries.all().to_vec())
        .unwrap_or_else(|| standard_set_items(set));
    for (index, item) in items.into_iter().enumerate() {
        unsafe { *values.add(index) = item };
    }
}

extern "C" fn cf_set_remove_all_values(set: Id) {
    if set == 0 {
        return;
    }
    let removed = {
        let mut table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&set)
            .map(|state| (state.callbacks, state.entries.take_all()))
    };
    if let Some((callbacks, entries)) = removed {
        if let Some(release) = callbacks.release {
            for item in entries {
                release(0, item);
            }
        }
        return;
    }
    runtime::send(set, "removeAllObjects", &[]);
}

extern "C" fn cf_set_remove_value(set: Id, value: usize) {
    if set == 0 {
        return;
    }
    if let Some((place, callbacks)) = custom_place(set, value) {
        let removed = place.and_then(|place| {
            let mut table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            table.get_mut(&set)?.entries.remove(place)
        });
        if let (Some(stored), Some(release)) = (removed, callbacks.release) {
            release(0, stored);
        }
        return;
    }
    if value != 0 {
        runtime::send(set, "removeObject:", &[value]);
    }
}

extern "C" fn cf_set_replace_value(set: Id, value: usize) {
    if set == 0 {
        return;
    }
    if let Some((place, callbacks)) = custom_place(set, value) {
        if let Some(place) = place {
            let retained = callbacks.retain.map_or(value, |retain| retain(0, value));
            let old = {
                let mut table = custom_sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                table
                    .get_mut(&set)
                    .and_then(|state| state.entries.replace(place, retained))
            };
            if let (Some(old_value), Some(release)) = (old, callbacks.release) {
                release(0, old_value);
            }
        }
        return;
    }
    if cf_set_contains_value(set, value) {
        runtime::send(set, "removeObject:", &[value]);
        runtime::send(set, "addObject:", &[value]);
    }
}

extern "C" fn cf_set_set_value(set: Id, value: usize) {
    if cf_set_contains_value(set, value) {
        cf_set_replace_value(set, value);
    } else {
        cf_set_add_value(set, value);
    }
}
