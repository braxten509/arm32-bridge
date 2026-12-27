//! Variadic `NSString` and `NSMutableString` format methods and `format_object` helper.
//!
//! Used by `super::register` to wire `stringWithFormat:`, `initWithFormat:`, `appendFormat:`, and
//! `stringByAppendingFormat:`, and exported via `super::format_object` for callers formatting
//! Objective-C format strings from variadic argument slots.
//!
//! Uses `super` storage helpers, `crate::apple::shared::object::{class_methods, methods}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::libc::variadic`, and
//! `crate::loader::varargs`, `super::plurals` for texts with a wording per number, and `core_data::numbers`
//! for the marks of a locale.
//!
//! Main parts, in order: assembly variadic trampolines, public `format_object`, sibling
//! `register_methods`, and the `#[no_mangle]` formatting implementations.

use super::plurals::{self, Numbers};
use super::{
    changed_by_own_method, get, hand_out, make_in, mutate_units_in_place, set, string_class_for, units_len, Range,
};
use crate::apple::core_data::numbers::{self, LocaleInfo};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::varargs;

// `stringWithFormat:` and friends take extra arguments in stack slots.
crate::apple_system::libc::variadic!(ios_string_with_format, 3, ios_string_with_format_impl);
crate::apple_system::libc::variadic!(ios_localized_string, 3, ios_localized_string_impl);
crate::apple_system::libc::variadic!(ios_init_with_format, 3, ios_init_with_format_impl);
crate::apple_system::libc::variadic!(ios_init_with_format_locale, 4, ios_init_with_format_locale_impl);
crate::apple_system::libc::variadic!(ios_append_format, 3, ios_append_format_impl);
crate::apple_system::libc::variadic!(ios_by_appending_format, 3, ios_by_appending_format_impl);

/// Formats an `NSString` format template using stack-passed variadic argument slots.
pub fn format_object(format: Id, arguments: *const u64) -> String {
    format_with(format, arguments, None)
}

/// Formats an `NSString` format template using `locale` (`nil` for unlocalized).
pub(super) fn format_in_locale(format: Id, arguments: *const u64, locale: Id) -> String {
    format_in(format, arguments, locale)
}

/// The same with numbers written as in `locale`: `1,234.5`. A nil locale writes them plainly.
fn format_in(format: Id, arguments: *const u64, locale: Id) -> String {
    let info = (locale != 0).then(|| numbers::locale_info(&numbers::locale_identifier(locale)));
    format_with(format, arguments, info.as_ref())
}

fn format_with(format: Id, arguments: *const u64, info: Option<&LocaleInfo>) -> String {
    let text = get(format);
    let template = plurals::choose(format, &text, &Numbers::Slots(arguments)).unwrap_or(text);
    let arguments = &mut varargs::Args::new(arguments);
    let bytes = match info {
        Some(info) => varargs::format_localized(template.as_bytes(), arguments, info),
        None => varargs::format(template.as_bytes(), arguments, true),
    };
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
            ("gamebridge_formatForValues:", plurals::format_for_values as usize),
        ],
    );
    class_methods(
        string,
        &[
            ("stringWithFormat:", ios_string_with_format as usize),
            ("localizedStringWithFormat:", ios_localized_string as usize),
        ],
    );
    methods(mutable, &[("appendFormat:", ios_append_format as usize)]);
}

#[no_mangle]
extern "C" fn ios_string_with_format_impl(class: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    counted::autorelease(make_in(string_class_for(class), &format_object(format, arguments)))
}

#[no_mangle]
extern "C" fn ios_localized_string_impl(class: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    counted::autorelease(make_in(string_class_for(class), &format_in(format, arguments, locale)))
}

#[no_mangle]
extern "C" fn ios_init_with_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    set(this, format_object(format, arguments).encode_utf16().collect());
    this
}

#[no_mangle]
extern "C" fn ios_append_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) {
    let formatted = format_object(format, arguments);
    let end = Range {
        location: units_len(this),
        length: 0,
    };
    let change = [(end, formatted.encode_utf16().collect::<Vec<u16>>())];
    if !changed_by_own_method(this, &change) {
        mutate_units_in_place(this, |value| value.extend_from_slice(&change[0].1));
    }
}

#[no_mangle]
extern "C" fn ios_by_appending_format_impl(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    let mut value = get(this);
    value.push_str(&format_object(format, arguments));
    hand_out(&value)
}

#[no_mangle]
extern "C" fn ios_init_with_format_locale_impl(this: Id, _: Sel, format: Id, locale: Id, arguments: *const u64) -> Id {
    set(this, format_in(format, arguments, locale).encode_utf16().collect());
    this
}

extern "C" fn init_with_format_arguments(this: Id, _: Sel, format: Id, arguments: *const u64) -> Id {
    ios_init_with_format_impl(this, 0, format, arguments)
}

extern "C" fn init_with_format_locale_arguments(this: Id, _: Sel, format: Id, locale: Id, arguments: *const u64) -> Id {
    ios_init_with_format_locale_impl(this, 0, format, locale, arguments)
}
