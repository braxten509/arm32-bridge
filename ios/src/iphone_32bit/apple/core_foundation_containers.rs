//! 32-bit CoreFoundation bridges for `CFBag`, `CFSet`, `CFBinaryHeap`, and `CFTree`.
//!
//! Used by `super::register` to translate creation callbacks, apply/sort callbacks, value
//! extraction, and `CFTreeContext` structs for 32-bit iPhone games while keeping raw-value
//! collections distinct from Objective-C object collections.
//!
//! Uses `super::core_foundation_collections`, `crate::apple::core_data::core_foundation`,
//! `arm32_bridge::engine::runtime`, and `super::{host_fn, object_to_guest, object_to_host}`.
//!
//! Main parts, in order: callback-name constants, `GuestTreeContext` table, non-capturing handler
//! macros for `CFBag`/`CFSet`, `register`, `CFBinaryHeap` handlers, and `CFTree` handlers plus
//! release trampoline.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Handler, Ret, Uc};

use crate::apple::core_data::core_foundation::{
    is_raw_bag, is_raw_binary_heap, is_raw_set, CFBinaryHeapCompareContext, CFTreeContext,
};

use super::core_foundation_callbacks::{resolve_heap_callbacks, resolve_six_callbacks};
use super::core_foundation_collections::{
    compare_trampoline, guest_item_to_host, host_item_to_guest, insert_apply, insert_compare, next_context_key,
    one_argument_apply_trampoline, read_guest_words, remove_apply, remove_compare, write_guest_words,
    GuestApplyContext, GuestCompareContext, WORD_SIZE,
};
use super::{host_fn, object_to_guest, object_to_host};

const BAG_CALLBACKS: &[&str] = &["kCFTypeBagCallBacks", "kCFCopyStringBagCallBacks"];
const SET_CALLBACKS: &[&str] = &["kCFTypeSetCallBacks", "kCFCopyStringSetCallBacks"];

#[derive(Clone, Copy, Default)]
struct GuestTreeContext {
    version: u32,
    info: u32,
    retain: u32,
    release: u32,
    copy_description: u32,
}

macro_rules! container_create_handler {
    ($name:literal, $callbacks:expr) => {{
        let handler: Handler = |uc, args| {
            let (_allocator, values_address, count, callbacks) = (args.u32(), args.u32(), args.i32(), args.u32());
            type Create = unsafe extern "C" fn(usize, *const usize, isize, usize) -> usize;
            let Some(create) = host_fn!($name: Create) else {
                return super::no_host_function(uc, $name);
            };
            let resolved = resolve_six_callbacks(callbacks, $callbacks);
            let values = read_guest_words(values_address, count.max(0) as usize, resolved.raw_items);
            let pointer = if values.is_empty() {
                std::ptr::null()
            } else {
                values.as_ptr()
            };
            Ret::U32(object_to_guest(unsafe {
                create(0, pointer, values.len() as isize, resolved.host_pointer)
            }))
        };
        handler
    }};
}

macro_rules! container_create_mutable_handler {
    ($name:literal, $callbacks:expr) => {{
        let handler: Handler = |uc, args| {
            let (_allocator, capacity, callbacks) = (args.u32(), args.i32(), args.u32());
            type CreateMutable = unsafe extern "C" fn(usize, isize, usize) -> usize;
            let Some(create) = host_fn!($name: CreateMutable) else {
                return super::no_host_function(uc, $name);
            };
            let resolved = resolve_six_callbacks(callbacks, $callbacks);
            Ret::U32(object_to_guest(unsafe {
                create(0, capacity as isize, resolved.host_pointer)
            }))
        };
        handler
    }};
}

macro_rules! container_apply_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, applier, context) = (object_to_host(args.u32()), args.u32(), args.u32());
            if applier == 0 {
                return Ret::Void;
            }
            type Apply = unsafe extern "C" fn(usize, extern "C" fn(usize, usize), usize);
            let Some(apply) = host_fn!($name: Apply) else {
                return super::no_host_function(uc, $name);
            };
            let key = insert_apply(GuestApplyContext {
                callback: applier,
                guest_context: context,
                raw_first: $is_raw(container),
                raw_second: false,
            });
            unsafe { apply(container, one_argument_apply_trampoline, key) };
            remove_apply(key);
            Ret::Void
        };
        handler
    }};
}

macro_rules! container_get_if_present_handler {
    ($name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, candidate, out_address) = (object_to_host(args.u32()), args.u32(), args.u32());
            type GetIfPresent = unsafe extern "C" fn(usize, usize, *mut usize) -> bool;
            let Some(get) = host_fn!($name: GetIfPresent) else {
                return super::no_host_function(uc, $name);
            };
            let raw = $is_raw(container);
            let mut found = 0usize;
            let present = unsafe { get(container, guest_item_to_host(candidate, raw), &mut found) };
            if present && out_address != 0 {
                mem().write_u32(out_address, host_item_to_guest(found, raw));
            }
            Ret::U32(u32::from(present))
        };
        handler
    }};
}

macro_rules! container_get_values_handler {
    ($count_name:literal, $values_name:literal, $is_raw:path) => {{
        let handler: Handler = |uc, args| {
            let (container, out_address) = (object_to_host(args.u32()), args.u32());
            let (Some(get_count), Some(get_values)) = (
                host_fn!($count_name: unsafe extern "C" fn(usize) -> isize),
                host_fn!($values_name: unsafe extern "C" fn(usize, *mut usize)),
            ) else {
                return super::no_host_function(uc, $values_name);
            };
            let count = unsafe { get_count(container) }.max(0) as usize;
            let mut buffer = vec![0usize; count];
            unsafe { get_values(container, buffer.as_mut_ptr()) };
            write_guest_words(out_address, &buffer, $is_raw(container));
            Ret::Void
        };
        handler
    }};
}

/// Registers 32-bit `CFBag`, `CFSet`, `CFBinaryHeap`, and `CFTree` callback and buffer bridges.
pub fn register() {
    super::super::function("CFBagCreate", container_create_handler!("CFBagCreate", BAG_CALLBACKS));
    super::super::function(
        "CFBagCreateMutable",
        container_create_mutable_handler!("CFBagCreateMutable", BAG_CALLBACKS),
    );
    super::super::function(
        "CFBagApplyFunction",
        container_apply_handler!("CFBagApplyFunction", is_raw_bag),
    );
    super::super::function(
        "CFBagGetValueIfPresent",
        container_get_if_present_handler!("CFBagGetValueIfPresent", is_raw_bag),
    );
    super::super::function(
        "CFBagGetValues",
        container_get_values_handler!("CFBagGetCount", "CFBagGetValues", is_raw_bag),
    );

    super::super::function("CFSetCreate", container_create_handler!("CFSetCreate", SET_CALLBACKS));
    super::super::function(
        "CFSetCreateMutable",
        container_create_mutable_handler!("CFSetCreateMutable", SET_CALLBACKS),
    );
    super::super::function(
        "CFSetApplyFunction",
        container_apply_handler!("CFSetApplyFunction", is_raw_set),
    );
    super::super::function(
        "CFSetGetValueIfPresent",
        container_get_if_present_handler!("CFSetGetValueIfPresent", is_raw_set),
    );
    super::super::function(
        "CFSetGetValues",
        container_get_values_handler!("CFSetGetCount", "CFSetGetValues", is_raw_set),
    );

    super::super::function("CFBinaryHeapCreate", binary_heap_create);
    super::super::function(
        "CFBinaryHeapApplyFunction",
        container_apply_handler!("CFBinaryHeapApplyFunction", is_raw_binary_heap),
    );
    super::super::function("CFBinaryHeapGetMinimumIfPresent", binary_heap_get_minimum_if_present);
    super::super::function(
        "CFBinaryHeapGetValues",
        container_get_values_handler!("CFBinaryHeapGetCount", "CFBinaryHeapGetValues", is_raw_binary_heap),
    );

    super::super::function("CFTreeCreate", tree_create);
    super::super::function("CFTreeGetContext", tree_get_context);
    super::super::function("CFTreeSetContext", tree_set_context);
    super::super::function("CFTreeApplyFunctionToChildren", tree_apply_function_to_children);
    super::super::function("CFTreeSortChildren", tree_sort_children);
}

fn tree_contexts() -> &'static Mutex<HashMap<usize, GuestTreeContext>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, GuestTreeContext>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn binary_heap_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, capacity, callbacks, _compare_context) = (args.u32(), args.i32(), args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, isize, usize, *const CFBinaryHeapCompareContext) -> usize;
    let Some(create) = host_fn!("CFBinaryHeapCreate": Create) else {
        return super::no_host_function(uc, "CFBinaryHeapCreate");
    };
    let host_callbacks = resolve_heap_callbacks(callbacks);
    Ret::U32(object_to_guest(unsafe {
        create(0, capacity as isize, host_callbacks, std::ptr::null())
    }))
}

fn binary_heap_get_minimum_if_present(uc: &mut Uc, args: &mut Args) -> Ret {
    let (heap, out_address) = (object_to_host(args.u32()), args.u32());
    type GetMinimum = unsafe extern "C" fn(usize, *mut usize) -> bool;
    let Some(get) = host_fn!("CFBinaryHeapGetMinimumIfPresent": GetMinimum) else {
        return super::no_host_function(uc, "CFBinaryHeapGetMinimumIfPresent");
    };
    let mut found = 0usize;
    let present = unsafe { get(heap, &mut found) };
    if present && out_address != 0 {
        mem().write_u32(out_address, host_item_to_guest(found, is_raw_binary_heap(heap)));
    }
    Ret::U32(u32::from(present))
}

fn tree_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (_allocator, context_address) = (args.u32(), args.u32());
    type Create = unsafe extern "C" fn(usize, *const CFTreeContext) -> usize;
    let Some(create) = host_fn!("CFTreeCreate": Create) else {
        return super::no_host_function(uc, "CFTreeCreate");
    };
    let host_context = build_tree_context(context_address);
    Ret::U32(object_to_guest(unsafe { create(0, &host_context) }))
}

fn tree_get_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (tree, out_address) = (object_to_host(args.u32()), args.u32());
    if out_address == 0 {
        return Ret::Void;
    }
    type GetContext = unsafe extern "C" fn(usize, *mut CFTreeContext);
    let Some(get) = host_fn!("CFTreeGetContext": GetContext) else {
        return super::no_host_function(uc, "CFTreeGetContext");
    };
    let mut host_context = CFTreeContext::default();
    unsafe { get(tree, &mut host_context) };
    let guest_context = tree_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&host_context.info)
        .copied()
        .unwrap_or_default();
    mem().write_u32(out_address, guest_context.version);
    mem().write_u32(out_address + WORD_SIZE, guest_context.info);
    mem().write_u32(out_address + WORD_SIZE * 2, guest_context.retain);
    mem().write_u32(out_address + WORD_SIZE * 3, guest_context.release);
    mem().write_u32(out_address + WORD_SIZE * 4, guest_context.copy_description);
    Ret::Void
}

fn tree_set_context(uc: &mut Uc, args: &mut Args) -> Ret {
    let (tree, context_address) = (object_to_host(args.u32()), args.u32());
    type SetContext = unsafe extern "C" fn(usize, *const CFTreeContext);
    let Some(set) = host_fn!("CFTreeSetContext": SetContext) else {
        return super::no_host_function(uc, "CFTreeSetContext");
    };
    let host_context = build_tree_context(context_address);
    unsafe { set(tree, &host_context) };
    Ret::Void
}

fn tree_apply_function_to_children(uc: &mut Uc, args: &mut Args) -> Ret {
    let (tree, applier, context) = (object_to_host(args.u32()), args.u32(), args.u32());
    if applier == 0 {
        return Ret::Void;
    }
    type Apply = unsafe extern "C" fn(usize, extern "C" fn(usize, usize), usize);
    let Some(apply) = host_fn!("CFTreeApplyFunctionToChildren": Apply) else {
        return super::no_host_function(uc, "CFTreeApplyFunctionToChildren");
    };
    let key = insert_apply(GuestApplyContext {
        callback: applier,
        guest_context: context,
        raw_first: false,
        raw_second: false,
    });
    unsafe { apply(tree, one_argument_apply_trampoline, key) };
    remove_apply(key);
    Ret::Void
}

fn tree_sort_children(uc: &mut Uc, args: &mut Args) -> Ret {
    let (tree, comparator, context) = (object_to_host(args.u32()), args.u32(), args.u32());
    if comparator == 0 {
        return Ret::Void;
    }
    type Sort = unsafe extern "C" fn(usize, extern "C" fn(usize, usize, usize) -> isize, usize);
    let Some(sort) = host_fn!("CFTreeSortChildren": Sort) else {
        return super::no_host_function(uc, "CFTreeSortChildren");
    };
    let key = insert_compare(GuestCompareContext {
        callback: comparator,
        guest_context: context,
        raw_items: false,
    });
    unsafe { sort(tree, compare_trampoline, key) };
    remove_compare(key);
    Ret::Void
}

fn build_tree_context(guest_address: u32) -> CFTreeContext {
    let mut stored = if guest_address != 0 {
        GuestTreeContext {
            version: mem().read_u32(guest_address),
            info: mem().read_u32(guest_address + WORD_SIZE),
            retain: mem().read_u32(guest_address + WORD_SIZE * 2),
            release: mem().read_u32(guest_address + WORD_SIZE * 3),
            copy_description: mem().read_u32(guest_address + WORD_SIZE * 4),
        }
    } else {
        GuestTreeContext::default()
    };
    if stored.retain != 0 {
        let _guard = runtime::hold_gil();
        let engine = runtime::engine();
        if let Ok(retained) = super::super::call(engine, stored.retain, &[stored.info]) {
            stored.info = retained as u32;
        }
    }
    let key = next_context_key();
    tree_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, stored);
    CFTreeContext {
        version: stored.version as isize,
        info: key,
        retain: None,
        release: Some(tree_release_trampoline),
        copy_description: None,
    }
}

extern "C" fn tree_release_trampoline(key: usize) {
    let removed = tree_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
    if let Some(entry) = removed {
        if entry.release != 0 {
            let _guard = runtime::hold_gil();
            let engine = runtime::engine();
            let _ = super::super::call(engine, entry.release, &[entry.info]);
        }
    }
}
