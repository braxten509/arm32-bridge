//! `NSExpression` from text: `+expressionWithFormat:` and its two relatives.
//!
//! Used by `super::register`. Uses `super::format`'s parser, `super::format_factory`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime` and `crate::apple_system::libc`.
//!
//! Main parts, in order: the variadic trampoline, `register`, `parse_expression` and the three constructors.

use super::format::{FormatArguments, Parser};
use super::format_factory::raise_parse_error;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

crate::apple_system::libc::variadic!(ios_expression_with_format, 3, ios_expression_with_format_impl);

/// Registers the class methods that read an `NSExpression` from text.
pub(super) fn register(class: Class) {
    class_methods(
        class,
        &[
            ("expressionWithFormat:", ios_expression_with_format as usize),
            ("expressionWithFormat:arguments:", expression_with_arguments as usize),
            ("expressionWithFormat:argumentArray:", expression_with_array as usize),
        ],
    );
}

fn parse_expression(format: Id, arguments: FormatArguments<'_>) -> Id {
    let text = string::get(format);
    let mut parser = Parser::new(&text, arguments);
    let made = parser.expression().and_then(|made| {
        parser.skip_space();
        match parser.index == parser.characters.len() {
            true => Ok(made),
            false => parser.fail("unexpected text"),
        }
    });
    made.unwrap_or_else(|error| raise_parse_error(&text, &error, true))
}

#[no_mangle]
extern "C" fn ios_expression_with_format_impl(_: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    parse_expression(format, FormatArguments::Slots(arguments))
}

/// `+expressionWithFormat:arguments:`, whose list of arguments is one of 8-byte slots.
extern "C" fn expression_with_arguments(_: Class, _: Sel, format: Id, arguments: *const u64) -> Id {
    parse_expression(format, FormatArguments::Slots(arguments))
}

extern "C" fn expression_with_array(_: Class, _: Sel, format: Id, list: Id) -> Id {
    parse_expression(format, FormatArguments::List(&collections::array_items(list)))
}
