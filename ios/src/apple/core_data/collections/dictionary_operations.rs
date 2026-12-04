//! Higher-level `NSDictionary` enumeration, equality, key sorting, formatting, and plist I/O.
//!
//! Used by `super::register` to attach secondary dictionary methods alongside `super::dictionary`,
//! and by `super::init_with_contents_of_file` via `dictionary_with_contents_of_file`.
//!
//! Uses `super::{array, dictionary}` helpers, `crate::apple::core_data::{plist, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `register_methods`, plist file/URL loader, array-pair initializer,
//! block enumeration/lookup/equality methods, value-based key sorting, and descriptions.

use std::cmp::Ordering;

use super::array::{array_from, array_items};
use super::dictionary::{dictionary_init_objects_keys_count, dictionary_pairs, is_dictionary, table_get};
use super::{
    compare_with_block, compare_with_selector, init_with_contents_of_file, keys_equal, merge_sort, raise_named,
    write_to_file,
};
use crate::apple::core_data::{plist, string};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) fn register_methods(dictionary: Class) {
    methods(
        dictionary,
        &[
            (
                "enumerateKeysAndObjectsUsingBlock:",
                dictionary_enumerate_block as usize,
            ),
            ("objectsForKeys:notFoundMarker:", dictionary_objects_for_keys as usize),
            ("isEqualToDictionary:", dictionary_is_equal as usize),
            ("isEqual:", dictionary_is_equal as usize),
            ("allKeysForObject:", dictionary_keys_for_object as usize),
            ("initWithContentsOfFile:", init_with_contents_of_file as usize),
            ("writeToFile:atomically:", write_to_file as usize),
            ("initWithObjects:forKeys:", dictionary_init_objects_for_keys as usize),
            (
                "keysSortedByValueUsingSelector:",
                dictionary_keys_sorted_by_selector as usize,
            ),
            (
                "keysSortedByValueUsingComparator:",
                dictionary_keys_sorted_by_comparator as usize,
            ),
            ("description", dictionary_description as usize),
            (
                "descriptionInStringsFileFormat",
                dictionary_strings_file_format as usize,
            ),
        ],
    );
    class_methods(
        dictionary,
        &[
            (
                "dictionaryWithObjects:forKeys:",
                dictionary_with_objects_for_keys as usize,
            ),
            (
                "dictionaryWithContentsOfFile:",
                dictionary_with_contents_of_file as usize,
            ),
            ("dictionaryWithContentsOfURL:", dictionary_with_contents_of_url as usize),
        ],
    );
}

pub(super) extern "C" fn dictionary_with_contents_of_file(_: Class, _: Sel, path: Id) -> Id {
    match std::fs::read(string::get(path))
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
    {
        Some(value @ plist::Value::Dict(_)) => plist::to_object(&value),
        _ => 0,
    }
}

extern "C" fn dictionary_with_contents_of_url(class: Class, selector: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = runtime::send(url, "path", &[]);
    if path == 0 {
        return 0;
    }
    dictionary_with_contents_of_file(class, selector, path)
}

extern "C" fn dictionary_with_objects_for_keys(class: Class, selector: Sel, values: Id, keys: Id) -> Id {
    dictionary_init_objects_for_keys(runtime::alloc_instance(class), selector, values, keys)
}

extern "C" fn dictionary_init_objects_for_keys(this: Id, selector: Sel, values: Id, keys: Id) -> Id {
    let (value_list, key_list) = (array_items(values), array_items(keys));
    if value_list.len() != key_list.len() {
        raise_named(
            "NSInvalidArgumentException",
            format!(
                "*** -[NSDictionary initWithObjects:forKeys:]: count of objects ({}) differs from count of keys ({})",
                value_list.len(),
                key_list.len()
            ),
        );
        return 0;
    }
    dictionary_init_objects_keys_count(this, selector, value_list.as_ptr(), key_list.as_ptr(), key_list.len())
}

extern "C" fn dictionary_enumerate_block(this: Id, _: Sel, block: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (key, value) in dictionary_pairs(this) {
        invoke(block, key, value, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn dictionary_objects_for_keys(this: Id, _: Sel, keys: Id, marker: Id) -> Id {
    let values: Vec<Id> = array_items(keys)
        .into_iter()
        .map(|key| {
            let value = table_get(this, key);
            if value == 0 {
                marker
            } else {
                value
            }
        })
        .collect();
    array_from(&values)
}

extern "C" fn dictionary_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if !is_dictionary(other) {
        return false;
    }
    let (first, second) = (dictionary_pairs(this), dictionary_pairs(other));
    first.len() == second.len()
        && first
            .iter()
            .all(|&(key, value)| keys_equal(table_get(other, key), value))
}

extern "C" fn dictionary_keys_for_object(this: Id, _: Sel, value: Id) -> Id {
    let keys: Vec<Id> = dictionary_pairs(this)
        .into_iter()
        .filter(|&(_, stored_value)| keys_equal(stored_value, value))
        .map(|(key, _)| key)
        .collect();
    array_from(&keys)
}

fn keys_sorted_by_value(this: Id, mut order: impl FnMut(Id, Id) -> Ordering) -> Id {
    let entries = merge_sort(dictionary_pairs(this), &mut |first: (Id, Id), second: (Id, Id)| {
        order(first.1, second.1)
    });
    array_from(&entries.into_iter().map(|(key, _)| key).collect::<Vec<_>>())
}

extern "C" fn dictionary_keys_sorted_by_selector(this: Id, _: Sel, selector: Sel) -> Id {
    keys_sorted_by_value(this, |first, second| compare_with_selector(first, second, selector))
}

extern "C" fn dictionary_keys_sorted_by_comparator(this: Id, _: Sel, block: usize) -> Id {
    keys_sorted_by_value(this, |first, second| compare_with_block(first, second, block))
}

extern "C" fn dictionary_description(this: Id, _: Sel) -> Id {
    let parts: Vec<String> = dictionary_pairs(this)
        .into_iter()
        .map(|(key, value)| format!("{} = {}", string::describe(key), string::describe(value)))
        .collect();
    string::make(&format!("{{{}}}", parts.join("; ")))
}

/// Formats entries as `"key" = "value";` lines matching Apple `.strings` files.
extern "C" fn dictionary_strings_file_format(this: Id, _: Sel) -> Id {
    let quote = |object: Id| {
        let text = string::describe(object);
        let escaped: String = text
            .chars()
            .flat_map(|character| match character {
                '"' => vec!['\\', '"'],
                '\\' => vec!['\\', '\\'],
                '\n' => vec!['\\', 'n'],
                '\t' => vec!['\\', 't'],
                other => vec![other],
            })
            .collect();
        format!("\"{escaped}\"")
    };
    let lines: String = dictionary_pairs(this)
        .into_iter()
        .map(|(key, value)| format!("{} = {};\n", quote(key), quote(value)))
        .collect();
    string::make(&lines)
}
