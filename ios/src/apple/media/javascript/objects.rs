//! `JavaScriptCore` `JSObjectMake*`, private data, and function/constructor call C APIs.
//!
//! Used by `super::register` and sibling Objective-C modules (`context_api`, `value_api`,
//! `value_bridge`, `value_factories`) to construct JavaScript objects, arrays, dates, errors,
//! regular expressions, functions, and constructors, and to invoke callable objects.
//!
//! Uses `rquickjs_sys`, `super::{class_callbacks, classes, runtime, strings, values}`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: constructor closure payload, `register`, public sibling creation/call
//! helpers, builtin construction helper, C API object/call exports, and the name check for
//! functions built from source.

use std::ffi::{c_int, c_void};

use rquickjs_sys as quickjs;

use super::class_callbacks;
use super::classes::{self, CallAsConstructorCallback, CallAsFunctionCallback, JavaScriptClassHandle};
use super::runtime::{self, ContextHandle, ObjectHandle, ValueHandle};
use super::strings::{self, JavaScriptStringHandle};
use super::values;
use crate::loader::symbols::Registry;

struct ConstructorWrapperData {
    class_handle: JavaScriptClassHandle,
    callback: Option<CallAsConstructorCallback>,
}

/// Registers `JSObjectMake*`, private-data, and function/constructor call C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSObjectMake", object_make as usize);
    registry.function(
        "JSObjectMakeFunctionWithCallback",
        object_make_function_with_callback as usize,
    );
    registry.function("JSObjectMakeConstructor", object_make_constructor as usize);
    registry.function("JSObjectMakeArray", object_make_array as usize);
    registry.function("JSObjectMakeDate", object_make_date as usize);
    registry.function("JSObjectMakeError", object_make_error as usize);
    registry.function("JSObjectMakeRegExp", object_make_regexp as usize);
    registry.function("JSObjectMakeFunction", object_make_function as usize);
    registry.function("JSObjectGetPrivate", object_get_private as usize);
    registry.function("JSObjectSetPrivate", object_set_private as usize);
    registry.function("JSObjectIsFunction", object_is_function as usize);
    registry.function("JSObjectCallAsFunction", object_call_as_function as usize);
    registry.function("JSObjectIsConstructor", object_is_constructor as usize);
    registry.function("JSObjectCallAsConstructor", object_call_as_constructor as usize);
}

/// Creates a plain empty JavaScript object (`{}`) inside `context`.
pub(super) fn make_plain_object(context: ContextHandle) -> ObjectHandle {
    object_make(context, 0, 0)
}

/// Creates a JavaScript Array populated with `items`.
pub(super) fn make_array(
    context: ContextHandle,
    items: &[ValueHandle],
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    object_make_array(context, items.len(), items.as_ptr(), exception_out)
}

/// Creates a JavaScript `Date` from milliseconds since the Unix epoch.
pub(super) fn make_date_from_milliseconds(context: ContextHandle, milliseconds: f64) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let created = quickjs::JS_NewDate(raw_context, milliseconds);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

/// Creates a JavaScript `RegExp` from `pattern` and `flags`.
pub(super) fn make_regexp_from_text(
    context: ContextHandle,
    pattern: &str,
    flags: &str,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let pattern_value = values::make_string_value(context, pattern);
    let flags_value = values::make_string_value(context, flags);
    let arguments = [pattern_value, flags_value];
    object_make_regexp(context, arguments.len(), arguments.as_ptr(), exception_out)
}

/// Creates a JavaScript `Error` with `message`.
pub(super) fn make_error_from_message(
    context: ContextHandle,
    message: &str,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let message_value = values::make_string_value(context, message);
    let arguments = [message_value];
    object_make_error(context, arguments.len(), arguments.as_ptr(), exception_out)
}

/// Calls `function` with `this_object` and `arguments`.
pub(super) fn call_as_function(
    context: ContextHandle,
    function: ObjectHandle,
    this_object: ObjectHandle,
    arguments: &[ValueHandle],
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    object_call_as_function(
        context,
        function,
        this_object,
        arguments.len(),
        arguments.as_ptr(),
        exception_out,
    )
}

/// Invokes `constructor` with `new` and `arguments`.
pub(super) fn call_as_constructor(
    context: ContextHandle,
    constructor: ObjectHandle,
    arguments: &[ValueHandle],
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    object_call_as_constructor(context, constructor, arguments.len(), arguments.as_ptr(), exception_out)
}

unsafe fn construct_builtin(
    context: ContextHandle,
    builtin_name: &std::ffi::CStr,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| {
        let global = quickjs::JS_GetGlobalObject(raw_context);
        let constructor = quickjs::JS_GetPropertyStr(raw_context, global, builtin_name.as_ptr());
        let mut raw_arguments = Vec::with_capacity(argument_count);
        if argument_count > 0 && !arguments.is_null() {
            for i in 0..argument_count {
                raw_arguments.push(runtime::resolve_value(group, *arguments.add(i)));
            }
        }
        let created = quickjs::JS_CallConstructor(
            raw_context,
            constructor,
            raw_arguments.len() as c_int,
            raw_arguments.as_mut_ptr(),
        );
        quickjs::JS_FreeValue(raw_context, constructor);
        quickjs::JS_FreeValue(raw_context, global);
        if quickjs::JS_IsException(created) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

unsafe fn ensure_constructor_wrapper_class(
    raw_runtime: *mut quickjs::JSRuntime,
    group: &runtime::ContextGroup,
) -> quickjs::JSClassID {
    let existing = runtime::constructor_wrapper_class_id(group);
    if existing != 0 {
        return existing;
    }
    let mut class_id: quickjs::JSClassID = 0;
    quickjs::JS_NewClassID(raw_runtime, &mut class_id);
    let definition = quickjs::JSClassDef {
        class_name: c"JSCConstructorCallback".as_ptr(),
        finalizer: Some(finalize_constructor_wrapper),
        gc_mark: None,
        call: Some(trampoline_constructor_wrapper_call),
        exotic: std::ptr::null_mut(),
    };
    quickjs::JS_NewClass(raw_runtime, class_id, &definition);
    runtime::set_constructor_wrapper_class_id(group, class_id);
    class_id
}

unsafe extern "C" fn trampoline_constructor_wrapper_call(
    raw_context: *mut quickjs::JSContext,
    constructor_object: quickjs::JSValue,
    _this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _flags: c_int,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return quickjs::JS_UNDEFINED;
    }
    let group = &*(group_handle as *const runtime::ContextGroup);
    let class_id = runtime::constructor_wrapper_class_id(group);
    let opaque = quickjs::JS_GetOpaque(constructor_object, class_id);
    if opaque.is_null() {
        return quickjs::JS_UNDEFINED;
    }
    let data = &*(opaque as *const ConstructorWrapperData);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let constructor_handle = quickjs::JS_VALUE_GET_PTR(constructor_object) as ObjectHandle;
    let mut frame_handles = Vec::new();
    let count = argument_count.max(0) as usize;
    let mut argument_handles = Vec::with_capacity(count);
    for i in 0..count {
        argument_handles.push(runtime::expose_callback_argument(
            raw_context,
            group,
            *arguments.add(i),
            &mut frame_handles,
        ));
    }
    let (created, exception) = match data.callback {
        Some(callback) => runtime::run_without_group_lock(group, raw_runtime, || {
            let mut exception: ValueHandle = 0;
            let created = callback(
                context_handle,
                constructor_handle,
                count,
                argument_handles.as_ptr(),
                &mut exception,
            );
            (created, exception)
        }),
        None => {
            let class_handle = data.class_handle;
            let instance = runtime::run_without_group_lock(group, raw_runtime, || {
                classes::make_object_of_class(context_handle, class_handle, 0)
            });
            (instance, 0)
        }
    };
    let output = if exception != 0 {
        let thrown = runtime::duplicate_value(raw_context, group, exception);
        quickjs::JS_Throw(raw_context, thrown)
    } else if created == 0 {
        quickjs::JS_UNDEFINED
    } else {
        runtime::duplicate_value(raw_context, group, created)
    };
    runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
    output
}

unsafe extern "C" fn finalize_constructor_wrapper(_raw_runtime: *mut quickjs::JSRuntime, value: quickjs::JSValue) {
    let mut class_id: quickjs::JSClassID = 0;
    let opaque = quickjs::JS_GetAnyOpaque(value, &mut class_id);
    if !opaque.is_null() {
        let data = Box::from_raw(opaque as *mut ConstructorWrapperData);
        if data.class_handle != 0 {
            classes::release_class(data.class_handle);
        }
    }
}

extern "C" fn object_make(
    context: ContextHandle,
    class_handle: JavaScriptClassHandle,
    private_data: usize,
) -> ObjectHandle {
    classes::make_object_of_class(context, class_handle, private_data)
}

extern "C" fn object_make_function_with_callback(
    context: ContextHandle,
    name: JavaScriptStringHandle,
    callback: Option<CallAsFunctionCallback>,
) -> ObjectHandle {
    let Some(function_callback) = callback else {
        return object_make(context, 0, 0);
    };
    let name_text = strings::to_rust_string(name);
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let created =
            class_callbacks::create_callback_function(raw_context, raw_runtime, group, &name_text, function_callback);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_make_constructor(
    context: ContextHandle,
    class_handle: JavaScriptClassHandle,
    callback: Option<CallAsConstructorCallback>,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let wrapper_class_id = ensure_constructor_wrapper_class(raw_runtime, group);
        let function_proto = quickjs::JS_GetFunctionProto(raw_context);
        let constructor = quickjs::JS_NewObjectProtoClass(raw_context, function_proto, wrapper_class_id);
        quickjs::JS_FreeValue(raw_context, function_proto);
        if quickjs::JS_IsException(constructor) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            return 0;
        }
        if class_handle != 0 {
            classes::retain_class(class_handle);
        }
        let opaque = Box::into_raw(Box::new(ConstructorWrapperData { class_handle, callback })) as *mut c_void;
        quickjs::JS_SetOpaque(constructor, opaque);
        quickjs::JS_SetConstructorBit(raw_context, constructor, true);
        // `prototype` is the class's own, so that instances pass `instanceof`.
        let prototype = if class_handle != 0 {
            class_callbacks::class_prototype(raw_context, raw_runtime, group, class_handle)
        } else {
            class_callbacks::object_prototype(raw_context)
        };
        let atom = quickjs::JS_NewAtom(raw_context, c"prototype".as_ptr());
        quickjs::JS_DefinePropertyValue(raw_context, constructor, atom, prototype, 0);
        quickjs::JS_FreeAtom(raw_context, atom);
        runtime::expose_owned_value(raw_runtime, group, constructor)
    })
    .unwrap_or(0)
}

extern "C" fn object_make_array(
    context: ContextHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let array = quickjs::JS_NewArray(raw_context);
        if quickjs::JS_IsException(array) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return 0;
        }
        if argument_count > 0 && !arguments.is_null() {
            for i in 0..argument_count {
                let item = runtime::duplicate_value(raw_context, group, *arguments.add(i));
                if quickjs::JS_SetPropertyUint32(raw_context, array, i as u32, item) < 0 {
                    runtime::record_exception(raw_context, raw_runtime, group, exception_out);
                    quickjs::JS_FreeValue(raw_context, array);
                    return 0;
                }
            }
        }
        runtime::expose_owned_value(raw_runtime, group, array)
    })
    .unwrap_or(0)
}

extern "C" fn object_make_date(
    context: ContextHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    unsafe { construct_builtin(context, c"Date", argument_count, arguments, exception_out) }
}

extern "C" fn object_make_error(
    context: ContextHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    unsafe { construct_builtin(context, c"Error", argument_count, arguments, exception_out) }
}

extern "C" fn object_make_regexp(
    context: ContextHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    unsafe { construct_builtin(context, c"RegExp", argument_count, arguments, exception_out) }
}

extern "C" fn object_make_function(
    context: ContextHandle,
    name: JavaScriptStringHandle,
    parameter_count: u32,
    parameter_names: *const JavaScriptStringHandle,
    body: JavaScriptStringHandle,
    source_url: JavaScriptStringHandle,
    starting_line_number: i32,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let function_name = strings::to_rust_string(name);
    let mut parameters = Vec::with_capacity(parameter_count as usize);
    if parameter_count > 0 && !parameter_names.is_null() {
        for i in 0..parameter_count as usize {
            parameters.push(strings::to_rust_string(unsafe { *parameter_names.add(i) }));
        }
    }
    let body_text = strings::to_rust_string(body);
    let written_name = if is_identifier(&function_name) {
        function_name.as_str()
    } else {
        "anonymous"
    };
    // The body starts on the first line, so that error line numbers match the caller's.
    let source = format!(
        "(function {written_name}({}) {{ {body_text}\n}})",
        parameters.join(", ")
    );
    let url_text = strings::to_rust_string(source_url);
    runtime::evaluate_script_text(
        context,
        &source,
        0,
        &url_text,
        starting_line_number.max(1),
        exception_out,
    )
}

extern "C" fn object_get_private(object: ObjectHandle) -> usize {
    classes::get_private_data(object)
}

extern "C" fn object_set_private(object: ObjectHandle, data: usize) -> bool {
    classes::set_private_data(object, data)
}

extern "C" fn object_is_function(context: ContextHandle, object: ObjectHandle) -> bool {
    if object == 0 || (object & 1) != 0 {
        return false;
    }
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        quickjs::JS_IsFunction(raw_context, target)
    })
    .unwrap_or(false)
}

extern "C" fn object_call_as_function(
    context: ContextHandle,
    object: ObjectHandle,
    this_object: ObjectHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let function = runtime::resolve_value(group, object);
        let receiver = if this_object != 0 {
            runtime::resolve_value(group, this_object)
        } else {
            quickjs::JS_UNDEFINED
        };
        let mut raw_arguments = Vec::with_capacity(argument_count);
        if argument_count > 0 && !arguments.is_null() {
            for i in 0..argument_count {
                raw_arguments.push(runtime::resolve_value(group, *arguments.add(i)));
            }
        }
        let result = quickjs::JS_Call(
            raw_context,
            function,
            receiver,
            raw_arguments.len() as c_int,
            raw_arguments.as_mut_ptr(),
        );
        if quickjs::JS_IsException(result) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, result)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_is_constructor(context: ContextHandle, object: ObjectHandle) -> bool {
    if object == 0 || (object & 1) != 0 {
        return false;
    }
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        quickjs::JS_IsConstructor(raw_context, target)
    })
    .unwrap_or(false)
}

extern "C" fn object_call_as_constructor(
    context: ContextHandle,
    object: ObjectHandle,
    argument_count: usize,
    arguments: *const ValueHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let constructor = runtime::resolve_value(group, object);
        let mut raw_arguments = Vec::with_capacity(argument_count);
        if argument_count > 0 && !arguments.is_null() {
            for i in 0..argument_count {
                raw_arguments.push(runtime::resolve_value(group, *arguments.add(i)));
            }
        }
        let result = quickjs::JS_CallConstructor(
            raw_context,
            constructor,
            raw_arguments.len() as c_int,
            raw_arguments.as_mut_ptr(),
        );
        if quickjs::JS_IsException(result) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, result)
        }
    })
    .unwrap_or(0)
}

fn is_identifier(name: &str) -> bool {
    let plain = |character: char| character.is_alphabetic() || character == '_' || character == '$';
    name.starts_with(plain) && name.chars().all(|character| plain(character) || character.is_numeric())
}
