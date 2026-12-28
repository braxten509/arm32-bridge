//! Apple property lists (XML, binary `bplist00`, and OpenStep text) and Foundation conversion.
//!
//! Used by `crate::apple::register`, sibling `core_data` modules (`collections`, `core_foundation`,
//! `data`, `keychain`), `apple::services::system` (keyed archives), `fw::graphics::text`, and
//! `fw::storyboard`. Uses sibling `collections`, `data`, `dates`, `string`, `apple::services::extras`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: submodule declarations and re-exports, the `Value` tree type, format-auto
//! parsers (`parse`, `parse_strings`), and Foundation object conversion (`to_object`,
//! `to_immutable_object`, `from_object`). `reading` reads as Apple's public readers do, and
//! `refusals` holds the errors for what can't be saved or read.

pub mod binary;
mod openstep;
mod reading;
mod refusals;
mod serialization;
pub mod xml_format;

#[cfg(feature = "own_tests")]
mod plist_tests;

use super::{collections, data, dates, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub use binary::to_binary;
pub(crate) use reading::value_read;
pub(crate) use refusals::bytes_to_save;
pub use serialization::register;
pub use xml_format::{base64_decode, base64_encode, to_xml};

/// Bounds conversion and reading so a cyclic or deeply nested list cannot exhaust the stack.
/// Apple's writes a list a thousand arrays deep, so the bound is above that.
const MAX_NESTING_DEPTH: usize = 1024;

/// One node in a parsed or constructed Apple property list.
#[derive(Debug, Clone)]
pub enum Value {
    Dict(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    Integer(i64),
    Unsigned(u64),
    Real(f64),
    Bool(bool),
    Data(Vec<u8>),
    Date(f64),
    /// Object reference number inside a keyed archive (binary lists use a UID marker; XML lists use `CF$UID`).
    Uid(u64),
}

impl Value {
    /// Returns the object table index this value stands for in a keyed archive, if it is a UID.
    pub fn as_uid(&self) -> Option<u64> {
        match self {
            Value::Uid(number) => Some(*number),
            Value::Dict(entries) if entries.len() == 1 && entries[0].0 == "CF$UID" => match entries[0].1 {
                Value::Integer(number) if number >= 0 => Some(number as u64),
                Value::Unsigned(number) => Some(number),
                _ => None,
            },
            _ => None,
        }
    }

    /// Looks up `key` when this value is a `Value::Dict`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(entries) => entries
                .iter()
                .find(|(entry_key, _)| entry_key == key)
                .map(|(_, entry_value)| entry_value),
            _ => None,
        }
    }
}

/// Parses an XML, binary, or braced/parenthesized OpenStep property list document.
///
/// Bare `.strings` tables without outer braces are rejected here so damaged files are detected;
/// use [`parse_strings`] for `.strings` files.
pub fn parse(bytes: &[u8]) -> Option<Value> {
    parse_any(bytes, false)
}

/// Parses a `.strings` table or property list, allowing unbraced entries and empty files.
pub fn parse_strings(bytes: &[u8]) -> Option<Value> {
    parse_any(bytes, true)
}

/// Converts `value` into Foundation objects with mutable dictionaries and arrays.
pub fn to_object(value: &Value) -> Id {
    to_objects(value, true)
}

/// Converts `value` into Foundation objects with immutable dictionaries and arrays.
pub fn to_immutable_object(value: &Value) -> Id {
    to_objects(value, false)
}

/// Converts a Foundation property-list object graph into a [`Value`], rejecting unsupported types.
pub fn from_object(object: Id) -> Option<Value> {
    value_of(object, 0).ok()
}

/// The object as a [`Value`], else why Apple's says it can't be saved, where that is known.
fn value_of(object: Id, depth: usize) -> Result<Value, Option<String>> {
    if object == 0 {
        return Err(Some("property lists cannot contain NULL".into()));
    }
    if depth > MAX_NESTING_DEPTH {
        return Err(None);
    }
    if string::is_string(object) {
        return Ok(Value::String(string::get(object)));
    }
    // One value that isn't a list (or a key that isn't a string) makes the
    // whole list not one, as Apple's: nothing is dropped quietly.
    if collections::is_dictionary(object) {
        let entries = collections::dictionary_pairs(object)
            .into_iter()
            .map(|(key, value)| {
                if !string::is_string(key) {
                    return Err(Some(refusals::wrong_key(key)));
                }
                Ok((string::get(key), value_of(value, depth + 1)?))
            })
            .collect::<Result<_, _>>()?;
        return Ok(Value::Dict(entries));
    }
    if collections::is_array(object) {
        return Ok(Value::Array(
            collections::array_items(object)
                .into_iter()
                .map(|item| value_of(item, depth + 1))
                .collect::<Result<_, _>>()?,
        ));
    }
    if collections::is_number(object) {
        // The number's own kind and exact value (integers don't pass through a double).
        return Ok(number_value(object));
    }
    if data::is_data(object) {
        return Ok(Value::Data(data::bytes(object)));
    }
    let date_class = runtime::class_named("NSDate");
    if date_class != 0 && runtime::send(object, "isKindOfClass:", &[date_class]) & 0xFF != 0 {
        return Ok(Value::Date(dates::date_seconds(object)));
    }
    crate::log!("can't save {} in a settings file", string::describe(object));
    Err(Some(refusals::wrong_value(object)))
}

/// Uses the same primitive representation in property lists and keyed archives.
pub fn number_value(object: Id) -> Value {
    if collections::number_is_bool(object) {
        Value::Bool(collections::number_as_i64(object) != 0)
    } else if let Some(value) = collections::number_unsigned_value(object) {
        Value::Unsigned(value)
    } else if collections::number_is_float(object) {
        Value::Real(collections::number_as_f64(object))
    } else {
        Value::Integer(collections::number_as_i64(object))
    }
}

fn parse_any(bytes: &[u8], allow_strings: bool) -> Option<Value> {
    if bytes.starts_with(b"bplist00") {
        return binary::parse_binary(bytes);
    }
    let text = decode_text(bytes);
    let head = text.trim_start();
    if is_xml(head) {
        return xml_format::parse_xml(&text);
    }
    if allow_strings || head.starts_with('{') || head.starts_with('(') {
        openstep::parse_text(&text)
    } else {
        None
    }
}

fn is_xml(head: &str) -> bool {
    head.starts_with("<?xml") || head.starts_with("<!DOCTYPE") || head.starts_with("<plist")
}

/// Decodes property-list text bytes from UTF-16 (when a BOM is present) or UTF-8.
fn decode_text(bytes: &[u8]) -> String {
    let units = |big_endian: bool| {
        bytes[2..].chunks_exact(2).map(move |pair| {
            if big_endian {
                u16::from_be_bytes([pair[0], pair[1]])
            } else {
                u16::from_le_bytes([pair[0], pair[1]])
            }
        })
    };
    match bytes {
        [0xFF, 0xFE, ..] => char::decode_utf16(units(false))
            .map(|decoded| decoded.unwrap_or('\u{FFFD}'))
            .collect(),
        [0xFE, 0xFF, ..] => char::decode_utf16(units(true))
            .map(|decoded| decoded.unwrap_or('\u{FFFD}'))
            .collect(),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn to_objects(value: &Value, mutable: bool) -> Id {
    // A changeable copy takes the place of what was made.
    let maybe_mutable = |object: Id| {
        if mutable {
            let copy = runtime::send(object, "mutableCopy", &[]);
            counted::release(object);
            copy
        } else {
            object
        }
    };
    match value {
        Value::Dict(entries) => {
            let pairs: Vec<(Id, Id)> = entries
                .iter()
                .map(|(key, entry)| (string::hand_out(key), to_objects(entry, mutable)))
                .collect();
            let made = collections::dictionary_from(&pairs);
            // The dictionary keeps them now.
            pairs.into_iter().for_each(|(_, value)| counted::release(value));
            maybe_mutable(made)
        }
        Value::Array(items) => {
            let list: Vec<Id> = items.iter().map(|item| to_objects(item, mutable)).collect();
            let made = collections::array_from(&list);
            list.into_iter().for_each(counted::release);
            maybe_mutable(made)
        }
        Value::String(text) => string::make(text),
        Value::Integer(number) => collections::number_int(*number),
        Value::Unsigned(number) => collections::number_unsigned(*number),
        Value::Real(float_value) => collections::number_float(*float_value),
        Value::Bool(flag) => collections::number_bool(*flag),
        Value::Data(bytes) => data::make(bytes),
        Value::Date(seconds) => extras::date(*seconds),
        Value::Uid(number) => collections::number_int(*number as i64),
    }
}
