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
use super::dictionary::{
    dictionary_get, dictionary_init_objects_keys_count, dictionary_named, dictionary_pairs, is_dictionary, INITIALIZER,
};
use super::number::{is_number, number_as_i64};
use super::subclasses::{make_with_initializer, Initializer};
use super::{
    compare_with_block, compare_with_selector, init_with_contents_of_file, init_with_contents_of_url_error, keys_equal,
    loaded_or_error, merge_sort, printing, raise_named, readable_path, write_to_file, write_to_url_error,
};
use crate::apple::core_data::{plist, string};
use crate::apple::services::{extras, paths};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) fn register_methods(dictionary: Class, mutable_dictionary: Class) {
    methods(
        dictionary,
        &[
            (
                "enumerateKeysAndObjectsUsingBlock:",
                dictionary_enumerate_block as usize,
            ),
            (
                "enumerateKeysAndObjectsWithOptions:usingBlock:",
                dictionary_enumerate_block_options as usize,
            ),
            ("keysOfEntriesPassingTest:", dictionary_keys_passing as usize),
            (
                "keysOfEntriesWithOptions:passingTest:",
                dictionary_keys_passing_options as usize,
            ),
            ("objectsForKeys:notFoundMarker:", dictionary_objects_for_keys as usize),
            ("isEqualToDictionary:", dictionary_is_equal as usize),
            ("isEqual:", dictionary_is_equal as usize),
            ("hash", super::count_as_hash as usize),
            ("allKeysForObject:", dictionary_keys_for_object as usize),
            ("initWithContentsOfFile:", init_with_contents_of_file as usize),
            ("initWithContentsOfURL:", dictionary_init_with_contents_of_url as usize),
            ("initWithContentsOfURL:error:", init_with_contents_of_url_error as usize),
            ("writeToFile:atomically:", write_to_file as usize),
            ("writeToURL:atomically:", dictionary_write_to_url as usize),
            ("writeToURL:error:", write_to_url_error as usize),
            ("initWithObjects:forKeys:", dictionary_init_objects_for_keys as usize),
            (
                "keysSortedByValueUsingSelector:",
                dictionary_keys_sorted_by_selector as usize,
            ),
            (
                "keysSortedByValueUsingComparator:",
                dictionary_keys_sorted_by_comparator as usize,
            ),
            (
                "keysSortedByValueWithOptions:usingComparator:",
                dictionary_keys_sorted_by_comparator_options as usize,
            ),
            ("description", dictionary_description as usize),
            ("descriptionWithLocale:", dictionary_description_locale as usize),
            ("descriptionWithLocale:indent:", dictionary_description_indent as usize),
            (
                "descriptionInStringsFileFormat",
                dictionary_strings_file_format as usize,
            ),
            ("fileSize", dictionary_file_size as usize),
            ("fileType", dictionary_file_type as usize),
            ("fileModificationDate", dictionary_file_modification_date as usize),
            ("fileCreationDate", dictionary_file_creation_date as usize),
            ("filePosixPermissions", dictionary_file_posix_permissions as usize),
            ("fileOwnerAccountName", dictionary_file_owner_name as usize),
            ("fileOwnerAccountID", dictionary_file_owner_id as usize),
            ("fileGroupOwnerAccountName", dictionary_file_group_name as usize),
            ("fileGroupOwnerAccountID", dictionary_file_group_id as usize),
            ("fileSystemNumber", dictionary_file_system_number as usize),
            ("fileSystemFileNumber", dictionary_file_system_file_number as usize),
            ("fileExtensionHidden", dictionary_file_extension_hidden as usize),
            ("fileHFSCreatorCode", dictionary_file_hfs_creator as usize),
            ("fileHFSTypeCode", dictionary_file_hfs_type as usize),
            ("fileIsImmutable", dictionary_file_is_immutable as usize),
            ("fileIsAppendOnly", dictionary_file_is_append_only as usize),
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
            (
                "dictionaryWithContentsOfURL:error:",
                dictionary_with_contents_of_url_error as usize,
            ),
            ("sharedKeySetForKeys:", dictionary_shared_key_set as usize),
        ],
    );
    class_methods(
        mutable_dictionary,
        &[("dictionaryWithSharedKeySet:", dictionary_with_shared_key_set as usize)],
    );
}

pub(super) extern "C" fn dictionary_with_contents_of_file(_: Class, _: Sel, path: Id) -> Id {
    match std::fs::read(paths::host_path_string(&string::get(path)))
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

extern "C" fn dictionary_with_contents_of_url_error(class: Class, selector: Sel, url: Id, error: *mut Id) -> Id {
    match readable_path(url, error) {
        0 => 0,
        path => loaded_or_error(dictionary_with_contents_of_file(class, selector, path), error),
    }
}

extern "C" fn dictionary_with_objects_for_keys(class: Class, selector: Sel, values: Id, keys: Id) -> Id {
    let (value_list, key_list) = (array_items(values), array_items(keys));
    let given = [value_list.as_ptr() as usize, key_list.as_ptr() as usize, key_list.len()];
    let basic: &[Initializer] = &[("initWithObjects:forKeys:", &[values, keys]), (INITIALIZER, &given)];
    // Lists of different lengths go to our own initializer, which raises the error.
    let usable = if value_list.len() == key_list.len() {
        basic
    } else {
        &basic[..1]
    };
    make_with_initializer(class, usable)
        .unwrap_or_else(|| dictionary_init_objects_for_keys(runtime::alloc_instance(class), selector, values, keys))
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
            let value = dictionary_get(this, key);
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
            .all(|&(key, value)| keys_equal(dictionary_get(other, key), value))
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
    string::make(&printing::dictionary_text(this, 0))
}

/// Formats entries as `"key" = "value";` lines matching Apple `.strings` files.
extern "C" fn dictionary_strings_file_format(this: Id, _: Sel) -> Id {
    let quote = |object: Id| format!("\"{}\"", printing::escaped(&string::describe(object)));
    let lines: String = printing::sorted_pairs(this)
        .into_iter()
        .map(|(key, value)| format!("{} = {};\n", quote(key), quote(value)))
        .collect();
    string::make(&lines)
}

extern "C" fn dictionary_init_with_contents_of_url(this: Id, selector: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = runtime::send(url, "path", &[]);
    if path == 0 {
        return 0;
    }
    init_with_contents_of_file(this, selector, path)
}

extern "C" fn dictionary_write_to_url(this: Id, selector: Sel, url: Id, atomically: u8) -> bool {
    if url == 0 || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return false;
    }
    let path = runtime::send(url, "path", &[]);
    path != 0 && write_to_file(this, selector, path, atomically)
}

extern "C" fn dictionary_enumerate_block_options(this: Id, selector: Sel, _options: usize, block: usize) {
    if block != 0 {
        dictionary_enumerate_block(this, selector, block);
    }
}

extern "C" fn dictionary_keys_passing(this: Id, _: Sel, block: usize) -> Id {
    if block == 0 {
        return extras::set_autoreleased(&[]);
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let mut matched = Vec::new();
    let mut stop = 0u8;
    for (key, value) in dictionary_pairs(this) {
        if invoke(block, key, value, &mut stop) != 0 {
            matched.push(key);
        }
        if stop != 0 {
            break;
        }
    }
    extras::set_autoreleased(&matched)
}

extern "C" fn dictionary_keys_passing_options(this: Id, selector: Sel, _options: usize, block: usize) -> Id {
    dictionary_keys_passing(this, selector, block)
}

extern "C" fn dictionary_keys_sorted_by_comparator_options(
    this: Id,
    selector: Sel,
    _options: usize,
    block: usize,
) -> Id {
    dictionary_keys_sorted_by_comparator(this, selector, block)
}

extern "C" fn dictionary_description_locale(this: Id, selector: Sel, _locale: Id) -> Id {
    dictionary_description(this, selector)
}

extern "C" fn dictionary_description_indent(this: Id, _: Sel, _locale: Id, indent: usize) -> Id {
    string::make(&printing::dictionary_text(this, indent))
}

extern "C" fn dictionary_shared_key_set(_: Class, _: Sel, keys: Id) -> Id {
    array_from(&array_items(keys))
}

extern "C" fn dictionary_with_shared_key_set(class: Class, _: Sel, _key_set: Id) -> Id {
    runtime::send(class, "dictionary", &[])
}

fn attribute_object(this: Id, key: &str) -> Id {
    dictionary_named(this, key)
}

fn attribute_i64(this: Id, key: &str) -> i64 {
    let value = attribute_object(this, key);
    if is_number(value) {
        number_as_i64(value)
    } else {
        0
    }
}

extern "C" fn dictionary_file_size(this: Id, _: Sel) -> u64 {
    attribute_i64(this, "NSFileSize") as u64
}
extern "C" fn dictionary_file_type(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileType")
}
extern "C" fn dictionary_file_modification_date(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileModificationDate")
}
extern "C" fn dictionary_file_creation_date(this: Id, _: Sel) -> Id {
    let created = attribute_object(this, "NSFileCreationDate");
    if created != 0 {
        created
    } else {
        attribute_object(this, "NSFileModificationDate")
    }
}
extern "C" fn dictionary_file_posix_permissions(this: Id, _: Sel) -> usize {
    attribute_i64(this, "NSFilePosixPermissions") as usize
}
extern "C" fn dictionary_file_owner_name(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileOwnerAccountName")
}
extern "C" fn dictionary_file_owner_id(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileOwnerAccountID")
}
extern "C" fn dictionary_file_group_name(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileGroupOwnerAccountName")
}
extern "C" fn dictionary_file_group_id(this: Id, _: Sel) -> Id {
    attribute_object(this, "NSFileGroupOwnerAccountID")
}
extern "C" fn dictionary_file_system_number(this: Id, _: Sel) -> isize {
    attribute_i64(this, "NSFileSystemNumber") as isize
}
extern "C" fn dictionary_file_system_file_number(this: Id, _: Sel) -> usize {
    attribute_i64(this, "NSFileSystemFileNumber") as usize
}
extern "C" fn dictionary_file_extension_hidden(this: Id, _: Sel) -> bool {
    attribute_i64(this, "NSFileExtensionHidden") != 0
}
extern "C" fn dictionary_file_hfs_creator(this: Id, _: Sel) -> u32 {
    attribute_i64(this, "NSFileHFSCreatorCode") as u32
}
extern "C" fn dictionary_file_hfs_type(this: Id, _: Sel) -> u32 {
    attribute_i64(this, "NSFileHFSTypeCode") as u32
}
extern "C" fn dictionary_file_is_immutable(this: Id, _: Sel) -> bool {
    attribute_i64(this, "NSFileImmutable") != 0
}
extern "C" fn dictionary_file_is_append_only(this: Id, _: Sel) -> bool {
    attribute_i64(this, "NSFileAppendOnly") != 0
}
