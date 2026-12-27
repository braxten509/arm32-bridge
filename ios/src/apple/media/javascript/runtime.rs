//! QuickJS runtime groups, global contexts, reentrant group locking, and script evaluation.
//!
//! Used by every sibling module in `media::javascript` to create, retain, release, and lock
//! `JSContextGroupRef` and `JSGlobalContextRef` handles, delegate handle tracking to `handles`,
//! and evaluate or syntax-check JavaScript scripts.
//!
//! Uses `rquickjs_sys`, `super::{classes, first_objects, group_lock, handles, strings}`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: re-exports from `handles`, `ContextGroup`/`ContextRecord`, `register`,
//! public sibling runtime/value delegation helpers, and C API context/eval exports.

use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use rquickjs_sys as quickjs;

use super::classes::{self, JavaScriptClassHandle};
use super::first_objects;
use super::group_lock::{self, RecursiveLock};
use super::handles::{self, GroupTables};
use super::strings::{self, JavaScriptStringHandle};
use crate::loader::symbols::Registry;

pub(super) use super::handles::{
    ContextGroupHandle, ContextHandle, ObjectHandle, ValueHandle, HANDLE_FALSE, HANDLE_NULL, HANDLE_TRUE,
    HANDLE_UNDEFINED,
};

pub(super) struct ContextGroup {
    retain_count: AtomicUsize,
    raw_runtime: usize,
    lock: RecursiveLock,
    tables: Mutex<GroupTables>,
}

struct ContextRecord {
    retain_count: AtomicUsize,
    group_handle: ContextGroupHandle,
    raw_context: usize,
    global_class: JavaScriptClassHandle,
    name: Mutex<Option<String>>,
}

/// Registers every `JSContextGroup*`, `JSGlobalContext*`, `JSContext*`, `JSGarbageCollect`, and
/// script evaluation C entry point.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSContextGroupCreate", context_group_create as usize);
    registry.function("JSContextGroupRetain", context_group_retain as usize);
    registry.function("JSContextGroupRelease", context_group_release as usize);
    registry.function("JSGlobalContextCreate", global_context_create as usize);
    registry.function("JSGlobalContextCreateInGroup", global_context_create_in_group as usize);
    registry.function("JSGlobalContextRetain", global_context_retain as usize);
    registry.function("JSGlobalContextRelease", global_context_release as usize);
    registry.function("JSContextGetGlobalObject", context_get_global_object as usize);
    registry.function("JSContextGetGroup", context_get_group as usize);
    registry.function("JSContextGetGlobalContext", context_get_global_context as usize);
    registry.function("JSGlobalContextCopyName", global_context_copy_name as usize);
    registry.function("JSGlobalContextSetName", global_context_set_name as usize);
    registry.function("JSGarbageCollect", garbage_collect as usize);
    registry.function("JSEvaluateScript", evaluate_script as usize);
    registry.function("JSCheckScriptSyntax", check_script_syntax as usize);
}

/// Creates a new `JSContextGroupRef`.
pub(super) fn create_group() -> ContextGroupHandle {
    context_group_create()
}

/// Retains a `JSContextGroupRef`.
pub(super) fn retain_group(group: ContextGroupHandle) -> ContextGroupHandle {
    context_group_retain(group)
}

/// Releases a `JSContextGroupRef`.
pub(super) fn release_group(group: ContextGroupHandle) {
    context_group_release(group);
}

/// Creates a new `JSGlobalContextRef` inside `group` (or a fresh group when `group == 0`).
pub(super) fn create_global_context_in_group(
    group: ContextGroupHandle,
    global_class: JavaScriptClassHandle,
) -> ContextHandle {
    global_context_create_in_group(group, global_class)
}

/// Retains a `JSGlobalContextRef`.
pub(super) fn retain_global_context(context: ContextHandle) -> ContextHandle {
    global_context_retain(context)
}

/// Releases a `JSGlobalContextRef`.
pub(super) fn release_global_context(context: ContextHandle) {
    global_context_release(context);
}

/// Returns the `JSContextGroupRef` owning `context`.
pub(super) fn group_of_context(context: ContextHandle) -> ContextGroupHandle {
    context_get_group(context)
}

/// Returns the global object handle of `context`.
pub(super) fn global_object_of(context: ContextHandle) -> ObjectHandle {
    context_get_global_object(context)
}

/// Sets the display name of a `JSGlobalContextRef`.
pub(super) fn set_context_name(context: ContextHandle, name: Option<String>) {
    if context == 0 {
        return;
    }
    let record = unsafe { &*(context as *const ContextRecord) };
    *record.name.lock().unwrap() = name;
}

/// Reads the display name of a `JSGlobalContextRef`, if one was set.
pub(super) fn get_context_name(context: ContextHandle) -> Option<String> {
    if context == 0 {
        return None;
    }
    let record = unsafe { &*(context as *const ContextRecord) };
    record.name.lock().unwrap().clone()
}

/// Executes `action` while holding the context group's reentrant runtime lock.
///
/// The context is retained for the whole call, since a guest callback may release the caller's
/// last reference. Leaving the outermost call runs the pending promise jobs, as Apple's does.
pub(super) fn with_context<R>(
    context: ContextHandle,
    action: impl FnOnce(*mut quickjs::JSContext, *mut quickjs::JSRuntime, &ContextGroup) -> R,
) -> Option<R> {
    // A context already being destroyed (its count is 0) takes no more calls.
    if context == 0 || !try_retain_context(context) {
        return None;
    }
    let outcome = {
        let record = unsafe { &*(context as *const ContextRecord) };
        let group = unsafe { &*(record.group_handle as *const ContextGroup) };
        let raw_runtime = group.raw_runtime as *mut quickjs::JSRuntime;
        let raw_context = record.raw_context as *mut quickjs::JSContext;
        let _guard = group.lock.acquire(raw_runtime);
        let outcome = action(raw_context, raw_runtime, group);
        if group_lock::at_outermost_entry() {
            unsafe { run_pending_jobs(raw_runtime) };
        }
        outcome
    };
    global_context_release(context);
    Some(outcome)
}

/// Executes `action` with the context group's lock temporarily released for guest callbacks.
pub(super) fn run_without_group_lock<R>(
    group: &ContextGroup,
    raw_runtime: *mut quickjs::JSRuntime,
    action: impl FnOnce() -> R,
) -> R {
    // While any callback is out, temporary handles stay: its callers still borrow them.
    group.tables.lock().unwrap().suspended_calls += 1;
    let outcome = group.lock.run_unlocked(raw_runtime, action);
    group.tables.lock().unwrap().suspended_calls -= 1;
    outcome
}

/// Resolves the `JSGlobalContextRef` stored as the opaque pointer on a QuickJS `JSContext*`.
pub(super) unsafe fn context_from_raw(raw_context: *mut quickjs::JSContext) -> ContextHandle {
    if raw_context.is_null() {
        return 0;
    }
    quickjs::JS_GetContextOpaque(raw_context) as ContextHandle
}

/// Looks up the QuickJS `JSClassID` registered for the class numbered `serial` inside `group`.
pub(super) fn cached_class_id(group: &ContextGroup, serial: usize) -> Option<quickjs::JSClassID> {
    group.tables.lock().unwrap().registered_classes.get(&serial).copied()
}

/// Records the QuickJS `JSClassID` registered for the class numbered `serial` inside `group`.
pub(super) fn store_class_id(group: &ContextGroup, serial: usize, class_id: quickjs::JSClassID) {
    group.tables.lock().unwrap().registered_classes.insert(serial, class_id);
}

/// Reads the shared callback-function wrapper `JSClassID` for `group` (0 if not yet registered).
pub(super) fn function_wrapper_class_id(group: &ContextGroup) -> quickjs::JSClassID {
    group.tables.lock().unwrap().function_wrapper_class_id
}

/// Stores the shared callback-function wrapper `JSClassID` for `group`.
pub(super) fn set_function_wrapper_class_id(group: &ContextGroup, class_id: quickjs::JSClassID) {
    group.tables.lock().unwrap().function_wrapper_class_id = class_id;
}

/// Reads the shared constructor wrapper `JSClassID` for `group` (0 if not yet registered).
pub(super) fn constructor_wrapper_class_id(group: &ContextGroup) -> quickjs::JSClassID {
    group.tables.lock().unwrap().constructor_wrapper_class_id
}

/// Stores the shared constructor wrapper `JSClassID` for `group`.
pub(super) fn set_constructor_wrapper_class_id(group: &ContextGroup, class_id: quickjs::JSClassID) {
    group.tables.lock().unwrap().constructor_wrapper_class_id = class_id;
}

/// Reads the shared Objective-C block wrapper `JSClassID` for `group` (0 if not yet registered).
pub(super) fn block_wrapper_class_id(group: &ContextGroup) -> quickjs::JSClassID {
    group.tables.lock().unwrap().block_wrapper_class_id
}

/// Stores the shared Objective-C block wrapper `JSClassID` for `group`.
pub(super) fn set_block_wrapper_class_id(group: &ContextGroup, class_id: quickjs::JSClassID) {
    group.tables.lock().unwrap().block_wrapper_class_id = class_id;
}

/// Reads the shared Objective-C object wrapper `JSClassID` for `group` (0 if not yet registered).
pub(super) fn object_wrapper_class_id(group: &ContextGroup) -> quickjs::JSClassID {
    group.tables.lock().unwrap().object_wrapper_class_id
}

/// Stores the shared Objective-C object wrapper `JSClassID` for `group`.
pub(super) fn set_object_wrapper_class_id(group: &ContextGroup, class_id: quickjs::JSClassID) {
    group.tables.lock().unwrap().object_wrapper_class_id = class_id;
}

/// Transfers ownership of a QuickJS `JSValue` into a `JSValueRef` inside `group`.
pub(super) unsafe fn expose_owned_value(
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    value: quickjs::JSValue,
) -> ValueHandle {
    handles::expose_owned_value(raw_runtime, &group.tables, value)
}

/// Converts a borrowed QuickJS `JSValue` into a temporary callback argument `JSValueRef`.
pub(super) unsafe fn expose_callback_argument(
    raw_context: *mut quickjs::JSContext,
    group: &ContextGroup,
    value: quickjs::JSValue,
    frame_handles: &mut Vec<ValueHandle>,
) -> ValueHandle {
    handles::expose_callback_argument(raw_context, &group.tables, value, frame_handles)
}

/// Releases unprotected callback argument handles created by `expose_callback_argument`.
pub(super) unsafe fn release_callback_arguments(
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    frame_handles: &[ValueHandle],
) {
    handles::release_callback_arguments(raw_runtime, &group.tables, frame_handles);
}

/// Reads a borrowed QuickJS `JSValue` for `handle`.
pub(super) fn resolve_value(group: &ContextGroup, handle: ValueHandle) -> quickjs::JSValue {
    handles::resolve_value(&group.tables, handle)
}

/// Duplicates the QuickJS `JSValue` behind `handle`.
pub(super) unsafe fn duplicate_value(
    raw_context: *mut quickjs::JSContext,
    group: &ContextGroup,
    handle: ValueHandle,
) -> quickjs::JSValue {
    handles::duplicate_value(raw_context, &group.tables, handle)
}

/// Protects `handle` from garbage collection inside `group`.
pub(super) unsafe fn protect_value(raw_context: *mut quickjs::JSContext, group: &ContextGroup, handle: ValueHandle) {
    handles::protect_value(raw_context, &group.tables, handle);
}

/// Unprotects `handle` inside `group`.
pub(super) fn unprotect_value(group: &ContextGroup, handle: ValueHandle) {
    handles::unprotect_value(&group.tables, handle);
}

/// Captures a pending QuickJS exception into `*exception_out` (or discards it when null).
pub(super) unsafe fn record_exception(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    exception_out: *mut ValueHandle,
) {
    handles::record_exception(raw_context, raw_runtime, &group.tables, exception_out);
}

/// Evaluates `script_text` with optional `this_object`, `source_url`, and `starting_line`.
pub(super) fn evaluate_script_text(
    context: ContextHandle,
    script_text: &str,
    this_object: ObjectHandle,
    source_url: &str,
    starting_line: i32,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    with_context(context, |raw_context, raw_runtime, group| unsafe {
        let source = terminated(script_text);
        let filename_text = if source_url.is_empty() { "<eval>" } else { source_url };
        let filename_cstring = CString::new(filename_text).unwrap_or_else(|_| CString::new("<eval>").unwrap());
        let mut options = quickjs::JSEvalOptions {
            version: quickjs::JS_EVAL_OPTIONS_VERSION as i32,
            eval_flags: quickjs::JS_EVAL_TYPE_GLOBAL as i32,
            filename: filename_cstring.as_ptr(),
            line_num: starting_line.max(1),
        };
        let result = if this_object != 0 {
            let target = resolve_value(group, this_object);
            quickjs::JS_EvalThis2(
                raw_context,
                target,
                source.as_ptr() as *const c_char,
                script_text.len() as quickjs::size_t,
                &mut options,
            )
        } else {
            quickjs::JS_Eval2(
                raw_context,
                source.as_ptr() as *const c_char,
                script_text.len() as quickjs::size_t,
                &mut options,
            )
        };
        if quickjs::JS_IsException(result) {
            record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            expose_owned_value(raw_runtime, group, result)
        }
    })
    .unwrap_or(0)
}

extern "C" fn context_group_create() -> ContextGroupHandle {
    let raw_runtime = unsafe { quickjs::JS_NewRuntime() };
    if raw_runtime.is_null() {
        return 0;
    }
    let group = Box::new(ContextGroup {
        retain_count: AtomicUsize::new(1),
        raw_runtime: raw_runtime as usize,
        lock: RecursiveLock::new(),
        tables: Mutex::new(GroupTables::new()),
    });
    let handle = Box::into_raw(group) as ContextGroupHandle;
    unsafe { quickjs::JS_SetRuntimeOpaque(raw_runtime, handle as *mut c_void) };
    handle
}

extern "C" fn context_group_retain(group: ContextGroupHandle) -> ContextGroupHandle {
    if group != 0 {
        let record = unsafe { &*(group as *const ContextGroup) };
        record.retain_count.fetch_add(1, Ordering::Relaxed);
    }
    group
}

extern "C" fn context_group_release(group: ContextGroupHandle) {
    if group == 0 {
        return;
    }
    let record = unsafe { &*(group as *const ContextGroup) };
    if record.retain_count.fetch_sub(1, Ordering::Release) != 1 {
        return;
    }
    std::sync::atomic::fence(Ordering::Acquire);
    let boxed = unsafe { Box::from_raw(group as *mut ContextGroup) };
    let raw_runtime = boxed.raw_runtime as *mut quickjs::JSRuntime;
    let remaining = handles::drain_all_values(&boxed.tables);
    unsafe {
        let _guard = boxed.lock.acquire(raw_runtime);
        for value in remaining {
            quickjs::JS_FreeValueRT(raw_runtime, value);
        }
        quickjs::JS_SetRuntimeOpaque(raw_runtime, std::ptr::null_mut());
        quickjs::JS_FreeRuntime(raw_runtime);
    }
}

extern "C" fn global_context_create(global_class: JavaScriptClassHandle) -> ContextHandle {
    let group = context_group_create();
    if group == 0 {
        return 0;
    }
    let context = global_context_create_in_group(group, global_class);
    context_group_release(group);
    context
}

extern "C" fn global_context_create_in_group(
    group: ContextGroupHandle,
    global_class: JavaScriptClassHandle,
) -> ContextHandle {
    let group_handle = if group == 0 {
        context_group_create()
    } else {
        context_group_retain(group)
    };
    if group_handle == 0 {
        return 0;
    }
    let group_record = unsafe { &*(group_handle as *const ContextGroup) };
    let raw_runtime = group_record.raw_runtime as *mut quickjs::JSRuntime;
    let raw_context = {
        let _guard = group_record.lock.acquire(raw_runtime);
        unsafe { quickjs::JS_NewContext(raw_runtime) }
    };
    if raw_context.is_null() {
        context_group_release(group_handle);
        return 0;
    }
    {
        let _guard = group_record.lock.acquire(raw_runtime);
        unsafe { first_objects::add(raw_context) };
    }
    if global_class != 0 {
        classes::retain_class(global_class);
    }
    let context_record = Box::new(ContextRecord {
        retain_count: AtomicUsize::new(1),
        group_handle,
        raw_context: raw_context as usize,
        global_class,
        name: Mutex::new(None),
    });
    let context_handle = Box::into_raw(context_record) as ContextHandle;
    unsafe { quickjs::JS_SetContextOpaque(raw_context, context_handle as *mut c_void) };
    if global_class != 0 {
        classes::configure_global_object(context_handle, global_class);
    }
    context_handle
}

extern "C" fn global_context_retain(context: ContextHandle) -> ContextHandle {
    if context != 0 {
        let record = unsafe { &*(context as *const ContextRecord) };
        record.retain_count.fetch_add(1, Ordering::Relaxed);
    }
    context
}

extern "C" fn global_context_release(context: ContextHandle) {
    if context == 0 {
        return;
    }
    let record = unsafe { &*(context as *const ContextRecord) };
    if record.retain_count.fetch_sub(1, Ordering::Release) != 1 {
        return;
    }
    std::sync::atomic::fence(Ordering::Acquire);
    super::bigint_and_promises::forget_inspectable_context(context);
    let boxed = unsafe { Box::from_raw(context as *mut ContextRecord) };
    let group_record = unsafe { &*(boxed.group_handle as *const ContextGroup) };
    let raw_runtime = group_record.raw_runtime as *mut quickjs::JSRuntime;
    let raw_context = boxed.raw_context as *mut quickjs::JSContext;
    {
        let _guard = group_record.lock.acquire(raw_runtime);
        unsafe {
            let global = quickjs::JS_GetGlobalObject(raw_context);
            let global_handle = quickjs::JS_VALUE_GET_PTR(global) as ObjectHandle;
            classes::remove_global_object_data(global_handle);
            quickjs::JS_FreeValue(raw_context, global);
            quickjs::JS_SetContextOpaque(raw_context, std::ptr::null_mut());
            quickjs::JS_FreeContext(raw_context);
        }
    }
    if boxed.global_class != 0 {
        classes::release_class(boxed.global_class);
    }
    context_group_release(boxed.group_handle);
}

extern "C" fn context_get_global_object(context: ContextHandle) -> ObjectHandle {
    with_context(context, |raw_context, raw_runtime, group| unsafe {
        let global = quickjs::JS_GetGlobalObject(raw_context);
        expose_owned_value(raw_runtime, group, global)
    })
    .unwrap_or(0)
}

extern "C" fn context_get_group(context: ContextHandle) -> ContextGroupHandle {
    if context == 0 {
        return 0;
    }
    let record = unsafe { &*(context as *const ContextRecord) };
    record.group_handle
}

extern "C" fn context_get_global_context(context: ContextHandle) -> ContextHandle {
    context
}

extern "C" fn global_context_copy_name(context: ContextHandle) -> JavaScriptStringHandle {
    match get_context_name(context) {
        Some(text) => strings::make_from_text(&text),
        None => 0,
    }
}

extern "C" fn global_context_set_name(context: ContextHandle, name: JavaScriptStringHandle) {
    if name == 0 {
        set_context_name(context, None);
    } else {
        set_context_name(context, Some(strings::to_rust_string(name)));
    }
}

extern "C" fn garbage_collect(context: ContextHandle) {
    let _ = with_context(context, |_raw_context, raw_runtime, group| {
        handles::flush_temporary_handles(raw_runtime, &group.tables);
        unsafe { quickjs::JS_RunGC(raw_runtime) };
    });
}

fn try_retain_context(context: ContextHandle) -> bool {
    let record = unsafe { &*(context as *const ContextRecord) };
    record
        .retain_count
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            (count > 0).then_some(count + 1)
        })
        .is_ok()
}

fn terminated(script_text: &str) -> Vec<u8> {
    let mut source = script_text.as_bytes().to_vec();
    source.push(0);
    source
}

unsafe fn run_pending_jobs(raw_runtime: *mut quickjs::JSRuntime) {
    let mut job_context: *mut quickjs::JSContext = std::ptr::null_mut();
    loop {
        let status = quickjs::JS_ExecutePendingJob(raw_runtime, &mut job_context);
        if status == 0 {
            break;
        }
        // A job's uncaught exception ends that job only.
        if status < 0 && !job_context.is_null() {
            let thrown = quickjs::JS_GetException(job_context);
            quickjs::JS_FreeValue(job_context, thrown);
        }
    }
}

extern "C" fn evaluate_script(
    context: ContextHandle,
    script: JavaScriptStringHandle,
    this_object: ObjectHandle,
    source_url: JavaScriptStringHandle,
    starting_line_number: i32,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    let script_text = strings::to_rust_string(script);
    let url_text = strings::to_rust_string(source_url);
    evaluate_script_text(
        context,
        &script_text,
        this_object,
        &url_text,
        starting_line_number,
        exception_out,
    )
}

extern "C" fn check_script_syntax(
    context: ContextHandle,
    script: JavaScriptStringHandle,
    source_url: JavaScriptStringHandle,
    starting_line_number: i32,
    exception_out: *mut ValueHandle,
) -> bool {
    with_context(context, |raw_context, raw_runtime, group| unsafe {
        let script_text = strings::to_rust_string(script);
        let url_text = strings::to_rust_string(source_url);
        let source = terminated(&script_text);
        let filename_text = if url_text.is_empty() { "<syntax>" } else { &url_text };
        let filename_cstring = CString::new(filename_text).unwrap_or_else(|_| CString::new("<syntax>").unwrap());
        let mut options = quickjs::JSEvalOptions {
            version: quickjs::JS_EVAL_OPTIONS_VERSION as i32,
            eval_flags: (quickjs::JS_EVAL_TYPE_GLOBAL | quickjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32,
            filename: filename_cstring.as_ptr(),
            line_num: starting_line_number.max(1),
        };
        let compiled = quickjs::JS_Eval2(
            raw_context,
            source.as_ptr() as *const c_char,
            script_text.len() as quickjs::size_t,
            &mut options,
        );
        if quickjs::JS_IsException(compiled) {
            record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            quickjs::JS_FreeValue(raw_context, compiled);
            true
        }
    })
    .unwrap_or(false)
}
