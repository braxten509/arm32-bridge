//! `JavaScriptCore` `JSValue*` C API: type checks, primitive constructors, JSON, and conversions.
//!
//! Used by `super::register` and sibling modules (`objective_c`, `objective_c_bridge`) to inspect,
//! construct, compare, serialize, convert, and protect `JSValueRef` values backed by QuickJS.
//!
//! Uses `rquickjs_sys`, `super::{classes, runtime, strings}`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `JSType` constants, `register`, public sibling helpers, and C API exports.

use std::ffi::CString;

use rquickjs_sys as quickjs;

use super::classes::{self, JavaScriptClassHandle};
use super::runtime::{
    self, ContextHandle, ObjectHandle, ValueHandle, HANDLE_FALSE, HANDLE_NULL, HANDLE_TRUE, HANDLE_UNDEFINED,
};
use super::strings::{self, JavaScriptStringHandle};
use crate::loader::symbols::Registry;

pub(super) const JS_TYPE_UNDEFINED: u32 = 0;
pub(super) const JS_TYPE_NULL: u32 = 1;
pub(super) const JS_TYPE_BOOLEAN: u32 = 2;
pub(super) const JS_TYPE_NUMBER: u32 = 3;
pub(super) const JS_TYPE_STRING: u32 = 4;
pub(super) const JS_TYPE_OBJECT: u32 = 5;
pub(super) const JS_TYPE_SYMBOL: u32 = 6;

const MAX_JSON_INDENT: u32 = 10;

/// Registers every `JSValue*` C entry point (except `JSValueGetTypedArrayType`, in `typed_arrays`).
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSValueGetType", value_get_type as usize);
    registry.function("JSValueIsUndefined", value_is_undefined as usize);
    registry.function("JSValueIsNull", value_is_null as usize);
    registry.function("JSValueIsBoolean", value_is_boolean as usize);
    registry.function("JSValueIsNumber", value_is_number as usize);
    registry.function("JSValueIsString", value_is_string as usize);
    registry.function("JSValueIsSymbol", value_is_symbol as usize);
    registry.function("JSValueIsObject", value_is_object as usize);
    registry.function("JSValueIsObjectOfClass", value_is_object_of_class as usize);
    registry.function("JSValueIsArray", value_is_array as usize);
    registry.function("JSValueIsDate", value_is_date as usize);
    registry.function("JSValueIsEqual", value_is_equal as usize);
    registry.function("JSValueIsStrictEqual", value_is_strict_equal as usize);
    registry.function(
        "JSValueIsInstanceOfConstructor",
        value_is_instance_of_constructor as usize,
    );
    registry.function("JSValueMakeUndefined", value_make_undefined as usize);
    registry.function("JSValueMakeNull", value_make_null as usize);
    registry.function("JSValueMakeBoolean", value_make_boolean as usize);
    registry.function("JSValueMakeNumber", value_make_number as usize);
    registry.function("JSValueMakeString", value_make_string as usize);
    registry.function("JSValueMakeSymbol", value_make_symbol as usize);
    registry.function("JSValueMakeFromJSONString", value_make_from_json_string as usize);
    registry.function("JSValueCreateJSONString", value_create_json_string as usize);
    registry.function("JSValueToBoolean", value_to_boolean as usize);
    registry.function("JSValueToNumber", value_to_number as usize);
    registry.function("JSValueToStringCopy", value_to_string_copy as usize);
    registry.function("JSValueToObject", value_to_object as usize);
    registry.function("JSValueProtect", value_protect as usize);
    registry.function("JSValueUnprotect", value_unprotect as usize);
}

/// Creates a QuickJS string value handle from a Rust string slice.
pub(super) fn make_string_value(context: ContextHandle, text: &str) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let units: Vec<u16> = text.encode_utf16().collect();
        let created = quickjs::JS_NewStringUTF16(raw_context, units.as_ptr(), units.len() as quickjs::size_t);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

/// Creates a QuickJS numeric value handle from `number`.
pub(super) fn make_number_value(context: ContextHandle, number: f64) -> ValueHandle {
    value_make_number(context, number)
}

/// Converts a `JSValueRef` into a Rust `String`, matching JavaScript `String(value)`.
pub(super) fn to_rust_string(
    context: ContextHandle,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) -> Option<String> {
    let string_handle = value_to_string_copy(context, value, exception_out);
    if string_handle == 0 {
        return None;
    }
    let text = strings::to_rust_string(string_handle);
    strings::release_string(string_handle);
    Some(text)
}

/// Converts a `JSValueRef` into `f64`, writing any thrown exception to `exception_out`.
pub(super) fn to_double(context: ContextHandle, value: ValueHandle, exception_out: *mut ValueHandle) -> f64 {
    value_to_number(context, value, exception_out)
}

/// Converts a `JSValueRef` into `bool`, matching JavaScript `Boolean(value)`.
pub(super) fn to_boolean(context: ContextHandle, value: ValueHandle) -> bool {
    value_to_boolean(context, value)
}

/// Protects `value` from garbage collection inside `context`.
pub(super) fn protect(context: ContextHandle, value: ValueHandle) {
    value_protect(context, value);
}

/// Unprotects `value` inside `context`.
pub(super) fn unprotect(context: ContextHandle, value: ValueHandle) {
    value_unprotect(context, value);
}

/// Reports the `JSType` discriminant of `value` inside `context`.
pub(super) fn type_of(context: ContextHandle, value: ValueHandle) -> u32 {
    value_get_type(context, value)
}

/// Reports whether `value` is a JavaScript Array.
pub(super) fn is_array(context: ContextHandle, value: ValueHandle) -> bool {
    value_is_array(context, value)
}

/// Reports whether `value` is a JavaScript Date.
pub(super) fn is_date(context: ContextHandle, value: ValueHandle) -> bool {
    value_is_date(context, value)
}

/// Reports whether `first == second` with JS type coercion.
pub(super) fn is_equal(
    context: ContextHandle,
    first: ValueHandle,
    second: ValueHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    value_is_equal(context, first, second, exception_out)
}

/// Reports whether `first === second`.
pub(super) fn is_strict_equal(context: ContextHandle, first: ValueHandle, second: ValueHandle) -> bool {
    value_is_strict_equal(context, first, second)
}

/// Reports whether `value instanceof constructor`.
pub(super) fn is_instance_of(
    context: ContextHandle,
    value: ValueHandle,
    constructor: ObjectHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    value_is_instance_of_constructor(context, value, constructor, exception_out)
}

extern "C" fn value_get_type(context: ContextHandle, value: ValueHandle) -> u32 {
    match value {
        HANDLE_UNDEFINED => JS_TYPE_UNDEFINED,
        0 | HANDLE_NULL => JS_TYPE_NULL,
        HANDLE_FALSE | HANDLE_TRUE => JS_TYPE_BOOLEAN,
        other if (other & 1) == 0 => JS_TYPE_OBJECT,
        _ => runtime::with_context(context, |_raw_context, _raw_runtime, group| unsafe {
            let resolved = runtime::resolve_value(group, value);
            if quickjs::JS_IsUndefined(resolved) {
                JS_TYPE_UNDEFINED
            } else if quickjs::JS_IsNull(resolved) {
                JS_TYPE_NULL
            } else if quickjs::JS_IsBool(resolved) {
                JS_TYPE_BOOLEAN
            } else if quickjs::JS_IsNumber(resolved) || quickjs::JS_IsBigInt(resolved) {
                JS_TYPE_NUMBER
            } else if quickjs::JS_IsString(resolved) {
                JS_TYPE_STRING
            } else if quickjs::JS_IsSymbol(resolved) {
                JS_TYPE_SYMBOL
            } else if quickjs::JS_IsObject(resolved) {
                JS_TYPE_OBJECT
            } else {
                JS_TYPE_UNDEFINED
            }
        })
        .unwrap_or(JS_TYPE_UNDEFINED),
    }
}

extern "C" fn value_is_undefined(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_UNDEFINED
}

extern "C" fn value_is_null(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_NULL
}

extern "C" fn value_is_boolean(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_BOOLEAN
}

extern "C" fn value_is_number(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_NUMBER
}

extern "C" fn value_is_string(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_STRING
}

extern "C" fn value_is_symbol(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_SYMBOL
}

extern "C" fn value_is_object(context: ContextHandle, value: ValueHandle) -> bool {
    value_get_type(context, value) == JS_TYPE_OBJECT
}

extern "C" fn value_is_object_of_class(
    context: ContextHandle,
    value: ValueHandle,
    class_handle: JavaScriptClassHandle,
) -> bool {
    if value == 0 || (value & 1) != 0 || class_handle == 0 {
        return false;
    }
    runtime::with_context(context, |_raw_context, _raw_runtime, _group| {
        classes::object_is_instance_of_class(value, class_handle)
    })
    .unwrap_or(false)
}

extern "C" fn value_is_array(context: ContextHandle, value: ValueHandle) -> bool {
    if value == 0 || (value & 1) != 0 {
        return false;
    }
    runtime::with_context(context, |_raw_context, _raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        quickjs::JS_IsArray(resolved)
    })
    .unwrap_or(false)
}

extern "C" fn value_is_date(context: ContextHandle, value: ValueHandle) -> bool {
    if value == 0 || (value & 1) != 0 {
        return false;
    }
    runtime::with_context(context, |_raw_context, _raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        quickjs::JS_IsDate(resolved)
    })
    .unwrap_or(false)
}

extern "C" fn value_is_equal(
    context: ContextHandle,
    first: ValueHandle,
    second: ValueHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let left = runtime::resolve_value(group, first);
        let right = runtime::resolve_value(group, second);
        let outcome = quickjs::JS_IsEqual(raw_context, left, right);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn value_is_strict_equal(context: ContextHandle, first: ValueHandle, second: ValueHandle) -> bool {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let left = runtime::resolve_value(group, first);
        let right = runtime::resolve_value(group, second);
        quickjs::JS_IsStrictEqual(raw_context, left, right)
    })
    .unwrap_or(false)
}

extern "C" fn value_is_instance_of_constructor(
    context: ContextHandle,
    value: ValueHandle,
    constructor: ObjectHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    if constructor == 0 || (constructor & 1) != 0 {
        return false;
    }
    if let Some(custom_result) = classes::try_custom_has_instance(context, constructor, value, exception_out) {
        return custom_result;
    }
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let candidate = runtime::resolve_value(group, value);
        let ctor = runtime::resolve_value(group, constructor);
        let outcome = quickjs::JS_IsInstanceOf(raw_context, candidate, ctor);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn value_make_undefined(_context: ContextHandle) -> ValueHandle {
    HANDLE_UNDEFINED
}

extern "C" fn value_make_null(_context: ContextHandle) -> ValueHandle {
    HANDLE_NULL
}

extern "C" fn value_make_boolean(_context: ContextHandle, boolean: bool) -> ValueHandle {
    if boolean {
        HANDLE_TRUE
    } else {
        HANDLE_FALSE
    }
}

extern "C" fn value_make_number(context: ContextHandle, number: f64) -> ValueHandle {
    runtime::with_context(context, |_raw_context, raw_runtime, group| unsafe {
        let created = quickjs::JS_NewFloat64(number);
        runtime::expose_owned_value(raw_runtime, group, created)
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn value_make_string(context: ContextHandle, string_handle: JavaScriptStringHandle) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let units = strings::utf16_units(string_handle);
        let created = quickjs::JS_NewStringUTF16(raw_context, units.as_ptr(), units.len() as quickjs::size_t);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn value_make_symbol(context: ContextHandle, description: JavaScriptStringHandle) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let created = if description == 0 {
            quickjs::JS_NewSymbol(raw_context, std::ptr::null(), false)
        } else {
            let text = strings::to_rust_string(description);
            let raw_text = CString::new(text.replace('\0', "")).unwrap_or_default();
            quickjs::JS_NewSymbol(raw_context, raw_text.as_ptr(), false)
        };
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn value_make_from_json_string(context: ContextHandle, json_string: JavaScriptStringHandle) -> ValueHandle {
    if json_string == 0 {
        return 0;
    }
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let text = strings::to_rust_string(json_string);
        let raw_text = match CString::new(text) {
            Ok(valid) => valid,
            Err(_) => return 0,
        };
        let filename = c"<json>";
        let parsed = quickjs::JS_ParseJSON(
            raw_context,
            raw_text.as_ptr(),
            raw_text.as_bytes().len() as quickjs::size_t,
            filename.as_ptr(),
        );
        if quickjs::JS_IsException(parsed) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, parsed)
        }
    })
    .unwrap_or(0)
}

extern "C" fn value_create_json_string(
    context: ContextHandle,
    value: ValueHandle,
    indent: u32,
    exception_out: *mut ValueHandle,
) -> JavaScriptStringHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, value);
        let space = if indent == 0 {
            quickjs::JS_UNDEFINED
        } else {
            quickjs::JS_MKVAL(quickjs::JS_TAG_INT, indent.min(MAX_JSON_INDENT) as i32)
        };
        let encoded = quickjs::JS_JSONStringify(raw_context, target, quickjs::JS_UNDEFINED, space);
        if quickjs::JS_IsException(encoded) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return 0;
        }
        if quickjs::JS_IsUndefined(encoded) {
            return 0;
        }
        let mut length: quickjs::size_t = 0;
        let units_pointer = quickjs::JS_ToCStringLenUTF16(raw_context, &mut length, encoded);
        let handle = if units_pointer.is_null() {
            0
        } else {
            let slice = std::slice::from_raw_parts(units_pointer, length as usize);
            let result = strings::make_from_units(slice.to_vec());
            quickjs::JS_FreeCStringUTF16(raw_context, units_pointer);
            result
        };
        quickjs::JS_FreeValue(raw_context, encoded);
        handle
    })
    .unwrap_or(0)
}

extern "C" fn value_to_boolean(context: ContextHandle, value: ValueHandle) -> bool {
    match value {
        0 | HANDLE_UNDEFINED | HANDLE_NULL | HANDLE_FALSE => false,
        HANDLE_TRUE => true,
        _ => runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
            let resolved = runtime::resolve_value(group, value);
            let outcome = quickjs::JS_ToBool(raw_context, resolved);
            if outcome < 0 {
                let discarded = quickjs::JS_GetException(raw_context);
                quickjs::JS_FreeValue(raw_context, discarded);
                false
            } else {
                outcome != 0
            }
        })
        .unwrap_or(false),
    }
}

extern "C" fn value_to_number(context: ContextHandle, value: ValueHandle, exception_out: *mut ValueHandle) -> f64 {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        let mut number: f64 = f64::NAN;
        if quickjs::JS_ToFloat64(raw_context, &mut number, resolved) < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            f64::NAN
        } else {
            number
        }
    })
    .unwrap_or(f64::NAN)
}

extern "C" fn value_to_string_copy(
    context: ContextHandle,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) -> JavaScriptStringHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        let mut length: quickjs::size_t = 0;
        let units_pointer = quickjs::JS_ToCStringLenUTF16(raw_context, &mut length, resolved);
        if units_pointer.is_null() {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return 0;
        }
        let slice = std::slice::from_raw_parts(units_pointer, length as usize);
        let handle = strings::make_from_units(slice.to_vec());
        quickjs::JS_FreeCStringUTF16(raw_context, units_pointer);
        handle
    })
    .unwrap_or(0)
}

extern "C" fn value_to_object(
    context: ContextHandle,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        if quickjs::JS_IsObject(resolved) {
            return quickjs::JS_VALUE_GET_PTR(resolved) as ObjectHandle;
        }
        let boxed = quickjs::JS_ToObject(raw_context, resolved);
        if quickjs::JS_IsException(boxed) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, boxed)
        }
    })
    .unwrap_or(0)
}

extern "C" fn value_protect(context: ContextHandle, value: ValueHandle) {
    let _ = runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        runtime::protect_value(raw_context, group, value);
    });
}

extern "C" fn value_unprotect(context: ContextHandle, value: ValueHandle) {
    let _ = runtime::with_context(context, |_raw_context, _raw_runtime, group| {
        runtime::unprotect_value(group, value);
    });
}
