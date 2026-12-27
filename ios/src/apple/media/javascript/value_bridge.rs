//! Bidirectional Foundation <-> QuickJS value conversion (`NSString`, `NSNumber`, collections, structs).
//!
//! Used by `super::{block_bridge, context_api, value_api, value_factories}` to convert Apple
//! Foundation objects into `JSValueRef` values and materialize JavaScript values back into
//! Foundation objects (`NSNull`, `NSNumber`, `NSString`, `NSDate`, `NSArray`, `NSDictionary`).
//!
//! Uses `super::{block_bridge, object_properties, object_wrapper, objects, runtime, value_api,
//! values}`,
//! `crate::apple::core_data::{collections, dates, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::services::extras`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: epoch constants, public conversion entry points (`objc_to_js_value`,
//! `js_value_to_objc`, struct/collection converters), and recursive conversion helpers.

use std::collections::HashSet;
use std::ffi::CStr;

use super::block_bridge;
use super::object_properties;
use super::object_wrapper;
use super::objects;
use super::runtime::{
    ContextHandle, ObjectHandle, ValueHandle, HANDLE_FALSE, HANDLE_NULL, HANDLE_TRUE, HANDLE_UNDEFINED,
};
use super::value_api;
use super::values;
use crate::apple::core_data::collections::{
    array_from, array_items, dictionary_from, dictionary_pairs, is_array, is_dictionary, is_number, number_as_f64,
    number_bool, number_float, number_is_bool, value_struct,
};
use crate::apple::core_data::dates;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self as objc, Class, Id};

const UNIX_TO_APPLE_EPOCH_SECONDS: f64 = 978_307_200.0;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawRange {
    location: usize,
    length: usize,
}

/// Converts an Objective-C object into a QuickJS `JSValueRef` inside `context_handle`.
pub(super) fn objc_to_js_value(context_handle: ContextHandle, object: Id) -> ValueHandle {
    if object == 0 {
        return HANDLE_UNDEFINED;
    }
    if value_api::is_js_value(object) {
        return value_api::value_handle_of(object);
    }
    if is_kind_of(object, "NSNull") {
        return HANDLE_NULL;
    }
    if string::is_string(object) {
        return values::make_string_value(context_handle, &string::get(object));
    }
    if is_number(object) {
        if number_is_bool(object) {
            return if number_as_f64(object) != 0.0 {
                HANDLE_TRUE
            } else {
                HANDLE_FALSE
            };
        }
        return values::make_number_value(context_handle, number_as_f64(object));
    }
    if is_kind_of(object, "NSDate") {
        let apple_seconds = dates::date_seconds(object);
        let unix_milliseconds = (apple_seconds + UNIX_TO_APPLE_EPOCH_SECONDS) * MILLISECONDS_PER_SECOND;
        let created = objects::make_date_from_milliseconds(context_handle, unix_milliseconds);
        return if created != 0 { created } else { HANDLE_UNDEFINED };
    }
    if is_array(object) {
        let items = array_items(object);
        let mut js_items = Vec::with_capacity(items.len());
        for item in items {
            js_items.push(objc_to_js_value(context_handle, item));
        }
        let created = objects::make_array(context_handle, &js_items, std::ptr::null_mut());
        return if created != 0 { created } else { HANDLE_UNDEFINED };
    }
    if is_dictionary(object) {
        let created = objects::make_plain_object(context_handle);
        if created == 0 {
            return HANDLE_UNDEFINED;
        }
        for (key, value) in dictionary_pairs(object) {
            let key_text = string::get(key);
            let converted = objc_to_js_value(context_handle, value);
            object_properties::set_property_text(context_handle, created, &key_text, converted, std::ptr::null_mut());
        }
        return created;
    }
    if is_kind_of(object, "NSBlock") {
        return block_bridge::wrap_block_as_js_function(context_handle, object);
    }
    if is_kind_of(object, "NSValue") {
        let encoding = unsafe {
            let pointer = objc::send(object, "objCType", &[]) as *const std::ffi::c_char;
            if pointer.is_null() {
                String::new()
            } else {
                CStr::from_ptr(pointer).to_string_lossy().into_owned()
            }
        };
        if encoding.starts_with("{CGPoint") {
            return point_to_js_object(context_handle, value_struct::<Point>(object));
        }
        if encoding.starts_with("{CGSize") {
            return size_to_js_object(context_handle, value_struct::<Size>(object));
        }
        if encoding.starts_with("{CGRect") {
            return rect_to_js_object(context_handle, value_struct::<Rect>(object));
        }
        if encoding.starts_with("{_NSRange") {
            let raw = value_struct::<RawRange>(object);
            return range_to_js_object(
                context_handle,
                Range {
                    location: raw.location,
                    length: raw.length,
                },
            );
        }
    }
    object_wrapper::wrap(context_handle, object)
}

/// Converts a `JSValueRef` into an Objective-C object (`nil`, `NSNull`, `NSNumber`, `NSString`,
/// `NSDate`, `NSArray`, or `NSDictionary`).
pub(super) fn js_value_to_objc(context_handle: ContextHandle, value: ValueHandle) -> Id {
    let mut visited = HashSet::new();
    js_value_to_objc_inner(context_handle, value, &mut visited)
}

/// Converts a `JSValueRef` into an Objective-C object checked against `expected_class`.
pub(super) fn js_value_to_objc_of_class(
    context_handle: ContextHandle,
    value: ValueHandle,
    expected_class: Class,
) -> Id {
    let converted = js_value_to_objc(context_handle, value);
    if converted == 0 || expected_class == 0 {
        return converted;
    }
    let state = objc::lock();
    let actual_class = state.class_of(converted);
    if state.is_subclass(actual_class, expected_class) {
        converted
    } else {
        0
    }
}

/// Creates a JS `{ x, y }` object from a `CGPoint`.
pub(super) fn point_to_js_object(context_handle: ContextHandle, point: Point) -> ValueHandle {
    let created = objects::make_plain_object(context_handle);
    if created == 0 {
        return HANDLE_UNDEFINED;
    }
    let x_value = values::make_number_value(context_handle, point.x);
    let y_value = values::make_number_value(context_handle, point.y);
    object_properties::set_property_text(context_handle, created, "x", x_value, std::ptr::null_mut());
    object_properties::set_property_text(context_handle, created, "y", y_value, std::ptr::null_mut());
    created
}

/// Creates a JS `{ width, height }` object from a `CGSize`.
pub(super) fn size_to_js_object(context_handle: ContextHandle, size: Size) -> ValueHandle {
    let created = objects::make_plain_object(context_handle);
    if created == 0 {
        return HANDLE_UNDEFINED;
    }
    let width_value = values::make_number_value(context_handle, size.width);
    let height_value = values::make_number_value(context_handle, size.height);
    object_properties::set_property_text(context_handle, created, "width", width_value, std::ptr::null_mut());
    object_properties::set_property_text(context_handle, created, "height", height_value, std::ptr::null_mut());
    created
}

/// Creates a JS `{ x, y, width, height }` object from a `CGRect`.
pub(super) fn rect_to_js_object(context_handle: ContextHandle, rect: Rect) -> ValueHandle {
    let created = objects::make_plain_object(context_handle);
    if created == 0 {
        return HANDLE_UNDEFINED;
    }
    let x_value = values::make_number_value(context_handle, rect.origin.x);
    let y_value = values::make_number_value(context_handle, rect.origin.y);
    let width_value = values::make_number_value(context_handle, rect.size.width);
    let height_value = values::make_number_value(context_handle, rect.size.height);
    object_properties::set_property_text(context_handle, created, "x", x_value, std::ptr::null_mut());
    object_properties::set_property_text(context_handle, created, "y", y_value, std::ptr::null_mut());
    object_properties::set_property_text(context_handle, created, "width", width_value, std::ptr::null_mut());
    object_properties::set_property_text(context_handle, created, "height", height_value, std::ptr::null_mut());
    created
}

/// Creates a JS `{ location, length }` object from an `NSRange`.
pub(super) fn range_to_js_object(context_handle: ContextHandle, range: Range) -> ValueHandle {
    let created = objects::make_plain_object(context_handle);
    if created == 0 {
        return HANDLE_UNDEFINED;
    }
    let location_value = values::make_number_value(context_handle, range.location as f64);
    let length_value = values::make_number_value(context_handle, range.length as f64);
    object_properties::set_property_text(
        context_handle,
        created,
        "location",
        location_value,
        std::ptr::null_mut(),
    );
    object_properties::set_property_text(context_handle, created, "length", length_value, std::ptr::null_mut());
    created
}

/// Reads a `CGPoint` from a JS object's `x` and `y` properties.
pub(super) fn js_object_to_point(context_handle: ContextHandle, value: ValueHandle) -> Point {
    let x_value = object_properties::get_property_text(context_handle, value, "x", std::ptr::null_mut());
    let y_value = object_properties::get_property_text(context_handle, value, "y", std::ptr::null_mut());
    Point {
        x: values::to_double(context_handle, x_value, std::ptr::null_mut()),
        y: values::to_double(context_handle, y_value, std::ptr::null_mut()),
    }
}

/// Reads a `CGSize` from a JS object's `width` and `height` properties.
pub(super) fn js_object_to_size(context_handle: ContextHandle, value: ValueHandle) -> Size {
    let width_value = object_properties::get_property_text(context_handle, value, "width", std::ptr::null_mut());
    let height_value = object_properties::get_property_text(context_handle, value, "height", std::ptr::null_mut());
    Size {
        width: values::to_double(context_handle, width_value, std::ptr::null_mut()),
        height: values::to_double(context_handle, height_value, std::ptr::null_mut()),
    }
}

/// Reads a `CGRect` from a JS object's `x`, `y`, `width`, and `height` properties.
pub(super) fn js_object_to_rect(context_handle: ContextHandle, value: ValueHandle) -> Rect {
    Rect {
        origin: js_object_to_point(context_handle, value),
        size: js_object_to_size(context_handle, value),
    }
}

/// Reads an `NSRange` from a JS object's `location` and `length` properties.
pub(super) fn js_object_to_range(context_handle: ContextHandle, value: ValueHandle) -> Range {
    let location_value = object_properties::get_property_text(context_handle, value, "location", std::ptr::null_mut());
    let length_value = object_properties::get_property_text(context_handle, value, "length", std::ptr::null_mut());
    let location = values::to_double(context_handle, location_value, std::ptr::null_mut());
    let length = values::to_double(context_handle, length_value, std::ptr::null_mut());
    Range {
        location: if location.is_finite() && location >= 0.0 {
            location as usize
        } else {
            0
        },
        length: if length.is_finite() && length >= 0.0 {
            length as usize
        } else {
            0
        },
    }
}

/// Converts a JavaScript Array `JSValueRef` into an `NSArray`, or `nil` if not an object.
pub(super) fn js_value_to_array(context_handle: ContextHandle, value: ValueHandle) -> Id {
    if values::type_of(context_handle, value) != values::JS_TYPE_OBJECT {
        return 0;
    }
    let mut visited = HashSet::new();
    js_array_to_objc(context_handle, value, &mut visited)
}

/// Converts a JavaScript Object `JSValueRef` into an `NSDictionary`, or `nil` if not an object.
pub(super) fn js_value_to_dictionary(context_handle: ContextHandle, value: ValueHandle) -> Id {
    if values::type_of(context_handle, value) != values::JS_TYPE_OBJECT {
        return 0;
    }
    let mut visited = HashSet::new();
    js_object_to_dictionary(context_handle, value, &mut visited)
}

/// Converts a `JSValueRef`'s number (a Date's time) into an `NSDate`, or `nil` when it has none.
pub(super) fn js_value_to_date(context_handle: ContextHandle, value: ValueHandle) -> Id {
    let milliseconds = values::to_double(context_handle, value, std::ptr::null_mut());
    if !milliseconds.is_finite() {
        return 0;
    }
    extras::date_from_unix_seconds(milliseconds / MILLISECONDS_PER_SECOND)
}

fn is_kind_of(object: Id, class_name: &str) -> bool {
    if object == 0 {
        return false;
    }
    let target_class = objc::class_named(class_name);
    if target_class == 0 {
        return false;
    }
    let state = objc::lock();
    state.is_subclass(state.class_of(object), target_class)
}

fn js_value_to_objc_inner(
    context_handle: ContextHandle,
    value: ValueHandle,
    visited: &mut HashSet<ObjectHandle>,
) -> Id {
    match values::type_of(context_handle, value) {
        values::JS_TYPE_UNDEFINED => 0,
        values::JS_TYPE_NULL => objc::send(objc::class_named("NSNull"), "null", &[]),
        values::JS_TYPE_BOOLEAN => number_bool(values::to_boolean(context_handle, value)),
        values::JS_TYPE_NUMBER => number_float(values::to_double(context_handle, value, std::ptr::null_mut())),
        values::JS_TYPE_STRING => {
            let text = values::to_rust_string(context_handle, value, std::ptr::null_mut()).unwrap_or_default();
            string::hand_out(&text)
        }
        values::JS_TYPE_OBJECT => {
            if let Some(object) = object_wrapper::unwrap(context_handle, value) {
                return object;
            }
            if let Some(block) = block_bridge::block_of(context_handle, value) {
                return block;
            }
            if values::is_date(context_handle, value) {
                return js_value_to_date(context_handle, value);
            }
            if !visited.insert(value) {
                return counted::autorelease(dictionary_from(&[]));
            }
            let result = if values::is_array(context_handle, value) {
                js_array_to_objc(context_handle, value, visited)
            } else {
                js_object_to_dictionary(context_handle, value, visited)
            };
            visited.remove(&value);
            result
        }
        _ => 0,
    }
}

fn js_array_to_objc(context_handle: ContextHandle, value: ObjectHandle, visited: &mut HashSet<ObjectHandle>) -> Id {
    let length_value = object_properties::get_property_text(context_handle, value, "length", std::ptr::null_mut());
    let raw_length = values::to_double(context_handle, length_value, std::ptr::null_mut());
    let length = if raw_length.is_finite() && raw_length > 0.0 {
        raw_length as u32
    } else {
        0
    };
    let null_object = objc::send(objc::class_named("NSNull"), "null", &[]);
    let mut items = Vec::with_capacity(length as usize);
    for i in 0..length {
        let element = object_properties::get_property_at_index(context_handle, value, i, std::ptr::null_mut());
        let converted = js_value_to_objc_inner(context_handle, element, visited);
        items.push(if converted == 0 { null_object } else { converted });
    }
    counted::autorelease(array_from(&items))
}

fn js_object_to_dictionary(
    context_handle: ContextHandle,
    value: ObjectHandle,
    visited: &mut HashSet<ObjectHandle>,
) -> Id {
    let names = object_properties::enumerable_property_names(context_handle, value);
    let null_object = objc::send(objc::class_named("NSNull"), "null", &[]);
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        let property = object_properties::get_property_text(context_handle, value, &name, std::ptr::null_mut());
        let converted = js_value_to_objc_inner(context_handle, property, visited);
        entries.push((
            string::hand_out(&name),
            if converted == 0 { null_object } else { converted },
        ));
    }
    counted::autorelease(dictionary_from(&entries))
}
