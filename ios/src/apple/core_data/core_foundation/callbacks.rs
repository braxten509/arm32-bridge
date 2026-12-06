//! CoreFoundation standard collection callback tables and recognition helpers.
//!
//! Used by `super::register` to export `kCFType*CallBacks`, `kCFCopyString*CallBacks`, and
//! `kCFStringBinaryHeapCallBacks`, and by sibling collection modules (`collections_extras`,
//! `containers`, `tree_heap`) to distinguish standard `CFType` collections from raw or custom ones.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: C callback-table structs, static standard tables, `register`,
//! recognition helpers, and standard C callback trampolines.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// C ABI layout of `CFArrayCallBacks` and `CFDictionaryValueCallBacks`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FiveFieldCallBacks {
    pub version: isize,
    pub retain: Option<extern "C" fn(usize, usize) -> usize>,
    pub release: Option<extern "C" fn(usize, usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub equal: Option<extern "C" fn(usize, usize) -> bool>,
}

/// C ABI layout of `CFDictionaryKeyCallBacks`, `CFSetCallBacks`, and `CFBagCallBacks`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SixFieldCallBacks {
    pub version: isize,
    pub retain: Option<extern "C" fn(usize, usize) -> usize>,
    pub release: Option<extern "C" fn(usize, usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub equal: Option<extern "C" fn(usize, usize) -> bool>,
    pub hash: Option<extern "C" fn(usize) -> usize>,
}

/// C ABI layout of `CFBinaryHeapCallBacks`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BinaryHeapCallBacks {
    pub version: isize,
    pub retain: Option<extern "C" fn(usize, usize) -> usize>,
    pub release: Option<extern "C" fn(usize, usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub compare: Option<extern "C" fn(usize, usize, usize) -> isize>,
}

/// Standard `CFType` callbacks exported as `kCFTypeArrayCallBacks` and `kCFTypeDictionaryValueCallBacks`.
pub(super) static TYPE_FIVE_CALLBACKS: FiveFieldCallBacks = FiveFieldCallBacks {
    version: 0,
    retain: Some(cf_type_retain_callback),
    release: Some(cf_type_release_callback),
    copy_description: Some(cf_type_description_callback),
    equal: Some(cf_type_equal_callback),
};

/// Standard `CFType` callbacks exported for dictionary keys, sets, and bags.
pub(super) static TYPE_SIX_CALLBACKS: SixFieldCallBacks = SixFieldCallBacks {
    version: 0,
    retain: Some(cf_type_retain_callback),
    release: Some(cf_type_release_callback),
    copy_description: Some(cf_type_description_callback),
    equal: Some(cf_type_equal_callback),
    hash: Some(cf_type_hash_callback),
};

/// Standard copy-string callbacks exported for `kCFCopyString{DictionaryKey,Set,Bag}CallBacks`.
pub(super) static COPY_STRING_SIX_CALLBACKS: SixFieldCallBacks = SixFieldCallBacks {
    version: 0,
    retain: Some(cf_copy_string_retain_callback),
    release: Some(cf_type_release_callback),
    copy_description: Some(cf_type_description_callback),
    equal: Some(cf_type_equal_callback),
    hash: Some(cf_type_hash_callback),
};

/// Standard string-ordering callbacks exported as `kCFStringBinaryHeapCallBacks`.
pub(super) static STRING_HEAP_CALLBACKS: BinaryHeapCallBacks = BinaryHeapCallBacks {
    version: 0,
    retain: Some(cf_type_retain_callback),
    release: Some(cf_type_release_callback),
    copy_description: Some(cf_type_description_callback),
    compare: Some(cf_string_heap_compare_callback),
};

/// Registers all standard CoreFoundation collection callback tables.
pub(super) fn register(registry: &mut Registry) {
    let five_address = (&TYPE_FIVE_CALLBACKS as *const FiveFieldCallBacks) as usize;
    let six_address = (&TYPE_SIX_CALLBACKS as *const SixFieldCallBacks) as usize;
    let copy_string_address = (&COPY_STRING_SIX_CALLBACKS as *const SixFieldCallBacks) as usize;
    let heap_address = (&STRING_HEAP_CALLBACKS as *const BinaryHeapCallBacks) as usize;
    registry.data("kCFTypeArrayCallBacks", five_address);
    registry.data("kCFTypeDictionaryValueCallBacks", five_address);
    registry.data("kCFTypeDictionaryKeyCallBacks", six_address);
    registry.data("kCFTypeSetCallBacks", six_address);
    registry.data("kCFTypeBagCallBacks", six_address);
    registry.data("kCFCopyStringDictionaryKeyCallBacks", copy_string_address);
    registry.data("kCFCopyStringSetCallBacks", copy_string_address);
    registry.data("kCFCopyStringBagCallBacks", copy_string_address);
    registry.data("kCFStringBinaryHeapCallBacks", heap_address);
}

/// Reports whether `callbacks` points to one of the standard `CFType` five-field callback tables.
pub(super) fn is_standard_five_callbacks(callbacks: *const FiveFieldCallBacks) -> bool {
    if callbacks.is_null() {
        return false;
    }
    let pointer = callbacks as usize;
    if pointer == (&TYPE_FIVE_CALLBACKS as *const FiveFieldCallBacks) as usize {
        return true;
    }
    let table = unsafe { *callbacks };
    table.retain.map(|function| function as usize) == Some(cf_type_retain_callback as usize)
        && table.release.map(|function| function as usize) == Some(cf_type_release_callback as usize)
        && table.equal.map(|function| function as usize) == Some(cf_type_equal_callback as usize)
}

/// Reports whether `callbacks` points to one of the standard `CFType` six-field callback tables.
pub(super) fn is_standard_six_callbacks(callbacks: *const SixFieldCallBacks) -> bool {
    if callbacks.is_null() {
        return false;
    }
    let pointer = callbacks as usize;
    if pointer == (&TYPE_SIX_CALLBACKS as *const SixFieldCallBacks) as usize
        || pointer == (&COPY_STRING_SIX_CALLBACKS as *const SixFieldCallBacks) as usize
    {
        return true;
    }
    let table = unsafe { *callbacks };
    let retain_matches = table.retain.map(|function| function as usize) == Some(cf_type_retain_callback as usize)
        || table.retain.map(|function| function as usize) == Some(cf_copy_string_retain_callback as usize);
    retain_matches
        && table.release.map(|function| function as usize) == Some(cf_type_release_callback as usize)
        && table.equal.map(|function| function as usize) == Some(cf_type_equal_callback as usize)
}

extern "C" fn cf_type_retain_callback(_allocator: usize, value: usize) -> usize {
    if value != 0 {
        counted::retain(value);
    }
    value
}

extern "C" fn cf_copy_string_retain_callback(_allocator: usize, value: usize) -> usize {
    if value == 0 {
        return 0;
    }
    if string::is_string(value) {
        return string::make(&string::get(value));
    }
    counted::retain(value)
}

extern "C" fn cf_type_release_callback(_allocator: usize, value: usize) {
    if value != 0 {
        counted::release(value);
    }
}

extern "C" fn cf_type_description_callback(value: usize) -> Id {
    if value == 0 {
        return string::make("(null)");
    }
    let description = runtime::send(value, "description", &[]);
    if description != 0 && string::is_string(description) {
        string::make(&string::get(description))
    } else {
        string::make(&string::describe(value))
    }
}

extern "C" fn cf_type_equal_callback(first: usize, second: usize) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) as u8 != 0)
}

extern "C" fn cf_type_hash_callback(value: usize) -> usize {
    if value == 0 {
        0
    } else {
        runtime::send(value, "hash", &[])
    }
}

extern "C" fn cf_string_heap_compare_callback(first: usize, second: usize, _context: usize) -> isize {
    string::get(first).cmp(&string::get(second)) as isize
}
