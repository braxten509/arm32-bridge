//! Objective-C factory methods and variadic entry points for predicate format strings.
//!
//! Used by `super::mod` (which re-exports `from_format`), `super::register`, and `super::expression_formats`.
//! Uses `super::format::{FormatArguments, Parser}`, `super::{make_predicate, Predicate}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::{libc, mach}`.
//!
//! Main parts, in order: variadic `+predicateWithFormat:` trampoline, `from_format`, `register`,
//! parse and exception helpers, and Objective-C format/value/block factory methods.

use super::format::{FormatArguments, Parser};
use super::{make_predicate, Predicate};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

crate::apple_system::libc::variadic!(ios_predicate_with_format, 3, ios_predicate_with_format_impl);

/// Parses a predicate format string with 8-byte variadic argument slots, returning `0` on error.
pub fn from_format(format: &str, variadic_arguments: *const u64) -> Id {
    match parse(format, FormatArguments::Slots(variadic_arguments)) {
        Ok(predicate_id) => predicate_id,
        Err(error) => {
            crate::log!("NSPredicate: can't read the format: {error}; nil");
            0
        }
    }
}

/// Registers `+predicateWithFormat:` and `+predicateWithValue:` class methods on `NSPredicate`.
pub(super) fn register(predicate_class: Class) {
    class_methods(
        predicate_class,
        &[
            ("predicateWithFormat:", ios_predicate_with_format as usize),
            (
                "predicateWithFormat:arguments:",
                predicate_with_format_arguments as usize,
            ),
            (
                "predicateWithFormat:argumentArray:",
                predicate_with_format_array as usize,
            ),
            ("predicateWithValue:", predicate_with_value as usize),
            ("predicateWithBlock:", predicate_with_block as usize),
        ],
    );
}

fn parse(format: &str, arguments: FormatArguments<'_>) -> Result<Id, String> {
    let mut parser = Parser::new(format, arguments);
    let result = parser.predicate()?;
    parser.skip_space();
    if parser.index != parser.characters.len() {
        return parser.fail("unexpected text");
    }
    Ok(result)
}

/// Raises for a text that is no predicate or no expression, in Apple's words.
pub(super) fn raise_parse_error(format: &str, error: &str, is_expression: bool) -> Id {
    let reason = if let Some(exact) = error.strip_prefix('!') {
        exact.to_string()
    } else if is_expression {
        format!("Unable to parse the format string \"{format} == 1\"")
    } else {
        format!("Unable to parse the format string \"{format}\"")
    };
    collections::raise_named("NSInvalidArgumentException", reason);
    0
}

#[no_mangle]
extern "C" fn ios_predicate_with_format_impl(
    _class: Class,
    _selector: Sel,
    format: Id,
    variadic_arguments: *const u64,
) -> Id {
    let text = string::get(format);
    parse(&text, FormatArguments::Slots(variadic_arguments))
        .unwrap_or_else(|error| raise_parse_error(&text, &error, false))
}

/// `+predicateWithFormat:arguments:` (arm64 `va_list` points directly at the 8-byte slots).
extern "C" fn predicate_with_format_arguments(
    _class: Class,
    _selector: Sel,
    format: Id,
    variadic_arguments: *const u64,
) -> Id {
    let text = string::get(format);
    parse(&text, FormatArguments::Slots(variadic_arguments))
        .unwrap_or_else(|error| raise_parse_error(&text, &error, false))
}

extern "C" fn predicate_with_format_array(_class: Class, _selector: Sel, format: Id, list: Id) -> Id {
    let text = string::get(format);
    let items = collections::array_items(list);
    parse(&text, FormatArguments::List(&items)).unwrap_or_else(|error| raise_parse_error(&text, &error, false))
}

extern "C" fn predicate_with_value(_class: Class, _selector: Sel, value: u8) -> Id {
    make_predicate(Predicate::Value(value != 0))
}

extern "C" fn predicate_with_block(_class: Class, _selector: Sel, block: usize) -> Id {
    if block == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "+predicateWithBlock: needs a block".into(),
        );
        return 0;
    }
    make_predicate(Predicate::Block(block_copy(block as *mut BlockHeader) as usize))
}
