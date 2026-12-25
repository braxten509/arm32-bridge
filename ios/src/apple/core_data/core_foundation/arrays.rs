//! CoreFoundation `CFArray` creation, mutation, search, binary search, and merge-sort functions.
//!
//! Used by `super::register` at startup to support both toll-free `NSArray`/`NSMutableArray`
//! objects and raw/custom-callback `CFArray` instances.
//!
//! Uses `super::callbacks`, `super::CFRange`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: custom-callback table, `register`, callback and merge-sort helpers,
//! and all 19 `CFArray*` C entry points.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::callbacks::{is_standard_five_callbacks, FiveFieldCallBacks};
use super::CFRange;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const NOT_FOUND: isize = -1;

fn array_callbacks() -> &'static Mutex<HashMap<Id, FiveFieldCallBacks>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FiveFieldCallBacks>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the 19 missing `CFArray*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFArrayAppendArray", cf_array_append_array as usize);
    registry.function("CFArrayAppendValue", cf_array_append_value as usize);
    registry.function("CFArrayApplyFunction", cf_array_apply_function as usize);
    registry.function("CFArrayBSearchValues", cf_array_bsearch_values as usize);
    registry.function("CFArrayContainsValue", cf_array_contains_value as usize);
    registry.function("CFArrayCreate", cf_array_create as usize);
    registry.function("CFArrayCreateCopy", cf_array_create_copy as usize);
    registry.function("CFArrayCreateMutable", cf_array_create_mutable as usize);
    registry.function("CFArrayCreateMutableCopy", cf_array_create_mutable_copy as usize);
    registry.function(
        "CFArrayExchangeValuesAtIndices",
        cf_array_exchange_values_at_indices as usize,
    );
    registry.function("CFArrayGetCountOfValue", cf_array_get_count_of_value as usize);
    registry.function(
        "CFArrayGetFirstIndexOfValue",
        cf_array_get_first_index_of_value as usize,
    );
    registry.function("CFArrayGetLastIndexOfValue", cf_array_get_last_index_of_value as usize);
    registry.function("CFArrayInsertValueAtIndex", cf_array_insert_value_at_index as usize);
    registry.function("CFArrayRemoveAllValues", cf_array_remove_all_values as usize);
    registry.function("CFArrayRemoveValueAtIndex", cf_array_remove_value_at_index as usize);
    registry.function("CFArrayReplaceValues", cf_array_replace_values as usize);
    registry.function("CFArraySetValueAtIndex", cf_array_set_value_at_index as usize);
    registry.function("CFArraySortValues", cf_array_sort_values as usize);
}

fn custom_callbacks(array: Id) -> Option<FiveFieldCallBacks> {
    array_callbacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&array)
        .copied()
}

fn retain_element(array: Id, value: Id) -> Id {
    match custom_callbacks(array) {
        Some(callbacks) => callbacks.retain.map_or(value, |retain| retain(0, value)),
        None => {
            if value != 0 {
                counted::keep(value);
            }
            value
        }
    }
}

fn release_element(array: Id, value: Id) {
    match custom_callbacks(array) {
        Some(callbacks) => {
            if let Some(release) = callbacks.release {
                release(0, value);
            }
        }
        None => {
            if value != 0 {
                counted::let_go_from_collection(value);
            }
        }
    }
}

fn elements_equal(array: Id, first: Id, second: Id) -> bool {
    match custom_callbacks(array) {
        Some(callbacks) => match callbacks.equal {
            Some(equal) => equal(first, second),
            None => first == second,
        },
        None => {
            first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) as u8 != 0)
        }
    }
}

fn clamp_array_range(length: usize, range: CFRange) -> (usize, usize) {
    let start = range.location.max(0) as usize;
    let count = range.length.max(0) as usize;
    let clamped_start = start.min(length);
    let clamped_end = clamped_start.saturating_add(count).min(length);
    (clamped_start, clamped_end)
}

fn compare_result(raw: isize) -> Ordering {
    let signed = raw as i64;
    let normalized = if signed >> 32 == 0 {
        signed as u32 as i32 as i64
    } else {
        signed
    };
    normalized.cmp(&0)
}

fn merge_sort_values(list: Vec<Id>, comparator: extern "C" fn(Id, Id, usize) -> isize, context: usize) -> Vec<Id> {
    if list.len() < 2 {
        return list;
    }
    let mut right = list;
    let left = right.drain(..right.len() / 2).collect();
    let (left, right) = (
        merge_sort_values(left, comparator, context),
        merge_sort_values(right, comparator, context),
    );
    let mut merged = Vec::with_capacity(left.len() + right.len());
    let (mut left_index, mut right_index) = (0usize, 0usize);
    while left_index < left.len() && right_index < right.len() {
        if compare_result(comparator(left[left_index], right[right_index], context)) == Ordering::Greater {
            merged.push(right[right_index]);
            right_index += 1;
        } else {
            merged.push(left[left_index]);
            left_index += 1;
        }
    }
    merged.extend_from_slice(&left[left_index..]);
    merged.extend_from_slice(&right[right_index..]);
    merged
}

fn create_array_with_callbacks(values: &[Id], callbacks: *const FiveFieldCallBacks, mutable: bool) -> Id {
    let class = if mutable {
        runtime::class_named("NSMutableArray")
    } else {
        runtime::class_named("NSArray")
    };
    if is_standard_five_callbacks(callbacks) {
        let array = runtime::alloc_instance(class);
        for &value in values {
            if value != 0 {
                counted::keep(value);
            }
        }
        collections::replace_array_items_unretained(array, values.to_vec());
        return array;
    }
    let table = if callbacks.is_null() {
        FiveFieldCallBacks {
            version: 0,
            retain: None,
            release: None,
            copy_description: None,
            equal: None,
        }
    } else {
        unsafe { *callbacks }
    };
    let array = runtime::alloc_instance(class);
    collections::mark_raw_array(array);
    array_callbacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(array, table);
    let retained: Vec<Id> = values
        .iter()
        .map(|&value| table.retain.map_or(value, |retain| retain(0, value)))
        .collect();
    collections::replace_array_items_unretained(array, retained);
    array
}

extern "C" fn cf_array_create(
    _allocator: usize,
    values: *const Id,
    count: isize,
    callbacks: *const FiveFieldCallBacks,
) -> Id {
    let slice = if values.is_null() || count <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(values, count as usize) }
    };
    create_array_with_callbacks(slice, callbacks, false)
}

extern "C" fn cf_array_create_mutable(_allocator: usize, _capacity: isize, callbacks: *const FiveFieldCallBacks) -> Id {
    create_array_with_callbacks(&[], callbacks, true)
}

extern "C" fn cf_array_create_copy(_allocator: usize, array: Id) -> Id {
    if array == 0 {
        return 0;
    }
    let items = collections::array_items(array);
    if let Some(table) = custom_callbacks(array) {
        create_array_with_callbacks(&items, &table, false)
    } else if collections::is_raw_array(array) {
        collections::array_from_raw(&items)
    } else {
        collections::array_from(&items)
    }
}

extern "C" fn cf_array_create_mutable_copy(_allocator: usize, _capacity: isize, array: Id) -> Id {
    let items = if array == 0 {
        Vec::new()
    } else {
        collections::array_items(array)
    };
    if let Some(table) = custom_callbacks(array) {
        create_array_with_callbacks(&items, &table, true)
    } else if array != 0 && collections::is_raw_array(array) {
        let copy = runtime::alloc_instance(runtime::class_named("NSMutableArray"));
        collections::mark_raw_array(copy);
        collections::replace_array_items_unretained(copy, items);
        copy
    } else {
        let copy = runtime::alloc_instance(runtime::class_named("NSMutableArray"));
        for &value in &items {
            if value != 0 {
                counted::keep(value);
            }
        }
        collections::replace_array_items_unretained(copy, items);
        copy
    }
}

extern "C" fn cf_array_append_value(array: Id, value: Id) {
    if array == 0 {
        return;
    }
    let retained = retain_element(array, value);
    let mut items = collections::array_items(array);
    items.push(retained);
    collections::replace_array_items_unretained(array, items);
}

extern "C" fn cf_array_append_array(array: Id, other: Id, range: CFRange) {
    if array == 0 || other == 0 {
        return;
    }
    let source = collections::array_items(other);
    let (start, end) = clamp_array_range(source.len(), range);
    let mut items = collections::array_items(array);
    for &value in &source[start..end] {
        items.push(retain_element(array, value));
    }
    collections::replace_array_items_unretained(array, items);
}

extern "C" fn cf_array_apply_function(
    array: Id,
    range: CFRange,
    applier: Option<extern "C" fn(Id, usize)>,
    context: usize,
) {
    let Some(applier) = applier else {
        return;
    };
    let items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    for &value in &items[start..end] {
        applier(value, context);
    }
}

extern "C" fn cf_array_bsearch_values(
    array: Id,
    range: CFRange,
    value: Id,
    comparator: Option<extern "C" fn(Id, Id, usize) -> isize>,
    context: usize,
) -> isize {
    let Some(comparator) = comparator else {
        return range.location.max(0);
    };
    let items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    let mut low = start;
    let mut high = end;
    while low < high {
        let mid = low + (high - low) / 2;
        match compare_result(comparator(items[mid], value, context)) {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return mid as isize,
        }
    }
    low as isize
}

extern "C" fn cf_array_contains_value(array: Id, range: CFRange, value: Id) -> bool {
    cf_array_get_first_index_of_value(array, range, value) != NOT_FOUND
}

extern "C" fn cf_array_exchange_values_at_indices(array: Id, first: isize, second: isize) {
    if array == 0 || first < 0 || second < 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let (first_index, second_index) = (first as usize, second as usize);
    if first_index < items.len() && second_index < items.len() {
        items.swap(first_index, second_index);
        collections::replace_array_items_unretained(array, items);
    }
}

extern "C" fn cf_array_get_count_of_value(array: Id, range: CFRange, value: Id) -> isize {
    let items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    items[start..end]
        .iter()
        .filter(|&&entry| elements_equal(array, entry, value))
        .count() as isize
}

extern "C" fn cf_array_get_first_index_of_value(array: Id, range: CFRange, value: Id) -> isize {
    let items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    items[start..end]
        .iter()
        .position(|&entry| elements_equal(array, entry, value))
        .map_or(NOT_FOUND, |offset| (start + offset) as isize)
}

extern "C" fn cf_array_get_last_index_of_value(array: Id, range: CFRange, value: Id) -> isize {
    let items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    items[start..end]
        .iter()
        .rposition(|&entry| elements_equal(array, entry, value))
        .map_or(NOT_FOUND, |offset| (start + offset) as isize)
}

extern "C" fn cf_array_insert_value_at_index(array: Id, index: isize, value: Id) {
    if array == 0 || index < 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let position = (index as usize).min(items.len());
    items.insert(position, retain_element(array, value));
    collections::replace_array_items_unretained(array, items);
}

extern "C" fn cf_array_remove_all_values(array: Id) {
    if array == 0 {
        return;
    }
    let old = collections::array_items(array);
    collections::replace_array_items_unretained(array, Vec::new());
    for value in old {
        release_element(array, value);
    }
}

extern "C" fn cf_array_remove_value_at_index(array: Id, index: isize) {
    if array == 0 || index < 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let position = index as usize;
    if position < items.len() {
        let removed = items.remove(position);
        collections::replace_array_items_unretained(array, items);
        release_element(array, removed);
    }
}

extern "C" fn cf_array_replace_values(array: Id, range: CFRange, new_values: *const Id, new_count: isize) {
    if array == 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    let incoming = if new_values.is_null() || new_count <= 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(new_values, new_count as usize) }
            .iter()
            .map(|&value| retain_element(array, value))
            .collect()
    };
    let removed: Vec<Id> = items.splice(start..end, incoming).collect();
    collections::replace_array_items_unretained(array, items);
    for value in removed {
        release_element(array, value);
    }
}

extern "C" fn cf_array_set_value_at_index(array: Id, index: isize, value: Id) {
    if array == 0 || index < 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let position = index as usize;
    let retained = retain_element(array, value);
    if position < items.len() {
        let old = std::mem::replace(&mut items[position], retained);
        collections::replace_array_items_unretained(array, items);
        release_element(array, old);
    } else if position == items.len() {
        items.push(retained);
        collections::replace_array_items_unretained(array, items);
    } else {
        release_element(array, retained);
    }
}

extern "C" fn cf_array_sort_values(
    array: Id,
    range: CFRange,
    comparator: Option<extern "C" fn(Id, Id, usize) -> isize>,
    context: usize,
) {
    let Some(comparator) = comparator else {
        return;
    };
    if array == 0 {
        return;
    }
    let mut items = collections::array_items(array);
    let (start, end) = clamp_array_range(items.len(), range);
    if end.saturating_sub(start) < 2 {
        return;
    }
    let sorted = merge_sort_values(items[start..end].to_vec(), comparator, context);
    items[start..end].copy_from_slice(&sorted);
    collections::replace_array_items_unretained(array, items);
}
