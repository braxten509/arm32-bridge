//! Prototype static-member installation, symbol hooks, and native callback function objects.
//!
//! Used by `super::{classes, objects}` to build class prototypes with `staticFunctions`,
//! `staticValues`, `Symbol.toPrimitive`, and `Symbol.hasInstance`, and to create QuickJS callable
//! objects for `JSObjectMakeFunctionWithCallback`.
//!
//! Uses `rquickjs_sys` and `super::{class_exotic, classes, runtime, strings, values}`.
//!
//! Main parts, in order: closure payload structs, prototype and member builders, callback-function
//! wrapper class helpers, static getter/setter/symbol closure trampolines, and the ordinary
//! primitive conversion used when a class declines to convert.

use std::ffi::{c_int, c_void, CString};

use rquickjs_sys as quickjs;

use super::class_exotic::throw_jsc_exception;
use super::classes::{
    self, CallAsFunctionCallback, ClassRecord, ConvertToTypeCallback, GetPropertyCallback, HasInstanceCallback,
    JavaScriptClassHandle, SetPropertyCallback, CLASS_ATTRIBUTE_NO_AUTOMATIC_PROTOTYPE, PROPERTY_ATTRIBUTE_DONT_DELETE,
    PROPERTY_ATTRIBUTE_DONT_ENUM, PROPERTY_ATTRIBUTE_READ_ONLY,
};
use super::runtime::{self, ContextGroup, ObjectHandle, ValueHandle, HANDLE_UNDEFINED};
use super::strings::{self, JavaScriptStringHandle};
use super::values::{JS_TYPE_NUMBER, JS_TYPE_STRING};

struct FunctionWrapperData {
    callback: CallAsFunctionCallback,
}

struct GetterClosureData {
    callback: GetPropertyCallback,
    property_name: JavaScriptStringHandle,
}

struct SetterClosureData {
    callback: SetPropertyCallback,
    property_name: JavaScriptStringHandle,
}

struct ConvertClosureData {
    callback: ConvertToTypeCallback,
}

struct HasInstanceClosureData {
    callback: HasInstanceCallback,
}

/// Creates a callable QuickJS object invoking `callback` with its own `ObjectHandle` as `function`.
pub(super) unsafe fn create_callback_function(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    name: &str,
    callback: CallAsFunctionCallback,
) -> quickjs::JSValue {
    let class_id = ensure_function_wrapper_class(raw_runtime, group);
    let function_proto = quickjs::JS_GetFunctionProto(raw_context);
    let created = quickjs::JS_NewObjectProtoClass(raw_context, function_proto, class_id);
    quickjs::JS_FreeValue(raw_context, function_proto);
    if quickjs::JS_IsException(created) {
        return created;
    }
    let opaque = Box::into_raw(Box::new(FunctionWrapperData { callback })) as *mut c_void;
    quickjs::JS_SetOpaque(created, opaque);
    if !name.is_empty() {
        let name_units: Vec<u16> = name.encode_utf16().collect();
        let name_value =
            quickjs::JS_NewStringUTF16(raw_context, name_units.as_ptr(), name_units.len() as quickjs::size_t);
        if !quickjs::JS_IsException(name_value) {
            let name_atom = quickjs::JS_NewAtom(raw_context, c"name".as_ptr());
            quickjs::JS_DefinePropertyValue(
                raw_context,
                created,
                name_atom,
                name_value,
                quickjs::JS_PROP_CONFIGURABLE as c_int,
            );
            quickjs::JS_FreeAtom(raw_context, name_atom);
        }
    }
    created
}

/// The class's prototype in this context, built on first use and then shared by every instance.
///
/// A class without an automatic prototype uses its parent's, or `Object.prototype`.
pub(super) unsafe fn class_prototype(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    class_handle: JavaScriptClassHandle,
) -> quickjs::JSValue {
    let class_id = classes::ensure_class_registered(raw_runtime, group, class_handle);
    let cached = quickjs::JS_GetClassProto(raw_context, class_id);
    if quickjs::JS_IsObject(cached) {
        return cached;
    }
    quickjs::JS_FreeValue(raw_context, cached);
    let record = &*(class_handle as *const ClassRecord);
    let parent_prototype = if record.parent_class != 0 {
        class_prototype(raw_context, raw_runtime, group, record.parent_class)
    } else {
        object_prototype(raw_context)
    };
    let prototype = if record.attributes & CLASS_ATTRIBUTE_NO_AUTOMATIC_PROTOTYPE != 0 {
        parent_prototype
    } else {
        let created = quickjs::JS_NewObjectProto(raw_context, parent_prototype);
        quickjs::JS_FreeValue(raw_context, parent_prototype);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            return object_prototype(raw_context);
        }
        install_static_members(raw_context, raw_runtime, group, created, record);
        created
    };
    quickjs::JS_SetClassProto(raw_context, class_id, quickjs::JS_DupValue(raw_context, prototype));
    prototype
}

/// The context's `Object.prototype`, owned by the caller.
pub(super) unsafe fn object_prototype(raw_context: *mut quickjs::JSContext) -> quickjs::JSValue {
    let probe = quickjs::JS_NewObject(raw_context);
    let prototype = quickjs::JS_GetPrototype(raw_context, probe);
    quickjs::JS_FreeValue(raw_context, probe);
    prototype
}

/// Installs static functions, static values, and symbol hooks for every class in `chain`.
pub(super) unsafe fn install_chain_static_members(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    target: quickjs::JSValue,
    chain: &[JavaScriptClassHandle],
) {
    for &entry in chain.iter().rev() {
        let record = &*(entry as *const ClassRecord);
        install_static_members(raw_context, raw_runtime, group, target, record);
    }
}

unsafe fn ensure_function_wrapper_class(
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
) -> quickjs::JSClassID {
    let existing = runtime::function_wrapper_class_id(group);
    if existing != 0 {
        return existing;
    }
    let mut class_id: quickjs::JSClassID = 0;
    quickjs::JS_NewClassID(raw_runtime, &mut class_id);
    let definition = quickjs::JSClassDef {
        class_name: c"JSCFunctionCallback".as_ptr(),
        finalizer: Some(finalize_function_wrapper),
        gc_mark: None,
        call: Some(trampoline_function_wrapper_call),
        exotic: std::ptr::null_mut(),
    };
    quickjs::JS_NewClass(raw_runtime, class_id, &definition);
    runtime::set_function_wrapper_class_id(group, class_id);
    class_id
}

unsafe fn install_static_members(
    raw_context: *mut quickjs::JSContext,
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    target: quickjs::JSValue,
    record: &ClassRecord,
) {
    for static_function in &record.static_functions {
        if let Some(callback) = static_function.call_as_function {
            let function_value =
                create_callback_function(raw_context, raw_runtime, group, &static_function.name, callback);
            if !quickjs::JS_IsException(function_value) {
                let raw_name = CString::new(static_function.name.replace('\0', "")).unwrap_or_default();
                let atom = quickjs::JS_NewAtom(raw_context, raw_name.as_ptr());
                let flags = classes::quickjs_property_flags(static_function.attributes);
                quickjs::JS_DefinePropertyValue(raw_context, target, atom, function_value, flags);
                quickjs::JS_FreeAtom(raw_context, atom);
            }
        }
    }
    for static_value in &record.static_values {
        let raw_name = CString::new(static_value.name.replace('\0', "")).unwrap_or_default();
        let atom = quickjs::JS_NewAtom(raw_context, raw_name.as_ptr());
        let getter = match static_value.get_property {
            Some(callback) => {
                let opaque = Box::into_raw(Box::new(GetterClosureData {
                    callback,
                    property_name: strings::make_from_text(&static_value.name),
                })) as *mut c_void;
                quickjs::JS_NewCClosure(
                    raw_context,
                    Some(trampoline_static_getter),
                    raw_name.as_ptr(),
                    Some(finalize_getter_closure),
                    0,
                    0,
                    opaque,
                )
            }
            None => quickjs::JS_UNDEFINED,
        };
        let setter = match static_value.set_property {
            Some(callback) if static_value.attributes & PROPERTY_ATTRIBUTE_READ_ONLY == 0 => {
                let opaque = Box::into_raw(Box::new(SetterClosureData {
                    callback,
                    property_name: strings::make_from_text(&static_value.name),
                })) as *mut c_void;
                quickjs::JS_NewCClosure(
                    raw_context,
                    Some(trampoline_static_setter),
                    raw_name.as_ptr(),
                    Some(finalize_setter_closure),
                    1,
                    0,
                    opaque,
                )
            }
            _ => quickjs::JS_UNDEFINED,
        };
        let mut flags = quickjs::JS_PROP_HAS_GET as c_int;
        if !quickjs::JS_IsUndefined(setter) {
            flags |= quickjs::JS_PROP_HAS_SET as c_int;
        }
        if static_value.attributes & PROPERTY_ATTRIBUTE_DONT_ENUM == 0 {
            flags |= (quickjs::JS_PROP_ENUMERABLE | quickjs::JS_PROP_HAS_ENUMERABLE) as c_int;
        } else {
            flags |= quickjs::JS_PROP_HAS_ENUMERABLE as c_int;
        }
        if static_value.attributes & PROPERTY_ATTRIBUTE_DONT_DELETE == 0 {
            flags |= (quickjs::JS_PROP_CONFIGURABLE | quickjs::JS_PROP_HAS_CONFIGURABLE) as c_int;
        } else {
            flags |= quickjs::JS_PROP_HAS_CONFIGURABLE as c_int;
        }
        quickjs::JS_DefineProperty(raw_context, target, atom, quickjs::JS_UNDEFINED, getter, setter, flags);
        quickjs::JS_FreeValue(raw_context, getter);
        quickjs::JS_FreeValue(raw_context, setter);
        quickjs::JS_FreeAtom(raw_context, atom);
    }
    if let Some(convert_callback) = record.convert_to_type {
        install_symbol_method(
            raw_context,
            target,
            "toPrimitive",
            Some(trampoline_to_primitive),
            Some(finalize_convert_closure),
            Box::into_raw(Box::new(ConvertClosureData {
                callback: convert_callback,
            })) as *mut c_void,
        );
    }
    if let Some(instance_callback) = record.has_instance {
        install_symbol_method(
            raw_context,
            target,
            "hasInstance",
            Some(trampoline_has_instance),
            Some(finalize_has_instance_closure),
            Box::into_raw(Box::new(HasInstanceClosureData {
                callback: instance_callback,
            })) as *mut c_void,
        );
    }
}

unsafe fn install_symbol_method(
    raw_context: *mut quickjs::JSContext,
    target: quickjs::JSValue,
    symbol_property: &str,
    handler: quickjs::JSCClosure,
    finalizer: quickjs::JSCClosureFinalizerFunc,
    opaque: *mut c_void,
) {
    let global = quickjs::JS_GetGlobalObject(raw_context);
    let symbol_constructor = quickjs::JS_GetPropertyStr(raw_context, global, c"Symbol".as_ptr());
    let property_cstring = CString::new(symbol_property).unwrap_or_default();
    let symbol_value = quickjs::JS_GetPropertyStr(raw_context, symbol_constructor, property_cstring.as_ptr());
    if quickjs::JS_IsSymbol(symbol_value) {
        let atom = quickjs::JS_ValueToAtom(raw_context, symbol_value);
        let closure = quickjs::JS_NewCClosure(raw_context, handler, property_cstring.as_ptr(), finalizer, 1, 0, opaque);
        if !quickjs::JS_IsException(closure) {
            quickjs::JS_DefinePropertyValue(
                raw_context,
                target,
                atom,
                closure,
                (quickjs::JS_PROP_CONFIGURABLE | quickjs::JS_PROP_WRITABLE) as c_int,
            );
        }
        quickjs::JS_FreeAtom(raw_context, atom);
    } else if let Some(drop_opaque) = finalizer {
        drop_opaque(opaque);
    }
    quickjs::JS_FreeValue(raw_context, symbol_value);
    quickjs::JS_FreeValue(raw_context, symbol_constructor);
    quickjs::JS_FreeValue(raw_context, global);
}

unsafe extern "C" fn trampoline_function_wrapper_call(
    raw_context: *mut quickjs::JSContext,
    function_object: quickjs::JSValue,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _flags: c_int,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return quickjs::JS_UNDEFINED;
    }
    let group = &*(group_handle as *const ContextGroup);
    let class_id = runtime::function_wrapper_class_id(group);
    let opaque = quickjs::JS_GetOpaque(function_object, class_id);
    if opaque.is_null() {
        return quickjs::JS_UNDEFINED;
    }
    let callback = (*(opaque as *const FunctionWrapperData)).callback;
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let function_handle = quickjs::JS_VALUE_GET_PTR(function_object) as ObjectHandle;
    let this_handle = if quickjs::JS_IsObject(this_value) {
        quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle
    } else {
        runtime::global_object_of(context_handle)
    };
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
    let (result_handle, exception) = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut exception: ValueHandle = 0;
        let returned = callback(
            context_handle,
            function_handle,
            this_handle,
            count,
            argument_handles.as_ptr(),
            &mut exception,
        );
        (returned, exception)
    });
    let output = if exception != 0 {
        throw_jsc_exception(raw_context, group, exception)
    } else if result_handle == 0 {
        quickjs::JS_UNDEFINED
    } else {
        runtime::duplicate_value(raw_context, group, result_handle)
    };
    runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
    output
}

unsafe extern "C" fn finalize_function_wrapper(_raw_runtime: *mut quickjs::JSRuntime, value: quickjs::JSValue) {
    let mut class_id: quickjs::JSClassID = 0;
    let opaque = quickjs::JS_GetAnyOpaque(value, &mut class_id);
    if !opaque.is_null() {
        drop(Box::from_raw(opaque as *mut FunctionWrapperData));
    }
}

unsafe extern "C" fn trampoline_static_getter(
    raw_context: *mut quickjs::JSContext,
    this_value: quickjs::JSValue,
    _argument_count: c_int,
    _arguments: *mut quickjs::JSValue,
    _magic: c_int,
    opaque: *mut c_void,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 || opaque.is_null() {
        return quickjs::JS_UNDEFINED;
    }
    let data = &*(opaque as *const GetterClosureData);
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let this_handle = if quickjs::JS_IsObject(this_value) {
        quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle
    } else {
        runtime::global_object_of(context_handle)
    };
    let (result_handle, exception) = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut exception: ValueHandle = 0;
        let returned = (data.callback)(context_handle, this_handle, data.property_name, &mut exception);
        (returned, exception)
    });
    if exception != 0 {
        throw_jsc_exception(raw_context, group, exception)
    } else if result_handle == 0 {
        quickjs::JS_UNDEFINED
    } else {
        runtime::duplicate_value(raw_context, group, result_handle)
    }
}

unsafe extern "C" fn finalize_getter_closure(opaque: *mut c_void) {
    if !opaque.is_null() {
        let data = Box::from_raw(opaque as *mut GetterClosureData);
        strings::release_string(data.property_name);
    }
}

unsafe extern "C" fn trampoline_static_setter(
    raw_context: *mut quickjs::JSContext,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _magic: c_int,
    opaque: *mut c_void,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 || opaque.is_null() {
        return quickjs::JS_UNDEFINED;
    }
    let data = &*(opaque as *const SetterClosureData);
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let this_handle = if quickjs::JS_IsObject(this_value) {
        quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle
    } else {
        runtime::global_object_of(context_handle)
    };
    let mut frame_handles = Vec::new();
    let incoming = if argument_count > 0 {
        runtime::expose_callback_argument(raw_context, group, *arguments, &mut frame_handles)
    } else {
        HANDLE_UNDEFINED
    };
    let exception = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut exception: ValueHandle = 0;
        let _ = (data.callback)(
            context_handle,
            this_handle,
            data.property_name,
            incoming,
            &mut exception,
        );
        exception
    });
    let output = if exception != 0 {
        throw_jsc_exception(raw_context, group, exception)
    } else {
        quickjs::JS_UNDEFINED
    };
    runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
    output
}

unsafe extern "C" fn finalize_setter_closure(opaque: *mut c_void) {
    if !opaque.is_null() {
        let data = Box::from_raw(opaque as *mut SetterClosureData);
        strings::release_string(data.property_name);
    }
}

unsafe extern "C" fn trampoline_to_primitive(
    raw_context: *mut quickjs::JSContext,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _magic: c_int,
    opaque: *mut c_void,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 || opaque.is_null() || !quickjs::JS_IsObject(this_value) {
        return quickjs::JS_UNDEFINED;
    }
    let callback = (*(opaque as *const ConvertClosureData)).callback;
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let this_handle = quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle;
    let target_type = if argument_count > 0 && quickjs::JS_IsString(*arguments) {
        let hint_pointer = quickjs::JS_ToCString(raw_context, *arguments);
        let hint_text = strings::read_cstring(hint_pointer);
        if !hint_pointer.is_null() {
            quickjs::JS_FreeCString(raw_context, hint_pointer);
        }
        if hint_text == "string" {
            JS_TYPE_STRING
        } else {
            JS_TYPE_NUMBER
        }
    } else {
        JS_TYPE_NUMBER
    };
    let (converted, exception) = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut exception: ValueHandle = 0;
        let returned = callback(context_handle, this_handle, target_type, &mut exception);
        (returned, exception)
    });
    if exception != 0 {
        throw_jsc_exception(raw_context, group, exception)
    } else if converted == 0 {
        ordinary_primitive(raw_context, this_value, target_type == JS_TYPE_STRING)
    } else {
        runtime::duplicate_value(raw_context, group, converted)
    }
}

unsafe extern "C" fn finalize_convert_closure(opaque: *mut c_void) {
    if !opaque.is_null() {
        drop(Box::from_raw(opaque as *mut ConvertClosureData));
    }
}

unsafe extern "C" fn trampoline_has_instance(
    raw_context: *mut quickjs::JSContext,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _magic: c_int,
    opaque: *mut c_void,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 || opaque.is_null() || !quickjs::JS_IsObject(this_value) {
        return quickjs::JS_FALSE;
    }
    let callback = (*(opaque as *const HasInstanceClosureData)).callback;
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let constructor_handle = quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle;
    let mut frame_handles = Vec::new();
    let candidate = if argument_count > 0 {
        runtime::expose_callback_argument(raw_context, group, *arguments, &mut frame_handles)
    } else {
        HANDLE_UNDEFINED
    };
    let (matched, exception) = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut exception: ValueHandle = 0;
        let matched = callback(context_handle, constructor_handle, candidate, &mut exception);
        (matched, exception)
    });
    let output = if exception != 0 {
        throw_jsc_exception(raw_context, group, exception)
    } else if matched {
        quickjs::JS_TRUE
    } else {
        quickjs::JS_FALSE
    };
    runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
    output
}

unsafe extern "C" fn finalize_has_instance_closure(opaque: *mut c_void) {
    if !opaque.is_null() {
        drop(Box::from_raw(opaque as *mut HasInstanceClosureData));
    }
}

/// JavaScript's own object-to-primitive steps: `valueOf` and `toString` in the hinted order.
unsafe fn ordinary_primitive(
    raw_context: *mut quickjs::JSContext,
    object: quickjs::JSValue,
    prefer_string: bool,
) -> quickjs::JSValue {
    let order = if prefer_string {
        [c"toString", c"valueOf"]
    } else {
        [c"valueOf", c"toString"]
    };
    for name in order {
        let method = quickjs::JS_GetPropertyStr(raw_context, object, name.as_ptr());
        if quickjs::JS_IsException(method) {
            return method;
        }
        if quickjs::JS_IsFunction(raw_context, method) {
            let result = quickjs::JS_Call(raw_context, method, object, 0, std::ptr::null_mut());
            quickjs::JS_FreeValue(raw_context, method);
            if quickjs::JS_IsException(result) || !quickjs::JS_IsObject(result) {
                return result;
            }
            quickjs::JS_FreeValue(raw_context, result);
        } else {
            quickjs::JS_FreeValue(raw_context, method);
        }
    }
    quickjs::JS_ThrowTypeError(raw_context, c"cannot convert object to primitive value".as_ptr())
}
