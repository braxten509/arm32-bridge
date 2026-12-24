//! Opaque JavaScript objects standing for Objective-C objects that have no JavaScript form.
//!
//! Used by `super::value_bridge`: a game's own object put into a `JSContext` comes back out as the
//! same object. The wrapper holds one reference until QuickJS collects it. `JSExport` members are
//! not exposed to scripts.
//!
//! Uses `rquickjs_sys`, `super::{class_callbacks, group_lock, runtime}`, and
//! `crate::apple::shared::counted`.
//!
//! Main parts, in order: `wrap`, `unwrap`, wrapper class registration, and its finalizer.

use std::ffi::c_void;

use rquickjs_sys as quickjs;

use super::class_callbacks;
use super::group_lock::{self, Deferred};
use super::runtime::{self, ContextGroup, ContextHandle, ValueHandle, HANDLE_UNDEFINED};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Makes a JavaScript object that holds `object`.
pub(super) fn wrap(context: ContextHandle, object: Id) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let class_id = ensure_wrapper_class(raw_runtime, group);
        let prototype = class_callbacks::object_prototype(raw_context);
        let created = quickjs::JS_NewObjectProtoClass(raw_context, prototype, class_id);
        quickjs::JS_FreeValue(raw_context, prototype);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            return HANDLE_UNDEFINED;
        }
        counted::keep(object);
        quickjs::JS_SetOpaque(created, object as *mut c_void);
        runtime::expose_owned_value(raw_runtime, group, created)
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

/// The object a wrapper made by `wrap` holds, if `value` is one.
pub(super) fn unwrap(context: ContextHandle, value: ValueHandle) -> Option<Id> {
    runtime::with_context(context, |_raw_context, _raw_runtime, group| unsafe {
        let class_id = runtime::object_wrapper_class_id(group);
        if class_id == 0 {
            return None;
        }
        let opaque = quickjs::JS_GetOpaque(runtime::resolve_value(group, value), class_id);
        (!opaque.is_null()).then_some(opaque as Id)
    })
    .flatten()
}

unsafe fn ensure_wrapper_class(raw_runtime: *mut quickjs::JSRuntime, group: &ContextGroup) -> quickjs::JSClassID {
    let existing = runtime::object_wrapper_class_id(group);
    if existing != 0 {
        return existing;
    }
    let mut class_id: quickjs::JSClassID = 0;
    quickjs::JS_NewClassID(raw_runtime, &mut class_id);
    let definition = quickjs::JSClassDef {
        class_name: c"JSCObjectWrapper".as_ptr(),
        finalizer: Some(finalize_wrapper),
        gc_mark: None,
        call: None,
        exotic: std::ptr::null_mut(),
    };
    quickjs::JS_NewClass(raw_runtime, class_id, &definition);
    runtime::set_object_wrapper_class_id(group, class_id);
    class_id
}

unsafe extern "C" fn finalize_wrapper(_raw_runtime: *mut quickjs::JSRuntime, value: quickjs::JSValue) {
    let mut class_id: quickjs::JSClassID = 0;
    let opaque = quickjs::JS_GetAnyOpaque(value, &mut class_id);
    if !opaque.is_null() {
        group_lock::defer(Deferred::ReleaseObject(opaque as Id));
    }
}
