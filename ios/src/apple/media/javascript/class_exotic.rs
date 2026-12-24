//! QuickJS exotic property interceptors, class finalizer, and call/constructor trampolines.
//!
//! Used by `super::classes` when registering a `JSClassRef` in QuickJS so custom classes can
//! intercept `hasProperty`, `getProperty`, `setProperty`, `deleteProperty`, `getPropertyNames`,
//! `callAsFunction`, `callAsConstructor`, and `finalize`.
//!
//! Uses `rquickjs_sys` and `super::{classes, runtime, strings}`.
//!
//! Main parts, in order: class finalizer and call trampolines, the method table builder, exotic
//! property trampolines, and ordinary-assignment and atom/exception conversion helpers.

use std::ffi::{c_char, c_int};
use std::sync::OnceLock;

use rquickjs_sys as quickjs;

use super::classes::{self, ClassRecord};
use super::runtime::{self, ContextGroup, ObjectHandle, ValueHandle, HANDLE_UNDEFINED};
use super::strings;

/// QuickJS finalizer: queues the `JSClassDefinition::finalize` chain until the lock is free.
pub(super) unsafe extern "C" fn trampoline_class_finalizer(
    _raw_runtime: *mut quickjs::JSRuntime,
    value: quickjs::JSValue,
) {
    classes::queue_finalizers(quickjs::JS_VALUE_GET_PTR(value) as ObjectHandle);
}

/// QuickJS `JSClassCall` trampoline dispatching `callAsFunction` and `callAsConstructor`.
pub(super) unsafe extern "C" fn trampoline_class_call(
    raw_context: *mut quickjs::JSContext,
    function_object: quickjs::JSValue,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    flags: c_int,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return quickjs::JS_UNDEFINED;
    }
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let function_handle = quickjs::JS_VALUE_GET_PTR(function_object) as ObjectHandle;
    let class_handle = classes::object_table()
        .lock()
        .unwrap()
        .get(&function_handle)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle == 0 {
        return quickjs::JS_UNDEFINED;
    }
    let chain = classes::class_chain_child_to_parent(class_handle);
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
    let is_constructor_call = (flags & quickjs::JS_CALL_FLAG_CONSTRUCTOR as c_int) != 0;
    let (result_handle, exception) = if is_constructor_call {
        if let Some(constructor_callback) = chain
            .iter()
            .find_map(|&entry| (*(entry as *const ClassRecord)).call_as_constructor)
        {
            runtime::run_without_group_lock(group, raw_runtime, || {
                let mut exception: ValueHandle = 0;
                let returned = constructor_callback(
                    context_handle,
                    function_handle,
                    count,
                    argument_handles.as_ptr(),
                    &mut exception,
                );
                (returned, exception)
            })
        } else {
            (HANDLE_UNDEFINED, 0)
        }
    } else if let Some(call_callback) = chain
        .iter()
        .find_map(|&entry| (*(entry as *const ClassRecord)).call_as_function)
    {
        let this_handle = if quickjs::JS_IsObject(this_value) {
            quickjs::JS_VALUE_GET_PTR(this_value) as ObjectHandle
        } else {
            runtime::global_object_of(context_handle)
        };
        runtime::run_without_group_lock(group, raw_runtime, || {
            let mut exception: ValueHandle = 0;
            let returned = call_callback(
                context_handle,
                function_handle,
                this_handle,
                count,
                argument_handles.as_ptr(),
                &mut exception,
            );
            (returned, exception)
        })
    } else {
        (HANDLE_UNDEFINED, 0)
    };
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

/// Picks the permanent QuickJS method table for the interceptors a class chain has.
pub(super) fn method_table(
    get: bool,
    set: bool,
    delete: bool,
    names: bool,
) -> Option<&'static quickjs::JSClassExoticMethods> {
    static TABLES: OnceLock<[quickjs::JSClassExoticMethods; 16]> = OnceLock::new();
    let index = usize::from(get) | usize::from(set) << 1 | usize::from(delete) << 2 | usize::from(names) << 3;
    if index == 0 {
        return None;
    }
    let tables = TABLES.get_or_init(|| {
        std::array::from_fn(|wanted| quickjs::JSClassExoticMethods {
            get_own_property: (wanted & 1 != 0).then_some(trampoline_exotic_get_own_property),
            set_property: (wanted & 2 != 0).then_some(trampoline_exotic_set_property),
            delete_property: (wanted & 4 != 0).then_some(trampoline_exotic_delete_property),
            get_own_property_names: (wanted & 8 != 0).then_some(trampoline_exotic_property_names),
            define_own_property: None,
            has_property: None,
            get_property: None,
        })
    });
    Some(&tables[index])
}

/// QuickJS exotic `get_own_property` forwarding to `hasProperty` / `getProperty` callbacks.
pub(super) unsafe extern "C" fn trampoline_exotic_get_own_property(
    raw_context: *mut quickjs::JSContext,
    descriptor: *mut quickjs::JSPropertyDescriptor,
    object_value: quickjs::JSValue,
    property_atom: quickjs::JSAtom,
) -> c_int {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return 0;
    }
    let object_handle = quickjs::JS_VALUE_GET_PTR(object_value) as ObjectHandle;
    let class_handle = classes::object_table()
        .lock()
        .unwrap()
        .get(&object_handle)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle == 0 {
        return 0;
    }
    let Some(name_text) = atom_to_string(raw_context, property_atom) else {
        return 0;
    };
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let property_name = strings::make_from_text(&name_text);
    let chain = classes::class_chain_child_to_parent(class_handle);
    let descriptor_needed = !descriptor.is_null();
    let (status, returned_value, thrown_exception) = runtime::run_without_group_lock(group, raw_runtime, || {
        let mut claimed = false;
        for &entry in &chain {
            let record = &*(entry as *const ClassRecord);
            // A class with `hasProperty` is only asked for the value of what it says it has.
            if let Some(has_callback) = record.has_property {
                if !has_callback(context_handle, object_handle, property_name) {
                    continue;
                }
                if !descriptor_needed {
                    return (1, 0, 0);
                }
                claimed = true;
            }
            if let Some(get_callback) = record.get_property {
                let mut exception: ValueHandle = 0;
                let returned = get_callback(context_handle, object_handle, property_name, &mut exception);
                if exception != 0 {
                    return (-1, 0, exception);
                }
                if returned != 0 {
                    return (1, returned, 0);
                }
            }
        }
        (i32::from(claimed), 0, 0)
    });
    strings::release_string(property_name);
    if status < 0 {
        throw_jsc_exception(raw_context, group, thrown_exception);
        return -1;
    }
    if status > 0 && descriptor_needed {
        (*descriptor).flags = quickjs::JS_PROP_C_W_E as c_int;
        (*descriptor).value = if returned_value != 0 {
            runtime::duplicate_value(raw_context, group, returned_value)
        } else {
            quickjs::JS_UNDEFINED
        };
        (*descriptor).getter = quickjs::JS_UNDEFINED;
        (*descriptor).setter = quickjs::JS_UNDEFINED;
    }
    status
}

/// QuickJS exotic `set_property` forwarding to `setProperty` callbacks with own-property fallback.
pub(super) unsafe extern "C" fn trampoline_exotic_set_property(
    raw_context: *mut quickjs::JSContext,
    object_value: quickjs::JSValue,
    property_atom: quickjs::JSAtom,
    value: quickjs::JSValue,
    receiver: quickjs::JSValue,
    _flags: c_int,
) -> c_int {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return 0;
    }
    let object_handle = quickjs::JS_VALUE_GET_PTR(object_value) as ObjectHandle;
    let class_handle = classes::object_table()
        .lock()
        .unwrap()
        .get(&object_handle)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle != 0 {
        if let Some(name_text) = atom_to_string(raw_context, property_atom) {
            let group = &*(group_handle as *const ContextGroup);
            let raw_runtime = quickjs::JS_GetRuntime(raw_context);
            let property_name = strings::make_from_text(&name_text);
            let mut frame_handles = Vec::new();
            let value_handle = runtime::expose_callback_argument(raw_context, group, value, &mut frame_handles);
            let chain = classes::class_chain_child_to_parent(class_handle);
            let (handled, thrown) = runtime::run_without_group_lock(group, raw_runtime, || {
                for &entry in &chain {
                    if let Some(set_callback) = (*(entry as *const ClassRecord)).set_property {
                        let mut exception: ValueHandle = 0;
                        let did_handle = set_callback(
                            context_handle,
                            object_handle,
                            property_name,
                            value_handle,
                            &mut exception,
                        );
                        if exception != 0 {
                            return (false, exception);
                        }
                        if did_handle {
                            return (true, 0);
                        }
                    }
                }
                (false, 0)
            });
            runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
            strings::release_string(property_name);
            if thrown != 0 {
                throw_jsc_exception(raw_context, group, thrown);
                return -1;
            }
            if handled {
                return 1;
            }
        }
    }
    ordinary_set(raw_context, object_value, property_atom, value, receiver)
}

/// QuickJS exotic `delete_property` forwarding to `deleteProperty` callbacks.
pub(super) unsafe extern "C" fn trampoline_exotic_delete_property(
    raw_context: *mut quickjs::JSContext,
    object_value: quickjs::JSValue,
    property_atom: quickjs::JSAtom,
) -> c_int {
    // Only reached for a property the object does not itself hold, so whatever the callbacks
    // leave alone counts as deleted.
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return 1;
    }
    let object_handle = quickjs::JS_VALUE_GET_PTR(object_value) as ObjectHandle;
    let class_handle = classes::object_table()
        .lock()
        .unwrap()
        .get(&object_handle)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle == 0 {
        return 1;
    }
    let Some(name_text) = atom_to_string(raw_context, property_atom) else {
        return 1;
    };
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let property_name = strings::make_from_text(&name_text);
    let chain = classes::class_chain_child_to_parent(class_handle);
    let thrown = runtime::run_without_group_lock(group, raw_runtime, || {
        for &entry in &chain {
            if let Some(delete_callback) = (*(entry as *const ClassRecord)).delete_property {
                let mut exception: ValueHandle = 0;
                let did_delete = delete_callback(context_handle, object_handle, property_name, &mut exception);
                if exception != 0 || did_delete {
                    return exception;
                }
            }
        }
        0
    });
    strings::release_string(property_name);
    if thrown != 0 {
        throw_jsc_exception(raw_context, group, thrown);
        return -1;
    }
    1
}

/// QuickJS exotic `get_own_property_names` forwarding to `getPropertyNames` callbacks.
pub(super) unsafe extern "C" fn trampoline_exotic_property_names(
    raw_context: *mut quickjs::JSContext,
    table_out: *mut *mut quickjs::JSPropertyEnum,
    count_out: *mut u32,
    object_value: quickjs::JSValue,
) -> c_int {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    let object_handle = quickjs::JS_VALUE_GET_PTR(object_value) as ObjectHandle;
    let class_handle = classes::object_table()
        .lock()
        .unwrap()
        .get(&object_handle)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if context_handle == 0 || group_handle == 0 || class_handle == 0 {
        *table_out = std::ptr::null_mut();
        *count_out = 0;
        return 0;
    }
    let group = &*(group_handle as *const ContextGroup);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let chain = classes::class_chain_child_to_parent(class_handle);
    let (_, mut collected) = runtime::run_without_group_lock(group, raw_runtime, || {
        strings::with_property_name_accumulator(|accumulator| {
            for &entry in &chain {
                if let Some(names_callback) = (*(entry as *const ClassRecord)).get_property_names {
                    names_callback(context_handle, object_handle, accumulator);
                }
            }
        })
    });
    let mut seen = std::collections::HashSet::new();
    collected.retain(|name| seen.insert(name.clone()));
    if collected.is_empty() {
        *table_out = std::ptr::null_mut();
        *count_out = 0;
        return 0;
    }
    let byte_size = collected.len() * std::mem::size_of::<quickjs::JSPropertyEnum>();
    let buffer = quickjs::js_malloc(raw_context, byte_size as quickjs::size_t) as *mut quickjs::JSPropertyEnum;
    if buffer.is_null() {
        return -1;
    }
    for (i, name) in collected.iter().enumerate() {
        let atom = quickjs::JS_NewAtomLen(
            raw_context,
            name.as_ptr() as *const c_char,
            name.len() as quickjs::size_t,
        );
        *buffer.add(i) = quickjs::JSPropertyEnum {
            is_enumerable: true,
            atom,
        };
    }
    *table_out = buffer;
    *count_out = collected.len() as u32;
    0
}

/// Throws a `JSValueRef` exception into the active QuickJS context.
pub(super) unsafe fn throw_jsc_exception(
    raw_context: *mut quickjs::JSContext,
    group: &ContextGroup,
    exception_handle: ValueHandle,
) -> quickjs::JSValue {
    let thrown = runtime::duplicate_value(raw_context, group, exception_handle);
    quickjs::JS_Throw(raw_context, thrown)
}

/// An ordinary `[[Set]]` on `receiver` for a property `object_value` does not itself hold.
unsafe fn ordinary_set(
    raw_context: *mut quickjs::JSContext,
    object_value: quickjs::JSValue,
    property_atom: quickjs::JSAtom,
    value: quickjs::JSValue,
    receiver: quickjs::JSValue,
) -> c_int {
    let mut holder = quickjs::JS_GetPrototype(raw_context, object_value);
    while quickjs::JS_IsObject(holder) {
        let mut descriptor: quickjs::JSPropertyDescriptor = std::mem::zeroed();
        let found = quickjs::JS_GetOwnProperty(raw_context, &mut descriptor, holder, property_atom);
        if found < 0 {
            quickjs::JS_FreeValue(raw_context, holder);
            return -1;
        }
        if found > 0 {
            let flags = descriptor.flags as u32;
            let outcome = if flags & quickjs::JS_PROP_GETSET != 0 {
                if quickjs::JS_IsFunction(raw_context, descriptor.setter) {
                    let mut argument = value;
                    let result = quickjs::JS_Call(raw_context, descriptor.setter, receiver, 1, &mut argument);
                    let failed = quickjs::JS_IsException(result);
                    quickjs::JS_FreeValue(raw_context, result);
                    Some(if failed { -1 } else { 1 })
                } else {
                    Some(0)
                }
            } else {
                (flags & quickjs::JS_PROP_WRITABLE == 0).then_some(0)
            };
            quickjs::JS_FreeValue(raw_context, descriptor.value);
            quickjs::JS_FreeValue(raw_context, descriptor.getter);
            quickjs::JS_FreeValue(raw_context, descriptor.setter);
            if let Some(status) = outcome {
                quickjs::JS_FreeValue(raw_context, holder);
                return status;
            }
            break;
        }
        let next = quickjs::JS_GetPrototype(raw_context, holder);
        quickjs::JS_FreeValue(raw_context, holder);
        holder = next;
    }
    quickjs::JS_FreeValue(raw_context, holder);
    quickjs::JS_DefinePropertyValue(
        raw_context,
        receiver,
        property_atom,
        quickjs::JS_DupValue(raw_context, value),
        (quickjs::JS_PROP_C_W_E | quickjs::JS_PROP_NO_EXOTIC) as c_int,
    )
}

/// The name of a string or index atom; `None` for symbols, which class callbacks never see.
unsafe fn atom_to_string(raw_context: *mut quickjs::JSContext, atom: quickjs::JSAtom) -> Option<String> {
    let key = quickjs::JS_AtomToValue(raw_context, atom);
    let symbol = quickjs::JS_IsSymbol(key);
    quickjs::JS_FreeValue(raw_context, key);
    if symbol {
        return None;
    }
    let mut length: quickjs::size_t = 0;
    let bytes = quickjs::JS_AtomToCStringLen(raw_context, &mut length, atom);
    if bytes.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts(bytes as *const u8, length as usize);
    let text = String::from_utf8_lossy(slice).into_owned();
    quickjs::JS_FreeCString(raw_context, bytes);
    Some(text)
}
