//! Extended `NSArray` and `NSMutableArray` search, enumeration, URL I/O, and batch mutation.
//!
//! Companion module to `array_operations` registered by `super::register`. Adds ranged search,
//! binary search (`indexOfObject:inSortedRange:options:usingComparator:`), reverse/index-set
//! block enumeration, plist URL I/O, `pathsMatchingExtensions:`, and batch insert/replace methods.
//!
//! Uses `super::{array, array_operations, index_set}` helpers, `crate::apple::core_data::{data,
//! string}`, `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: option constants, `register_methods`, search and sort handlers, block
//! enumeration handlers, URL/path helpers, and mutable batch insert/replace/remove handlers.

use std::cmp::Ordering;

use super::array::{array_from, array_items, items, note_mutation, our_list, put_back, remove_where};
use super::array_operations::array_with_contents_of_file;
use super::index_set::{index_set, indexes};
use super::{
    compare_with_block, comparison, count_of, init_with_contents_of_file, init_with_contents_of_url_error, keep_all,
    keys_equal, let_go_all, loaded_or_error, merge_sort, nil_entry, out_of_range, printing, raise_named, readable_path,
    write_to_file, write_to_url_error, NOT_FOUND,
};
use crate::apple::core_data::{data, string};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ENUMERATION_REVERSE: usize = 2;
const BINARY_SEARCH_FIRST_EQUAL: usize = 1 << 8;
const BINARY_SEARCH_LAST_EQUAL: usize = 1 << 9;
const BINARY_SEARCH_INSERTION_INDEX: usize = 1 << 10;

/// Registers extended `NSArray` and `NSMutableArray` selectors.
pub(super) fn register_methods(array: Class, mutable_array: Class) {
    class_methods(
        array,
        &[
            ("arrayWithContentsOfURL:", array_with_contents_of_url as usize),
            (
                "arrayWithContentsOfURL:error:",
                array_with_contents_of_url_error as usize,
            ),
        ],
    );
    methods(
        array,
        &[
            ("getObjects:", array_get_all_objects as usize),
            ("indexOfObject:inRange:", array_index_in_range as usize),
            ("indexOfObjectIdenticalTo:inRange:", array_identical_in_range as usize),
            ("firstObjectCommonWithArray:", array_first_common as usize),
            (
                "enumerateObjectsWithOptions:usingBlock:",
                array_enumerate_options as usize,
            ),
            (
                "enumerateObjectsAtIndexes:options:usingBlock:",
                array_enumerate_at_indexes as usize,
            ),
            (
                "indexOfObjectWithOptions:passingTest:",
                array_index_options_passing as usize,
            ),
            (
                "indexesOfObjectsWithOptions:passingTest:",
                array_indexes_options_passing as usize,
            ),
            (
                "indexOfObjectAtIndexes:options:passingTest:",
                array_index_at_indexes_passing as usize,
            ),
            (
                "indexesOfObjectsAtIndexes:options:passingTest:",
                array_indexes_at_indexes_passing as usize,
            ),
            (
                "indexOfObject:inSortedRange:options:usingComparator:",
                array_binary_search as usize,
            ),
            (
                "sortedArrayWithOptions:usingComparator:",
                array_sorted_options_comparator as usize,
            ),
            ("sortedArrayHint", array_sorted_hint as usize),
            (
                "sortedArrayUsingFunction:context:hint:",
                array_sorted_function_hint as usize,
            ),
            ("initWithContentsOfURL:", array_init_with_contents_of_url as usize),
            ("initWithContentsOfURL:error:", init_with_contents_of_url_error as usize),
            ("writeToURL:atomically:", array_write_to_url as usize),
            ("writeToURL:error:", write_to_url_error as usize),
            ("pathsMatchingExtensions:", array_paths_matching_extensions as usize),
            ("descriptionWithLocale:", array_description_locale as usize),
            ("descriptionWithLocale:indent:", array_description_indent as usize),
        ],
    );
    methods(
        mutable_array,
        &[
            ("insertObjects:atIndexes:", array_insert_at_indexes as usize),
            ("removeObject:inRange:", array_remove_in_range as usize),
            (
                "removeObjectIdenticalTo:inRange:",
                array_remove_identical_in_range as usize,
            ),
            (
                "removeObjectsFromIndices:numIndices:",
                array_remove_from_indices as usize,
            ),
            (
                "replaceObjectsInRange:withObjectsFromArray:",
                array_replace_range_with as usize,
            ),
            (
                "replaceObjectsInRange:withObjectsFromArray:range:",
                array_replace_range_with_range as usize,
            ),
            (
                "replaceObjectsAtIndexes:withObjects:",
                array_replace_at_indexes as usize,
            ),
            (
                "sortWithOptions:usingComparator:",
                array_sort_options_comparator as usize,
            ),
        ],
    );
}

fn validated_range(method: &str, range: string::Range, total: usize) -> Option<(usize, usize)> {
    let end = range.location.saturating_add(range.length);
    if end > total {
        out_of_range(method, end.saturating_sub(1), total);
        return None;
    }
    Some((range.location, end))
}

fn ordered_positions(length: usize, options: usize) -> Vec<usize> {
    if options & ENUMERATION_REVERSE != 0 {
        (0..length).rev().collect()
    } else {
        (0..length).collect()
    }
}

fn ordered_index_set(set: Id, options: usize, length: usize, method: &str) -> Option<Vec<usize>> {
    let wanted = index_set(set);
    if let Some(last) = wanted.last().filter(|&last| last >= length) {
        out_of_range(method, last, length);
        return None;
    }
    let mut positions: Vec<usize> = wanted.iter().collect();
    if options & ENUMERATION_REVERSE != 0 {
        positions.reverse();
    }
    Some(positions)
}

extern "C" fn array_get_all_objects(this: Id, _: Sel, out: *mut Id) {
    let list = array_items(this);
    if !out.is_null() && !list.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len()) };
    }
}

extern "C" fn array_index_in_range(this: Id, _: Sel, item: Id, range: string::Range) -> usize {
    let list = array_items(this);
    let Some((start, end)) = validated_range("indexOfObject:inRange:", range, list.len()) else {
        return NOT_FOUND;
    };
    (start..end)
        .find(|&index| keys_equal(list[index], item))
        .unwrap_or(NOT_FOUND)
}

extern "C" fn array_identical_in_range(this: Id, _: Sel, item: Id, range: string::Range) -> usize {
    let list = array_items(this);
    let Some((start, end)) = validated_range("indexOfObjectIdenticalTo:inRange:", range, list.len()) else {
        return NOT_FOUND;
    };
    (start..end).find(|&index| list[index] == item).unwrap_or(NOT_FOUND)
}

extern "C" fn array_first_common(this: Id, _: Sel, other: Id) -> Id {
    let right = array_items(other);
    array_items(this)
        .into_iter()
        .find(|&item| right.iter().any(|&candidate| keys_equal(item, candidate)))
        .unwrap_or(0)
}

extern "C" fn array_enumerate_options(this: Id, _: Sel, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let list = array_items(this);
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in ordered_positions(list.len(), options) {
        invoke(block, list[index], index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn array_enumerate_at_indexes(this: Id, _: Sel, set: Id, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let list = array_items(this);
    let Some(positions) = ordered_index_set(
        set,
        options,
        list.len(),
        "enumerateObjectsAtIndexes:options:usingBlock:",
    ) else {
        return;
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in positions {
        invoke(block, list[index], index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn array_index_options_passing(this: Id, _: Sel, options: usize, block: usize) -> usize {
    if block == 0 {
        return NOT_FOUND;
    }
    let list = array_items(this);
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in ordered_positions(list.len(), options) {
        if invoke(block, list[index], index, &mut stop) != 0 {
            return index;
        }
        if stop != 0 {
            break;
        }
    }
    NOT_FOUND
}

extern "C" fn array_indexes_options_passing(this: Id, _: Sel, options: usize, block: usize) -> Id {
    let result = runtime::alloc_instance(runtime::class_named("NSIndexSet"));
    if block == 0 {
        return result;
    }
    let list = array_items(this);
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in ordered_positions(list.len(), options) {
        if invoke(block, list[index], index, &mut stop) != 0 {
            indexes(result).add(index, index + 1);
        }
        if stop != 0 {
            break;
        }
    }
    result
}

extern "C" fn array_index_at_indexes_passing(this: Id, _: Sel, set: Id, options: usize, block: usize) -> usize {
    if block == 0 {
        return NOT_FOUND;
    }
    let list = array_items(this);
    let Some(positions) = ordered_index_set(set, options, list.len(), "indexOfObjectAtIndexes:options:passingTest:")
    else {
        return NOT_FOUND;
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in positions {
        if invoke(block, list[index], index, &mut stop) != 0 {
            return index;
        }
        if stop != 0 {
            break;
        }
    }
    NOT_FOUND
}

extern "C" fn array_indexes_at_indexes_passing(this: Id, _: Sel, set: Id, options: usize, block: usize) -> Id {
    let result = runtime::alloc_instance(runtime::class_named("NSIndexSet"));
    if block == 0 {
        return result;
    }
    let list = array_items(this);
    let Some(positions) = ordered_index_set(
        set,
        options,
        list.len(),
        "indexesOfObjectsAtIndexes:options:passingTest:",
    ) else {
        return result;
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in positions {
        if invoke(block, list[index], index, &mut stop) != 0 {
            indexes(result).add(index, index + 1);
        }
        if stop != 0 {
            break;
        }
    }
    result
}

extern "C" fn array_binary_search(
    this: Id,
    _: Sel,
    target: Id,
    range: string::Range,
    options: usize,
    block: usize,
) -> usize {
    let list = array_items(this);
    let Some((start, end)) = validated_range(
        "indexOfObject:inSortedRange:options:usingComparator:",
        range,
        list.len(),
    ) else {
        return NOT_FOUND;
    };
    if block == 0 {
        return NOT_FOUND;
    }
    let want_first = options & BINARY_SEARCH_FIRST_EQUAL != 0;
    let want_last = options & BINARY_SEARCH_LAST_EQUAL != 0;
    let insertion = options & BINARY_SEARCH_INSERTION_INDEX != 0;
    let (mut low, mut high) = (start, end);
    let mut found: Option<usize> = None;
    while low < high {
        let middle = low + (high - low) / 2;
        match compare_with_block(list[middle], target, block) {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => {
                found = Some(middle);
                if want_first {
                    high = middle;
                } else if want_last {
                    low = middle + 1;
                } else {
                    return middle;
                }
            }
        }
    }
    if let Some(matched) = found {
        if insertion && want_last {
            matched + 1
        } else {
            matched
        }
    } else if insertion {
        low
    } else {
        NOT_FOUND
    }
}

extern "C" fn array_sorted_options_comparator(this: Id, _: Sel, _options: usize, block: usize) -> Id {
    array_from(&merge_sort(array_items(this), &mut |first, second| {
        compare_with_block(first, second, block)
    }))
}

extern "C" fn array_sort_options_comparator(this: Id, _: Sel, _options: usize, block: usize) {
    put_back(
        this,
        merge_sort(array_items(this), &mut |first, second| {
            compare_with_block(first, second, block)
        }),
    );
}

extern "C" fn array_sorted_hint(this: Id, _: Sel) -> Id {
    let hashes: Vec<u8> = array_items(this)
        .into_iter()
        .flat_map(|item| (runtime::send(item, "hash", &[]) as u32).to_le_bytes())
        .collect();
    crate::apple::shared::counted::autorelease(data::make(&hashes))
}

extern "C" fn array_sorted_function_hint(this: Id, _: Sel, function: usize, context: usize, _hint: Id) -> Id {
    let comparator: extern "C" fn(Id, Id, usize) -> usize = unsafe { std::mem::transmute(function) };
    array_from(&merge_sort(array_items(this), &mut |first, second| {
        comparison(comparator(first, second, context))
    }))
}

extern "C" fn array_with_contents_of_url(class: Class, selector: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = runtime::send(url, "path", &[]);
    if path == 0 {
        return 0;
    }
    array_with_contents_of_file(class, selector, path)
}

extern "C" fn array_with_contents_of_url_error(class: Class, selector: Sel, url: Id, error: *mut Id) -> Id {
    match readable_path(url, error) {
        0 => 0,
        path => loaded_or_error(array_with_contents_of_file(class, selector, path), error),
    }
}

extern "C" fn array_init_with_contents_of_url(this: Id, selector: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = runtime::send(url, "path", &[]);
    if path == 0 {
        return 0;
    }
    init_with_contents_of_file(this, selector, path)
}

extern "C" fn array_write_to_url(this: Id, selector: Sel, url: Id, atomically: u8) -> bool {
    if url == 0 || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return false;
    }
    let path = runtime::send(url, "path", &[]);
    path != 0 && write_to_file(this, selector, path, atomically)
}

extern "C" fn array_paths_matching_extensions(this: Id, _: Sel, extensions: Id) -> Id {
    let allowed: Vec<String> = array_items(extensions)
        .into_iter()
        .filter(|&item| string::is_string(item))
        .map(string::get)
        .collect();
    let matched: Vec<Id> = array_items(this)
        .into_iter()
        .filter(|&item| {
            if !string::is_string(item) {
                return false;
            }
            let extension = string::get(runtime::send(item, "pathExtension", &[]));
            !extension.is_empty() && allowed.iter().any(|wanted| wanted == &extension)
        })
        .collect();
    array_from(&matched)
}

extern "C" fn array_description_locale(this: Id, _: Sel, _locale: Id) -> Id {
    runtime::send(this, "description", &[])
}

extern "C" fn array_description_indent(this: Id, _: Sel, _locale: Id, indent: usize) -> Id {
    string::make(&printing::list_text(&array_items(this), "(", ")", indent))
}

extern "C" fn array_insert_at_indexes(this: Id, _: Sel, objects: Id, set: Id) {
    let incoming = array_items(objects);
    let positions: Vec<usize> = index_set(set).iter().collect();
    if incoming.len() != positions.len() {
        raise_named(
            "NSInvalidArgumentException",
            format!(
                "*** -[NSMutableArray insertObjects:atIndexes:]: count of objects ({}) differs from count of indexes ({})",
                incoming.len(),
                positions.len()
            ),
        );
        return;
    }
    let final_len = count_of(this) + incoming.len();
    if let Some(&past) = positions.iter().find(|&&index| index >= final_len) {
        return out_of_range("insertObjects:atIndexes:", past, final_len);
    }
    if incoming.contains(&0) {
        return nil_entry("-[NSMutableArray insertObjects:atIndexes:]");
    }
    if our_list(this) {
        if !incoming.is_empty() {
            keep_all(&incoming);
            let list = items(this);
            for (item, index) in incoming.into_iter().zip(positions) {
                list.insert(index, item);
            }
            note_mutation(this);
        }
    } else {
        for (item, index) in incoming.into_iter().zip(positions) {
            runtime::send(this, "insertObject:atIndex:", &[item, index]);
        }
    }
}

extern "C" fn array_remove_in_range(this: Id, _: Sel, item: Id, range: string::Range) {
    let Some((start, end)) = validated_range("removeObject:inRange:", range, count_of(this)) else {
        return;
    };
    remove_where(this, |index, entry| {
        (start..end).contains(&index) && keys_equal(entry, item)
    });
}

extern "C" fn array_remove_identical_in_range(this: Id, _: Sel, item: Id, range: string::Range) {
    let Some((start, end)) = validated_range("removeObjectIdenticalTo:inRange:", range, count_of(this)) else {
        return;
    };
    remove_where(this, |index, entry| (start..end).contains(&index) && entry == item);
}

extern "C" fn array_remove_from_indices(this: Id, _: Sel, indices: *const usize, count: usize) {
    if indices.is_null() || count == 0 {
        return;
    }
    let remove = unsafe { std::slice::from_raw_parts(indices, count) }.to_vec();
    remove_where(this, |index, _| remove.contains(&index));
}

extern "C" fn array_replace_range_with_range(
    this: Id,
    _: Sel,
    range: string::Range,
    other: Id,
    other_range: string::Range,
) {
    let Some((start, end)) = validated_range(
        "replaceObjectsInRange:withObjectsFromArray:range:",
        range,
        count_of(this),
    ) else {
        return;
    };
    let source = array_items(other);
    let Some((other_start, other_end)) = validated_range(
        "replaceObjectsInRange:withObjectsFromArray:range:",
        other_range,
        source.len(),
    ) else {
        return;
    };
    let replacement = source[other_start..other_end].to_vec();
    if our_list(this) {
        keep_all(&replacement);
        let removed: Vec<Id> = items(this).splice(start..end, replacement).collect();
        note_mutation(this);
        let_go_all(&removed);
    } else {
        for index in (start..end).rev() {
            runtime::send(this, "removeObjectAtIndex:", &[index]);
        }
        for (offset, item) in replacement.into_iter().enumerate() {
            runtime::send(this, "insertObject:atIndex:", &[item, start + offset]);
        }
    }
}

extern "C" fn array_replace_range_with(this: Id, selector: Sel, range: string::Range, other: Id) {
    let other_length = array_items(other).len();
    array_replace_range_with_range(
        this,
        selector,
        range,
        other,
        string::Range {
            location: 0,
            length: other_length,
        },
    );
}

extern "C" fn array_replace_at_indexes(this: Id, _: Sel, set: Id, objects: Id) {
    let replacement = array_items(objects);
    let positions: Vec<usize> = index_set(set).iter().collect();
    if replacement.len() != positions.len() {
        raise_named(
            "NSInvalidArgumentException",
            "*** -[NSMutableArray replaceObjectsAtIndexes:withObjects:]: count mismatch".into(),
        );
        return;
    }
    let total = count_of(this);
    if let Some(&past) = positions.iter().find(|&&index| index >= total) {
        return out_of_range("replaceObjectsAtIndexes:withObjects:", past, total);
    }
    for (index, item) in positions.into_iter().zip(replacement) {
        runtime::send(this, "replaceObjectAtIndex:withObject:", &[index, item]);
    }
}
