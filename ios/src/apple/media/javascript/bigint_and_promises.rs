//! JavaScriptCore BigInt, 64-bit integer conversion, comparison, Promise, Symbol, and inspectable APIs.
//!
//! Used by `super::register`. Adds all remaining C symbols (`JSBigIntCreateWith*`,
//! `JSValueIsBigInt`, `JSValueToInt32/Int64/UInt32/UInt64`, `JSValueCompare*`,
//! `JSObjectMakeDeferredPromise`, `JSGlobalContextIs/SetInspectable`) and the matching Objective-C
//! `JSValue` methods backed by QuickJS (`rquickjs_sys`).
//!
//! Uses `rquickjs_sys`, `super::{context_api, runtime, strings, value_api, value_bridge, values}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::object`, `crate::apple_objects`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: inspectable context table, `register`, C API implementations, and
//! Objective-C `JSValue` methods.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use rquickjs_sys as quickjs;

use super::context_api;
use super::runtime::{self, ContextHandle, ObjectHandle, ValueHandle, HANDLE_UNDEFINED};
use super::strings::{self, JavaScriptStringHandle};
use super::value_api;
use super::value_bridge;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self as objc, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const COMPARE_UNDEFINED: u32 = 0;
const COMPARE_EQUAL: u32 = 1;
const COMPARE_LEFT_GREATER: u32 = 2;
const COMPARE_RIGHT_GREATER: u32 = 3;

fn inspectable_contexts() -> &'static Mutex<HashMap<ContextHandle, bool>> {
    static TABLE: OnceLock<Mutex<HashMap<ContextHandle, bool>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Removes the inspectable flag stored for `context` when it is destroyed.
pub(super) fn forget_inspectable_context(context: ContextHandle) {
    inspectable_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&context);
}

/// Registers BigInt, comparison, 64-bit integer, deferred Promise, and inspectable JS APIs.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("JSBigIntCreateWithDouble", bigint_create_with_double as usize),
        ("JSBigIntCreateWithInt64", bigint_create_with_int64 as usize),
        ("JSBigIntCreateWithUInt64", bigint_create_with_uint64 as usize),
        ("JSBigIntCreateWithString", bigint_create_with_string as usize),
        ("JSValueIsBigInt", value_is_bigint as usize),
        ("JSValueToInt32", value_to_int32 as usize),
        ("JSValueToUInt32", value_to_uint32 as usize),
        ("JSValueToInt64", value_to_int64 as usize),
        ("JSValueToUInt64", value_to_uint64 as usize),
        ("JSValueCompare", value_compare as usize),
        ("JSValueCompareDouble", value_compare_double as usize),
        ("JSValueCompareInt64", value_compare_int64 as usize),
        ("JSValueCompareUInt64", value_compare_uint64 as usize),
        ("JSObjectMakeDeferredPromise", object_make_deferred_promise as usize),
        ("JSGlobalContextIsInspectable", context_is_inspectable as usize),
        ("JSGlobalContextSetInspectable", context_set_inspectable as usize),
    ] {
        registry.function(name, function);
    }

    let js_value = objc::class_named("JSValue");
    if js_value != 0 {
        class_methods(
            js_value,
            &[
                (
                    "valueWithNewBigIntFromDouble:inContext:",
                    objc_value_bigint_double as usize,
                ),
                (
                    "valueWithNewBigIntFromInt64:inContext:",
                    objc_value_bigint_int64 as usize,
                ),
                (
                    "valueWithNewBigIntFromUInt64:inContext:",
                    objc_value_bigint_uint64 as usize,
                ),
                (
                    "valueWithNewBigIntFromString:inContext:",
                    objc_value_bigint_string as usize,
                ),
                (
                    "valueWithNewPromiseInContext:fromExecutor:",
                    objc_value_promise_executor as usize,
                ),
                (
                    "valueWithNewPromiseResolvedWithResult:inContext:",
                    objc_value_promise_resolved as usize,
                ),
                (
                    "valueWithNewPromiseRejectedWithReason:inContext:",
                    objc_value_promise_rejected as usize,
                ),
                (
                    "valueWithNewSymbolFromDescription:inContext:",
                    objc_value_symbol as usize,
                ),
            ],
        );
        methods(
            js_value,
            &[
                ("isBigInt", objc_is_bigint as usize),
                ("toInt64", objc_to_int64 as usize),
                ("toUInt64", objc_to_uint64 as usize),
                ("compareJSValue:", objc_compare_value as usize),
                ("compareDouble:", objc_compare_double as usize),
                ("compareInt64:", objc_compare_int64 as usize),
                ("compareUInt64:", objc_compare_uint64 as usize),
            ],
        );
    }
}

fn eval_expression(context: ContextHandle, source: &str, exception: *mut ValueHandle) -> ValueHandle {
    let Ok(raw_source) = CString::new(source) else {
        return 0;
    };
    let Ok(filename) = CString::new("<jsc>") else {
        return 0;
    };
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let evaluated = quickjs::JS_Eval(
            raw_context,
            raw_source.as_ptr(),
            source.len() as quickjs::size_t,
            filename.as_ptr(),
            quickjs::JS_EVAL_TYPE_GLOBAL as i32,
        );
        if quickjs::JS_IsException(evaluated) {
            let caught = quickjs::JS_GetException(raw_context);
            if !exception.is_null() {
                *exception = runtime::expose_owned_value(raw_runtime, group, caught);
            } else {
                quickjs::JS_FreeValue(raw_context, caught);
            }
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, evaluated)
        }
    })
    .unwrap_or(0)
}

extern "C" fn bigint_create_with_int64(
    context: ContextHandle,
    integer: i64,
    exception: *mut ValueHandle,
) -> ValueHandle {
    eval_expression(context, &format!("{integer}n"), exception)
}

extern "C" fn bigint_create_with_uint64(
    context: ContextHandle,
    integer: u64,
    exception: *mut ValueHandle,
) -> ValueHandle {
    eval_expression(context, &format!("{integer}n"), exception)
}

extern "C" fn bigint_create_with_double(
    context: ContextHandle,
    value: f64,
    exception: *mut ValueHandle,
) -> ValueHandle {
    if !value.is_finite() || value.fract() != 0.0 {
        return eval_expression(context, "BigInt(NaN)", exception);
    }
    eval_expression(context, &format!("BigInt({value:.0})"), exception)
}

extern "C" fn bigint_create_with_string(
    context: ContextHandle,
    text_handle: JavaScriptStringHandle,
    exception: *mut ValueHandle,
) -> ValueHandle {
    let text = strings::to_rust_string(text_handle);
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    eval_expression(context, &format!("BigInt(\"{escaped}\")"), exception)
}

extern "C" fn value_is_bigint(context: ContextHandle, value: ValueHandle) -> bool {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        let tag = quickjs::JS_VALUE_GET_TAG(resolved);
        let _ = raw_context;
        tag == quickjs::JS_TAG_BIG_INT
    })
    .unwrap_or(false)
}

extern "C" fn value_to_int32(context: ContextHandle, value: ValueHandle, exception: *mut ValueHandle) -> i32 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        let mut out: i32 = 0;
        if quickjs::JS_ToInt32(raw_context, &mut out, resolved) < 0 {
            let caught = quickjs::JS_GetException(raw_context);
            if !exception.is_null() {
                *exception = runtime::expose_owned_value(raw_runtime, group, caught);
            } else {
                quickjs::JS_FreeValue(raw_context, caught);
            }
            0
        } else {
            out
        }
    })
    .unwrap_or(0)
}

extern "C" fn value_to_uint32(context: ContextHandle, value: ValueHandle, exception: *mut ValueHandle) -> u32 {
    value_to_int32(context, value, exception) as u32
}

extern "C" fn value_to_int64(context: ContextHandle, value: ValueHandle, exception: *mut ValueHandle) -> i64 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        let mut out: i64 = 0;
        let status = if quickjs::JS_VALUE_GET_TAG(resolved) == quickjs::JS_TAG_BIG_INT {
            quickjs::JS_ToBigInt64(raw_context, &mut out, resolved)
        } else {
            quickjs::JS_ToInt64Ext(raw_context, &mut out, resolved)
        };
        if status < 0 {
            let caught = quickjs::JS_GetException(raw_context);
            if !exception.is_null() {
                *exception = runtime::expose_owned_value(raw_runtime, group, caught);
            } else {
                quickjs::JS_FreeValue(raw_context, caught);
            }
            0
        } else {
            out
        }
    })
    .unwrap_or(0)
}

extern "C" fn value_to_uint64(context: ContextHandle, value: ValueHandle, exception: *mut ValueHandle) -> u64 {
    value_to_int64(context, value, exception) as u64
}

unsafe fn compare_in_engine(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &super::runtime::ContextGroup,
    left: quickjs::JSValue,
    right: quickjs::JSValue,
    exception: *mut ValueHandle,
) -> u32 {
    const SCRIPT: &[u8] = b"(function(a,b){if(a===b||a==b)return 1;if(a>b)return 2;if(a<b)return 3;return 0;})\0";
    let filename = c"<jsc-compare>";
    let func = quickjs::JS_Eval(
        raw_context,
        SCRIPT.as_ptr() as *const libc::c_char,
        (SCRIPT.len() - 1) as quickjs::size_t,
        filename.as_ptr(),
        quickjs::JS_EVAL_TYPE_GLOBAL as i32,
    );
    if quickjs::JS_IsException(func) {
        let caught = quickjs::JS_GetException(raw_context);
        if !exception.is_null() {
            *exception = runtime::expose_owned_value(raw_runtime, group, caught);
        } else {
            quickjs::JS_FreeValue(raw_context, caught);
        }
        return COMPARE_UNDEFINED;
    }
    let mut args = [left, right];
    let result = quickjs::JS_Call(raw_context, func, quickjs::JS_UNDEFINED, 2, args.as_mut_ptr());
    quickjs::JS_FreeValue(raw_context, func);
    if quickjs::JS_IsException(result) {
        let caught = quickjs::JS_GetException(raw_context);
        if !exception.is_null() {
            *exception = runtime::expose_owned_value(raw_runtime, group, caught);
        } else {
            quickjs::JS_FreeValue(raw_context, caught);
        }
        return COMPARE_UNDEFINED;
    }
    let mut code: i32 = COMPARE_UNDEFINED as i32;
    let _ = quickjs::JS_ToInt32(raw_context, &mut code, result);
    quickjs::JS_FreeValue(raw_context, result);
    match code {
        1 => COMPARE_EQUAL,
        2 => COMPARE_LEFT_GREATER,
        3 => COMPARE_RIGHT_GREATER,
        _ => COMPARE_UNDEFINED,
    }
}

fn value_is_numeric(tag: i32) -> bool {
    matches!(
        tag,
        quickjs::JS_TAG_INT | quickjs::JS_TAG_FLOAT64 | quickjs::JS_TAG_BIG_INT
    )
}

extern "C" fn value_compare(
    context: ContextHandle,
    left: ValueHandle,
    right: ValueHandle,
    exception: *mut ValueHandle,
) -> u32 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let left_value = runtime::resolve_value(group, left);
        let right_value = runtime::resolve_value(group, right);
        if !value_is_numeric(quickjs::JS_VALUE_GET_TAG(left_value))
            || !value_is_numeric(quickjs::JS_VALUE_GET_TAG(right_value))
        {
            return COMPARE_UNDEFINED;
        }
        compare_in_engine(raw_context, raw_runtime, group, left_value, right_value, exception)
    })
    .unwrap_or(COMPARE_UNDEFINED)
}

extern "C" fn value_compare_double(
    context: ContextHandle,
    left: ValueHandle,
    right: f64,
    exception: *mut ValueHandle,
) -> u32 {
    if right.is_nan() {
        return COMPARE_UNDEFINED;
    }
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let left_value = runtime::resolve_value(group, left);
        if !value_is_numeric(quickjs::JS_VALUE_GET_TAG(left_value)) {
            return COMPARE_UNDEFINED;
        }
        let right_value = quickjs::JS_NewFloat64(right);
        let ordering = compare_in_engine(raw_context, raw_runtime, group, left_value, right_value, exception);
        quickjs::JS_FreeValue(raw_context, right_value);
        ordering
    })
    .unwrap_or(COMPARE_UNDEFINED)
}

extern "C" fn value_compare_int64(
    context: ContextHandle,
    left: ValueHandle,
    right: i64,
    exception: *mut ValueHandle,
) -> u32 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let left_value = runtime::resolve_value(group, left);
        if !value_is_numeric(quickjs::JS_VALUE_GET_TAG(left_value)) {
            return COMPARE_UNDEFINED;
        }
        let right_value = quickjs::JS_NewBigInt64(raw_context, right);
        let ordering = compare_in_engine(raw_context, raw_runtime, group, left_value, right_value, exception);
        quickjs::JS_FreeValue(raw_context, right_value);
        ordering
    })
    .unwrap_or(COMPARE_UNDEFINED)
}

extern "C" fn value_compare_uint64(
    context: ContextHandle,
    left: ValueHandle,
    right: u64,
    exception: *mut ValueHandle,
) -> u32 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let left_value = runtime::resolve_value(group, left);
        if !value_is_numeric(quickjs::JS_VALUE_GET_TAG(left_value)) {
            return COMPARE_UNDEFINED;
        }
        let right_value = quickjs::JS_NewBigUint64(raw_context, right);
        let ordering = compare_in_engine(raw_context, raw_runtime, group, left_value, right_value, exception);
        quickjs::JS_FreeValue(raw_context, right_value);
        ordering
    })
    .unwrap_or(COMPARE_UNDEFINED)
}

extern "C" fn object_make_deferred_promise(
    context: ContextHandle,
    resolve_out: *mut ObjectHandle,
    reject_out: *mut ObjectHandle,
    exception: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let mut resolving = [quickjs::JS_UNDEFINED, quickjs::JS_UNDEFINED];
        let promise = quickjs::JS_NewPromiseCapability(raw_context, resolving.as_mut_ptr());
        if quickjs::JS_IsException(promise) {
            let caught = quickjs::JS_GetException(raw_context);
            if !exception.is_null() {
                *exception = runtime::expose_owned_value(raw_runtime, group, caught);
            } else {
                quickjs::JS_FreeValue(raw_context, caught);
            }
            return 0;
        }
        let resolve_handle = runtime::expose_owned_value(raw_runtime, group, resolving[0]);
        let reject_handle = runtime::expose_owned_value(raw_runtime, group, resolving[1]);
        if !resolve_out.is_null() {
            *resolve_out = resolve_handle;
        }
        if !reject_out.is_null() {
            *reject_out = reject_handle;
        }
        runtime::expose_owned_value(raw_runtime, group, promise)
    })
    .unwrap_or(0)
}

extern "C" fn context_is_inspectable(context: ContextHandle) -> bool {
    inspectable_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)
        .copied()
        .unwrap_or(false)
}

extern "C" fn context_set_inspectable(context: ContextHandle, inspectable: bool) {
    inspectable_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(context, inspectable);
}

// ----- Objective-C JSValue additions -----

extern "C" fn objc_value_bigint_double(_: Class, _: Sel, value: f64, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let handle = bigint_create_with_double(context, value, std::ptr::null_mut());
    if handle == 0 {
        0
    } else {
        value_api::wrap_value(context_object, handle)
    }
}

extern "C" fn objc_value_bigint_int64(_: Class, _: Sel, value: i64, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let handle = bigint_create_with_int64(context, value, std::ptr::null_mut());
    value_api::wrap_value(context_object, if handle == 0 { HANDLE_UNDEFINED } else { handle })
}

extern "C" fn objc_value_bigint_uint64(_: Class, _: Sel, value: u64, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let handle = bigint_create_with_uint64(context, value, std::ptr::null_mut());
    value_api::wrap_value(context_object, if handle == 0 { HANDLE_UNDEFINED } else { handle })
}

extern "C" fn objc_value_bigint_string(_: Class, _: Sel, text: Id, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let rust_text = string::get(text);
    let escaped = rust_text.replace('\\', "\\\\").replace('"', "\\\"");
    let handle = eval_expression(context, &format!("BigInt(\"{escaped}\")"), std::ptr::null_mut());
    if handle == 0 {
        0
    } else {
        value_api::wrap_value(context_object, handle)
    }
}

extern "C" fn objc_value_promise_executor(_: Class, _: Sel, context_object: Id, executor: usize) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let mut resolve_handle = 0usize;
    let mut reject_handle = 0usize;
    let promise_handle =
        object_make_deferred_promise(context, &mut resolve_handle, &mut reject_handle, std::ptr::null_mut());
    if promise_handle == 0 {
        return 0;
    }
    if executor != 0 {
        let resolve_object = value_api::wrap_value(context_object, resolve_handle);
        let reject_object = value_api::wrap_value(context_object, reject_handle);
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(executor as *const BlockHeader)).invoke) };
        invoke(executor, resolve_object, reject_object);
    }
    value_api::wrap_value(context_object, promise_handle)
}

extern "C" fn objc_value_promise_resolved(_: Class, _: Sel, result: Id, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let mut resolve_handle = 0usize;
    let mut reject_handle = 0usize;
    let promise = object_make_deferred_promise(context, &mut resolve_handle, &mut reject_handle, std::ptr::null_mut());
    if promise == 0 {
        return 0;
    }
    let resolved_value = value_bridge::objc_to_js_value(context, result);
    let resolve_object = value_api::wrap_value(context_object, resolve_handle);
    let value_object = value_api::wrap_value(context_object, resolved_value);
    let arguments = crate::apple::core_data::collections::array_from(&[value_object]);
    objc::send(resolve_object, "callWithArguments:", &[arguments]);
    value_api::wrap_value(context_object, promise)
}

extern "C" fn objc_value_promise_rejected(_: Class, _: Sel, reason: Id, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let mut resolve_handle = 0usize;
    let mut reject_handle = 0usize;
    let promise = object_make_deferred_promise(context, &mut resolve_handle, &mut reject_handle, std::ptr::null_mut());
    if promise == 0 {
        return 0;
    }
    let reason_value = value_bridge::objc_to_js_value(context, reason);
    let reject_object = value_api::wrap_value(context_object, reject_handle);
    let value_object = value_api::wrap_value(context_object, reason_value);
    let arguments = crate::apple::core_data::collections::array_from(&[value_object]);
    objc::send(reject_object, "callWithArguments:", &[arguments]);
    value_api::wrap_value(context_object, promise)
}

extern "C" fn objc_value_symbol(_: Class, _: Sel, description: Id, context_object: Id) -> Id {
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return 0;
    }
    let label = string::get(description);
    let escaped = label.replace('\\', "\\\\").replace('"', "\\\"");
    let handle = eval_expression(context, &format!("Symbol(\"{escaped}\")"), std::ptr::null_mut());
    value_api::wrap_value(context_object, if handle == 0 { HANDLE_UNDEFINED } else { handle })
}

extern "C" fn objc_is_bigint(this: Id, _: Sel) -> bool {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    let raw = objc::send(this, "JSValueRef", &[]);
    context != 0 && value_is_bigint(context, raw)
}

extern "C" fn objc_to_int64(this: Id, _: Sel) -> i64 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    let raw = objc::send(this, "JSValueRef", &[]);
    if context != 0 {
        value_to_int64(context, raw, std::ptr::null_mut())
    } else {
        0
    }
}

extern "C" fn objc_to_uint64(this: Id, _: Sel) -> u64 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    let raw = objc::send(this, "JSValueRef", &[]);
    if context != 0 && raw != 0 {
        value_to_uint64(context, raw, std::ptr::null_mut())
    } else {
        0
    }
}

extern "C" fn objc_compare_value(this: Id, _: Sel, other: Id) -> u32 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    if context == 0 || other == 0 {
        return COMPARE_UNDEFINED;
    }
    value_compare(
        context,
        objc::send(this, "JSValueRef", &[]),
        objc::send(other, "JSValueRef", &[]),
        std::ptr::null_mut(),
    )
}

extern "C" fn objc_compare_double(this: Id, _: Sel, other: f64) -> u32 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return COMPARE_UNDEFINED;
    }
    value_compare_double(
        context,
        objc::send(this, "JSValueRef", &[]),
        other,
        std::ptr::null_mut(),
    )
}

extern "C" fn objc_compare_int64(this: Id, _: Sel, other: i64) -> u32 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return COMPARE_UNDEFINED;
    }
    value_compare_int64(
        context,
        objc::send(this, "JSValueRef", &[]),
        other,
        std::ptr::null_mut(),
    )
}

extern "C" fn objc_compare_uint64(this: Id, _: Sel, other: u64) -> u32 {
    let context_object = objc::send(this, "context", &[]);
    let context = context_api::context_handle_of(context_object);
    if context == 0 {
        return COMPARE_UNDEFINED;
    }
    value_compare_uint64(
        context,
        objc::send(this, "JSValueRef", &[]),
        other,
        std::ptr::null_mut(),
    )
}
