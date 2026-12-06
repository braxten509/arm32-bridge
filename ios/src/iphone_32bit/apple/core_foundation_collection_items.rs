//! Raw-vs-object safe 32-bit wrappers for single-item CoreFoundation collection accessors.
//!
//! Used by `super::register` so `CFArray`, `CFDictionary`, `CFBag`, `CFSet`, and `CFBinaryHeap`
//! mutations and lookups never run Objective-C object bridging on raw pointer/integer entries
//! stored inside NULL-callback or custom-callback 32-bit collections.
//!
//! Uses `super::core_foundation_collections::{guest_item_to_host, host_item_to_guest}`,
//! `crate::apple::core_data::{collections, core_foundation}`, `arm32_bridge::engine::runtime`,
//! and `super::{host_fn, object_to_host}`.
//!
//! Main parts, in order: non-capturing handler macros per container shape, `register` (with literal
//! `function("Name", ...)` calls so `tools/generate_ios32_wrappers.py` skips every override), and
//! the `CFBinaryHeapGetMinimum` handler.

use arm32_bridge::engine::runtime::{ArgSource, Args, Handler, Ret, Uc};

use crate::apple::core_data::collections;
use crate::apple::core_data::core_foundation::{
    is_raw_bag, is_raw_binary_heap, is_raw_dictionary_keys, is_raw_dictionary_values, is_raw_set, CFRange,
};

use super::core_foundation_collections::{guest_item_to_host, host_item_to_guest};
use super::{host_fn, object_to_host};

macro_rules! void_item_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, item) = (object_to_host(args.u32()), args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, usize)) else {
                return super::no_host_function(uc, $name);
            };
            unsafe { target(container, guest_item_to_host(item, $is_raw(container))) };
            Ret::Void
        };
        handler
    }};
}

macro_rules! bool_item_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, item) = (object_to_host(args.u32()), args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, usize) -> bool) else {
                return super::no_host_function(uc, $name);
            };
            Ret::U32(u32::from(unsafe {
                target(container, guest_item_to_host(item, $is_raw(container)))
            }))
        };
        handler
    }};
}

macro_rules! count_item_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, item) = (object_to_host(args.u32()), args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, usize) -> isize) else {
                return super::no_host_function(uc, $name);
            };
            Ret::U32(unsafe { target(container, guest_item_to_host(item, $is_raw(container))) } as u32)
        };
        handler
    }};
}

macro_rules! lookup_item_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, item) = (object_to_host(args.u32()), args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, usize) -> usize) else {
                return super::no_host_function(uc, $name);
            };
            let raw = $is_raw(container);
            let value = unsafe { target(container, guest_item_to_host(item, raw)) };
            Ret::U32(host_item_to_guest(value, raw))
        };
        handler
    }};
}

macro_rules! index_item_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (array, index, item) = (object_to_host(args.u32()), args.i32() as isize, args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, isize, usize)) else {
                return super::no_host_function(uc, $name);
            };
            unsafe { target(array, index, guest_item_to_host(item, $is_raw(array))) };
            Ret::Void
        };
        handler
    }};
}

macro_rules! range_bool_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (array, location, length, item) = (
                object_to_host(args.u32()),
                args.i32() as isize,
                args.i32() as isize,
                args.u32(),
            );
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, CFRange, usize) -> bool) else {
                return super::no_host_function(uc, $name);
            };
            let range = CFRange { location, length };
            Ret::U32(u32::from(unsafe {
                target(array, range, guest_item_to_host(item, $is_raw(array)))
            }))
        };
        handler
    }};
}

macro_rules! range_index_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (array, location, length, item) = (
                object_to_host(args.u32()),
                args.i32() as isize,
                args.i32() as isize,
                args.u32(),
            );
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, CFRange, usize) -> isize) else {
                return super::no_host_function(uc, $name);
            };
            let range = CFRange { location, length };
            Ret::U32(unsafe { target(array, range, guest_item_to_host(item, $is_raw(array))) } as u32)
        };
        handler
    }};
}

macro_rules! dictionary_pair_handler {
    ($name:literal) => {{
        let handler: Handler = |uc, args| {
            let (dictionary, key, value) = (object_to_host(args.u32()), args.u32(), args.u32());
            let Some(target) = host_fn!($name: unsafe extern "C" fn(usize, usize, usize)) else {
                return super::no_host_function(uc, $name);
            };
            let host_key = guest_item_to_host(key, is_raw_dictionary_keys(dictionary));
            let host_value = guest_item_to_host(value, is_raw_dictionary_values(dictionary));
            unsafe { target(dictionary, host_key, host_value) };
            Ret::Void
        };
        handler
    }};
}

/// Registers raw-vs-object aware single-item wrappers overriding `generated.rs`.
pub fn register() {
    super::super::function(
        "CFArrayAppendValue",
        void_item_handler!("CFArrayAppendValue", collections::is_raw_array),
    );
    super::super::function(
        "CFArrayInsertValueAtIndex",
        index_item_handler!("CFArrayInsertValueAtIndex", collections::is_raw_array),
    );
    super::super::function(
        "CFArraySetValueAtIndex",
        index_item_handler!("CFArraySetValueAtIndex", collections::is_raw_array),
    );
    super::super::function(
        "CFArrayContainsValue",
        range_bool_handler!("CFArrayContainsValue", collections::is_raw_array),
    );
    super::super::function(
        "CFArrayGetCountOfValue",
        range_index_handler!("CFArrayGetCountOfValue", collections::is_raw_array),
    );
    super::super::function(
        "CFArrayGetFirstIndexOfValue",
        range_index_handler!("CFArrayGetFirstIndexOfValue", collections::is_raw_array),
    );
    super::super::function(
        "CFArrayGetLastIndexOfValue",
        range_index_handler!("CFArrayGetLastIndexOfValue", collections::is_raw_array),
    );

    super::super::function("CFDictionarySetValue", dictionary_pair_handler!("CFDictionarySetValue"));
    super::super::function("CFDictionaryAddValue", dictionary_pair_handler!("CFDictionaryAddValue"));
    super::super::function(
        "CFDictionaryReplaceValue",
        dictionary_pair_handler!("CFDictionaryReplaceValue"),
    );
    super::super::function(
        "CFDictionaryRemoveValue",
        void_item_handler!("CFDictionaryRemoveValue", is_raw_dictionary_keys),
    );
    super::super::function(
        "CFDictionaryContainsKey",
        bool_item_handler!("CFDictionaryContainsKey", is_raw_dictionary_keys),
    );
    super::super::function(
        "CFDictionaryContainsValue",
        bool_item_handler!("CFDictionaryContainsValue", is_raw_dictionary_values),
    );
    super::super::function(
        "CFDictionaryGetCountOfKey",
        count_item_handler!("CFDictionaryGetCountOfKey", is_raw_dictionary_keys),
    );
    super::super::function(
        "CFDictionaryGetCountOfValue",
        count_item_handler!("CFDictionaryGetCountOfValue", is_raw_dictionary_values),
    );

    super::super::function("CFBagAddValue", void_item_handler!("CFBagAddValue", is_raw_bag));
    super::super::function("CFBagRemoveValue", void_item_handler!("CFBagRemoveValue", is_raw_bag));
    super::super::function("CFBagReplaceValue", void_item_handler!("CFBagReplaceValue", is_raw_bag));
    super::super::function("CFBagSetValue", void_item_handler!("CFBagSetValue", is_raw_bag));
    super::super::function(
        "CFBagContainsValue",
        bool_item_handler!("CFBagContainsValue", is_raw_bag),
    );
    super::super::function(
        "CFBagGetCountOfValue",
        count_item_handler!("CFBagGetCountOfValue", is_raw_bag),
    );
    super::super::function("CFBagGetValue", lookup_item_handler!("CFBagGetValue", is_raw_bag));

    super::super::function("CFSetAddValue", void_item_handler!("CFSetAddValue", is_raw_set));
    super::super::function("CFSetRemoveValue", void_item_handler!("CFSetRemoveValue", is_raw_set));
    super::super::function("CFSetReplaceValue", void_item_handler!("CFSetReplaceValue", is_raw_set));
    super::super::function("CFSetSetValue", void_item_handler!("CFSetSetValue", is_raw_set));
    super::super::function(
        "CFSetContainsValue",
        bool_item_handler!("CFSetContainsValue", is_raw_set),
    );
    super::super::function(
        "CFSetGetCountOfValue",
        count_item_handler!("CFSetGetCountOfValue", is_raw_set),
    );
    super::super::function("CFSetGetValue", lookup_item_handler!("CFSetGetValue", is_raw_set));

    super::super::function(
        "CFBinaryHeapAddValue",
        void_item_handler!("CFBinaryHeapAddValue", is_raw_binary_heap),
    );
    super::super::function(
        "CFBinaryHeapContainsValue",
        bool_item_handler!("CFBinaryHeapContainsValue", is_raw_binary_heap),
    );
    super::super::function(
        "CFBinaryHeapGetCountOfValue",
        count_item_handler!("CFBinaryHeapGetCountOfValue", is_raw_binary_heap),
    );
    super::super::function("CFBinaryHeapGetMinimum", binary_heap_get_minimum);
}

fn binary_heap_get_minimum(uc: &mut Uc, args: &mut Args) -> Ret {
    let heap = object_to_host(args.u32());
    let Some(get) = host_fn!("CFBinaryHeapGetMinimum": unsafe extern "C" fn(usize) -> usize) else {
        return super::no_host_function(uc, "CFBinaryHeapGetMinimum");
    };
    Ret::U32(host_item_to_guest(unsafe { get(heap) }, is_raw_binary_heap(heap)))
}
