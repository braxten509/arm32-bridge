//! `NSJSONSerialization`: converts JSON text to and from Apple Foundation objects.
//!
//! Used by `crate::apple::register` to expose `NSJSONSerialization` to iPhone apps that read or write
//! `NSDictionary`, `NSArray`, `NSString`, `NSNumber`, and `NSNull` graphs. Uses sibling modules
//! `collections`, `data`, `json_reader`, and `string`, plus `apple::services::extras`,
//! `apple::shared::{counted, object}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: option and error constants, `register`, the writer, and the Objective-C
//! entry points.

use super::json_reader::{self, null, ALLOW_FRAGMENTS};
use super::string::compare::{compare, CASE_INSENSITIVE, NUMERIC};
use super::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const PRETTY_PRINTED: usize = 1;
const SORTED_KEYS: usize = 2;
const PLAIN_SLASHES: usize = 8;
const ASCII_CONTROL_LIMIT: u32 = 0x20;
/// Digits that keep every double exact.
const EXACT_DIGITS: i32 = 17;
const COCOA_READ_CORRUPT_ERROR: isize = 3840;

/// Registers the `NSJSONSerialization` class and its JSON encoding/decoding class methods.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSJSONSerialization", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("JSONObjectWithData:options:error:", json_object_with_data as usize),
            ("dataWithJSONObject:options:error:", data_with_json_object as usize),
            ("isValidJSONObject:", is_valid_json_object as usize),
        ],
    );
}

fn quote(text: &str, options: usize, output: &mut String) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{8}' => output.push_str("\\b"),
            '\u{c}' => output.push_str("\\f"),
            '/' if options & PLAIN_SLASHES == 0 => output.push_str("\\/"),
            character if (character as u32) < ASCII_CONTROL_LIMIT => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

/// Starts a new line inside a pretty-printed text.
fn new_line(options: usize, depth: usize, output: &mut String) {
    if options & PRETTY_PRINTED != 0 {
        output.push('\n');
        output.push_str(&"  ".repeat(depth));
    }
}

/// An empty list still takes an empty line when pretty-printed.
fn close(options: usize, depth: usize, is_empty: bool, bracket: char, output: &mut String) {
    if is_empty && options & PRETTY_PRINTED != 0 {
        output.push('\n');
    }
    new_line(options, depth, output);
    output.push(bracket);
}

/// Writes one value, or gives the reason of the exception Apple raises.
fn write(object: Id, options: usize, depth: usize, output: &mut String) -> Result<(), String> {
    if string::is_string(object) {
        quote(&string::get(object), options, output);
    } else if collections::is_dictionary(object) {
        write_dictionary(object, options, depth, output)?;
    } else if collections::is_array(object) {
        output.push('[');
        let items = collections::array_items(object);
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            new_line(options, depth + 1, output);
            write(*item, options, depth + 1, output)?;
        }
        close(options, depth, items.is_empty(), ']', output);
    } else if collections::is_number(object) {
        output.push_str(&number_text(object)?);
    } else if object != 0 && object == null() {
        output.push_str("null");
    } else {
        return Err(format!(
            "Invalid type in JSON write ({})",
            string::describe_class_of(object)
        ));
    }
    Ok(())
}

fn write_dictionary(object: Id, options: usize, depth: usize, output: &mut String) -> Result<(), String> {
    let mut pairs = collections::dictionary_pairs(object);
    if pairs.iter().any(|(key, _)| !string::is_string(*key)) {
        return Err("Invalid (non-string) key in JSON dictionary".into());
    }
    if options & SORTED_KEYS != 0 {
        pairs.sort_by(|(first, _), (second, _)| {
            let (first, second) = (string::units(*first), string::units(*second));
            compare(&first, &second, CASE_INSENSITIVE | NUMERIC)
                .cmp(&0)
                .then_with(|| first.cmp(&second))
        });
    }
    output.push('{');
    for (index, (key, value)) in pairs.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        new_line(options, depth + 1, output);
        quote(&string::get(*key), options, output);
        output.push_str(if options & PRETTY_PRINTED != 0 { " : " } else { ":" });
        write(*value, options, depth + 1, output)?;
    }
    close(options, depth, pairs.is_empty(), '}', output);
    Ok(())
}

fn number_text(number: Id) -> Result<String, String> {
    if collections::number_is_bool(number) {
        return Ok((collections::number_as_i64(number) != 0).to_string());
    }
    let value = collections::number_as_f64(number);
    if value.is_nan() {
        return Err("Invalid number value (NaN) in JSON write".into());
    }
    if value.is_infinite() {
        return Err("Invalid number value (infinite) in JSON write".into());
    }
    Ok(if collections::number_is_float(number) {
        collections::general_text(value, EXACT_DIGITS)
    } else {
        string::get(runtime::send(number, "stringValue", &[]))
    })
}

fn raise(reason: String) {
    collections::raise_named("NSInvalidArgumentException", reason);
}

extern "C" fn json_object_with_data(_: Class, _: Sel, bytes: Id, options: usize, error: *mut Id) -> Id {
    if bytes == 0 {
        raise("data parameter is nil".into());
        return 0;
    }
    let failure = match json_reader::read(&data::bytes(bytes), options) {
        Ok(value) => return value,
        Err(failure) => failure,
    };
    if !error.is_null() {
        let mut details = vec![(
            string::hand_out("NSDebugDescription"),
            string::hand_out(&failure.reason),
        )];
        if let Some(position) = failure.position {
            details.push((
                string::hand_out("NSJSONSerializationErrorIndex"),
                collections::number_int(position as i64),
            ));
        }
        let made = runtime::send(
            runtime::class_named("NSError"),
            "errorWithDomain:code:userInfo:",
            &[
                string::hand_out("NSCocoaErrorDomain"),
                COCOA_READ_CORRUPT_ERROR as usize,
                counted::autorelease(collections::dictionary_from(&details)),
            ],
        );
        unsafe { *error = made };
    }
    0
}

/// Objects that JSON has no words for are the game's mistake, so they raise and set no error.
extern "C" fn data_with_json_object(_: Class, _: Sel, object: Id, options: usize, _error: *mut Id) -> Id {
    if object == 0 {
        raise("*** +[NSJSONSerialization dataWithJSONObject:options:error:]: value parameter is nil".into());
        return 0;
    }
    if !is_container(object) && options & ALLOW_FRAGMENTS == 0 {
        raise(
            "*** +[NSJSONSerialization dataWithJSONObject:options:error:]: Invalid top-level type in JSON write".into(),
        );
        return 0;
    }
    let mut output = String::new();
    match write(object, options, 0, &mut output) {
        Ok(()) => counted::autorelease(data::make(output.as_bytes())),
        Err(reason) => {
            raise(reason);
            0
        }
    }
}

fn is_container(object: Id) -> bool {
    collections::is_dictionary(object) || collections::is_array(object)
}

extern "C" fn is_valid_json_object(_: Class, _: Sel, object: Id) -> bool {
    is_container(object) && write(object, 0, 0, &mut String::new()).is_ok()
}
