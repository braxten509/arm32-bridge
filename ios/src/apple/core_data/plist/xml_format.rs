//! XML property list parsing, XML emission, Base64 helpers, and ISO-8601 plist dates.
//!
//! Used by `super` (`parse_any`, `to_xml`, `base64_encode`), `super::reading`, and sibling
//! `core_data::data` (for `NSData -base64EncodedStringWithOptions:`). Uses `super::Value` and
//! `core_data::dates::{civil_from_days, days_from_civil}`.
//!
//! Main parts, in order: encoding and epoch constants, the `Xml` tag scanner, public `base64_encode`
//! and `to_xml`, `parse_xml`, `read_xml`, and private entity, Base64-decode, and UTC date helpers.

use super::super::dates::{civil_from_days, days_from_civil};
use super::{Value, MAX_NESTING_DEPTH};

const BASE64_TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const SECONDS_BETWEEN_1970_AND_2001: i64 = 978_307_200;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;

/// Why a document can't be read, in Apple's words where those are known.
type Failure = Option<String>;

fn unexpected_end() -> Failure {
    Some("Encountered unexpected EOF".into())
}

/// The line, counted from 1, that the byte at `at` is on. A return, a new line and the two
/// together each end one line.
pub(super) fn line_of(text: &str, at: usize) -> usize {
    let before = &text.as_bytes()[..at.min(text.len())];
    let ends = before
        .iter()
        .enumerate()
        .filter(|&(index, &byte)| byte == b'\n' || byte == b'\r' && text.as_bytes().get(index + 1) != Some(&b'\n'));
    1 + ends.count()
}

struct Tag {
    name: String,
    closing: bool,
    self_closing: bool,
    /// Where the tag starts in the document.
    start: usize,
}

struct Xml<'a> {
    text: &'a str,
    position: usize,
}

impl<'a> Xml<'a> {
    fn document(&mut self) -> Result<Value, Failure> {
        let first = self.tag().map_err(|failure| match failure {
            failure if failure == unexpected_end() => Some("No XML content found".into()),
            other => other,
        })?;
        if first.closing {
            return Err(None);
        }
        if first.name != "plist" {
            return self.value_from(&first, 0);
        }
        let empty = || Some("Encountered empty plist tag".into());
        if first.self_closing {
            return Err(empty());
        }
        let root = self.tag()?;
        if root.closing {
            return Err(empty());
        }
        let value = self.value_from(&root, 0)?;
        // The document may end here; anything else has to close the list.
        match self.tag() {
            Ok(tag) if !tag.closing => {
                let line = self.line(self.position);
                Err(Some(format!(
                    "Encountered unexpected element at line {line} (plist can only include one object)"
                )))
            }
            Ok(tag) if tag.name != "plist" => Err(self.mismatch(tag.start, "plist")),
            Err(failure) if failure != unexpected_end() => Err(failure),
            _ => Ok(value),
        }
    }

    fn line(&self, at: usize) -> usize {
        line_of(self.text, at)
    }

    fn mismatch(&self, at: usize, open: &str) -> Failure {
        let line = self.line(at);
        Some(format!("Close tag on line {line} does not match open tag {open}"))
    }

    /// Where the document goes on behind the `closing` that ends what opens at `start`. Apple's
    /// reader does not see one that the document ends with.
    fn past(&self, start: usize, opening: usize, closing: &str) -> Option<usize> {
        let rest = &self.text[start + opening..];
        let at = rest.find(closing).filter(|at| at + closing.len() < rest.len())?;
        Some(start + opening + at + closing.len())
    }

    /// The next element tag, past declarations and comments.
    fn tag(&mut self) -> Result<Tag, Failure> {
        loop {
            let found = self.text[self.position..].find('<').ok_or_else(unexpected_end)?;
            let start = self.position + found;
            if self.text[start..].starts_with("<!--") {
                self.position = self
                    .past(start, 4, "-->")
                    .ok_or_else(|| Some(format!("Unterminated comment started on line {}", self.line(start))))?;
                continue;
            }
            if self.text[start..].starts_with("<?") {
                self.position = self.past(start, 2, "?>").ok_or_else(|| {
                    let line = self.line(start);
                    Some(format!(
                        "Encountered unexpected EOF while parsing the processing instruction begun on line {line}"
                    ))
                })?;
                continue;
            }
            let end = start + self.text[start..].find('>').ok_or_else(unexpected_end)?;
            self.position = end + 1;
            let inner = &self.text[start + 1..end];
            if inner.starts_with('!') {
                continue;
            }
            let name = inner.trim_start_matches('/').trim_end_matches('/');
            return Ok(Tag {
                name: name.split_whitespace().next().ok_or(None)?.to_string(),
                closing: inner.starts_with('/'),
                self_closing: inner.ends_with('/'),
                start,
            });
        }
    }

    fn text_until_close(&mut self, name: &str) -> Result<String, Failure> {
        let close = format!("</{name}>");
        let rest = &self.text[self.position..];
        let Some(found) = rest.find(&close) else {
            return Err(match rest.find("</") {
                Some(other) => self.mismatch(self.position + other, name),
                None => unexpected_end(),
            });
        };
        let value = unescape(&rest[..found]);
        self.position += found + close.len();
        Ok(value)
    }

    /// The next tag inside the container `open`, or `None` once that is closed.
    fn child(&mut self, open: &str) -> Result<Option<Tag>, Failure> {
        let tag = self.tag()?;
        match tag.closing {
            false => Ok(Some(tag)),
            true if tag.name == open => Ok(None),
            true => Err(self.mismatch(tag.start, open)),
        }
    }

    /// The value that must follow a key.
    fn value_of_key(&mut self, depth: usize) -> Result<Value, Failure> {
        let missing = |line| Some(format!("Value missing for key inside <dict> at line {line}"));
        match self.tag() {
            Ok(tag) if !tag.closing => self.value_from(&tag, depth),
            Ok(tag) => Err(missing(self.line(tag.start))),
            Err(_) => Err(missing(self.line(self.text.len()))),
        }
    }

    fn empty_of(&self, name: &str, at: usize) -> Failure {
        let line = self.line(at);
        Some(format!("Encountered empty <{name}> on line {line}"))
    }

    /// An integer: space, a sign, then decimal digits or `0x` and hexadecimal ones, up to the tag.
    fn integer(&mut self) -> Result<Value, Failure> {
        let start = self.position;
        let text = self.text_until_close("integer")?;
        let body = text.trim_start();
        if body.is_empty() {
            return Err(self.empty_of("integer", start));
        }
        let (negative, body) = match body.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, body.strip_prefix('+').unwrap_or(body)),
        };
        let (radix, digits) = match body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
            Some(hexadecimal) => (16, hexadecimal),
            None => (10, body),
        };
        if let Some((at, sign)) = digits.char_indices().find(|(_, sign)| !sign.is_digit(radix)) {
            let line = self.line(start + text.len() - digits.len() + at);
            let code = u32::from(sign);
            return Err(Some(format!(
                "Unknown character '{sign}' (0x{code:x}) in <integer> on line {line}"
            )));
        }
        let size = i128::from_str_radix(digits, radix).map_err(|_| None)?;
        let number = if negative { -size } else { size };
        match i64::try_from(number) {
            Ok(signed) => Ok(Value::Integer(signed)),
            Err(_) => u64::try_from(number).map(Value::Unsigned).map_err(|_| None),
        }
    }

    fn dictionary(&mut self, depth: usize) -> Result<Value, Failure> {
        let mut entries = Vec::new();
        while let Some(key) = self.child("dict")? {
            if key.name != "key" {
                self.value_from(&key, depth + 1)?;
                let line = self.line(self.position);
                return Err(Some(format!("Found non-key inside <dict> at line {line}")));
            }
            let key = if key.self_closing {
                String::new()
            } else {
                self.text_until_close("key")?
            };
            entries.push((key, self.value_of_key(depth + 1)?));
        }
        Ok(Value::Dict(entries))
    }

    fn value_from(&mut self, tag: &Tag, depth: usize) -> Result<Value, Failure> {
        if depth > MAX_NESTING_DEPTH {
            return Err(None);
        }
        let empty = tag.self_closing;
        Ok(match tag.name.as_str() {
            "dict" if empty => Value::Dict(Vec::new()),
            "dict" => self.dictionary(depth)?,
            "array" => {
                let mut items = Vec::new();
                if !empty {
                    while let Some(item) = self.child("array")? {
                        items.push(self.value_from(&item, depth + 1)?);
                    }
                }
                Value::Array(items)
            }
            "string" if empty => Value::String(String::new()),
            "string" => Value::String(self.text_until_close("string")?),
            name @ ("integer" | "real" | "date") if empty => return Err(self.empty_of(name, tag.start)),
            "integer" => self.integer()?,
            "real" => {
                let text = self.text_until_close("real")?;
                if text.trim().is_empty() {
                    return Err(self.empty_of("real", tag.start));
                }
                Value::Real(text.trim().parse().map_err(|_| {
                    let line = self.line(self.position);
                    Some(format!("Encountered misformatted real on line {line}"))
                })?)
            }
            name @ ("true" | "false") => {
                if !empty && self.child(name)?.is_some() {
                    return Err(None);
                }
                Value::Bool(name == "true")
            }
            "data" if empty => Value::Data(Vec::new()),
            "data" => Value::Data(base64_decode(&self.text_until_close("data")?)),
            "date" => {
                let text = self.text_until_close("date")?;
                Value::Date(date_seconds(&text).ok_or_else(|| {
                    let line = self.line(self.position);
                    Some(format!("Could not interpret <date> at line {line}"))
                })?)
            }
            unknown => {
                let line = self.line(tag.start);
                return Err(Some(format!("Encountered unknown tag {unknown} on line {line}")));
            }
        })
    }
}

/// Encodes `bytes` as standard padded Base64 without line breaks.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let triple =
            (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                output.push(BASE64_TABLE[(triple >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                output.push('=');
            }
        }
    }
    output
}

/// Serializes `value` as an Apple XML 1.0 property list document.
pub fn to_xml(value: &Value) -> String {
    fn write(value: &Value, output: &mut String, indent: usize) {
        let pad = "\t".repeat(indent);
        match value {
            Value::Dict(entries) => {
                output.push_str(&format!("{pad}<dict>\n"));
                for (key, value) in entries {
                    output.push_str(&format!("{pad}\t<key>{}</key>\n", escape(key)));
                    write(value, output, indent + 1);
                }
                output.push_str(&format!("{pad}</dict>\n"));
            }
            Value::Array(items) => {
                output.push_str(&format!("{pad}<array>\n"));
                for item in items {
                    write(item, output, indent + 1);
                }
                output.push_str(&format!("{pad}</array>\n"));
            }
            Value::String(text) => output.push_str(&format!("{pad}<string>{}</string>\n", escape(text))),
            Value::Integer(number) => output.push_str(&format!("{pad}<integer>{number}</integer>\n")),
            Value::Unsigned(number) => output.push_str(&format!("{pad}<integer>{number}</integer>\n")),
            Value::Real(float_value) => output.push_str(&format!("{pad}<real>{float_value}</real>\n")),
            Value::Bool(true) => output.push_str(&format!("{pad}<true/>\n")),
            Value::Bool(false) => output.push_str(&format!("{pad}<false/>\n")),
            Value::Data(bytes) => output.push_str(&format!("{pad}<data>{}</data>\n", base64_encode(bytes))),
            Value::Date(seconds) => output.push_str(&format!("{pad}<date>{}</date>\n", date_text(*seconds))),
            Value::Uid(number) => output.push_str(&format!(
                "{pad}<dict>\n{pad}\t<key>CF$UID</key>\n{pad}\t<integer>{number}</integer>\n{pad}</dict>\n"
            )),
        }
    }
    let mut output = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
    );
    write(value, &mut output, 0);
    output.push_str("</plist>\n");
    output
}

pub(super) fn parse_xml(text: &str) -> Option<Value> {
    read_xml(text).ok()
}

/// The XML property list in `text`, else why it can't be read where that is known.
pub(super) fn read_xml(text: &str) -> Result<Value, Option<String>> {
    Xml { text, position: 0 }.document()
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Decodes standard Base64 text bytes, ignoring non-alphabet characters such as whitespace.
pub fn base64_decode(text: &str) -> Vec<u8> {
    let mut output = Vec::new();
    let mut accumulator = 0u32;
    let mut bits = 0;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        accumulator = (accumulator << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
        }
    }
    output
}

/// Formats seconds since 2001-01-01 as an XML plist UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
fn date_text(seconds: f64) -> String {
    let total = (seconds.floor() as i64).saturating_add(SECONDS_BETWEEN_1970_AND_2001);
    let (days, rest) = (total.div_euclid(SECONDS_PER_DAY), total.rem_euclid(SECONDS_PER_DAY));
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / SECONDS_PER_HOUR,
        rest / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
        rest % SECONDS_PER_MINUTE
    )
}

/// Parses an XML plist UTC timestamp (`2026-10-29T20:53:20Z`) into seconds since 2001-01-01.
fn date_seconds(text: &str) -> Option<f64> {
    let text = text.trim().trim_end_matches('Z');
    let (date, time) = text.split_once('T').unwrap_or((text, "00:00:00"));
    let mut date_parts = date.splitn(3, '-').map(|part| part.parse::<i64>());
    let (year, month, day) = (
        date_parts.next()?.ok()?,
        date_parts.next().unwrap_or(Ok(1)).ok()?,
        date_parts.next().unwrap_or(Ok(1)).ok()?,
    );
    let mut time_parts = time.splitn(3, ':').map(|part| part.parse::<f64>());
    let (hour, minute, second) = (
        time_parts.next()?.ok()?,
        time_parts.next().unwrap_or(Ok(0.0)).ok()?,
        time_parts.next().unwrap_or(Ok(0.0)).ok()?,
    );
    let days = days_from_civil(year, month, day);
    let seconds_since_epoch = (days * SECONDS_PER_DAY - SECONDS_BETWEEN_1970_AND_2001) as f64;
    Some(seconds_since_epoch + hour * SECONDS_PER_HOUR as f64 + minute * SECONDS_PER_MINUTE as f64 + second)
}
