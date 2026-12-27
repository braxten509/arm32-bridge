//! Higher-level `NSArray` and `NSMutableArray` sorting, filtering, slicing, and plist file I/O.
//!
//! Used by `super::register` to attach secondary array methods alongside `super::array`, and by
//! `super::init_with_contents_of_file` via `array_with_contents_of_file`.
//!
//! Uses `super::{array, index_set}` helpers, `crate::apple::core_data::{plist, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `register_methods`, plist loader, sorting methods, query/slice/equality
//! methods, block/index-set operations, and mutable range/exchange/removal methods.

use std::cmp::Ordering;

use super::array::{
    append_all, array_from, array_items, array_remove_all, is_array, our_list, position_of, put_back, remove_where,
    set_array_items,
};
use super::index_set::{index_set, indexes};
use super::{
    compare_with_block, compare_with_selector, comparison, count_of, init_with_contents_of_file, keys_equal,
    merge_sort, out_of_range, raise_named, write_to_file, NOT_FOUND,
};
use crate::apple::core_data::{plist, string};
use crate::apple::services::paths;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) fn register_methods(array: Class, mutable_array: Class) {
    methods(
        array,
        &[
            ("sortedArrayUsingSelector:", array_sorted_selector as usize),
            ("sortedArrayUsingComparator:", array_sorted_comparator as usize),
            ("sortedArrayUsingFunction:context:", array_sorted_function as usize),
            ("componentsJoinedByString:", array_joined as usize),
            ("arrayByAddingObject:", array_adding as usize),
            ("arrayByAddingObjectsFromArray:", array_adding_array as usize),
            ("subarrayWithRange:", array_subarray as usize),
            ("indexOfObjectIdenticalTo:", array_index_identical as usize),
            ("isEqualToArray:", array_is_equal as usize),
            ("isEqual:", array_is_equal as usize),
            ("hash", super::count_as_hash as usize),
            ("makeObjectsPerformSelector:", array_make_perform as usize),
            (
                "makeObjectsPerformSelector:withObject:",
                array_make_perform_with as usize,
            ),
            ("enumerateObjectsUsingBlock:", array_enumerate_block as usize),
            ("initWithContentsOfFile:", init_with_contents_of_file as usize),
            ("writeToFile:atomically:", write_to_file as usize),
            ("indexOfObjectPassingTest:", array_index_passing as usize),
            ("indexesOfObjectsPassingTest:", array_indexes_passing as usize),
            ("objectsAtIndexes:", array_objects_at_indexes as usize),
            ("initWithArray:copyItems:", array_init_copy_items as usize),
        ],
    );
    class_methods(
        array,
        &[("arrayWithContentsOfFile:", array_with_contents_of_file as usize)],
    );
    methods(
        mutable_array,
        &[
            ("removeObjectsAtIndexes:", array_remove_at_indexes as usize),
            ("removeObjectsInRange:", array_remove_range as usize),
            ("setArray:", array_set_array as usize),
            ("sortUsingSelector:", array_sort_selector as usize),
            ("sortUsingComparator:", array_sort_comparator as usize),
            ("sortUsingFunction:context:", array_sort_function as usize),
            ("removeObjectsInArray:", array_remove_in as usize),
            ("exchangeObjectAtIndex:withObjectAtIndex:", array_exchange as usize),
            ("removeObjectIdenticalTo:", array_remove_identical as usize),
        ],
    );
}

pub(super) extern "C" fn array_with_contents_of_file(_: Class, _: Sel, path: Id) -> Id {
    match std::fs::read(paths::host_path_string(&string::get(path)))
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
    {
        Some(value @ plist::Value::Array(_)) => plist::to_object(&value),
        _ => 0,
    }
}

fn sorted(list: Vec<Id>, mut order: impl FnMut(Id, Id) -> Ordering) -> Vec<Id> {
    merge_sort(list, &mut order)
}

extern "C" fn array_sorted_selector(this: Id, _: Sel, selector: Sel) -> Id {
    array_from(&sorted(array_items(this), |first, second| {
        compare_with_selector(first, second, selector)
    }))
}

extern "C" fn array_sort_selector(this: Id, _: Sel, selector: Sel) {
    put_back(
        this,
        sorted(array_items(this), |first, second| {
            compare_with_selector(first, second, selector)
        }),
    );
}

extern "C" fn array_sorted_comparator(this: Id, _: Sel, block: usize) -> Id {
    array_from(&sorted(array_items(this), |first, second| {
        compare_with_block(first, second, block)
    }))
}

extern "C" fn array_sort_comparator(this: Id, _: Sel, block: usize) {
    put_back(
        this,
        sorted(array_items(this), |first, second| {
            compare_with_block(first, second, block)
        }),
    );
}

extern "C" fn array_sorted_function(this: Id, _: Sel, function: usize, context: usize) -> Id {
    let comparator: extern "C" fn(Id, Id, usize) -> usize = unsafe { std::mem::transmute(function) };
    array_from(&sorted(array_items(this), |first, second| {
        comparison(comparator(first, second, context))
    }))
}

extern "C" fn array_sort_function(this: Id, _: Sel, function: usize, context: usize) {
    let comparator: extern "C" fn(Id, Id, usize) -> usize = unsafe { std::mem::transmute(function) };
    put_back(
        this,
        sorted(array_items(this), |first, second| {
            comparison(comparator(first, second, context))
        }),
    );
}

extern "C" fn array_joined(this: Id, _: Sel, separator: Id) -> Id {
    let parts: Vec<String> = array_items(this).into_iter().map(string::describe).collect();
    string::make(&parts.join(&string::get(separator)))
}

extern "C" fn array_adding(this: Id, _: Sel, item: Id) -> Id {
    let mut list = array_items(this);
    list.push(item);
    array_from(&list)
}

extern "C" fn array_adding_array(this: Id, _: Sel, other: Id) -> Id {
    let mut list = array_items(this);
    list.extend(array_items(other));
    array_from(&list)
}

extern "C" fn array_subarray(this: Id, _: Sel, range: string::Range) -> Id {
    let list = array_items(this);
    let string::Range { location, length } = range;
    let part = location.checked_add(length).and_then(|end| list.get(location..end));
    match part {
        Some(part) => array_from(part),
        None => {
            let bounds = match list.len() {
                0 => "for empty array".to_string(),
                count => format!("[0 .. {}]", count - 1),
            };
            raise_named(
                "NSRangeException",
                format!(
                    "*** -[NSArray subarrayWithRange:]: range {{{location}, {length}}} extends beyond bounds {bounds}"
                ),
            );
            0
        }
    }
}

extern "C" fn array_index_identical(this: Id, _: Sel, item: Id) -> usize {
    position_of(this, |entry| entry == item)
}

extern "C" fn array_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if !is_array(other) {
        return false;
    }
    let (first, second) = (array_items(this), array_items(other));
    first.len() == second.len()
        && first
            .iter()
            .zip(second.iter())
            .all(|(&left, &right)| keys_equal(left, right))
}

extern "C" fn array_make_perform(this: Id, _: Sel, selector: Sel) {
    let name = lock().sel_name(selector);
    for item in array_items(this) {
        runtime::send(item, &name, &[]);
    }
}

extern "C" fn array_make_perform_with(this: Id, _: Sel, selector: Sel, argument: Id) {
    let name = lock().sel_name(selector);
    for item in array_items(this) {
        runtime::send(item, &name, &[argument]);
    }
}

extern "C" fn array_enumerate_block(this: Id, _: Sel, block: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (index, item) in array_items(this).into_iter().enumerate() {
        invoke(block, item, index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

/// Calls a predicate block `(item, index, &stop) -> BOOL` for each entry until stopped.
fn passing_test(list: &[Id], block: usize, mut found: impl FnMut(usize)) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (index, &item) in list.iter().enumerate() {
        if invoke(block, item, index, &mut stop) != 0 {
            found(index);
        }
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn array_index_passing(this: Id, _: Sel, block: usize) -> usize {
    let mut first = None;
    let list = array_items(this);
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (index, &item) in list.iter().enumerate() {
        if invoke(block, item, index, &mut stop) != 0 {
            first = Some(index);
            break;
        }
        if stop != 0 {
            break;
        }
    }
    first.unwrap_or(NOT_FOUND)
}

extern "C" fn array_indexes_passing(this: Id, _: Sel, block: usize) -> Id {
    let set = runtime::alloc_instance(runtime::class_named("NSIndexSet"));
    passing_test(&array_items(this), block, |index| {
        indexes(set).add(index, index + 1);
    });
    set
}

extern "C" fn array_objects_at_indexes(this: Id, _: Sel, set: Id) -> Id {
    let list = array_items(this);
    let wanted = index_set(set);
    if let Some(last) = wanted.last().filter(|&last| last >= list.len()) {
        let bounds = super::array_bounds(list.len());
        raise_named(
            "NSRangeException",
            format!("*** -[NSArray objectsAtIndexes:]: index {last} in index set beyond bounds {bounds}"),
        );
        return 0;
    }
    array_from(&wanted.iter().map(|index| list[index]).collect::<Vec<_>>())
}

extern "C" fn array_init_copy_items(this: Id, _: Sel, other: Id, copy_items: u8) -> Id {
    let original = array_items(other);
    if copy_items != 0 {
        let copied: Vec<Id> = original
            .iter()
            .map(|&item| {
                if item == 0 {
                    0
                } else {
                    runtime::send(item, "copyWithZone:", &[0])
                }
            })
            .collect();
        set_array_items(this, copied.clone());
        for (&orig, &copy) in original.iter().zip(copied.iter()) {
            if copy != 0 {
                counted::release_new_copy(orig, copy);
            }
        }
    } else {
        set_array_items(this, original);
    }
    this
}

/// Removes only entries identical to `item` by pointer address.
extern "C" fn array_remove_identical(this: Id, _: Sel, item: Id) {
    remove_where(this, |_, entry| entry == item);
}

extern "C" fn array_remove_in(this: Id, _: Sel, other: Id) {
    let remove = array_items(other);
    remove_where(this, |_, entry| remove.iter().any(|&target| keys_equal(entry, target)));
}

extern "C" fn array_exchange(this: Id, _: Sel, first: usize, second: usize) {
    let mut list = array_items(this);
    if let Some(&past) = [first, second].iter().find(|&&index| index >= list.len()) {
        return out_of_range("exchangeObjectAtIndex:withObjectAtIndex:", past, list.len());
    }
    list.swap(first, second);
    if our_list(this) {
        put_back(this, list);
    } else {
        runtime::send(this, "replaceObjectAtIndex:withObject:", &[first, list[first]]);
        runtime::send(this, "replaceObjectAtIndex:withObject:", &[second, list[second]]);
    }
}

extern "C" fn array_remove_at_indexes(this: Id, _: Sel, set: Id) {
    let remove = index_set(set);
    let count = count_of(this);
    if let Some(last) = remove.last().filter(|&last| last >= count) {
        return out_of_range("removeObjectsAtIndexes:", last, count);
    }
    remove_where(this, |index, _| remove.contains(index));
}

extern "C" fn array_remove_range(this: Id, _: Sel, range: string::Range) {
    let (start, end) = (range.location, range.location.saturating_add(range.length));
    let count = count_of(this);
    if end > count {
        return super::range_out_of_bounds(
            "NSMutableArray",
            "removeObjectsInRange:",
            range.location,
            range.length,
            count,
        );
    }
    remove_where(this, |index, _| (start..end).contains(&index));
}

extern "C" fn array_set_array(this: Id, selector: Sel, other: Id) {
    let list = array_items(other);
    if our_list(this) {
        set_array_items(this, list);
    } else {
        array_remove_all(this, selector);
        append_all(this, list);
    }
}
