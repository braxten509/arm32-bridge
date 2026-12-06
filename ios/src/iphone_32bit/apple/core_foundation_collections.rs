//! 32-bit CoreFoundation callback constants plus `CFArray` and `CFDictionary` callback bridges.
//!
//! Used by `super::register`, `super::core_foundation_containers`, and
//! `super::core_foundation_collection_items`. Lazily allocates Apple's 9 standard callback-table
//! globals plus allocator and epoch constants in permanent guest memory so 32-bit callers passing
//! `&kCFType*CallBacks` are distinguished from NULL/custom-callback raw collections.
//!
//! Uses `crate::apple::core_data::{collections, core_foundation}`, `arm32_bridge::engine::runtime`,
//! and `super::{host_data, host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: layout constants, shared callback context records and tables, `register`,
//! shared `pub(super)` helpers, constant registration, `CFArray` and `CFDictionary` handlers, and
//! host-to-guest apply/compare trampolines.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::collections;
use crate::apple::core_data::core_foundation::{is_raw_dictionary_keys, is_raw_dictionary_values, CFRange};

use super::core_foundation_callbacks::{register_callback_constants, resolve_five_callbacks, resolve_six_callbacks};
use super::{host_data, host_fn, object_to_guest, object_to_host};

pub(super) const WORD_SIZE: u32 = 4;
const DOUBLE_BYTES: u32 = 8;
const EPOCH_SINCE_1970: f64 = 978_307_200.0;
const EPOCH_SINCE_1904: f64 = 3_061_152_000.0;

const DICTIONARY_KEY_CALLBACKS: &[&str] = &["kCFTypeDictionaryKeyCallBacks", "kCFCopyStringDictionaryKeyCallBacks"];
const DICTIONARY_VALUE_CALLBACKS: &[&str] = &["kCFTypeDictionaryValueCallBacks"];

#[derive(Clone, Copy)]
pub(super) struct GuestApplyContext {
    pub callback: u32,
    pub guest_context: u32,
    pub raw_first: bool,
    pub raw_second: bool,
}

#[derive(Clone, Copy)]
pub(super) struct GuestCompareContext {
    pub callback: u32,
    pub guest_context: u32,
    pub raw_items: bool,
}

static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

/// Registers standard CoreFoundation callback/allocator/epoch constants plus `CFArray` and
/// `CFDictionary` callback bridges.
pub fn register() {
    register_constants();
    super::super::function("CFArrayCreate", array_create);
    super::super::function("CFArrayCreateMutable", array_create_mutable);
    super::super::function("CFArrayReplaceValues", array_replace_values);
    super::super::function("CFArrayApplyFunction", array_apply_function);
    super::super::function("CFArrayBSearchValues", array_binary_search_values);
    super::super::function("CFArraySortValues", array_sort_values);
    super::super::function("CFDictionaryCreate", dictionary_create);
    super::super::function("CFDictionaryCreateMutable", dictionary_create_mutable);
    super::super::function("CFDictionaryApplyFunction", dictionary_apply_function);
    super::super::function("CFDictionaryGetValueIfPresent", dictionary_get_value_if_present);
}

/// Converts a guest word to a host value, skipping object bridging when `raw` is true.
pub(super) fn guest_item_to_host(word: u32, raw: bool) -> usize {
    if raw {
        word as usize
    } else {
        object_to_host(word)
    }
}

/// Converts a host value to a guest word, skipping object bridging when `raw` is true.
pub(super) fn host_item_to_guest(value: usize, raw: bool) -> u32 {
    if raw {
        value as u32
    } else {
        object_to_guest(value)
    }
}

/// Reads `count` 32-bit guest words from `address`, bridging objects unless `raw` is true.
pub(super) fn read_guest_words(address: u32, count: usize, raw: bool) -> Vec<usize> {
    if address == 0 || count == 0 {
        return Vec::new();
    }
    (0..count)
        .map(|index| guest_item_to_host(mem().read_u32(address + index as u32 * WORD_SIZE), raw))
        .collect()
}

/// Writes host `items` as 32-bit guest words into `address` (no-op when `address` is 0).
pub(super) fn write_guest_words(address: u32, items: &[usize], raw: bool) {
    if address == 0 {
        return;
    }
    for (index, &item) in items.iter().enumerate() {
        mem().write_u32(address + index as u32 * WORD_SIZE, host_item_to_guest(item, raw));
    }
}

/// Generates a unique non-zero key for host context maps.
pub(super) fn next_context_key() -> usize {
    NEXT_KEY.fetch_add(1, Ordering::Relaxed)
}

/// Inserts an active guest apply callback context and returns its key.
pub(super) fn insert_apply(entry: GuestApplyContext) -> usize {
    let key = next_context_key();
    apply_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, entry);
    key
}

/// Removes an apply callback context previously created with `insert_apply`.
pub(super) fn remove_apply(key: usize) {
    apply_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
}

/// Inserts an active guest comparator callback context and returns its key.
pub(super) fn insert_compare(entry: GuestCompareContext) -> usize {
    let key = next_context_key();
    compare_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, entry);
    key
}

/// Removes a comparator callback context previously created with `insert_compare`.
pub(super) fn remove_compare(key: usize) {
    compare_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
}

/// Host-to-guest trampoline for single-value CoreFoundation applier callbacks.
pub(super) extern "C" fn one_argument_apply_trampoline(value: usize, key: usize) {
    let entry = apply_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(entry) = entry else {
        return;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let guest_value = host_item_to_guest(value, entry.raw_first);
    let _ = super::super::call(engine, entry.callback, &[guest_value, entry.guest_context]);
}

/// Host-to-guest trampoline for three-argument CoreFoundation comparator callbacks.
pub(super) extern "C" fn compare_trampoline(first: usize, second: usize, key: usize) -> isize {
    let entry = compare_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(entry) = entry else {
        return 0;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let guest_first = host_item_to_guest(first, entry.raw_items);
    let guest_second = host_item_to_guest(second, entry.raw_items);
    super::super::call(
        engine,
        entry.callback,
        &[guest_first, guest_second, entry.guest_context],
    )
    .map_or(0, |value| value as u32 as i32 as isize)
}

fn apply_contexts() -> &'static Mutex<HashMap<usize, GuestApplyContext>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestApplyContext>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compare_contexts() -> &'static Mutex<HashMap<usize, GuestCompareContext>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestCompareContext>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_constants() {
    register_callback_constants();

    for name in ["kCFAllocatorMallocZone", "kCFAllocatorUseContext"] {
        if host_data(name).is_some() {
            super::object_constant(name);
        }
    }
    super::super::data("kCFAbsoluteTimeIntervalSince1970", || {
        let cell = super::super::alloc_permanent(DOUBLE_BYTES, WORD_SIZE);
        mem().write_u64(cell, EPOCH_SINCE_1970.to_bits());
        cell
    });
    super::super::data("kCFAbsoluteTimeIntervalSince1904", || {
        let cell = super::super::alloc_permanent(DOUBLE_BYTES, WORD_SIZE);
        mem().write_u64(cell, EPOCH_SINCE_1904.to_bits());
        cell
    });
}

fn array_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, values_address, count, callbacks) = (args.u32(), args.u32(), args.i32(), args.u32());
    type Create = unsafe extern "C" fn(usize, *const usize, isize, usize) -> usize;
    let Some(create) = host_fn!("CFArrayCreate": Create) else {
        return super::no_host_function(uc, "CFArrayCreate");
    };
    let resolved = resolve_five_callbacks(callbacks, &["kCFTypeArrayCallBacks"]);
    let values = read_guest_words(values_address, count.max(0) as usize, resolved.raw_items);
    let pointer = if values.is_empty() {
        std::ptr::null()
    } else {
        values.as_ptr()
    };
    let created = unsafe { create(0, pointer, values.len() as isize, resolved.host_pointer) };
    Ret::U32(object_to_guest(created))
}

fn array_create_mutable(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, capacity, callbacks) = (args.u32(), args.i32(), args.u32());
    type CreateMutable = unsafe extern "C" fn(usize, isize, usize) -> usize;
    let Some(create) = host_fn!("CFArrayCreateMutable": CreateMutable) else {
        return super::no_host_function(uc, "CFArrayCreateMutable");
    };
    let resolved = resolve_five_callbacks(callbacks, &["kCFTypeArrayCallBacks"]);
    Ret::U32(object_to_guest(unsafe {
        create(0, capacity as isize, resolved.host_pointer)
    }))
}

fn array_replace_values(uc: &mut Uc, args: &mut Args) -> Ret {
    let (array, location, length, new_values, new_count) = (
        object_to_host(args.u32()),
        args.i32() as isize,
        args.i32() as isize,
        args.u32(),
        args.i32(),
    );
    type Replace = unsafe extern "C" fn(usize, CFRange, *const usize, isize);
    let Some(replace) = host_fn!("CFArrayReplaceValues": Replace) else {
        return super::no_host_function(uc, "CFArrayReplaceValues");
    };
    let raw = collections::is_raw_array(array);
    let values = read_guest_words(new_values, new_count.max(0) as usize, raw);
    let pointer = if values.is_empty() {
        std::ptr::null()
    } else {
        values.as_ptr()
    };
    unsafe { replace(array, CFRange { location, length }, pointer, values.len() as isize) };
    Ret::Void
}

fn array_apply_function(uc: &mut Uc, args: &mut Args) -> Ret {
    let (array, location, length, applier, context) = (
        object_to_host(args.u32()),
        args.i32() as isize,
        args.i32() as isize,
        args.u32(),
        args.u32(),
    );
    if applier == 0 {
        return Ret::Void;
    }
    type Apply = unsafe extern "C" fn(usize, CFRange, extern "C" fn(usize, usize), usize);
    let Some(apply) = host_fn!("CFArrayApplyFunction": Apply) else {
        return super::no_host_function(uc, "CFArrayApplyFunction");
    };
    let key = insert_apply(GuestApplyContext {
        callback: applier,
        guest_context: context,
        raw_first: collections::is_raw_array(array),
        raw_second: false,
    });
    unsafe { apply(array, CFRange { location, length }, one_argument_apply_trampoline, key) };
    remove_apply(key);
    Ret::Void
}

fn array_binary_search_values(uc: &mut Uc, args: &mut Args) -> Ret {
    let (array, location, length, value, comparator, context) = (
        object_to_host(args.u32()),
        args.i32() as isize,
        args.i32() as isize,
        args.u32(),
        args.u32(),
        args.u32(),
    );
    if comparator == 0 {
        return Ret::U32(location.max(0) as u32);
    }
    type BinarySearch =
        unsafe extern "C" fn(usize, CFRange, usize, extern "C" fn(usize, usize, usize) -> isize, usize) -> isize;
    let Some(search) = host_fn!("CFArrayBSearchValues": BinarySearch) else {
        return super::no_host_function(uc, "CFArrayBSearchValues");
    };
    let raw = collections::is_raw_array(array);
    let key = insert_compare(GuestCompareContext {
        callback: comparator,
        guest_context: context,
        raw_items: raw,
    });
    let result = unsafe {
        search(
            array,
            CFRange { location, length },
            guest_item_to_host(value, raw),
            compare_trampoline,
            key,
        )
    };
    remove_compare(key);
    Ret::U32(result as u32)
}

fn array_sort_values(uc: &mut Uc, args: &mut Args) -> Ret {
    let (array, location, length, comparator, context) = (
        object_to_host(args.u32()),
        args.i32() as isize,
        args.i32() as isize,
        args.u32(),
        args.u32(),
    );
    if comparator == 0 {
        return Ret::Void;
    }
    type Sort = unsafe extern "C" fn(usize, CFRange, extern "C" fn(usize, usize, usize) -> isize, usize);
    let Some(sort) = host_fn!("CFArraySortValues": Sort) else {
        return super::no_host_function(uc, "CFArraySortValues");
    };
    let key = insert_compare(GuestCompareContext {
        callback: comparator,
        guest_context: context,
        raw_items: collections::is_raw_array(array),
    });
    unsafe { sort(array, CFRange { location, length }, compare_trampoline, key) };
    remove_compare(key);
    Ret::Void
}

fn dictionary_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, keys_address, values_address, count, key_callbacks, value_callbacks) =
        (args.u32(), args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, *const usize, *const usize, isize, usize, usize) -> usize;
    let Some(create) = host_fn!("CFDictionaryCreate": Create) else {
        return super::no_host_function(uc, "CFDictionaryCreate");
    };
    let resolved_keys = resolve_six_callbacks(key_callbacks, DICTIONARY_KEY_CALLBACKS);
    let resolved_values = resolve_five_callbacks(value_callbacks, DICTIONARY_VALUE_CALLBACKS);
    let count = count.max(0) as usize;
    let keys = read_guest_words(keys_address, count, resolved_keys.raw_items);
    let values = read_guest_words(values_address, count, resolved_values.raw_items);
    let keys_pointer = if keys.is_empty() {
        std::ptr::null()
    } else {
        keys.as_ptr()
    };
    let values_pointer = if values.is_empty() {
        std::ptr::null()
    } else {
        values.as_ptr()
    };
    let dictionary = unsafe {
        create(
            0,
            keys_pointer,
            values_pointer,
            count as isize,
            resolved_keys.host_pointer,
            resolved_values.host_pointer,
        )
    };
    Ret::U32(object_to_guest(dictionary))
}

fn dictionary_create_mutable(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, capacity, key_callbacks, value_callbacks) = (args.u32(), args.i32(), args.u32(), args.u32());
    type CreateMutable = unsafe extern "C" fn(usize, isize, usize, usize) -> usize;
    let Some(create) = host_fn!("CFDictionaryCreateMutable": CreateMutable) else {
        return super::no_host_function(uc, "CFDictionaryCreateMutable");
    };
    let resolved_keys = resolve_six_callbacks(key_callbacks, DICTIONARY_KEY_CALLBACKS);
    let resolved_values = resolve_five_callbacks(value_callbacks, DICTIONARY_VALUE_CALLBACKS);
    let dictionary = unsafe {
        create(
            0,
            capacity as isize,
            resolved_keys.host_pointer,
            resolved_values.host_pointer,
        )
    };
    Ret::U32(object_to_guest(dictionary))
}

fn dictionary_apply_function(uc: &mut Uc, args: &mut Args) -> Ret {
    let (dictionary, applier, context) = (object_to_host(args.u32()), args.u32(), args.u32());
    if applier == 0 {
        return Ret::Void;
    }
    type Apply = unsafe extern "C" fn(usize, extern "C" fn(usize, usize, usize), usize);
    let Some(apply) = host_fn!("CFDictionaryApplyFunction": Apply) else {
        return super::no_host_function(uc, "CFDictionaryApplyFunction");
    };
    let key = insert_apply(GuestApplyContext {
        callback: applier,
        guest_context: context,
        raw_first: is_raw_dictionary_keys(dictionary),
        raw_second: is_raw_dictionary_values(dictionary),
    });
    unsafe { apply(dictionary, two_argument_apply_trampoline, key) };
    remove_apply(key);
    Ret::Void
}

fn dictionary_get_value_if_present(uc: &mut Uc, args: &mut Args) -> Ret {
    let (dictionary, key_word, out_address) = (object_to_host(args.u32()), args.u32(), args.u32());
    type GetIfPresent = unsafe extern "C" fn(usize, usize, *mut usize) -> bool;
    let Some(get) = host_fn!("CFDictionaryGetValueIfPresent": GetIfPresent) else {
        return super::no_host_function(uc, "CFDictionaryGetValueIfPresent");
    };
    let raw_keys = is_raw_dictionary_keys(dictionary);
    let raw_values = is_raw_dictionary_values(dictionary);
    let mut found = 0usize;
    let present = unsafe { get(dictionary, guest_item_to_host(key_word, raw_keys), &mut found) };
    if present && out_address != 0 {
        mem().write_u32(out_address, host_item_to_guest(found, raw_values));
    }
    Ret::U32(u32::from(present))
}

extern "C" fn two_argument_apply_trampoline(first: usize, second: usize, key: usize) {
    let entry = apply_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let Some(entry) = entry else {
        return;
    };
    let _guard = runtime::hold_gil();
    let engine = runtime::engine();
    let guest_first = host_item_to_guest(first, entry.raw_first);
    let guest_second = host_item_to_guest(second, entry.raw_second);
    let _ = super::super::call(
        engine,
        entry.callback,
        &[guest_first, guest_second, entry.guest_context],
    );
}
