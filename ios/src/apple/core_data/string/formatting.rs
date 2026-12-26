//! Variadic `NSString` and `NSMutableString` format methods and `format_object` helper.
//!
//! Used by `super::register` to wire `stringWithFormat:`, `initWithFormat:`, `appendFormat:`, and
//! `stringByAppendingFormat:`, and exported via `super::format_object` for callers formatting
//! Objective-C format strings from variadic argument slots.
//!
//! Uses `super` storage helpers, `crate::apple::shared::object::{class_methods, methods}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::libc::variadic`, and
//! `crate::loader::varargs`.
//!
//! Main parts, in order: assembly variadic trampolines, public `format_object`, sibling
//! `register_methods`, and the `#[no_mangle]` formatting implementations.

use super::{get, hand_out, make_in, set, string_class_for, units};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::varargs;

// `stringWithFormat:` and friends take extra arguments in stack slots.
crate::apple_system::libc::variadic!(ios_string_with_format, 3, ios_string_with_format_impl);
crate::apple_system::libc::variadic!(ios_init_with_format, 3, ios_init_with_format_impl);
crate::apple_system::libc::variadic!(ios_init_with_format_locale, 4, ios_init_with_format_locale_impl);
crate::apple_system::libc::variadic!(ios_append_format, 3, ios_append_format_impl);
crate::apple_system::libc::variadic!(ios_by_appending_format, 3, ios_by_appending_format_impl);

/// Formats an `NSString` format template using stack-passed variadic argument slots.
pub fn format_object(format: Id, arguments: *const u64) -> String {
    let template = get(format);
    let bytes = varargs::format(template.as_bytes(), &mut varargs::Args::new(arguments), true);
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(super) fn register_methods(string: Class, mutable: Class) {
    methods(
        string,
        &[
            ("initWithFormat:", ios_init_with_format as usize),
            ("initWithFormat:arguments:", init_with_format_arguments as usize),
            ("initWithFormat:locale:", ios_init_with_format_locale as usize),
            (
                "initWithFormat:locale:arguments:",
                init_with_format_locale_arguments as usize,
            ),
            ("stringByAppendingFormat:", ios_by_appending_format as usize),
        ],
    );
    class_methods(
        string,
        &[
            ("stringWithFormat:", ios_string_with_format as usize),
            ("localizedStringWithFormat:", ios_string_with_format as usize),
        ],
    );
    methods(mutable, &[("appendFormat:", ios_append_format as usize)]);
}

#[no_mangle]
extern "C" fn ios_string_with_format_impl(class: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    counted::autorelease(make_in(string_class_for(class), &format_object(format, arguments)))
}

#[no_mangle]
extern "C" fn ios_init_with_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    set(this, format_object(format, arguments).encode_utf16().collect());
    this
}

#[no_mangle]
extern "C" fn ios_append_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) {
    let mut value = units(this);
    value.extend(format_object(format, arguments).encode_utf16());
    set(this, value);
}

#[no_mangle]
extern "C" fn ios_by_appending_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    let mut value = get(this);
    value.push_str(&format_object(format, arguments));
    hand_out(&value)
}

#[no_mangle]
extern "C" fn ios_init_with_format_locale_impl(this: Id, _: Sel, format: Id, _locale: Id, arguments: *const u64) -> Id {
    set(this, format_object(format, arguments).encode_utf16().collect());
    this
}

extern "C" fn init_with_format_arguments(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    ios_init_with_format_impl(this, 0, format, arguments)
}

extern "C" fn init_with_format_locale_arguments(
    this: Id,
    _: Sel,
    format: Id,
    _locale: Id,
    arguments: *const u64,
) -> Id {
    ios_init_with_format_impl(this, 0, format, arguments)
}
