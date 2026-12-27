//! Lightweight PDF value AST, tokenizer, and indirect-reference resolver.
//!
//! Used by `pdf::objects`, `pdf::document`, and `pdf::scanner` to parse PDF booleans, numbers,
//! names, literal/hex strings, arrays, dictionaries, and indirect object references from byte slices.
//!
//! Uses only the Rust standard library (`std::collections::HashMap`).
//!
//! Main parts, in order: `PdfValue` AST enum, public `resolve_value`/`dict_lookup`/`parse_pdf_value`/
//! `skip_pdf_whitespace`/`read_token` helpers, and private string/name/dictionary parsers.

use std::collections::HashMap;

const HEX_RADIX: u32 = 16;
const MAX_PARSE_DEPTH: usize = 64;
const DEFAULT_MAJOR_VERSION: i32 = 1;
const DEFAULT_MINOR_VERSION: i32 = 4;

/// Indirect object key `(object_number, generation)`.
pub(super) type PdfObjectKey = (u32, u16);

/// Parsed immutable PDF AST value before or after indirect reference resolution.
#[derive(Clone, Debug)]
pub(super) enum PdfValue {
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    Name(String),
    String(Vec<u8>),
    Array(Vec<PdfValue>),
    Dictionary(Vec<(String, PdfValue)>),
    Stream {
        dictionary: Vec<(String, PdfValue)>,
        bytes: Vec<u8>,
    },
    Reference(u32, u16),
}

/// Resolves indirect object references up to `depth` hops.
pub(super) fn resolve_value(value: &PdfValue, table: &HashMap<PdfObjectKey, PdfValue>, depth: usize) -> PdfValue {
    if depth == 0 {
        return PdfValue::Null;
    }
    match value {
        PdfValue::Reference(object_number, generation) => table
            .get(&(*object_number, *generation))
            .map_or(PdfValue::Null, |target| resolve_value(target, table, depth - 1)),
        other => other.clone(),
    }
}

/// What `value` stands for, without copying it.
pub(super) fn follow<'a>(value: &'a PdfValue, table: &'a HashMap<PdfObjectKey, PdfValue>) -> &'a PdfValue {
    let mut here = value;
    // A chain of references longer than this goes round.
    for _ in 0..16 {
        let PdfValue::Reference(number, generation) = here else {
            return here;
        };
        match table.get(&(*number, *generation)) {
            Some(target) => here = target,
            None => break,
        }
    }
    &PdfValue::Null
}

/// Looks up `key` inside a PDF dictionary entry list.
pub(super) fn dict_lookup<'a>(entries: &'a [(String, PdfValue)], key: &str) -> Option<&'a PdfValue> {
    entries
        .iter()
        .find(|(entry_key, _)| entry_key == key)
        .map(|(_, val)| val)
}

/// Parses one PDF object value starting at `*cursor` inside `bytes`.
pub(super) fn parse_pdf_value(bytes: &[u8], cursor: &mut usize) -> Option<PdfValue> {
    parse_pdf_value_depth(bytes, cursor, MAX_PARSE_DEPTH)
}

fn parse_pdf_value_depth(bytes: &[u8], cursor: &mut usize, depth: usize) -> Option<PdfValue> {
    if depth == 0 {
        return None;
    }
    skip_pdf_whitespace(bytes, cursor);
    if *cursor >= bytes.len() {
        return None;
    }
    match bytes[*cursor] {
        b'(' => Some(PdfValue::String(parse_literal_string(bytes, cursor))),
        b'<' if *cursor + 1 < bytes.len() && bytes[*cursor + 1] == b'<' => {
            *cursor += 2;
            let entries = parse_dictionary_body(bytes, cursor, depth - 1);
            Some(PdfValue::Dictionary(entries))
        }
        b'<' => Some(PdfValue::String(parse_hex_string(bytes, cursor))),
        b'[' => {
            *cursor += 1;
            let mut items = Vec::new();
            loop {
                skip_pdf_whitespace(bytes, cursor);
                if *cursor >= bytes.len() || bytes[*cursor] == b']' {
                    if *cursor < bytes.len() {
                        *cursor += 1;
                    }
                    break;
                }
                if let Some(item) = parse_pdf_value_depth(bytes, cursor, depth - 1) {
                    items.push(item);
                } else {
                    break;
                }
            }
            Some(PdfValue::Array(items))
        }
        b'/' => Some(PdfValue::Name(parse_name(bytes, cursor))),
        _ => {
            let saved = *cursor;
            let token = read_token(bytes, cursor)?;
            match token.as_str() {
                "null" => Some(PdfValue::Null),
                "true" => Some(PdfValue::Boolean(true)),
                "false" => Some(PdfValue::Boolean(false)),
                _ => {
                    if let Ok(int_value) = token.parse::<i64>() {
                        let after_first = *cursor;
                        if int_value >= 0 {
                            if let Some(second) = read_token(bytes, cursor) {
                                if let Ok(generation) = second.parse::<u16>() {
                                    if read_token(bytes, cursor).as_deref() == Some("R") {
                                        return Some(PdfValue::Reference(int_value as u32, generation));
                                    }
                                }
                            }
                        }
                        *cursor = after_first;
                        return Some(PdfValue::Integer(int_value));
                    }
                    if let Ok(real_value) = token.parse::<f64>() {
                        return Some(PdfValue::Real(real_value));
                    }
                    *cursor = saved;
                    None
                }
            }
        }
    }
}

/// Advances `*cursor` past PDF whitespace bytes and `%...` line comments.
pub(super) fn skip_pdf_whitespace(bytes: &[u8], cursor: &mut usize) {
    while *cursor < bytes.len() {
        let byte = bytes[*cursor];
        if byte == b'%' {
            while *cursor < bytes.len() && bytes[*cursor] != b'\n' && bytes[*cursor] != b'\r' {
                *cursor += 1;
            }
        } else if matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ') {
            *cursor += 1;
        } else {
            break;
        }
    }
}

/// Reads the next delimiter-terminated PDF regular token starting at `*cursor`.
pub(super) fn read_token(bytes: &[u8], cursor: &mut usize) -> Option<String> {
    skip_pdf_whitespace(bytes, cursor);
    let start = *cursor;
    while *cursor < bytes.len() && !is_delimiter(bytes[*cursor]) {
        *cursor += 1;
    }
    if *cursor == start {
        None
    } else {
        Some(String::from_utf8_lossy(&bytes[start..*cursor]).into_owned())
    }
}

/// Finds the first occurrence of `needle` inside `haystack`.
pub(super) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// Parses a `%PDF-X.Y` version header slice into `(major, minor)`.
pub(super) fn parse_version(rest: &[u8]) -> (i32, i32) {
    let text = String::from_utf8_lossy(&rest[..rest.len().min(8)]);
    let mut parts = text.split(['.', '\r', '\n', ' ']);
    let major = parts
        .next()
        .and_then(|part| part.parse::<i32>().ok())
        .unwrap_or(DEFAULT_MAJOR_VERSION);
    let minor = parts
        .next()
        .and_then(|part| part.parse::<i32>().ok())
        .unwrap_or(DEFAULT_MINOR_VERSION);
    (major, minor)
}

/// Scans `bytes` for indirect `N G obj ... endobj` definitions (honoring numeric `/Length`).
pub(super) fn parse_indirect_objects(bytes: &[u8]) -> HashMap<PdfObjectKey, PdfValue> {
    let mut objects = HashMap::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        skip_pdf_whitespace(bytes, &mut cursor);
        if cursor >= bytes.len() {
            break;
        }
        let saved = cursor;
        if let (Some(first), Some(second), Some(third)) = (
            read_token(bytes, &mut cursor),
            read_token(bytes, &mut cursor),
            read_token(bytes, &mut cursor),
        ) {
            if third == "obj" {
                if let (Ok(object_number), Ok(generation)) = (first.parse::<u32>(), second.parse::<u16>()) {
                    if let Some(mut value) = parse_pdf_value(bytes, &mut cursor) {
                        let after_value = cursor;
                        if read_token(bytes, &mut cursor).as_deref() == Some("stream") {
                            if let PdfValue::Dictionary(entries) = value {
                                if cursor < bytes.len() && bytes[cursor] == b'\r' {
                                    cursor += 1;
                                }
                                if cursor < bytes.len() && bytes[cursor] == b'\n' {
                                    cursor += 1;
                                }
                                let stream_start = cursor;
                                let explicit_length = dict_lookup(&entries, "Length").and_then(|entry| match entry {
                                    PdfValue::Integer(length) if *length >= 0 => Some(*length as usize),
                                    _ => None,
                                });
                                let (raw_slice, next_cursor) = if let Some(length) = explicit_length {
                                    let candidate_end = stream_start.saturating_add(length);
                                    if candidate_end <= bytes.len() {
                                        let mut check_cursor = candidate_end;
                                        if read_token(bytes, &mut check_cursor).as_deref() == Some("endstream") {
                                            (&bytes[stream_start..candidate_end], check_cursor)
                                        } else {
                                            scan_until_endstream(bytes, stream_start)
                                        }
                                    } else {
                                        scan_until_endstream(bytes, stream_start)
                                    }
                                } else {
                                    scan_until_endstream(bytes, stream_start)
                                };
                                value = PdfValue::Stream {
                                    dictionary: entries,
                                    bytes: raw_slice.to_vec(),
                                };
                                cursor = next_cursor;
                            }
                        } else {
                            cursor = after_value;
                        }
                        objects.insert((object_number, generation), value);
                    }
                    if let Some(offset) = find_subslice(&bytes[cursor..], b"endobj") {
                        cursor += offset + b"endobj".len();
                    }
                    continue;
                }
            }
        }
        cursor = saved + 1;
        while cursor < bytes.len() && bytes[cursor] != b'\n' && bytes[cursor] != b'\r' {
            cursor += 1;
        }
    }
    objects
}

/// Parses the last `trailer << ... >>` dictionary present in `bytes`.
pub(super) fn parse_trailer_dictionary(bytes: &[u8]) -> Option<Vec<(String, PdfValue)>> {
    let mut search_end = bytes.len();
    while search_end >= b"trailer".len() {
        if let Some(offset) = bytes[..search_end]
            .windows(b"trailer".len())
            .rposition(|window| window == b"trailer")
        {
            let mut cursor = offset + b"trailer".len();
            if let Some(PdfValue::Dictionary(entries)) = parse_pdf_value(bytes, &mut cursor) {
                return Some(entries);
            }
            search_end = offset;
        } else {
            break;
        }
    }
    None
}

fn scan_until_endstream(bytes: &[u8], stream_start: usize) -> (&[u8], usize) {
    let stream_end =
        find_subslice(&bytes[stream_start..], b"endstream").map_or(bytes.len(), |offset| stream_start + offset);
    let mut raw_slice = &bytes[stream_start..stream_end];
    if raw_slice.ends_with(b"\r\n") {
        raw_slice = &raw_slice[..raw_slice.len() - 2];
    } else if raw_slice.ends_with(b"\n") {
        raw_slice = &raw_slice[..raw_slice.len() - 1];
    }
    (raw_slice, (stream_end + b"endstream".len()).min(bytes.len()))
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn parse_name(bytes: &[u8], cursor: &mut usize) -> String {
    *cursor += 1;
    let mut name = String::new();
    while *cursor < bytes.len() && !is_delimiter(bytes[*cursor]) {
        if bytes[*cursor] == b'#' && *cursor + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[*cursor + 1..*cursor + 3]) {
                if let Ok(decoded) = u8::from_str_radix(hex, HEX_RADIX) {
                    name.push(char::from(decoded));
                    *cursor += 3;
                    continue;
                }
            }
        }
        name.push(char::from(bytes[*cursor]));
        *cursor += 1;
    }
    name
}

fn parse_literal_string(bytes: &[u8], cursor: &mut usize) -> Vec<u8> {
    *cursor += 1;
    let mut out = Vec::new();
    let mut depth = 1usize;
    while *cursor < bytes.len() && depth > 0 {
        let byte = bytes[*cursor];
        *cursor += 1;
        match byte {
            b'(' => {
                depth += 1;
                out.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b')');
                }
            }
            b'\\' if *cursor < bytes.len() => {
                let escaped = bytes[*cursor];
                *cursor += 1;
                match escaped {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0C),
                    b'\n' => {}
                    b'\r' => {
                        if *cursor < bytes.len() && bytes[*cursor] == b'\n' {
                            *cursor += 1;
                        }
                    }
                    b'0'..=b'7' => {
                        let mut value = u32::from(escaped - b'0');
                        for _ in 0..2 {
                            if *cursor < bytes.len() && (b'0'..=b'7').contains(&bytes[*cursor]) {
                                value = (value << 3) | u32::from(bytes[*cursor] - b'0');
                                *cursor += 1;
                            } else {
                                break;
                            }
                        }
                        out.push((value & 0xFF) as u8);
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn parse_hex_string(bytes: &[u8], cursor: &mut usize) -> Vec<u8> {
    *cursor += 1;
    let mut nibbles = Vec::new();
    while *cursor < bytes.len() && bytes[*cursor] != b'>' {
        let byte = bytes[*cursor];
        *cursor += 1;
        if let Some(digit) = char::from(byte).to_digit(HEX_RADIX) {
            nibbles.push(digit as u8);
        }
    }
    if *cursor < bytes.len() {
        *cursor += 1;
    }
    if nibbles.len() % 2 == 1 {
        nibbles.push(0);
    }
    nibbles.chunks_exact(2).map(|pair| (pair[0] << 4) | pair[1]).collect()
}

fn parse_dictionary_body(bytes: &[u8], cursor: &mut usize, depth: usize) -> Vec<(String, PdfValue)> {
    let mut entries = Vec::new();
    if depth == 0 {
        return entries;
    }
    loop {
        skip_pdf_whitespace(bytes, cursor);
        if *cursor + 1 < bytes.len() && bytes[*cursor] == b'>' && bytes[*cursor + 1] == b'>' {
            *cursor += 2;
            break;
        }
        if *cursor >= bytes.len() || bytes[*cursor] != b'/' {
            break;
        }
        let key = parse_name(bytes, cursor);
        let Some(value) = parse_pdf_value_depth(bytes, cursor, depth) else {
            break;
        };
        entries.push((key, value));
    }
    entries
}
