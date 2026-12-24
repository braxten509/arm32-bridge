//! Objective-C `JSValue` class factory methods (`+valueWith*`).
//!
//! Used by `super::value_api::register` to attach every `+valueWith*` constructor onto `JSValue`,
//! covering Foundation objects, scalars, new objects/arrays/regex/errors, null/undefined, raw
//! `JSValueRef` handles, and geometry/range structs.
//!
//! Uses `super::{context_api, objects, runtime, value_api, value_bridge, values}`,
//! `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::object::class_methods`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register_class_methods` and all `JSValue` `+valueWith*` class methods.

use super::context_api;
use super::objects;
use super::runtime::{ValueHandle, HANDLE_FALSE, HANDLE_NULL, HANDLE_TRUE, HANDLE_UNDEFINED};
use super::value_api;
use super::value_bridge;
use super::values;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Registers all `+valueWith*` factory class methods on `value_class`.
pub(super) fn register_class_methods(value_class: Class) {
    class_methods(
        value_class,
        &[
            ("valueWithObject:inContext:", value_with_object as usize),
            ("valueWithBool:inContext:", value_with_bool as usize),
            ("valueWithDouble:inContext:", value_with_double as usize),
            ("valueWithInt32:inContext:", value_with_int32 as usize),
            ("valueWithUInt32:inContext:", value_with_uint32 as usize),
            ("valueWithNewObjectInContext:", value_with_new_object as usize),
            ("valueWithNewArrayInContext:", value_with_new_array as usize),
            (
                "valueWithNewRegularExpressionFromPattern:flags:inContext:",
                value_with_new_regexp as usize,
            ),
            ("valueWithNewErrorFromMessage:inContext:", value_with_new_error as usize),
            ("valueWithNullInContext:", value_with_null as usize),
            ("valueWithUndefinedInContext:", value_with_undefined as usize),
            ("valueWithJSValueRef:inContext:", value_with_js_value_ref as usize),
            ("valueWithPoint:inContext:", value_with_point as usize),
            ("valueWithRange:inContext:", value_with_range as usize),
            ("valueWithRect:inContext:", value_with_rect as usize),
            ("valueWithSize:inContext:", value_with_size as usize),
        ],
    );
}

extern "C" fn value_with_object(_: Class, _: Sel, object: Id, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    let converted = value_bridge::objc_to_js_value(context_handle, object);
    value_api::wrap_value(context_object, converted)
}

extern "C" fn value_with_bool(_: Class, _: Sel, value: bool, context_object: Id) -> Id {
    value_api::wrap_value(context_object, if value { HANDLE_TRUE } else { HANDLE_FALSE })
}

extern "C" fn value_with_double(_: Class, _: Sel, value: f64, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, values::make_number_value(context_handle, value))
}

extern "C" fn value_with_int32(_: Class, _: Sel, value: i32, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, values::make_number_value(context_handle, value as f64))
}

extern "C" fn value_with_uint32(_: Class, _: Sel, value: u32, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, values::make_number_value(context_handle, value as f64))
}

extern "C" fn value_with_new_object(_: Class, _: Sel, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, objects::make_plain_object(context_handle))
}

extern "C" fn value_with_new_array(_: Class, _: Sel, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    let mut exception: ValueHandle = 0;
    let array = objects::make_array(context_handle, &[], &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    value_api::wrap_value(context_object, array)
}

extern "C" fn value_with_new_regexp(_: Class, _: Sel, pattern: Id, flags: Id, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    let pattern_text = string::get(pattern);
    let flags_text = if flags == 0 { String::new() } else { string::get(flags) };
    let mut exception: ValueHandle = 0;
    let created = objects::make_regexp_from_text(context_handle, &pattern_text, &flags_text, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    value_api::wrap_value(context_object, created)
}

extern "C" fn value_with_new_error(_: Class, _: Sel, message: Id, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    let message_text = string::get(message);
    let mut exception: ValueHandle = 0;
    let created = objects::make_error_from_message(context_handle, &message_text, &mut exception);
    if exception != 0 {
        context_api::report_exception_handle(context_object, exception);
    }
    value_api::wrap_value(context_object, created)
}

extern "C" fn value_with_null(_: Class, _: Sel, context_object: Id) -> Id {
    value_api::wrap_value(context_object, HANDLE_NULL)
}

extern "C" fn value_with_undefined(_: Class, _: Sel, context_object: Id) -> Id {
    value_api::wrap_value(context_object, HANDLE_UNDEFINED)
}

extern "C" fn value_with_js_value_ref(_: Class, _: Sel, value_handle: ValueHandle, context_object: Id) -> Id {
    value_api::wrap_value(context_object, value_handle)
}

extern "C" fn value_with_point(_: Class, _: Sel, point: Point, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, value_bridge::point_to_js_object(context_handle, point))
}

extern "C" fn value_with_range(_: Class, _: Sel, range: Range, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, value_bridge::range_to_js_object(context_handle, range))
}

extern "C" fn value_with_rect(_: Class, _: Sel, rect: Rect, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, value_bridge::rect_to_js_object(context_handle, rect))
}

extern "C" fn value_with_size(_: Class, _: Sel, size: Size, context_object: Id) -> Id {
    let context_handle = context_api::context_handle_of(context_object);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(context_object, value_bridge::size_to_js_object(context_handle, size))
}
