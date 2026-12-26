//! XML property list parsing, XML emission, Base64 helpers, and ISO-8601 plist dates.
//!
//! Used by `super` (`parse_any`, `to_xml`, `base64_encode`), `super::serialization`, and sibling
//! `core_data::data` (for `NSData -base64EncodedStringWithOptions:`). Uses `super::Value` and
//! `core_data::dates::{civil_from_days, days_from_civil}`.
//!
//! Main parts, in order: encoding and epoch constants, the `Xml` tag scanner, public `base64_encode`
//! and `to_xml`, `parse_xml`, and private entity, Base64-decode, and UTC date helpers.

use super::super::dates::{civil_from_days, days_from_civil};
use super::Value;

const BASE64_TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const SECONDS_BETWEEN_1970_AND_2001: i64 = 978_307_200;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;

struct Xml<'a> {
    text: &'a str,
    position: usize,
}

impl<'a> Xml<'a> {
    /// Returns the next element tag as `(name, is_closing, is_self_closing)`.
    fn tag(&mut self) -> Option<(String, bool, bool)> {
        loop {
            let start = self.position + self.text[self.position..].find('<')?;
            let end = start + self.text[start..].find('>')?;
            self.position = end + 1;
            let inner = &self.text[start + 1..end];
            if inner.starts_with('?') || inner.starts_with('!') {
                continue;
            }
            let closing = inner.starts_with('/');
            let self_closing = inner.ends_with('/');
            let name = inner
                .trim_start_matches('/')
                .trim_end_matches('/')
                .split_whitespace()
                .next()?
                .to_string();
            return Some((name, closing, self_closing));
        }
    }

    fn text_until_close(&mut self, name: &str) -> Option<String> {
        let close = format!("</{name}>");
        let end = self.position + self.text[self.position..].find(&close)?;
        let value = unescape(&self.text[self.position..end]);
        self.position = end + close.len();
        Some(value)
    }

    fn value_from(&mut self, name: &str, self_closing: bool) -> Option<Value> {
        Some(match name {
            "dict" => {
                let mut entries = Vec::new();
                if self_closing {
                    return Some(Value::Dict(entries));
                }
                loop {
                    let (tag, closing, _) = self.tag()?;
                    if closing && tag == "dict" {
                        break;
                    }
                    if tag != "key" {
                        return None;
                    }
                    let key = self.text_until_close("key")?;
                    let (tag, _, self_closing) = self.tag()?;
                    let value = self.value_from(&tag, self_closing)?;
                    entries.push((key, value));
                }
                Value::Dict(entries)
            }
            "array" => {
                let mut items = Vec::new();
                if self_closing {
                    return Some(Value::Array(items));
                }
                loop {
                    let (tag, closing, self_closing) = self.tag()?;
                    if closing && tag == "array" {
                        break;
                    }
                    items.push(self.value_from(&tag, self_closing)?);
                }
                Value::Array(items)
            }
            "string" => Value::String(if self_closing {
                String::new()
            } else {
                self.text_until_close("string")?
            }),
            "integer" => {
                let text = self.text_until_close("integer")?;
                match text.trim().parse() {
                    Ok(signed) => Value::Integer(signed),
                    Err(_) => Value::Unsigned(text.trim().parse().ok()?),
                }
            }
            "real" => Value::Real(self.text_until_close("real")?.trim().parse().ok()?),
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            "data" => Value::Data(base64_decode(&self.text_until_close("data")?)),
            "date" => Value::Date(date_seconds(&self.text_until_close("date")?)?),
            _ => return None,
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
    let mut xml = Xml { text, position: 0 };
    loop {
        let (name, closing, self_closing) = xml.tag()?;
        if name == "plist" && !closing {
            let (name, _, self_closing) = xml.tag()?;
            return xml.value_from(&name, self_closing);
        }
        if !closing && name != "plist" {
            return xml.value_from(&name, self_closing);
        }
    }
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
