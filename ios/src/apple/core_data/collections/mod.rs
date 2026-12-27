//! `NSArray`, `NSDictionary`, `NSCache`, `NSEnumerator`, `NSValue`, `NSNumber`, and `NSIndexSet`.
//!
//! Used by `crate::apple::register` and across every Apple framework module to store lists, key-value
//! tables, boxed numbers/structs, and index ranges. Inserted objects are kept via `counted::keep`
//! and 32-bit game objects are released when removed.
//!
//! Uses `crate::apple::core_data::{exception, plist, string}`, `crate::apple::services::system`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{libc, mach}`, `crate::apple::graphics::geometry`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations and re-exports, shared constants and class table,
//! `register` and `raise_named`, shared retention/storage/exception helpers, sorting helpers, and
//! shared plist file reading/writing methods.

mod array;
mod array_extras;
mod array_operations;
mod cache;
mod dictionary;
mod dictionary_operations;
mod enumerator;
mod hash_order;
mod index_set;
mod index_set_ranges;
mod literals;
mod map_table;
mod number;
mod ordered_set;
mod pointer_array;
mod pointer_entries;
mod pointer_tables;
pub(crate) mod printing;
mod subclasses;
pub(crate) mod table;
mod value;

#[cfg(test)]
mod collection_tests;
#[cfg(test)]
mod index_and_hash_tests;
#[cfg(test)]
mod ordered_and_tables_tests;
#[cfg(test)]
mod value_tests;

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::apple::core_data::files::{file_error, give, save, Doing};
use crate::apple::core_data::{exception, plist, string};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

pub use array::{
    array_autoreleased, array_from, array_from_raw, array_from_unretained, array_items, is_array, is_raw_array,
    mark_raw_array, replace_array_items_unretained, set_array_items,
};
pub use dictionary::{
    dictionary_from, dictionary_get, dictionary_named, dictionary_of_first, dictionary_pairs, is_dictionary,
};
pub use enumerator::{enumerator, enumerator_for};
pub use index_set::{index_set, Ranges};
pub(crate) use number::general_text;
pub use number::{
    decimal_number, decimal_object, decimal_of, is_number, number, number_as_f64, number_as_i64, number_bool,
    number_float, number_int, number_is_bool, number_is_float, number_unsigned, number_unsigned_value, store_decimal,
};
pub use pointer_tables::{
    fast_enumerate_slice, fast_enumerate_slice_tracked, hand_out, hand_out_tracked, hash_items, map_pairs,
};
pub(crate) use subclasses::make_with_initializer;
pub use value::{
    value_struct, value_with, value_with_bytes, POINT_TYPE, RANGE_TYPE, RECT_TYPE, SIZE_TYPE,
    THREE_DIMENSIONAL_TRANSFORM_TYPE as TRANSFORM_3D_TYPE, TRANSFORM_TYPE,
};

pub(super) const NOT_FOUND: usize = isize::MAX as usize;
pub(super) const COLLECTION_INSTANCE_SIZE: usize = 16;
pub(super) const VALUE_INSTANCE_SIZE: usize = 24;
/// An `NSDecimalNumber`: the value words and its 20-byte `NSDecimal`.
const DECIMAL_INSTANCE_SIZE: usize = 48;
/// `NSPropertyListWriteStreamError`, which Apple also gives when something in the list cannot be saved in one.
const PLIST_WRITE_INVALID: usize = 3851;
pub(super) const PAYLOAD_OFFSET: usize = 8;
pub(super) const SECOND_WORD_OFFSET: usize = 16;

static CLASSES: OnceLock<Classes> = OnceLock::new();
pub(super) static COUNT_SELECTOR: PrimitiveSelector = PrimitiveSelector("count", OnceLock::new());

pub(super) struct Classes {
    pub(super) array: Class,
    pub(super) mutable_array: Class,
    pub(super) dictionary: Class,
    pub(super) mutable_dictionary: Class,
    pub(super) number: Class,
}

/// A primitive method name and its cached selector, looked up once to avoid repeated locks.
pub(super) struct PrimitiveSelector(pub(super) &'static str, pub(super) OnceLock<Sel>);

/// Registers all collection, enumerator, cache, value, number, and index-set classes.
pub fn register(_registry: &mut Registry) {
    let array_class = define_class("NSArray", "NSObject", COLLECTION_INSTANCE_SIZE);
    let mutable_array_class = define_class("NSMutableArray", "NSArray", COLLECTION_INSTANCE_SIZE);
    let dictionary_class = define_class("NSDictionary", "NSObject", COLLECTION_INSTANCE_SIZE);
    let mutable_dictionary_class = define_class("NSMutableDictionary", "NSDictionary", COLLECTION_INSTANCE_SIZE);
    let value_class = define_class("NSValue", "NSObject", VALUE_INSTANCE_SIZE);
    let number_class = define_class("NSNumber", "NSValue", VALUE_INSTANCE_SIZE);
    define_class("NSDecimalNumber", "NSNumber", DECIMAL_INSTANCE_SIZE);

    CLASSES
        .set(Classes {
            array: array_class,
            mutable_array: mutable_array_class,
            dictionary: dictionary_class,
            mutable_dictionary: mutable_dictionary_class,
            number: number_class,
        })
        .ok();

    value::register_methods(value_class);
    number::register_methods(number_class);
    index_set::register();
    index_set_ranges::register();
    enumerator::register(array_class, dictionary_class);
    literals::register();
    array::register_methods(array_class, mutable_array_class);
    array_operations::register_methods(array_class, mutable_array_class);
    array_extras::register_methods(array_class, mutable_array_class);
    dictionary::register_methods(dictionary_class, mutable_dictionary_class);
    dictionary_operations::register_methods(dictionary_class, mutable_dictionary_class);
    ordered_set::register();
    pointer_tables::register();
    pointer_array::register();
    cache::register();
}

/// The object saved under `key`, which must be of one of these classes, or hold only such ones.
pub(crate) fn saved_object(coder: Id, key: &str, classes: &[&str]) -> Id {
    let classes: Vec<Id> = classes.iter().map(|name| runtime::class_named(name)).collect();
    let set = runtime::class_named("NSSet");
    let allowed = runtime::send(set, "setWithArray:", &[array_from(&classes)]);
    runtime::send(
        coder,
        "decodeObjectOfClasses:forKey:",
        &[allowed, string::hand_out(key)],
    )
}

/// Raises a Foundation `NSException` named `name` with `reason`.
pub(crate) fn raise_named(name: &str, reason: String) {
    let created = runtime::send(
        runtime::class_named("NSException"),
        "exceptionWithName:reason:userInfo:",
        &[string::make(name), string::make(&reason), 0],
    );
    exception::raise(created);
}

pub(super) fn classes() -> &'static Classes {
    CLASSES.get().unwrap()
}

/// Retains objects placed into a collection, matching Apple's collection ownership rules.
pub(super) fn keep_all(list: &[Id]) {
    list.iter().for_each(|&object| counted::keep(object));
}

/// Releases the 32-bit game objects and blocks removed from a collection; pictures stay retained.
pub(super) fn let_go_all(list: &[Id]) {
    list.iter().for_each(|&object| counted::let_go_from_collection(object));
}

/// Checks whether a collection keeps its entries in our storage by inspecting its primitive method.
///
/// Subclasses or proxies that override the primitive method are read through message dispatch,
/// matching Foundation's class-cluster contract.
pub(super) fn keeps_our_storage(object: Id, primitive: &PrimitiveSelector, ours: usize) -> bool {
    let selector = *primitive.1.get_or_init(|| runtime::sel(primitive.0));
    runtime::imp_for(object, selector) == Some(ours as runtime::Imp)
}

/// Reads an object's `isa` class pointer without taking the runtime lock.
pub(super) fn isa(object: Id) -> Class {
    if object == 0 {
        0
    } else {
        unsafe { *(object as *const usize) }
    }
}

/// Sends `-respondsToSelector:` by message so forwarding proxies can answer.
pub(super) fn answers(object: Id, selector: &str) -> bool {
    runtime::send(object, "respondsToSelector:", &[runtime::sel(selector)]) & 0xFF != 0
}

pub(super) fn count_of(object: Id) -> usize {
    runtime::send(object, "count", &[])
}

/// Lists that are equal are as long as each other, and that is all Apple's have for a hash.
pub(crate) extern "C" fn count_as_hash(this: Id, _: Sel) -> usize {
    count_of(this)
}

pub(super) fn keys_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    if first == 0 || second == 0 {
        return false;
    }
    if string::is_plain_string(first) {
        if string::is_plain_string(second) {
            return string::plain_strings_equal(first, second);
        }
        if number::is_plain_number(second) {
            return false;
        }
    } else if number::is_plain_number(first) {
        if number::is_plain_number(second) {
            return number::plain_numbers_equal(first, second);
        }
        if string::is_plain_string(second) {
            return false;
        }
    }
    runtime::send(first, "isEqual:", &[second]) & 0xFF != 0
}

/// Formats the bounds suffix Apple uses in `NSRangeException` messages.
pub(super) fn array_bounds(count: usize) -> String {
    if count == 0 {
        "for empty array".to_string()
    } else {
        format!("[0 .. {}]", count - 1)
    }
}

/// Raises `NSRangeException` for an index beyond an array's bounds, worded like Apple's.
pub(super) fn out_of_range(method: &str, index: usize, count: usize) {
    let bounds = array_bounds(count);
    raise_named(
        "NSRangeException",
        format!("*** -[NSArray {method}]: index {index} beyond bounds {bounds}"),
    );
}

/// Raises `NSRangeException` for a `{location, length}` range beyond an array's bounds.
pub(super) fn range_out_of_bounds(class: &str, method: &str, location: usize, length: usize, count: usize) {
    let bounds = array_bounds(count);
    raise_named(
        "NSRangeException",
        format!("*** -[{class} {method}]: range {{{location}, {length}}} extends beyond bounds {bounds}"),
    );
}

/// Raises `NSInvalidArgumentException` when a caller inserts `nil` into a collection.
pub(super) fn nil_entry(method: &str) {
    raise_named(
        "NSInvalidArgumentException",
        format!("*** {method}: object cannot be nil"),
    );
}

/// Collects a nil-terminated variadic list starting with `first` and continuing in `arguments`.
pub(super) fn nil_terminated(first: Id, arguments: *const u64) -> Vec<Id> {
    let mut list = Vec::new();
    if first == 0 {
        return list;
    }
    list.push(first);
    let mut index = 0;
    loop {
        let item = unsafe { *arguments.add(index) } as Id;
        if item == 0 {
            break;
        }
        list.push(item);
        index += 1;
    }
    list
}

/// Stable merge sort matching `CFSortIndexes`: finishes even if `order` is not a total order.
///
/// Always calls `order(left, right)` with `left` from the earlier run, matching Apple's merge.
pub(crate) fn merge_sort<T: Copy>(list: Vec<T>, order: &mut dyn FnMut(T, T) -> Ordering) -> Vec<T> {
    if list.len() < 2 {
        return list;
    }
    let mut right = list;
    let left = right.drain(..right.len() / 2).collect();
    let (left, right) = (merge_sort(left, order), merge_sort(right, order));
    let mut merged = Vec::with_capacity(left.len() + right.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if order(left[i], right[j]) == Ordering::Greater {
            merged.push(right[j]);
            j += 1;
        } else {
            merged.push(left[i]);
            i += 1;
        }
    }
    merged.extend_from_slice(&left[i..]);
    merged.extend_from_slice(&right[j..]);
    merged
}

/// Converts a raw `NSComparisonResult` (32-bit zero-extended or 64-bit sign-extended) to `Ordering`.
pub(crate) fn comparison(result: usize) -> Ordering {
    let value = result as i64;
    let signed = if value >> 32 == 0 {
        value as u32 as i32 as i64
    } else {
        value
    };
    signed.cmp(&0)
}

pub(crate) fn compare_with_selector(first: Id, second: Id, selector: Sel) -> Ordering {
    let name = lock().sel_name(selector);
    comparison(runtime::send(first, &name, &[second]))
}

pub(crate) fn compare_with_block(first: Id, second: Id, block: usize) -> Ordering {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id) -> usize = unsafe { std::mem::transmute((*header).invoke) };
    comparison(invoke(block, first, second))
}

pub(super) extern "C" fn return_self_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

pub(super) extern "C" fn init_with_contents_of_file(this: Id, _: Sel, path: Id) -> Id {
    let is_dict = is_dictionary(this);
    let loaded = if is_dict {
        dictionary_operations::dictionary_with_contents_of_file(0, 0, path)
    } else {
        array_operations::array_with_contents_of_file(0, 0, path)
    };
    if loaded == 0 {
        return 0;
    }
    if is_dict {
        dictionary::fill(this, dictionary_pairs(loaded));
    } else {
        *array::items(this) = array_items(loaded);
    }
    this
}

/// The path of a file `url` leads to, or 0 with the reason in `error` when nothing can be read there.
pub(super) fn readable_path(url: Id, error: *mut Id) -> Id {
    let path = if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        runtime::send(url, "path", &[])
    } else {
        0
    };
    let path_text = string::get(path);
    let problem = match std::fs::File::open(paths::host_path_string(&path_text)) {
        Ok(_) if path != 0 => return path,
        Ok(_) => std::io::ErrorKind::NotFound.into(),
        Err(problem) => problem,
    };
    give(error, file_error(Doing::Reading, &path_text, &problem));
    0
}

/// Says that a file holds something else than a list or map, unless `loaded` is one.
pub(super) fn loaded_or_error(loaded: Id, error: *mut Id) -> Id {
    if loaded == 0 {
        const READ_CORRUPT: isize = 3840;
        let text = "The data couldn’t be read because it isn’t in the correct format.";
        give(
            error,
            extras::error_autoreleased("NSCocoaErrorDomain", READ_CORRUPT, text),
        );
    }
    loaded
}

/// `initWithContentsOfURL:error:` of lists and maps.
pub(super) extern "C" fn init_with_contents_of_url_error(this: Id, selector: Sel, url: Id, error: *mut Id) -> Id {
    match readable_path(url, error) {
        0 => 0,
        path => loaded_or_error(init_with_contents_of_file(this, selector, path), error),
    }
}

pub(super) extern "C" fn write_to_file(this: Id, _: Sel, path: Id, atomically: u8) -> bool {
    save_as_plist(this, path, atomically != 0, std::ptr::null_mut())
}

/// `writeToURL:error:` of lists and maps: like `writeToFile:atomically:`, and says what went wrong.
pub(super) extern "C" fn write_to_url_error(this: Id, _: Sel, url: Id, error: *mut Id) -> bool {
    let path = if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        runtime::send(url, "path", &[])
    } else {
        0
    };
    if path == 0 {
        let problem = std::io::Error::from_raw_os_error(libc::EINVAL);
        give(error, file_error(Doing::Saving, "", &problem));
        return false;
    }
    save_as_plist(this, path, true, error)
}

fn save_as_plist(object: Id, path: Id, safely: bool, error: *mut Id) -> bool {
    match plist::from_object(object) {
        Some(value) => save(&string::get(path), plist::to_xml(&value).as_ref(), safely, error),
        None => {
            let domain = string::hand_out("NSCocoaErrorDomain");
            let make = "errorWithDomain:code:userInfo:";
            let class = runtime::class_named("NSError");
            give(error, runtime::send(class, make, &[domain, PLIST_WRITE_INVALID, 0]));
            false
        }
    }
}
