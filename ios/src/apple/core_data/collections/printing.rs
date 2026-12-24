//! How collections print themselves: the multi-line layout of `-description` that `%@` shows.
//!
//! Used by the `description` methods of arrays, dictionaries, sets and ordered sets, by
//! `dictionary_operations` for `.strings` text, and by other classes that quote a value. Uses
//! `super` to read collections and `core_data::string` for the text of their entries.
//!
//! ```text
//! {
//!     name = value;
//!     list =     (
//!         1,
//!         "2.5"
//!     );
//! }
//! ```
//!
//! Main parts, in order: `list_text`, `dictionary_text`, `quoted` and `escaped`, and how one entry
//! is written.

use super::{array_items, dictionary_pairs, is_array, is_dictionary, is_number};
use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};

const INDENT: &str = "    ";

/// The text of a list between `open` and `close`, nested `level` steps deep.
pub(crate) fn list_text(items: &[Id], open: &str, close: &str, level: usize) -> String {
    let margin = INDENT.repeat(level);
    let entries: Vec<String> = items
        .iter()
        .map(|&item| format!("{margin}{INDENT}{}", entry_text(item, level + 1)))
        .collect();
    let mut body = entries.join(",\n");
    if !body.is_empty() {
        body.push('\n');
    }
    format!("{margin}{open}\n{body}{margin}{close}")
}

/// The text of a dictionary nested `level` steps deep, with its keys in order when they have one.
pub(crate) fn dictionary_text(dictionary: Id, level: usize) -> String {
    let margin = INDENT.repeat(level);
    let entries: String = sorted_pairs(dictionary)
        .into_iter()
        .map(|(key, value)| {
            format!(
                "{margin}{INDENT}{} = {};\n",
                entry_text(key, level + 1),
                entry_text(value, level + 1)
            )
        })
        .collect();
    format!("{margin}{{\n{entries}{margin}}}")
}

/// A dictionary's entries, sorted when every key is a string or every key is a number.
pub(crate) fn sorted_pairs(dictionary: Id) -> Vec<(Id, Id)> {
    let mut pairs = dictionary_pairs(dictionary);
    let all = |kind: fn(Id) -> bool| pairs.iter().all(|&(key, _)| kind(key));
    if all(string::is_string) || all(is_number) {
        let order = |first: Id, second: Id| (runtime::send(first, "compare:", &[second]) as isize).cmp(&0);
        pairs.sort_by(|first, second| order(first.0, second.0));
    }
    pairs
}

/// Puts text in quotes unless it is only ASCII letters and digits.
pub(crate) fn quoted(text: &str) -> String {
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        text.to_string()
    } else {
        format!("\"{}\"", escaped(text))
    }
}

/// Writes quotes, backslashes, control characters and everything beyond ASCII as escapes.
pub(crate) fn escaped(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for unit in text.encode_utf16() {
        match unit {
            0x07 => output.push_str("\\a"),
            0x08 => output.push_str("\\b"),
            0x09 => output.push_str("\\t"),
            0x0A => output.push_str("\\n"),
            0x0B => output.push_str("\\v"),
            0x0C => output.push_str("\\f"),
            0x22 => output.push_str("\\\""),
            0x5C => output.push_str("\\\\"),
            0..0x80 => output.push(unit as u8 as char),
            _ => output.push_str(&format!("\\U{unit:04x}")),
        }
    }
    output
}

/// One entry: nested lists and dictionaries keep their layout, data its braces, the rest is quoted.
fn entry_text(item: Id, level: usize) -> String {
    if is_array(item) {
        return list_text(&array_items(item), "(", ")", level);
    }
    if is_dictionary(item) {
        return dictionary_text(item, level);
    }
    let text = string::describe(item);
    if data::is_data(item) {
        text
    } else {
        quoted(&text)
    }
}
