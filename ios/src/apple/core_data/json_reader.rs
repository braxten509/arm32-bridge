//! Reads JSON text into Foundation objects, with Apple's rules and Apple's error wording.
//!
//! Used by `super::json` (`NSJSONSerialization`). Uses sibling modules `collections` and `string`,
//! and `apple_objects::runtime`.
//!
//! Like Apple's reader it lets a comma end a list and keeps the first of two equal keys.
//!
//! Main parts, in order: option constants, `Failure`, `text_of` (which text encoding the data is
//! in), the recursive-descent `Reader`, and unit tests.

use std::borrow::Cow;

use super::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const MUTABLE_CONTAINERS: usize = 1;
const MUTABLE_LEAVES: usize = 2;
pub(super) const ALLOW_FRAGMENTS: usize = 4;
const BACKSPACE_CODE: u16 = 8;
const FORM_FEED_CODE: u16 = 12;
const BYTE_ORDER_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];
const HIGH_SURROGATES: std::ops::RangeInclusive<u16> = 0xD800..=0xDBFF;
const LOW_SURROGATES: std::ops::RangeInclusive<u16> = 0xDC00..=0xDFFF;
const HEX_ESCAPE_DIGITS: usize = 4;
/// How many lists and objects may stand inside each other around a value.
const DEEPEST_NESTING: usize = 512;

/// Why the text could not be read, and the byte where reading stopped.
#[derive(Debug)]
pub(super) struct Failure {
    pub(super) reason: String,
    pub(super) position: Option<usize>,
}

pub(super) type Reading<T> = Result<T, Failure>;

fn failure<T>(reason: &str, position: usize) -> Reading<T> {
    Err(Failure {
        reason: reason.into(),
        position: Some(position),
    })
}

/// The data as UTF-8, without its byte order mark. Zero bytes near the start mean UTF-16.
fn text_of(data: &[u8]) -> Cow<'_, [u8]> {
    if let Some(rest) = data.strip_prefix(&BYTE_ORDER_MARK) {
        return rest.into();
    }
    let little_endian = match data {
        [0xFF, 0xFE, ..] => true,
        [0xFE, 0xFF, ..] => false,
        [first, 0, ..] if *first != 0 => true,
        [0, second, ..] if *second != 0 => false,
        _ => return data.into(),
    };
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|pair| {
            let pair = [pair[0], pair[1]];
            if little_endian {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        })
        .collect();
    let text = String::from_utf16_lossy(&units);
    text.trim_start_matches('\u{feff}').as_bytes().to_vec().into()
}

/// Reads a whole JSON text.
pub(super) fn read(data: &[u8], options: usize) -> Reading<Id> {
    if data.is_empty() {
        return Err(Failure {
            reason: "Unable to parse empty data.".into(),
            position: None,
        });
    }
    let text = text_of(data);
    let mut reader = Reader {
        text: &text,
        position: 0,
        options,
        depth: 0,
    };
    reader.space();
    let result = match reader.next() {
        None => failure("JSON text did not have any content", reader.position),
        Some(b'{' | b'[') => reader.value(),
        Some(_) if options & ALLOW_FRAGMENTS == 0 => failure(
            "JSON text did not start with array or object and option to allow fragments not set.",
            reader.position,
        ),
        Some(_) => reader.value(),
    };
    let result = result.and_then(|value| {
        reader.space();
        match reader.next() {
            None => Ok(value),
            Some(_) => failure("Garbage at end", reader.position),
        }
    });
    result.map_err(|error| Failure {
        reason: match error.position {
            Some(position) => format!("{} around {}.", error.reason, place(&text, position)),
            None => error.reason,
        },
        position: error.position,
    })
}

/// `line 1, column 5`: lines count from one and columns from zero.
fn place(text: &[u8], position: usize) -> String {
    let before = &text[..position.min(text.len())];
    let line = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let column = before.iter().rev().take_while(|&&byte| byte != b'\n').count();
    format!("line {line}, column {column}")
}

struct Reader<'a> {
    text: &'a [u8],
    position: usize,
    options: usize,
    /// How many lists and objects are open.
    depth: usize,
}

impl Reader<'_> {
    fn next(&self) -> Option<u8> {
        self.text.get(self.position).copied()
    }

    fn space(&mut self) {
        while matches!(self.next(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.position += 1;
        }
    }

    /// Reads one value, autoreleased: whoever keeps it holds it, and a failed reading leaves nothing.
    fn value(&mut self) -> Reading<Id> {
        self.space();
        if self.depth > DEEPEST_NESTING {
            return failure("Too many nested arrays or dictionaries", self.position);
        }
        let made = match self.next() {
            Some(b'{') => self.nested(Self::object),
            Some(b'[') => self.nested(Self::array),
            Some(b'"') => {
                let made = string::make(&self.string()?);
                Ok(if self.options & MUTABLE_LEAVES != 0 {
                    changeable(made)
                } else {
                    made
                })
            }
            // The two booleans are shared, so each use is held first.
            Some(b't') => self.word("true", || counted::retain(collections::number_bool(true))),
            Some(b'f') => self.word("false", || counted::retain(collections::number_bool(false))),
            Some(b'n') => self.word("null", null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => failure("Invalid value", self.position),
            None => failure("Unexpected end of file", self.position),
        };
        made.map(counted::autorelease)
    }

    fn nested(&mut self, read: fn(&mut Self) -> Reading<Id>) -> Reading<Id> {
        self.depth += 1;
        let made = read(self);
        self.depth -= 1;
        made
    }

    fn word(&mut self, word: &str, value: impl Fn() -> Id) -> Reading<Id> {
        let rest = &self.text[self.position..];
        if rest.starts_with(word.as_bytes()) {
            self.position += word.len();
            Ok(value())
        } else if rest.len() < word.len() {
            failure("Unexpected end of file during JSON parse.", self.position)
        } else {
            failure("Invalid value", self.position)
        }
    }

    /// Passes over digits and says how many there were.
    fn digits(&mut self) -> usize {
        let first = self.position;
        while self.next().is_some_and(|byte| byte.is_ascii_digit()) {
            self.position += 1;
        }
        self.position - first
    }

    /// Parses JSON's number grammar: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`.
    fn number(&mut self) -> Reading<Id> {
        let start = self.position;
        if self.next() == Some(b'-') {
            self.position += 1;
        }
        let leading_zero = self.next() == Some(b'0');
        let first_digit = self.position;
        let whole = self.digits();
        if whole == 0 {
            return failure("Number with minus sign but no digits", self.position);
        }
        if leading_zero && whole > 1 {
            return failure("Number with leading zero", first_digit + 1);
        }
        let mut fraction = false;
        if self.next() == Some(b'.') {
            self.position += 1;
            fraction = true;
            if self.digits() == 0 {
                return failure("Number with decimal point but no additional digits", self.position);
            }
        }
        if matches!(self.next(), Some(b'e' | b'E')) {
            self.position += 1;
            fraction = true;
            if matches!(self.next(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if self.digits() == 0 {
                return failure("Number with exponent but no additional digits", self.position);
            }
        }
        let text = String::from_utf8_lossy(&self.text[start..self.position]).into_owned();
        if !fraction {
            if let Ok(whole) = text.parse::<i64>() {
                return Ok(collections::number_int(whole));
            }
            if let Ok(whole) = text.parse::<u64>() {
                return Ok(collections::number_unsigned(whole));
            }
            // Whole numbers too big for 64 bits keep all their digits.
            let decimal = runtime::class_named("NSDecimalNumber");
            let made = runtime::send(decimal, "decimalNumberWithString:", &[string::hand_out(&text)]);
            // It comes autoreleased, and `value` expects one to give up.
            return Ok(counted::retain(made));
        }
        match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(collections::number_float(value)),
            _ => failure("Number wound up as NaN", start),
        }
    }

    fn string(&mut self) -> Reading<String> {
        let start = self.position;
        self.position += 1;
        let mut text = String::new();
        let mut plain = self.position;
        loop {
            let Some(byte) = self.next() else {
                return failure("Unterminated string", start);
            };
            if !matches!(byte, b'"' | b'\\' | 0..=0x1F) {
                self.position += 1;
                continue;
            }
            match std::str::from_utf8(&self.text[plain..self.position]) {
                Ok(piece) => text.push_str(piece),
                Err(_) => return failure("Unable to convert data to string", plain),
            }
            match byte {
                b'"' => break,
                b'\\' => text.push(self.escape(start)?),
                _ => return failure("Unescaped control character", self.position),
            }
            plain = self.position;
        }
        self.position += 1;
        Ok(text)
    }

    /// Reads one escape, starting at its backslash; `string_start` is where its string began.
    fn escape(&mut self, string_start: usize) -> Reading<char> {
        let start = self.position;
        let Some(&letter) = self.text.get(start + 1) else {
            return failure("Unterminated string", string_start);
        };
        self.position += 2;
        let unit = match letter {
            b'n' => u16::from(b'\n'),
            b't' => u16::from(b'\t'),
            b'r' => u16::from(b'\r'),
            b'b' => BACKSPACE_CODE,
            b'f' => FORM_FEED_CODE,
            b'"' | b'\\' | b'/' => u16::from(letter),
            b'u' => {
                let first = self.hex(start)?;
                if !HIGH_SURROGATES.contains(&first) {
                    first
                } else {
                    let missing = "Unexpected end of file during string parse \
                                   (expected low-surrogate code point but did not find one).";
                    if !self.text[self.position..].starts_with(b"\\u") {
                        return failure(missing, start);
                    }
                    self.position += 2;
                    let second = self.hex(start)?;
                    return match char::decode_utf16([first, second]).next() {
                        Some(Ok(character)) if LOW_SURROGATES.contains(&second) => Ok(character),
                        _ => failure(missing, start),
                    };
                }
            }
            _ => return failure("Invalid escape sequence", start),
        };
        match char::from_u32(u32::from(unit)) {
            Some(character) => Ok(character),
            None => failure("Unable to convert hex escape sequence to string", start),
        }
    }

    fn hex(&mut self, escape_start: usize) -> Reading<u16> {
        let digits = self.text.get(self.position..self.position + HEX_ESCAPE_DIGITS);
        let value = digits
            .filter(|digits| digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|digits| u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok());
        match value {
            Some(value) => {
                self.position += HEX_ESCAPE_DIGITS;
                Ok(value)
            }
            None => failure("Invalid escape sequence", escape_start),
        }
    }

    fn array(&mut self) -> Reading<Id> {
        self.position += 1;
        let mut list = Vec::new();
        loop {
            self.space();
            if self.next() == Some(b']') {
                self.position += 1;
                break;
            }
            list.push(self.value()?);
            self.space();
            match self.next() {
                Some(b',') => self.position += 1,
                Some(b']') => {}
                Some(_) => return failure("Badly formed array", self.position),
                None => return failure("Unexpected end of file", self.position),
            }
        }
        Ok(self.container(collections::array_from(&list)))
    }

    fn object(&mut self) -> Reading<Id> {
        self.position += 1;
        let mut keys = std::collections::HashSet::new();
        let mut pairs = Vec::new();
        loop {
            self.space();
            match self.next() {
                Some(b'}') => {
                    self.position += 1;
                    break;
                }
                Some(b'"') => {}
                Some(_) => return failure("No string key for value in object", self.position),
                None => return failure("Unexpected end of file", self.position),
            }
            let key = self.string()?;
            self.space();
            match self.next() {
                Some(b':') => self.position += 1,
                Some(_) => return failure("No value for key in object", self.position),
                None => return failure("Unexpected end of file", self.position),
            }
            let value = self.value()?;
            let made = string::hand_out(&key);
            // A key named again: the first value counts.
            if keys.insert(key) {
                pairs.push((made, value));
            }
            self.space();
            match self.next() {
                Some(b',') => self.position += 1,
                Some(b'}') => {}
                Some(_) => return failure("Badly formed object", self.position),
                None => return failure("Unexpected end of file", self.position),
            }
        }
        Ok(self.container(collections::dictionary_from(&pairs)))
    }

    /// The array or dictionary itself, or a changeable copy when the game asked for one.
    fn container(&self, made: Id) -> Id {
        if self.options & (MUTABLE_CONTAINERS | MUTABLE_LEAVES) != 0 {
            changeable(made)
        } else {
            made
        }
    }
}

/// A changeable copy in place of what was made.
fn changeable(made: Id) -> Id {
    let copy = runtime::send(made, "mutableCopy", &[]);
    counted::release(made);
    copy
}

pub(super) fn null() -> Id {
    runtime::send(runtime::class_named("NSNull"), "null", &[])
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::loader::run;

    fn read(text: &str) -> Reading<Id> {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        super::read(text.as_bytes(), ALLOW_FRAGMENTS)
    }

    #[own_test]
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
