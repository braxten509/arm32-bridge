//! QuickJS `JSValue` handle tables, GC protection counters, and exception capture helpers.
//!
//! Used by `super::runtime` and sibling C API modules to map QuickJS values onto pointer-sized
//! `JSValueRef` / `JSObjectRef` handles with bounded temporary lifetimes and explicit protect/unprotect
//! reference counts.
//!
//! Apple keeps any value a C caller still has on its stack. Here each new handle is temporary:
//! it stays until many newer ones push it out or a collection drops the older ones, and never
//! while a guest callback is running. A protected value stays until it is unprotected.
//!
//! Uses `rquickjs_sys`.
//!
//! Main parts, in order: primitive handle constants, `GroupTables` storage, value exposure and
//! resolution helpers, protection helpers, and cleanup/flushing helpers.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;

use rquickjs_sys as quickjs;

pub type ContextGroupHandle = usize;
pub type ContextHandle = usize;
pub type ValueHandle = usize;
pub type ObjectHandle = usize;

pub(super) const HANDLE_UNDEFINED: ValueHandle = 0x1;
pub(super) const HANDLE_NULL: ValueHandle = 0x3;
pub(super) const HANDLE_FALSE: ValueHandle = 0x5;
pub(super) const HANDLE_TRUE: ValueHandle = 0x7;

const FIRST_DYNAMIC_NON_OBJECT_SLOT: usize = 4;
const TEMPORARY_OBJECT_HIGH_WATER: usize = 16_384;
const TEMPORARY_NON_OBJECT_HIGH_WATER: usize = 32_768;
/// Newest handles a collection keeps, standing in for those on a caller's C stack.
const KEPT_BY_COLLECTION: usize = 64;

struct NonObjectSlot {
    value: quickjs::JSValue,
    protect_count: usize,
    /// How often the handle is in `temporary_non_objects`.
    queued: usize,
}

/// Per-`JSContextGroupRef` tables storing temporary values, protected roots, and QuickJS class IDs.
pub(super) struct GroupTables {
    next_slot_id: usize,
    non_object_slots: HashMap<ValueHandle, NonObjectSlot>,
    temporary_non_objects: VecDeque<ValueHandle>,
    temporary_objects: VecDeque<quickjs::JSValue>,
    protected_objects: HashMap<ObjectHandle, (quickjs::JSValue, usize)>,
    /// QuickJS class ids by class serial number.
    pub(super) registered_classes: HashMap<usize, quickjs::JSClassID>,
    /// Guest callbacks now running; while any is, no temporary handle is dropped.
    pub(super) suspended_calls: usize,
    pub(super) object_wrapper_class_id: quickjs::JSClassID,
    pub(super) function_wrapper_class_id: quickjs::JSClassID,
    pub(super) constructor_wrapper_class_id: quickjs::JSClassID,
    pub(super) block_wrapper_class_id: quickjs::JSClassID,
}

impl GroupTables {
    pub(super) fn new() -> Self {
        Self {
            next_slot_id: FIRST_DYNAMIC_NON_OBJECT_SLOT,
            non_object_slots: HashMap::new(),
            temporary_non_objects: VecDeque::new(),
            temporary_objects: VecDeque::new(),
            protected_objects: HashMap::new(),
            registered_classes: HashMap::new(),
            suspended_calls: 0,
            object_wrapper_class_id: 0,
            function_wrapper_class_id: 0,
            constructor_wrapper_class_id: 0,
            block_wrapper_class_id: 0,
        }
    }
}

/// Transfers ownership of a QuickJS `JSValue` (consuming 1 QuickJS reference) into a `JSValueRef`.
pub(super) unsafe fn expose_owned_value(
    raw_runtime: *mut quickjs::JSRuntime,
    tables_lock: &Mutex<GroupTables>,
    value: quickjs::JSValue,
) -> ValueHandle {
    let tag = quickjs::JS_VALUE_GET_TAG(value);
    if tag == quickjs::JS_TAG_UNDEFINED {
        return HANDLE_UNDEFINED;
    }
    if tag == quickjs::JS_TAG_NULL {
        return HANDLE_NULL;
    }
    if tag == quickjs::JS_TAG_BOOL {
        return if quickjs::JS_VALUE_GET_BOOL(value) {
            HANDLE_TRUE
        } else {
            HANDLE_FALSE
        };
    }
    if tag == quickjs::JS_TAG_OBJECT {
        let object_handle = quickjs::JS_VALUE_GET_PTR(value) as ObjectHandle;
        let evicted = {
            let mut tables = tables_lock.lock().unwrap();
            tables.temporary_objects.push_back(value);
            take_overflow_objects(&mut tables)
        };
        for old_value in evicted {
            quickjs::JS_FreeValueRT(raw_runtime, old_value);
        }
        return object_handle;
    }
    let (handle, evicted) = {
        let mut tables = tables_lock.lock().unwrap();
        let slot_id = tables.next_slot_id;
        tables.next_slot_id += 1;
        let handle = (slot_id << 1) | 1;
        tables.non_object_slots.insert(
            handle,
            NonObjectSlot {
                value,
                protect_count: 0,
                queued: 1,
            },
        );
        tables.temporary_non_objects.push_back(handle);
        let evicted = take_overflow_non_objects(&mut tables);
        (handle, evicted)
    };
    for old_value in evicted {
        quickjs::JS_FreeValueRT(raw_runtime, old_value);
    }
    handle
}

/// Converts a borrowed QuickJS `JSValue` into a temporary callback argument `JSValueRef`.
///
/// Object handles reuse their canonical QuickJS object pointer without adding a reference;
/// non-object values are recorded in `frame_handles` so they are released after the callback.
pub(super) unsafe fn expose_callback_argument(
    raw_context: *mut quickjs::JSContext,
    tables_lock: &Mutex<GroupTables>,
    value: quickjs::JSValue,
    frame_handles: &mut Vec<ValueHandle>,
) -> ValueHandle {
    let tag = quickjs::JS_VALUE_GET_TAG(value);
    if tag == quickjs::JS_TAG_UNDEFINED {
        return HANDLE_UNDEFINED;
    }
    if tag == quickjs::JS_TAG_NULL {
        return HANDLE_NULL;
    }
    if tag == quickjs::JS_TAG_BOOL {
        return if quickjs::JS_VALUE_GET_BOOL(value) {
            HANDLE_TRUE
        } else {
            HANDLE_FALSE
        };
    }
    if tag == quickjs::JS_TAG_OBJECT {
        return quickjs::JS_VALUE_GET_PTR(value) as ObjectHandle;
    }
    let duplicated = quickjs::JS_DupValue(raw_context, value);
    let mut tables = tables_lock.lock().unwrap();
    let slot_id = tables.next_slot_id;
    tables.next_slot_id += 1;
    let handle = (slot_id << 1) | 1;
    tables.non_object_slots.insert(
        handle,
        NonObjectSlot {
            value: duplicated,
            protect_count: 0,
            queued: 0,
        },
    );
    frame_handles.push(handle);
    handle
}

/// Releases unprotected callback argument handles created by `expose_callback_argument`.
pub(super) unsafe fn release_callback_arguments(
    raw_runtime: *mut quickjs::JSRuntime,
    tables_lock: &Mutex<GroupTables>,
    frame_handles: &[ValueHandle],
) {
    let mut to_free = Vec::new();
    {
        let mut tables = tables_lock.lock().unwrap();
        for &handle in frame_handles {
            let should_remove = tables
                .non_object_slots
                .get(&handle)
                .is_some_and(|slot| slot.protect_count == 0 && slot.queued == 0);
            if should_remove {
                if let Some(slot) = tables.non_object_slots.remove(&handle) {
                    to_free.push(slot.value);
                }
            }
        }
    }
    for value in to_free {
        quickjs::JS_FreeValueRT(raw_runtime, value);
    }
}

/// Reads a borrowed QuickJS `JSValue` for any `JSValueRef`.
///
/// A null `JSValueRef` is JavaScript `null`, as on Apple; an unknown handle is `undefined`.
pub(super) fn resolve_value(tables_lock: &Mutex<GroupTables>, handle: ValueHandle) -> quickjs::JSValue {
    match handle {
        HANDLE_UNDEFINED => quickjs::JS_UNDEFINED,
        0 | HANDLE_NULL => quickjs::JS_NULL,
        HANDLE_FALSE => quickjs::JS_FALSE,
        HANDLE_TRUE => quickjs::JS_TRUE,
        other if (other & 1) == 0 => quickjs::JS_MKPTR(quickjs::JS_TAG_OBJECT, other as *mut c_void),
        other => tables_lock
            .lock()
            .unwrap()
            .non_object_slots
            .get(&other)
            .map(|slot| slot.value)
            .unwrap_or(quickjs::JS_UNDEFINED),
    }
}

/// Duplicates the QuickJS `JSValue` behind `handle` so the caller owns one QuickJS reference.
pub(super) unsafe fn duplicate_value(
    raw_context: *mut quickjs::JSContext,
    tables_lock: &Mutex<GroupTables>,
    handle: ValueHandle,
) -> quickjs::JSValue {
    let value = resolve_value(tables_lock, handle);
    quickjs::JS_DupValue(raw_context, value)
}

/// Pins `handle` against garbage collection by incrementing its protect count.
pub(super) unsafe fn protect_value(
    raw_context: *mut quickjs::JSContext,
    tables_lock: &Mutex<GroupTables>,
    handle: ValueHandle,
) {
    if is_immediate_handle(handle) {
        return;
    }
    if (handle & 1) == 0 {
        let mut tables = tables_lock.lock().unwrap();
        if let Some((_, count)) = tables.protected_objects.get_mut(&handle) {
            *count += 1;
            return;
        }
        let object_value = quickjs::JS_MKPTR(quickjs::JS_TAG_OBJECT, handle as *mut c_void);
        let retained = quickjs::JS_DupValue(raw_context, object_value);
        tables.protected_objects.insert(handle, (retained, 1));
    } else {
        let mut tables = tables_lock.lock().unwrap();
        if let Some(slot) = tables.non_object_slots.get_mut(&handle) {
            slot.protect_count += 1;
        }
    }
}

/// Decrements the protect count of `handle`; at zero it becomes a temporary handle again.
///
/// Nothing is freed here: callers often unprotect a value just before returning it.
pub(super) fn unprotect_value(tables_lock: &Mutex<GroupTables>, handle: ValueHandle) {
    if is_immediate_handle(handle) {
        return;
    }
    let mut guard = tables_lock.lock().unwrap();
    let tables = &mut *guard;
    if (handle & 1) == 0 {
        match tables.protected_objects.get_mut(&handle) {
            Some((_, count)) if *count > 1 => *count -= 1,
            Some(_) => {
                if let Some((value, _)) = tables.protected_objects.remove(&handle) {
                    tables.temporary_objects.push_back(value);
                }
            }
            None => {}
        }
    } else if let Some(slot) = tables.non_object_slots.get_mut(&handle) {
        if slot.protect_count > 0 {
            slot.protect_count -= 1;
            if slot.protect_count == 0 {
                slot.queued += 1;
                tables.temporary_non_objects.push_back(handle);
            }
        }
    }
}

/// Captures a pending QuickJS exception into `*exception_out` (or discards it when null).
pub(super) unsafe fn record_exception(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    tables_lock: &Mutex<GroupTables>,
    exception_out: *mut ValueHandle,
) {
    if !quickjs::JS_HasException(raw_context) {
        return;
    }
    let thrown = quickjs::JS_GetException(raw_context);
    if !exception_out.is_null() {
        *exception_out = expose_owned_value(raw_runtime, tables_lock, thrown);
    } else {
        quickjs::JS_FreeValue(raw_context, thrown);
    }
}

/// Releases the older unprotected temporary handles before a garbage collection sweep.
pub(super) fn flush_temporary_handles(raw_runtime: *mut quickjs::JSRuntime, tables_lock: &Mutex<GroupTables>) {
    let values: Vec<quickjs::JSValue> = {
        let mut guard = tables_lock.lock().unwrap();
        let tables = &mut *guard;
        if tables.suspended_calls > 0 {
            return;
        }
        let objects = tables.temporary_objects.len().saturating_sub(KEPT_BY_COLLECTION);
        let mut values: Vec<quickjs::JSValue> = tables.temporary_objects.drain(..objects).collect();
        let non_objects = tables.temporary_non_objects.len().saturating_sub(KEPT_BY_COLLECTION);
        for _ in 0..non_objects {
            values.extend(drop_oldest_non_object(tables));
        }
        values
    };
    for value in values {
        unsafe { quickjs::JS_FreeValueRT(raw_runtime, value) };
    }
}

/// Drains every remaining QuickJS value held in `tables_lock` right before `JS_FreeRuntime`.
pub(super) fn drain_all_values(tables_lock: &Mutex<GroupTables>) -> Vec<quickjs::JSValue> {
    let mut tables = tables_lock.lock().unwrap();
    let mut values = Vec::with_capacity(
        tables.temporary_objects.len() + tables.protected_objects.len() + tables.non_object_slots.len(),
    );
    values.extend(tables.temporary_objects.drain(..));
    values.extend(tables.protected_objects.drain().map(|(_, (value, _))| value));
    values.extend(tables.non_object_slots.drain().map(|(_, slot)| slot.value));
    tables.temporary_non_objects.clear();
    values
}

fn is_immediate_handle(handle: ValueHandle) -> bool {
    handle == 0
        || handle == HANDLE_UNDEFINED
        || handle == HANDLE_NULL
        || handle == HANDLE_FALSE
        || handle == HANDLE_TRUE
}

fn take_overflow_objects(tables: &mut GroupTables) -> Vec<quickjs::JSValue> {
    if tables.suspended_calls > 0 {
        return Vec::new();
    }
    let excess = tables
        .temporary_objects
        .len()
        .saturating_sub(TEMPORARY_OBJECT_HIGH_WATER);
    tables.temporary_objects.drain(..excess).collect()
}

fn take_overflow_non_objects(tables: &mut GroupTables) -> Vec<quickjs::JSValue> {
    let mut values = Vec::new();
    while tables.suspended_calls == 0 && tables.temporary_non_objects.len() > TEMPORARY_NON_OBJECT_HIGH_WATER {
        values.extend(drop_oldest_non_object(tables));
    }
    values
}

/// Takes the oldest queued handle off; returns its value when nothing else holds the handle.
fn drop_oldest_non_object(tables: &mut GroupTables) -> Option<quickjs::JSValue> {
    let handle = tables.temporary_non_objects.pop_front()?;
    let slot = tables.non_object_slots.get_mut(&handle)?;
    slot.queued = slot.queued.saturating_sub(1);
    if slot.queued > 0 || slot.protect_count > 0 {
        return None;
    }
    tables.non_object_slots.remove(&handle).map(|removed| removed.value)
}
