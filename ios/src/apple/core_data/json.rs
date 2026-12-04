//! `NSJSONSerialization`: converts JSON text to and from Apple Foundation objects.
//!
//! Used by `crate::apple::register` to expose `NSJSONSerialization` to iPhone apps that read or write
//! `NSDictionary`, `NSArray`, `NSString`, `NSNumber`, and `NSNull` graphs. Uses sibling modules
//! `collections`, `data`, and `string`, plus `apple::services::extras`, `apple::shared::{counted, object}`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: JSON option and error constants, the recursive-descent `Reader`, `register`,
//! JSON serializer and Objective-C entry points, and unit tests.

use super::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const MUTABLE_CONTAINERS: usize = 1;
const MUTABLE_LEAVES: usize = 2;
const ALLOW_FRAGMENTS: usize = 4;
const PRETTY_PRINTED: usize = 1;
const ASCII_CONTROL_LIMIT: u32 = 0x20;
const BACKSPACE_CODE: u16 = 8;
const FORM_FEED_CODE: u16 = 12;
const MAX_EXACT_INTEGER_FLOAT: f64 = 1e15;
const COCOA_READ_CORRUPT_ERROR: isize = 3840;

struct Reader<'a> {
    text: &'a [u8],
    position: usize,
    options: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.position < self.text.len() && matches!(self.text[self.position], b' ' | b'\t' | b'\n' | b'\r') {
            self.position += 1;
        }
    }

    fn take(&mut self, expected: u8) -> Result<(), String> {
        self.space();
        if self.text.get(self.position) == Some(&expected) {
            self.position += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", expected as char, self.position))
        }
    }

    fn value(&mut self) -> Result<Id, String> {
        self.space();
        match self.text.get(self.position) {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => {
                let text = self.string()?;
                let made = string::make(&text);
                Ok(if self.options & MUTABLE_LEAVES != 0 {
                    runtime::send(made, "mutableCopy", &[])
                } else {
                    made
                })
            }
            Some(b't') => self.word("true", collections::number_bool(true)),
            Some(b'f') => self.word("false", collections::number_bool(false)),
            Some(b'n') => self.word("null", null()),
            Some(byte) if *byte == b'-' || byte.is_ascii_digit() => self.number(),
            _ => Err(format!("unexpected text at {}", self.position)),
        }
    }

    fn word(&mut self, word: &str, value: Id) -> Result<Id, String> {
        if self.text[self.position..].starts_with(word.as_bytes()) {
            self.position += word.len();
            Ok(value)
        } else {
            Err(format!("unexpected text at {}", self.position))
        }
    }

    /// Parses JSON's number grammar: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`.
    fn number(&mut self) -> Result<Id, String> {
        let start = self.position;
        let bad = || format!("bad number at {start}");
        let digits = |reader: &mut Self| {
            let first = reader.position;
            while reader.text.get(reader.position).is_some_and(u8::is_ascii_digit) {
                reader.position += 1;
            }
            reader.position - first
        };
        if self.text.get(self.position) == Some(&b'-') {
            self.position += 1;
        }
        let leading_zero = self.text.get(self.position) == Some(&b'0');
        let whole = digits(self);
        if whole == 0 || (leading_zero && whole > 1) {
            return Err(bad());
        }
        let mut fraction = false;
        if self.text.get(self.position) == Some(&b'.') {
            self.position += 1;
            fraction = true;
            if digits(self) == 0 {
                return Err(bad());
            }
        }
        if matches!(self.text.get(self.position), Some(b'e' | b'E')) {
            self.position += 1;
            fraction = true;
            if matches!(self.text.get(self.position), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if digits(self) == 0 {
                return Err(bad());
            }
        }
        let text = std::str::from_utf8(&self.text[start..self.position]).map_err(|_| bad())?;
        if !fraction {
            if let Ok(whole) = text.parse::<i64>() {
                return Ok(collections::number_int(whole));
            }
        }
        text.parse::<f64>().map(collections::number_float).map_err(|_| bad())
    }

    fn string(&mut self) -> Result<String, String> {
        self.take(b'"')?;
        let mut units: Vec<u16> = Vec::new();
        let mut plain = Vec::new();
        let flush = |plain: &mut Vec<u8>, units: &mut Vec<u16>| -> Result<(), String> {
            units.extend(
                std::str::from_utf8(plain)
                    .map_err(|_| "text is not valid UTF-8".to_string())?
                    .encode_utf16(),
            );
            plain.clear();
            Ok(())
        };
        loop {
            let Some(&byte) = self.text.get(self.position) else {
                return Err("text ends inside a string".into());
            };
            self.position += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    flush(&mut plain, &mut units)?;
                    let Some(&escaped) = self.text.get(self.position) else {
                        return Err("text ends inside a string".into());
                    };
                    self.position += 1;
                    match escaped {
                        b'n' => units.push(b'\n' as u16),
                        b't' => units.push(b'\t' as u16),
                        b'r' => units.push(b'\r' as u16),
                        b'b' => units.push(BACKSPACE_CODE),
                        b'f' => units.push(FORM_FEED_CODE),
                        b'u' => {
                            let hex = self
                                .text
                                .get(self.position..self.position + 4)
                                .ok_or("short \\u escape")?;
                            if !hex.iter().all(u8::is_ascii_hexdigit) {
                                return Err("bad \\u escape".into());
                            }
                            let value = u16::from_str_radix(std::str::from_utf8(hex).unwrap_or(""), 16)
                                .map_err(|_| "bad \\u escape")?;
                            units.push(value);
                            self.position += 4;
                        }
                        b'"' | b'\\' | b'/' => units.push(escaped as u16),
                        _ => return Err(format!("bad escape at {}", self.position - 1)),
                    }
                }
                0..=0x1F => return Err(format!("control character inside a string at {}", self.position - 1)),
                _ => plain.push(byte),
            }
        }
        flush(&mut plain, &mut units)?;
        Ok(String::from_utf16_lossy(&units))
    }

    fn array(&mut self) -> Result<Id, String> {
        self.take(b'[')?;
        let mut list = Vec::new();
        self.space();
        if self.text.get(self.position) == Some(&b']') {
            self.position += 1;
        } else {
            loop {
                list.push(self.value()?);
                self.space();
                match self.text.get(self.position) {
                    Some(b',') => self.position += 1,
                    Some(b']') => {
                        self.position += 1;
                        break;
                    }
                    _ => return Err(format!("expected ',' or ']' at {}", self.position)),
                }
            }
        }
        let array = collections::array_from(&list);
        Ok(if self.options & MUTABLE_CONTAINERS != 0 {
            runtime::send(array, "mutableCopy", &[])
        } else {
            array
        })
    }

    fn object(&mut self) -> Result<Id, String> {
        self.take(b'{')?;
        let mut pairs = Vec::new();
        self.space();
        if self.text.get(self.position) == Some(&b'}') {
            self.position += 1;
        } else {
            loop {
                self.space();
                let key = string::make(&self.string()?);
                self.take(b':')?;
                let value = self.value()?;
                pairs.push((key, value));
                self.space();
                match self.text.get(self.position) {
                    Some(b',') => self.position += 1,
                    Some(b'}') => {
                        self.position += 1;
                        break;
                    }
                    _ => return Err(format!("expected ',' or '}}' at {}", self.position)),
                }
            }
        }
        let dictionary = collections::dictionary_from(&pairs);
        Ok(if self.options & MUTABLE_CONTAINERS != 0 {
            runtime::send(dictionary, "mutableCopy", &[])
        } else {
            dictionary
        })
    }
}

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

fn null() -> Id {
    runtime::send(runtime::class_named("NSNull"), "null", &[])
}

fn quote(text: &str, output: &mut String) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '/' => output.push_str("\\/"),
            character if (character as u32) < ASCII_CONTROL_LIMIT => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

fn write(object: Id, pretty: bool, depth: usize, output: &mut String) -> Result<(), String> {
    let indent = |output: &mut String, depth: usize| {
        if pretty {
            output.push('\n');
            output.push_str(&"  ".repeat(depth));
        }
    };
    if string::is_string(object) {
        quote(&string::get(object), output);
    } else if collections::is_dictionary(object) {
        output.push('{');
        let pairs = collections::dictionary_pairs(object);
        for (i, (key, value)) in pairs.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            indent(output, depth + 1);
            if !string::is_string(*key) {
                return Err("a dictionary key is not a string".into());
            }
            quote(&string::get(*key), output);
            output.push_str(if pretty { " : " } else { ":" });
            write(*value, pretty, depth + 1, output)?;
        }
        if !pairs.is_empty() {
            indent(output, depth);
        }
        output.push('}');
    } else if collections::is_array(object) {
        output.push('[');
        let items = collections::array_items(object);
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                output.push(',');
            }
            indent(output, depth + 1);
            write(*item, pretty, depth + 1, output)?;
        }
        if !items.is_empty() {
            indent(output, depth);
        }
        output.push(']');
    } else if collections::is_number(object) {
        if collections::number_is_bool(object) {
            output.push_str(if collections::number_as_i64(object) != 0 {
                "true"
            } else {
                "false"
            });
        } else {
            let value = collections::number_as_f64(object);
            if value.fract() == 0.0 && value.abs() < MAX_EXACT_INTEGER_FLOAT {
                output.push_str(&collections::number_as_i64(object).to_string());
            } else if value.is_finite() {
                output.push_str(&value.to_string());
            } else {
                return Err("a number is not finite".into());
            }
        }
    } else if object != 0 && object == null() {
        output.push_str("null");
    } else {
        return Err(format!(
            "a {} can't be written as JSON",
            string::describe_class_of(object)
        ));
    }
    Ok(())
}

fn set_error(error: *mut Id, reason: &str) {
    if !error.is_null() {
        unsafe { *error = extras::error("NSCocoaErrorDomain", COCOA_READ_CORRUPT_ERROR, reason) };
    }
}

extern "C" fn json_object_with_data(_: Class, _: Sel, bytes: Id, options: usize, error: *mut Id) -> Id {
    let content = data::bytes(bytes);
    let mut reader = Reader {
        text: &content,
        position: 0,
        options,
    };
    let result = reader.value().and_then(|value| {
        reader.space();
        if reader.position != reader.text.len() {
            return Err(format!("extra text at {}", reader.position));
        }
        let container = collections::is_dictionary(value) || collections::is_array(value);
        if !container && options & ALLOW_FRAGMENTS == 0 {
            return Err("the top level is not an object or array".into());
        }
        Ok(value)
    });
    match result {
        Ok(value) => value,
        Err(reason) => {
            set_error(error, &format!("JSON text not read: {reason}"));
            0
        }
    }
}

extern "C" fn data_with_json_object(_: Class, _: Sel, object: Id, options: usize, error: *mut Id) -> Id {
    let mut output = String::new();
    match write(object, options & PRETTY_PRINTED != 0, 0, &mut output) {
        Ok(()) => counted::autorelease(data::make(output.as_bytes())),
        Err(reason) => {
            set_error(error, &format!("JSON text not written: {reason}"));
            0
        }
    }
}

extern "C" fn is_valid_json_object(_: Class, _: Sel, object: Id) -> bool {
    (collections::is_dictionary(object) || collections::is_array(object))
        && write(object, false, 0, &mut String::new()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::run;

    fn read(text: &str) -> Result<Id, String> {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        let mut reader = Reader {
            text: text.as_bytes(),
            position: 0,
            options: ALLOW_FRAGMENTS,
        };
        let value = reader.value()?;
        reader.space();
        if reader.position != reader.text.len() {
            return Err("extra text".into());
        }
        Ok(value)
    }

    #[test]
    fn json_grammar_is_enforced() {
        for good in [
            "0",
            "-0",
            "12",
            "1.5",
            "-2e10",
            "3E+2",
            "1.25e-3",
            r#""a\/b\"\\""#,
            r#""\u00e9""#,
            "[1,{\"k\":null}]",
        ] {
            assert!(read(good).is_ok(), "{good} should be read");
        }
        for bad in ["01", "1.", ".5", "-", "1e", "+1", r#""\q""#, "\"a\tb\"", r#""\u12G4""#] {
            assert!(read(bad).is_err(), "{bad} should be refused");
        }
        assert_eq!(collections::number_as_i64(read("42").unwrap()), 42);
        assert_eq!(string::get(read(r#""\u00e9x""#).unwrap()), "éx");
    }
}
