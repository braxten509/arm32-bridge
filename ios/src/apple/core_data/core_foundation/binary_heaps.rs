//! CoreFoundation `CFBinaryHeap` comparator priority queue.
//!
//! Used by `super::register` at startup and by the 32-bit bridge (`is_raw_binary_heap`,
//! `CFBinaryHeapCompareContext`) to expose all 13 `CFBinaryHeap*` functions.
//!
//! Uses `super::callbacks`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFBinaryHeapCompareContext`, `HeapState`, `register`, public
//! `is_raw_binary_heap`, comparison helpers, and all 13 `CFBinaryHeap*` C entry points.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::callbacks::{BinaryHeapCallBacks, STRING_HEAP_CALLBACKS};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;

/// C ABI layout of `CFBinaryHeapCompareContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFBinaryHeapCompareContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

#[derive(Clone)]
struct HeapState {
    callbacks: BinaryHeapCallBacks,
    compare_context: CFBinaryHeapCompareContext,
    raw_values: bool,
    items: Vec<usize>,
}

static HEAP_CLASS: OnceLock<Class> = OnceLock::new();
static HEAP_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn heaps() -> &'static Mutex<HashMap<Id, HeapState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HeapState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFBinaryHeap` and all 13 `CFBinaryHeap*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let heap_class = object::define_class("__CFBinaryHeap", "NSObject", OBJECT_INSTANCE_SIZE);
    let heap_type_id = type_ids::bind_counted_class(heap_class);
    HEAP_CLASS.set(heap_class).ok();
    HEAP_TYPE_ID.set(heap_type_id).ok();

    registry.function("CFBinaryHeapAddValue", cf_binary_heap_add_value as usize);
    registry.function("CFBinaryHeapApplyFunction", cf_binary_heap_apply_function as usize);
    registry.function("CFBinaryHeapContainsValue", cf_binary_heap_contains_value as usize);
    registry.function("CFBinaryHeapCreate", cf_binary_heap_create as usize);
    registry.function("CFBinaryHeapCreateCopy", cf_binary_heap_create_copy as usize);
    registry.function("CFBinaryHeapGetCount", cf_binary_heap_get_count as usize);
    registry.function(
        "CFBinaryHeapGetCountOfValue",
        cf_binary_heap_get_count_of_value as usize,
    );
    registry.function("CFBinaryHeapGetMinimum", cf_binary_heap_get_minimum as usize);
    registry.function(
        "CFBinaryHeapGetMinimumIfPresent",
        cf_binary_heap_get_minimum_if_present as usize,
    );
    registry.function("CFBinaryHeapGetTypeID", cf_binary_heap_get_type_id as usize);
    registry.function("CFBinaryHeapGetValues", cf_binary_heap_get_values as usize);
    registry.function("CFBinaryHeapRemoveAllValues", cf_binary_heap_remove_all_values as usize);
    registry.function(
        "CFBinaryHeapRemoveMinimumValue",
        cf_binary_heap_remove_minimum_value as usize,
    );
}

/// Reports whether `heap` stores raw non-object values (anything other than `kCFStringBinaryHeapCallBacks`).
pub fn is_raw_binary_heap(heap: Id) -> bool {
    heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .is_some_and(|state| state.raw_values)
}

fn clean_up_heap(object_id: Id) {
    let removed = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if let Some(release) = state.callbacks.release {
            for item in state.items {
                release(0, item);
            }
        }
        if let Some(release_info) = state.compare_context.release {
            release_info(state.compare_context.info);
        }
    }
    runtime::object_finished(object_id);
}

fn compare_raw(result: isize) -> Ordering {
    let signed = result as i64;
    let normalized = if signed >> 32 == 0 {
        signed as u32 as i32 as i64
    } else {
        signed
    };
    normalized.cmp(&0)
}

fn compare_heap_items(state: &HeapState, first: usize, second: usize) -> Ordering {
    match state.callbacks.compare {
        Some(compare) => compare_raw(compare(first, second, state.compare_context.info)),
        None => first.cmp(&second),
    }
}

extern "C" fn cf_binary_heap_get_type_id() -> usize {
    *HEAP_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_binary_heap_create(
    _allocator: usize,
    _capacity: isize,
    callbacks: *const BinaryHeapCallBacks,
    compare_context: *const CFBinaryHeapCompareContext,
) -> Id {
    let Some(&class) = HEAP_CLASS.get() else {
        return 0;
    };
    let table = if callbacks.is_null() {
        BinaryHeapCallBacks {
            version: 0,
            retain: None,
            release: None,
            copy_description: None,
            compare: None,
        }
    } else {
        unsafe { *callbacks }
    };
    let is_string_heap = !callbacks.is_null() && std::ptr::eq(callbacks, &STRING_HEAP_CALLBACKS);
    let mut context = if compare_context.is_null() {
        CFBinaryHeapCompareContext::default()
    } else {
        unsafe { *compare_context }
    };
    if let Some(retain) = context.retain {
        context.info = retain(context.info);
    }
    let object_id = runtime::alloc_instance(class);
    heaps().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object_id,
        HeapState {
            callbacks: table,
            compare_context: context,
            raw_values: !is_string_heap,
            items: Vec::new(),
        },
    );
    counted::track(object_id, clean_up_heap);
    object_id
}

extern "C" fn cf_binary_heap_create_copy(_allocator: usize, _capacity: isize, heap: Id) -> Id {
    let snapshot = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .cloned();
    let Some(state) = snapshot else {
        return 0;
    };
    let callbacks_pointer = if !state.raw_values {
        &STRING_HEAP_CALLBACKS as *const BinaryHeapCallBacks
    } else {
        &state.callbacks as *const BinaryHeapCallBacks
    };
    let copy = cf_binary_heap_create(0, state.items.len() as isize, callbacks_pointer, &state.compare_context);
    for item in state.items {
        cf_binary_heap_add_value(copy, item);
    }
    copy
}

extern "C" fn cf_binary_heap_add_value(heap: Id, value: usize) {
    let snapshot = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .cloned();
    let Some(state) = snapshot else {
        return;
    };
    let retained = state.callbacks.retain.map_or(value, |retain| retain(0, value));
    let mut items = state.items.clone();
    let position = items
        .iter()
        .position(|&existing| compare_heap_items(&state, retained, existing) == Ordering::Less)
        .unwrap_or(items.len());
    items.insert(position, retained);
    if let Some(entry) = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&heap)
    {
        entry.items = items;
    }
}

extern "C" fn cf_binary_heap_apply_function(heap: Id, applier: Option<extern "C" fn(usize, usize)>, context: usize) {
    let Some(applier) = applier else {
        return;
    };
    let items = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .map(|state| state.items.clone())
        .unwrap_or_default();
    for item in items {
        applier(item, context);
    }
}

extern "C" fn cf_binary_heap_contains_value(heap: Id, value: usize) -> bool {
    cf_binary_heap_get_count_of_value(heap, value) > 0
}

extern "C" fn cf_binary_heap_get_count(heap: Id) -> isize {
    heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .map_or(0, |state| state.items.len() as isize)
}

extern "C" fn cf_binary_heap_get_count_of_value(heap: Id, value: usize) -> isize {
    let snapshot = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .cloned();
    let Some(state) = snapshot else {
        return 0;
    };
    state
        .items
        .iter()
        .filter(|&&existing| compare_heap_items(&state, existing, value) == Ordering::Equal)
        .count() as isize
}

extern "C" fn cf_binary_heap_get_minimum(heap: Id) -> usize {
    let mut out = 0usize;
    if cf_binary_heap_get_minimum_if_present(heap, &mut out) {
        out
    } else {
        0
    }
}

extern "C" fn cf_binary_heap_get_minimum_if_present(heap: Id, out_value: *mut usize) -> bool {
    let minimum = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .and_then(|state| state.items.first().copied());
    match minimum {
        Some(value) => {
            if !out_value.is_null() {
                unsafe { *out_value = value };
            }
            true
        }
        None => false,
    }
}

extern "C" fn cf_binary_heap_get_values(heap: Id, values: *mut usize) {
    if values.is_null() {
        return;
    }
    let items = heaps()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&heap)
        .map(|state| state.items.clone())
        .unwrap_or_default();
    for (index, item) in items.into_iter().enumerate() {
        unsafe { *values.add(index) = item };
    }
}

extern "C" fn cf_binary_heap_remove_all_values(heap: Id) {
    let removed = {
        let mut table = heaps().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&heap)
            .map(|state| (state.callbacks, std::mem::take(&mut state.items)))
    };
    if let Some((callbacks, items)) = removed {
        if let Some(release) = callbacks.release {
            for item in items {
                release(0, item);
            }
        }
    }
}

extern "C" fn cf_binary_heap_remove_minimum_value(heap: Id) {
    let removed = {
        let mut table = heaps().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&heap).and_then(|state| {
            if state.items.is_empty() {
                None
            } else {
                Some((state.callbacks, state.items.remove(0)))
            }
        })
    };
    if let Some((callbacks, item)) = removed {
        if let Some(release) = callbacks.release {
            release(0, item);
        }
    }
}
