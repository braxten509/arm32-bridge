//! `JavaScriptCore` object property, prototype, indexed-element, and key-enumeration C APIs.
//!
//! Used by `super::register` and sibling Objective-C modules (`context_api`, `value_api`,
//! `value_bridge`) to read, write, delete, enumerate, and define properties and prototypes on
//! QuickJS objects.
//!
//! Uses `rquickjs_sys`, `super::{classes, runtime, strings}`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, public sibling property helpers, atom helper, and C API
//! prototype/property/enumeration exports.

use std::collections::HashSet;
use std::ffi::{c_char, c_int};

use rquickjs_sys as quickjs;

use super::classes;
use super::runtime::{self, ContextHandle, ObjectHandle, ValueHandle, HANDLE_UNDEFINED};
use super::strings::{self, JavaScriptStringHandle, PropertyNameArrayHandle};
use crate::loader::symbols::Registry;

/// Registers `JSObjectGetPrototype`, `JSObjectSetPrototype`, property, key, index, and name C APIs.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSObjectGetPrototype", object_get_prototype as usize);
    registry.function("JSObjectSetPrototype", object_set_prototype as usize);
    registry.function("JSObjectHasProperty", object_has_property as usize);
    registry.function("JSObjectGetProperty", object_get_property as usize);
    registry.function("JSObjectSetProperty", object_set_property as usize);
    registry.function("JSObjectDeleteProperty", object_delete_property as usize);
    registry.function("JSObjectHasPropertyForKey", object_has_property_for_key as usize);
    registry.function("JSObjectGetPropertyForKey", object_get_property_for_key as usize);
    registry.function("JSObjectSetPropertyForKey", object_set_property_for_key as usize);
    registry.function("JSObjectDeletePropertyForKey", object_delete_property_for_key as usize);
    registry.function("JSObjectGetPropertyAtIndex", object_get_property_at_index as usize);
    registry.function("JSObjectSetPropertyAtIndex", object_set_property_at_index as usize);
    registry.function("JSObjectCopyPropertyNames", object_copy_property_names as usize);
}

/// Reads a named property from `object` using a Rust string key.
pub(super) fn get_property_text(
    context: ContextHandle,
    object: ObjectHandle,
    property: &str,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    let name = strings::make_from_text(property);
    let result = object_get_property(context, object, name, exception_out);
    strings::release_string(name);
    result
}

/// Writes a named property on `object` using a Rust string key.
pub(super) fn set_property_text(
    context: ContextHandle,
    object: ObjectHandle,
    property: &str,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) {
    let name = strings::make_from_text(property);
    object_set_property(context, object, name, value, 0, exception_out);
    strings::release_string(name);
}

/// Deletes a named property from `object` using a Rust string key.
pub(super) fn delete_property_text(
    context: ContextHandle,
    object: ObjectHandle,
    property: &str,
    exception_out: *mut ValueHandle,
) -> bool {
    let name = strings::make_from_text(property);
    let deleted = object_delete_property(context, object, name, exception_out);
    strings::release_string(name);
    deleted
}

/// Reports whether `object` has a named property using a Rust string key.
pub(super) fn has_property_text(context: ContextHandle, object: ObjectHandle, property: &str) -> bool {
    let name = strings::make_from_text(property);
    let present = object_has_property(context, object, name);
    strings::release_string(name);
    present
}

/// Reads a property at numeric `index` from `object`.
pub(super) fn get_property_at_index(
    context: ContextHandle,
    object: ObjectHandle,
    index: u32,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    object_get_property_at_index(context, object, index, exception_out)
}

/// Writes `value` at numeric `index` on `object`.
pub(super) fn set_property_at_index(
    context: ContextHandle,
    object: ObjectHandle,
    index: u32,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) {
    object_set_property_at_index(context, object, index, value, exception_out);
}

/// The enumerable string property names of `object` and its prototypes, as `for`-`in` lists them.
pub(super) fn enumerable_property_names(context: ContextHandle, object: ObjectHandle) -> Vec<String> {
    if object == 0 || (object & 1) != 0 {
        return Vec::new();
    }
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let mut names = Vec::new();
        let mut seen = HashSet::new();
        let mut holder = quickjs::JS_DupValue(raw_context, runtime::resolve_value(group, object));
        while quickjs::JS_IsObject(holder) {
            append_own_names(raw_context, holder, &mut names, &mut seen);
            let next = quickjs::JS_GetPrototype(raw_context, holder);
            quickjs::JS_FreeValue(raw_context, holder);
            holder = next;
        }
        quickjs::JS_FreeValue(raw_context, holder);
        names
    })
    .unwrap_or_default()
}

unsafe fn append_own_names(
    raw_context: *mut quickjs::JSContext,
    holder: quickjs::JSValue,
    names: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let mut entries: *mut quickjs::JSPropertyEnum = std::ptr::null_mut();
    let mut count: u32 = 0;
    let flags = (quickjs::JS_GPN_STRING_MASK | quickjs::JS_GPN_ENUM_ONLY) as c_int;
    if quickjs::JS_GetOwnPropertyNames(raw_context, &mut entries, &mut count, holder, flags) < 0 {
        let discarded = quickjs::JS_GetException(raw_context);
        quickjs::JS_FreeValue(raw_context, discarded);
        return;
    }
    for i in 0..count as usize {
        let atom = (*entries.add(i)).atom;
        let mut length: quickjs::size_t = 0;
        let text_pointer = quickjs::JS_AtomToCStringLen(raw_context, &mut length, atom);
        if !text_pointer.is_null() {
            let slice = std::slice::from_raw_parts(text_pointer as *const u8, length as usize);
            let name = String::from_utf8_lossy(slice).into_owned();
            quickjs::JS_FreeCString(raw_context, text_pointer);
            if seen.insert(name.clone()) {
                names.push(name);
            }
        }
    }
    quickjs::JS_FreePropertyEnum(raw_context, entries, count);
}

/// Defines a property on `object` via `Object.defineProperty(object, property, descriptor)`.
pub(super) fn define_property_with_descriptor(
    context: ContextHandle,
    object: ObjectHandle,
    property: &str,
    descriptor: ValueHandle,
    exception_out: *mut ValueHandle,
) {
    let _ = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let global = quickjs::JS_GetGlobalObject(raw_context);
        let object_constructor = quickjs::JS_GetPropertyStr(raw_context, global, c"Object".as_ptr());
        let define_property = quickjs::JS_GetPropertyStr(raw_context, object_constructor, c"defineProperty".as_ptr());
        let target = runtime::resolve_value(group, object);
        let property_units: Vec<u16> = property.encode_utf16().collect();
        let key = quickjs::JS_NewStringUTF16(
            raw_context,
            property_units.as_ptr(),
            property_units.len() as quickjs::size_t,
        );
        let descriptor_value = runtime::resolve_value(group, descriptor);
        let mut arguments = [target, key, descriptor_value];
        let outcome = quickjs::JS_Call(
            raw_context,
            define_property,
            object_constructor,
            3,
            arguments.as_mut_ptr(),
        );
        if quickjs::JS_IsException(outcome) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
        } else {
            quickjs::JS_FreeValue(raw_context, outcome);
        }
        quickjs::JS_FreeValue(raw_context, key);
        quickjs::JS_FreeValue(raw_context, define_property);
        quickjs::JS_FreeValue(raw_context, object_constructor);
        quickjs::JS_FreeValue(raw_context, global);
    });
}

unsafe fn atom_from_string_handle(
    raw_context: *mut quickjs::JSContext,
    handle: JavaScriptStringHandle,
) -> quickjs::JSAtom {
    let text = strings::to_rust_string(handle);
    quickjs::JS_NewAtomLen(
        raw_context,
        text.as_ptr() as *const c_char,
        text.len() as quickjs::size_t,
    )
}

/// Writes `value` (consumed); `attributes` shape the property only when it does not yet exist.
unsafe fn assign(
    raw_context: *mut quickjs::JSContext,
    target: quickjs::JSValue,
    atom: quickjs::JSAtom,
    value: quickjs::JSValue,
    attributes: u32,
) -> c_int {
    if attributes != 0 && quickjs::JS_HasProperty(raw_context, target, atom) == 0 {
        let flags = classes::quickjs_property_flags(attributes);
        quickjs::JS_DefinePropertyValue(raw_context, target, atom, value, flags)
    } else {
        quickjs::JS_SetProperty(raw_context, target, atom, value)
    }
}

extern "C" fn object_get_prototype(context: ContextHandle, object: ObjectHandle) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let prototype = quickjs::JS_GetPrototype(raw_context, target);
        if quickjs::JS_IsException(prototype) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, prototype)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn object_set_prototype(context: ContextHandle, object: ObjectHandle, value: ValueHandle) {
    let _ = runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let prototype = runtime::resolve_value(group, value);
        if quickjs::JS_SetPrototype(raw_context, target, prototype) < 0 {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
        }
    });
}

extern "C" fn object_has_property(
    context: ContextHandle,
    object: ObjectHandle,
    property_name: JavaScriptStringHandle,
) -> bool {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let atom = atom_from_string_handle(raw_context, property_name);
        let outcome = quickjs::JS_HasProperty(raw_context, target, atom);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn object_get_property(
    context: ContextHandle,
    object: ObjectHandle,
    property_name: JavaScriptStringHandle,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let atom = atom_from_string_handle(raw_context, property_name);
        let value = quickjs::JS_GetProperty(raw_context, target, atom);
        quickjs::JS_FreeAtom(raw_context, atom);
        if quickjs::JS_IsException(value) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, value)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn object_set_property(
    context: ContextHandle,
    object: ObjectHandle,
    property_name: JavaScriptStringHandle,
    value: ValueHandle,
    attributes: u32,
    exception_out: *mut ValueHandle,
) {
    let _ = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let atom = atom_from_string_handle(raw_context, property_name);
        let duplicated = runtime::duplicate_value(raw_context, group, value);
        let outcome = assign(raw_context, target, atom, duplicated, attributes);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
        }
    });
}

extern "C" fn object_delete_property(
    context: ContextHandle,
    object: ObjectHandle,
    property_name: JavaScriptStringHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let atom = atom_from_string_handle(raw_context, property_name);
        let outcome = quickjs::JS_DeleteProperty(raw_context, target, atom, 0);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn object_has_property_for_key(
    context: ContextHandle,
    object: ObjectHandle,
    property_key: ValueHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let key = runtime::resolve_value(group, property_key);
        let atom = quickjs::JS_ValueToAtom(raw_context, key);
        if atom == quickjs::JS_ATOM_NULL {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return false;
        }
        let outcome = quickjs::JS_HasProperty(raw_context, target, atom);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn object_get_property_for_key(
    context: ContextHandle,
    object: ObjectHandle,
    property_key: ValueHandle,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let key = runtime::resolve_value(group, property_key);
        let value = quickjs::JS_GetPropertyValue(raw_context, target, quickjs::JS_DupValue(raw_context, key));
        if quickjs::JS_IsException(value) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, value)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn object_set_property_for_key(
    context: ContextHandle,
    object: ObjectHandle,
    property_key: ValueHandle,
    value: ValueHandle,
    attributes: u32,
    exception_out: *mut ValueHandle,
) {
    let _ = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let key = runtime::resolve_value(group, property_key);
        let atom = quickjs::JS_ValueToAtom(raw_context, key);
        if atom == quickjs::JS_ATOM_NULL {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return;
        }
        let duplicated = runtime::duplicate_value(raw_context, group, value);
        let outcome = assign(raw_context, target, atom, duplicated, attributes);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
        }
    });
}

extern "C" fn object_delete_property_for_key(
    context: ContextHandle,
    object: ObjectHandle,
    property_key: ValueHandle,
    exception_out: *mut ValueHandle,
) -> bool {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let key = runtime::resolve_value(group, property_key);
        let atom = quickjs::JS_ValueToAtom(raw_context, key);
        if atom == quickjs::JS_ATOM_NULL {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return false;
        }
        let outcome = quickjs::JS_DeleteProperty(raw_context, target, atom, 0);
        quickjs::JS_FreeAtom(raw_context, atom);
        if outcome < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            false
        } else {
            outcome != 0
        }
    })
    .unwrap_or(false)
}

extern "C" fn object_get_property_at_index(
    context: ContextHandle,
    object: ObjectHandle,
    property_index: u32,
    exception_out: *mut ValueHandle,
) -> ValueHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let value = quickjs::JS_GetPropertyUint32(raw_context, target, property_index);
        if quickjs::JS_IsException(value) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            HANDLE_UNDEFINED
        } else {
            runtime::expose_owned_value(raw_runtime, group, value)
        }
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

extern "C" fn object_set_property_at_index(
    context: ContextHandle,
    object: ObjectHandle,
    property_index: u32,
    value: ValueHandle,
    exception_out: *mut ValueHandle,
) {
    let _ = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let target = runtime::resolve_value(group, object);
        let duplicated = runtime::duplicate_value(raw_context, group, value);
        if quickjs::JS_SetPropertyUint32(raw_context, target, property_index, duplicated) < 0 {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
        }
    });
}

extern "C" fn object_copy_property_names(context: ContextHandle, object: ObjectHandle) -> PropertyNameArrayHandle {
    let names = enumerable_property_names(context, object);
    strings::make_property_name_array(names)
}
