//! Objective-C `JSValue` storage table, wrapper lifecycle, and instance methods.
//!
//! Used by `super::{block_bridge, context_api, value_bridge, value_factories}` to retain,
//! inspect, convert, subscript, define properties on, and invoke JavaScript values from Objective-C.
//!
//! Uses `super::{context_api, object_properties, objects, runtime, value_bridge, value_factories,
//! values}`, `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state struct, `register`, public wrapper/accessor helpers, cleanup
//! helper, conversion/type-check methods, and property/invocation methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::context_api;
use super::object_properties;
use super::objects;
use super::runtime::{ContextHandle, ValueHandle, HANDLE_UNDEFINED};
use super::value_bridge;
use super::value_factories;
use super::values;
use crate::apple::core_data::collections::{array_items, number_float};
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self as objc, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

struct JavaScriptValueState {
    context_object: Id,
    context_handle: ContextHandle,
    value_handle: ValueHandle,
}

/// Registers the `JSValue` Objective-C class, factory class methods, and instance methods.
pub(super) fn register() {
    let value_class = define_class("JSValue", "NSObject", INSTANCE_SIZE);
    counted::count_class(value_class);
    value_factories::register_class_methods(value_class);
    methods(
        value_class,
        &[
            ("context", get_context as usize),
            ("JSValueRef", get_js_value_ref as usize),
            ("toObject", to_object as usize),
            ("toObjectOfClass:", to_object_of_class as usize),
            ("toBool", to_bool as usize),
            ("toDouble", to_double as usize),
            ("toInt32", to_int32 as usize),
            ("toUInt32", to_uint32 as usize),
            ("toNumber", to_number as usize),
            ("toString", to_string as usize),
            ("description", to_string as usize),
            ("toDate", to_date as usize),
            ("toArray", to_array as usize),
            ("toDictionary", to_dictionary as usize),
            ("toPoint", to_point as usize),
            ("toRange", to_range as usize),
            ("toRect", to_rect as usize),
            ("toSize", to_size as usize),
            ("isUndefined", is_undefined as usize),
            ("isNull", is_null as usize),
            ("isBoolean", is_boolean as usize),
            ("isNumber", is_number as usize),
            ("isString", is_string as usize),
            ("isSymbol", is_symbol as usize),
            ("isObject", is_object as usize),
            ("isArray", is_array as usize),
            ("isDate", is_date as usize),
            ("isEqualToObject:", is_equal_to_object as usize),
            (
                "isEqualWithTypeCoercionToObject:",
                is_equal_with_type_coercion_to_object as usize,
            ),
            ("isInstanceOf:", is_instance_of as usize),
            ("valueForProperty:", value_for_property as usize),
            ("setValue:forProperty:", set_value_for_property as usize),
            ("deleteProperty:", delete_property as usize),
            ("hasProperty:", has_property as usize),
            ("valueAtIndex:", value_at_index as usize),
            ("setValue:atIndex:", set_value_at_index as usize),
            ("objectForKeyedSubscript:", object_for_keyed_subscript as usize),
            ("setObject:forKeyedSubscript:", set_object_for_keyed_subscript as usize),
            ("objectAtIndexedSubscript:", value_at_index as usize),
            ("setObject:atIndexedSubscript:", set_value_at_index as usize),
            ("defineProperty:descriptor:", define_property_descriptor as usize),
            ("callWithArguments:", call_with_arguments as usize),
            ("constructWithArguments:", construct_with_arguments as usize),
            ("invokeMethod:withArguments:", invoke_method_with_arguments as usize),
        ],
    );
}

/// Wraps a `JSValueRef` in an autoreleased Objective-C `JSValue`, protecting it until dealloc.
pub(super) fn wrap_value(context_object: Id, value_handle: ValueHandle) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    let handle = if value_handle == 0 {
        HANDLE_UNDEFINED
    } else {
        value_handle
    };
    values::protect(context_handle, handle);
    counted::retain(context_object);
    let instance = objc::alloc_instance(objc::class_named("JSValue"));
    value_table().lock().unwrap().insert(
        instance,
        JavaScriptValueState {
            context_object,
            context_handle,
            value_handle: handle,
        },
    );
    counted::track(instance, clean_up_value);
    counted::autorelease(instance)
}

/// Reports whether `object` is an Objective-C `JSValue` instance.
pub(super) fn is_js_value(object: Id) -> bool {
    object != 0 && value_table().lock().unwrap().contains_key(&object)
}

/// Returns the underlying `JSValueRef` of a `JSValue` object, or `HANDLE_UNDEFINED` when unknown.
pub(super) fn value_handle_of(object: Id) -> ValueHandle {
    value_table()
        .lock()
        .unwrap()
        .get(&object)
        .map(|state| state.value_handle)
        .unwrap_or(HANDLE_UNDEFINED)
}

/// Returns the owning Objective-C `JSContext` of a `JSValue` object.
pub(super) fn context_object_of(object: Id) -> Id {
    value_table()
        .lock()
        .unwrap()
        .get(&object)
        .map(|state| state.context_object)
        .unwrap_or(0)
}

fn value_table() -> &'static Mutex<HashMap<Id, JavaScriptValueState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, JavaScriptValueState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clean_up_value(object: Id) {
    let removed = value_table().lock().unwrap().remove(&object);
    if let Some(state) = removed {
        values::unprotect(state.context_handle, state.value_handle);
        counted::release(state.context_object);
    }
}

fn state_of(object: Id) -> Option<(Id, ContextHandle, ValueHandle)> {
    value_table()
        .lock()
        .unwrap()
        .get(&object)
        .map(|state| (state.context_object, state.context_handle, state.value_handle))
}

extern "C" fn get_context(this: Id, _: Sel) -> Id {
    context_object_of(this)
}

extern "C" fn get_js_value_ref(this: Id, _: Sel) -> ValueHandle {
    value_handle_of(this)
}

extern "C" fn to_object(this: Id, _: Sel) -> Id {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    value_bridge::js_value_to_objc(context_handle, value_handle)
}

extern "C" fn to_object_of_class(this: Id, _: Sel, expected_class: Class) -> Id {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    value_bridge::js_value_to_objc_of_class(context_handle, value_handle, expected_class)
}

extern "C" fn to_bool(this: Id, _: Sel) -> bool {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    values::to_boolean(context_handle, value_handle)
}

extern "C" fn to_double(this: Id, _: Sel) -> f64 {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return f64::NAN;
    };
    let mut exception: ValueHandle = 0;
    let number = values::to_double(context_handle, value_handle, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    number
}

extern "C" fn to_int32(this: Id, _: Sel) -> i32 {
    let number = to_double(this, 0);
    if !number.is_finite() || number == 0.0 {
        return 0;
    }
    let truncated = number.trunc();
    let wrapped = truncated.rem_euclid(4_294_967_296.0) as u32;
    wrapped as i32
}

extern "C" fn to_uint32(this: Id, _: Sel) -> u32 {
    to_int32(this, 0) as u32
}

extern "C" fn to_number(this: Id, _: Sel) -> Id {
    number_float(to_double(this, 0))
}

extern "C" fn to_string(this: Id, _: Sel) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return string::make("");
    };
    let mut exception: ValueHandle = 0;
    let text = values::to_rust_string(context_handle, value_handle, &mut exception).unwrap_or_default();
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    string::make(&text)
}

extern "C" fn to_date(this: Id, _: Sel) -> Id {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    value_bridge::js_value_to_date(context_handle, value_handle)
}

extern "C" fn to_array(this: Id, _: Sel) -> Id {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    value_bridge::js_value_to_array(context_handle, value_handle)
}

extern "C" fn to_dictionary(this: Id, _: Sel) -> Id {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    value_bridge::js_value_to_dictionary(context_handle, value_handle)
}

extern "C" fn to_point(this: Id, _: Sel) -> Point {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return Point::default();
    };
    value_bridge::js_object_to_point(context_handle, value_handle)
}

extern "C" fn to_range(this: Id, _: Sel) -> Range {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return Range { location: 0, length: 0 };
    };
    value_bridge::js_object_to_range(context_handle, value_handle)
}

extern "C" fn to_rect(this: Id, _: Sel) -> Rect {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return Rect::default();
    };
    value_bridge::js_object_to_rect(context_handle, value_handle)
}

extern "C" fn to_size(this: Id, _: Sel) -> Size {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return Size::default();
    };
    value_bridge::js_object_to_size(context_handle, value_handle)
}

extern "C" fn is_undefined(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_UNDEFINED
    })
}

extern "C" fn is_null(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_NULL
    })
}

extern "C" fn is_boolean(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_BOOLEAN
    })
}

extern "C" fn is_number(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_NUMBER
    })
}

extern "C" fn is_string(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_STRING
    })
}

extern "C" fn is_symbol(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_SYMBOL
    })
}

extern "C" fn is_object(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| {
        values::type_of(context_handle, value_handle) == values::JS_TYPE_OBJECT
    })
}

extern "C" fn is_array(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| values::is_array(context_handle, value_handle))
}

extern "C" fn is_date(this: Id, _: Sel) -> bool {
    state_of(this).is_some_and(|(_, context_handle, value_handle)| values::is_date(context_handle, value_handle))
}

extern "C" fn is_equal_to_object(this: Id, _: Sel, other: Id) -> bool {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    let other_handle = value_bridge::objc_to_js_value(context_handle, other);
    values::is_strict_equal(context_handle, value_handle, other_handle)
}

extern "C" fn is_equal_with_type_coercion_to_object(this: Id, _: Sel, other: Id) -> bool {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    let other_handle = value_bridge::objc_to_js_value(context_handle, other);
    let mut exception: ValueHandle = 0;
    let equal = values::is_equal(context_handle, value_handle, other_handle, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    equal
}

extern "C" fn is_instance_of(this: Id, _: Sel, constructor_object: Id) -> bool {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    let constructor_handle = value_bridge::objc_to_js_value(context_handle, constructor_object);
    let mut exception: ValueHandle = 0;
    let outcome = values::is_instance_of(context_handle, value_handle, constructor_handle, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    outcome
}

extern "C" fn value_for_property(this: Id, _: Sel, property: Id) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    let property_name = string::get(property);
    let mut exception: ValueHandle = 0;
    let result = object_properties::get_property_text(context_handle, value_handle, &property_name, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    wrap_value(context_object, result)
}

extern "C" fn set_value_for_property(this: Id, _: Sel, value: Id, property: Id) {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return;
    };
    let property_name = string::get(property);
    let converted = value_bridge::objc_to_js_value(context_handle, value);
    let mut exception: ValueHandle = 0;
    object_properties::set_property_text(context_handle, value_handle, &property_name, converted, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
}

extern "C" fn delete_property(this: Id, _: Sel, property: Id) -> bool {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    let property_name = string::get(property);
    let mut exception: ValueHandle = 0;
    let deleted = object_properties::delete_property_text(context_handle, value_handle, &property_name, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    deleted
}

extern "C" fn has_property(this: Id, _: Sel, property: Id) -> bool {
    let Some((_, context_handle, value_handle)) = state_of(this) else {
        return false;
    };
    object_properties::has_property_text(context_handle, value_handle, &string::get(property))
}

extern "C" fn value_at_index(this: Id, _: Sel, index: usize) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    let mut exception: ValueHandle = 0;
    let result = object_properties::get_property_at_index(context_handle, value_handle, index as u32, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    wrap_value(context_object, result)
}

extern "C" fn set_value_at_index(this: Id, _: Sel, value: Id, index: usize) {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return;
    };
    let converted = value_bridge::objc_to_js_value(context_handle, value);
    let mut exception: ValueHandle = 0;
    object_properties::set_property_at_index(context_handle, value_handle, index as u32, converted, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
}

extern "C" fn object_for_keyed_subscript(this: Id, _: Sel, key: Id) -> Id {
    value_for_property(this, 0, key)
}

extern "C" fn set_object_for_keyed_subscript(this: Id, _: Sel, object: Id, key: Id) {
    set_value_for_property(this, 0, object, key);
}

extern "C" fn define_property_descriptor(this: Id, _: Sel, property: Id, descriptor: Id) {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return;
    };
    let property_name = string::get(property);
    let converted_descriptor = value_bridge::objc_to_js_value(context_handle, descriptor);
    let mut exception: ValueHandle = 0;
    object_properties::define_property_with_descriptor(
        context_handle,
        value_handle,
        &property_name,
        converted_descriptor,
        &mut exception,
    );
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
}

extern "C" fn call_with_arguments(this: Id, _: Sel, arguments: Id) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    let js_arguments: Vec<ValueHandle> = array_items(arguments)
        .into_iter()
        .map(|item| value_bridge::objc_to_js_value(context_handle, item))
        .collect();
    let mut exception: ValueHandle = 0;
    let outcome = objects::call_as_function(context_handle, value_handle, 0, &js_arguments, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
        return wrap_value(context_object, HANDLE_UNDEFINED);
    }
    wrap_value(context_object, outcome)
}

extern "C" fn construct_with_arguments(this: Id, _: Sel, arguments: Id) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    let js_arguments: Vec<ValueHandle> = array_items(arguments)
        .into_iter()
        .map(|item| value_bridge::objc_to_js_value(context_handle, item))
        .collect();
    let mut exception: ValueHandle = 0;
    let outcome = objects::call_as_constructor(context_handle, value_handle, &js_arguments, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
        return wrap_value(context_object, HANDLE_UNDEFINED);
    }
    wrap_value(context_object, outcome)
}

extern "C" fn invoke_method_with_arguments(this: Id, _: Sel, method: Id, arguments: Id) -> Id {
    let Some((context_object, context_handle, value_handle)) = state_of(this) else {
        return 0;
    };
    let method_name = string::get(method);
    let mut exception: ValueHandle = 0;
    let function = object_properties::get_property_text(context_handle, value_handle, &method_name, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
        return wrap_value(context_object, HANDLE_UNDEFINED);
    }
    let js_arguments: Vec<ValueHandle> = array_items(arguments)
        .into_iter()
        .map(|item| value_bridge::objc_to_js_value(context_handle, item))
        .collect();
    let outcome = objects::call_as_function(context_handle, function, value_handle, &js_arguments, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
        return wrap_value(context_object, HANDLE_UNDEFINED);
    }
    wrap_value(context_object, outcome)
}
