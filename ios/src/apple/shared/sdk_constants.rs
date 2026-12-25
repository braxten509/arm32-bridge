//! The iPhone frameworks' public string, number and size constants, as a running iPhone answers for them.
//!
//! Used by `crate::apple::register` (called last, after every handwritten framework module)
//! to register public constant symbols that no handwritten module already provides.
//!
//! The table is made by
//! `tools/generate_ios_constants.py`, which asks Apple's simulator for each name.
//! Uses `crate::apple::core_data::string`, `crate::apple::graphics::geometry`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: embedded `sdk_constants.tsv` table, public `register`, and private
//! TSV line and JSON-string decoders.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Size;
use crate::loader::symbols::{leak, Registry};

const TABLE: &str = include_str!("sdk_constants.tsv");

/// Registers every constant from `sdk_constants.tsv` not already present in `registry`.
pub fn register(registry: &mut Registry) {
    for line in TABLE.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut columns = line.splitn(3, '\t');
        let Some(name) = columns.next() else {
            continue;
        };
        let Some(kind) = columns.next() else {
            continue;
        };
        let Some(encoded_value) = columns.next() else {
            continue;
        };
        if registry.get(name).is_some() {
            continue;
        }
        match kind {
            "string" => {
                if let Some(decoded) = decode_json_string(encoded_value) {
                    registry.data(name, leak(string::make(&decoded)));
                }
            }
            "f64" => {
                if let Some(value) = parse_f64_bits(encoded_value) {
                    registry.data(name, leak(value));
                }
            }
            "u64" => {
                if let Ok(value) = encoded_value.parse::<u64>() {
                    registry.data(name, leak(value));
                }
            }
            "u32" => {
                if let Ok(value) = encoded_value.parse::<u32>() {
                    registry.data(name, leak(value));
                }
            }
            "usize" => {
                if let Ok(value) = encoded_value.parse::<usize>() {
                    registry.data(name, leak(value));
                }
            }
            "size" => {
                if let Some((width_text, height_text)) = encoded_value.split_once(',') {
                    if let (Some(width), Some(height)) = (parse_f64_bits(width_text), parse_f64_bits(height_text)) {
                        registry.data(name, leak(Size { width, height }));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Parses a `0x`-prefixed 64-bit IEEE-754 hex bit pattern into an exact `f64`.
fn parse_f64_bits(text: &str) -> Option<f64> {
    let hex = text.strip_prefix("0x")?;
    u64::from_str_radix(hex, 16).ok().map(f64::from_bits)
}

/// Decodes a JSON-quoted string literal (including `\uXXXX` and surrogate pairs) into a `String`.
fn decode_json_string(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut output = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            output.push(character);
            continue;
        }
        match characters.next()? {
            '"' => output.push('"'),
            '\\' => output.push('\\'),
            '/' => output.push('/'),
            'b' => output.push('\u{0008}'),
            'f' => output.push('\u{000C}'),
            'n' => output.push('\n'),
            'r' => output.push('\r'),
            't' => output.push('\t'),
            'u' => {
                let first = take_hex_u16(&mut characters)?;
                if (0xD800..=0xDBFF).contains(&first) {
                    if characters.next() != Some('\\') || characters.next() != Some('u') {
                        return None;
                    }
                    let second = take_hex_u16(&mut characters)?;
                    let combined = 0x10000 + (((first as u32 - 0xD800) << 10) | (second as u32 - 0xDC00));
                    output.push(char::from_u32(combined)?);
                } else {
                    output.push(char::from_u32(first as u32)?);
                }
            }
            _ => return None,
        }
    }
    Some(output)
}

/// Reads four hexadecimal digits from `characters` as a UTF-16 code unit.
fn take_hex_u16(characters: &mut std::str::Chars<'_>) -> Option<u16> {
    let mut value = 0u16;
    for _ in 0..4 {
        let digit = characters.next()?.to_digit(16)? as u16;
        value = (value << 4) | digit;
    }
    Some(value)
}
