//! A small reader (and writer) for DER and BER, the byte formats of keys, certificates, and PKCS#12.
//!
//! Used by `super::{rsa, elliptic_curve, certificate, pkcs12}`. Uses only the standard library.
//! Every read checks its length against the bytes that remain, so damaged input gives `None`.
//!
//! Main parts, in order: the tag numbers, `Element` and `Reader`, then `single`, `unsigned`,
//! `element`, `unsigned_element`, `ber_octet_string`, and PEM/base64 helpers.

pub const BOOLEAN: u8 = 0x01;
pub const INTEGER: u8 = 0x02;
pub const BIT_STRING: u8 = 0x03;
pub const OCTET_STRING: u8 = 0x04;
pub const OBJECT_ID: u8 = 0x06;
pub const UTC_TIME: u8 = 0x17;
pub const GENERALIZED_TIME: u8 = 0x18;
pub const BMP_STRING: u8 = 0x1e;
pub const CONSTRUCTED_OCTET_STRING: u8 = 0x24;
pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;
/// Implicit primitive context tags used in extensions and encrypted content.
pub const IMPLICIT_ZERO: u8 = 0x80;
pub const IMPLICIT_TWO: u8 = 0x82;
pub const IMPLICIT_SEVEN: u8 = 0x87;
/// The constructed context tags `[0]` to `[3]`.
pub const CONTEXT_ZERO: u8 = 0xa0;
pub const CONTEXT_ONE: u8 = 0xa1;
pub const CONTEXT_THREE: u8 = 0xa3;

/// Lengths below this fit in one byte.
const SHORT_LENGTH: usize = 0x80;
/// The longest length field accepted.
const MAXIMUM_LENGTH_BYTES: usize = 4;
/// Maximum nesting depth for BER indefinite-length elements.
const MAXIMUM_BER_DEPTH: usize = 32;

/// One tag, its contents, and the whole encoding including the tag and length.
#[derive(Clone, Copy)]
pub struct Element<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub full: &'a [u8],
}

/// Reads elements one after another.
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    pub fn peek_tag(&self) -> Option<u8> {
        self.rest.first().copied()
    }

    /// The next element, whatever its tag.
    pub fn read(&mut self) -> Option<Element<'a>> {
        let (&tag, rest) = self.rest.split_first()?;
        let (&first, rest) = rest.split_first()?;
        let (length, rest) = if usize::from(first) < SHORT_LENGTH {
            (usize::from(first), rest)
        } else {
            let count = usize::from(first) - SHORT_LENGTH;
            if count == 0 || count > MAXIMUM_LENGTH_BYTES || rest.len() < count {
                return None;
            }
            let length = rest[..count]
                .iter()
                .fold(0usize, |total, &byte| total << 8 | usize::from(byte));
            (length, &rest[count..])
        };
        if rest.len() < length {
            return None;
        }
        let used = self.rest.len() - rest.len() + length;
        let element = Element {
            tag,
            body: &rest[..length],
            full: &self.rest[..used],
        };
        self.rest = &rest[length..];
        Some(element)
    }

    /// The contents of the next element, which must have `tag`.
    pub fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        let element = self.read()?;
        (element.tag == tag).then_some(element.body)
    }

    /// The contents of the next element only when it has `tag`; otherwise nothing is taken.
    pub fn optional(&mut self, tag: u8) -> Option<&'a [u8]> {
        if self.peek_tag() == Some(tag) {
            self.expect(tag)
        } else {
            None
        }
    }

    /// Reads the next BER element, supporting indefinite-length constructed encodings (`0x80 ... 00 00`).
    pub fn read_ber(&mut self) -> Option<Element<'a>> {
        read_ber_depth(self, 0)
    }

    /// Reads a BER element that must have `tag`.
    pub fn expect_ber(&mut self, tag: u8) -> Option<&'a [u8]> {
        let element = self.read_ber()?;
        (element.tag == tag).then_some(element.body)
    }
}

/// The contents of `bytes` when it is exactly one element with `tag`.
pub fn single(bytes: &[u8], tag: u8) -> Option<&[u8]> {
    let mut reader = Reader::new(bytes);
    let body = reader.expect(tag)?;
    reader.is_empty().then_some(body)
}

/// A nonnegative integer's bytes without leading zeros.
pub fn unsigned(body: &[u8]) -> &[u8] {
    let start = body.iter().position(|&byte| byte != 0).unwrap_or(body.len());
    &body[start..]
}

/// Encodes one element.
pub fn element(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    if body.len() < SHORT_LENGTH {
        out.push(body.len() as u8);
    } else {
        let bytes = body.len().to_be_bytes();
        let bytes = unsigned(&bytes);
        out.push((SHORT_LENGTH + bytes.len()) as u8);
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(body);
    out
}

/// Encodes big-endian bytes as a nonnegative `INTEGER`.
pub fn unsigned_element(big_endian: &[u8]) -> Vec<u8> {
    let digits = unsigned(big_endian);
    let mut body = Vec::new();
    if digits.first().is_none_or(|&byte| byte & 0x80 != 0) {
        body.push(0);
    }
    body.extend_from_slice(digits);
    element(INTEGER, &body)
}

/// Maximum recursion depth for constructed BER `OCTET STRING` chunks.
const MAX_BER_OCTET_DEPTH: usize = 32;

/// Concatenates the bytes of a primitive or constructed BER `OCTET STRING` (or context-tagged bytes).
pub fn ber_octet_string(element: Element<'_>) -> Option<Vec<u8>> {
    ber_octet_string_bounded(element, MAX_BER_OCTET_DEPTH)
}

fn ber_octet_string_bounded(element: Element<'_>, remaining_depth: usize) -> Option<Vec<u8>> {
    if element.tag & 0x20 == 0 {
        return Some(element.body.to_vec());
    }
    let next_depth = remaining_depth.checked_sub(1)?;
    let mut out = Vec::new();
    let mut reader = Reader::new(element.body);
    while !reader.is_empty() {
        let chunk = reader.read_ber()?;
        if chunk.tag != OCTET_STRING && chunk.tag != CONSTRUCTED_OCTET_STRING {
            return None;
        }
        out.extend(ber_octet_string_bounded(chunk, next_depth)?);
    }
    Some(out)
}

/// Decodes a UTF-16BE `BMPString` into a Rust string.
pub fn decode_bmp_string(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

/// Extracts every `-----BEGIN CERTIFICATE-----` PEM block as raw DER bytes.
pub fn decode_pem_certificates(text: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut collecting = false;
    let mut encoded = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            collecting = true;
            encoded.clear();
        } else if trimmed == "-----END CERTIFICATE-----" && collecting {
            collecting = false;
            if let Some(decoded) = decode_base64(&encoded) {
                out.push(decoded);
            }
            encoded.clear();
        } else if collecting {
            encoded.push_str(trimmed);
        }
    }
    out
}

/// Decodes standard Base64 text, ignoring ASCII whitespace.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let mut group = [0u8; 4];
    let mut count = 0usize;
    let mut padding = 0usize;
    for byte in text.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            padding += 1;
            group[count] = 0;
            count += 1;
        } else {
            if padding > 0 {
                return None;
            }
            let digit = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            group[count] = digit;
            count += 1;
        }
        if count == 4 {
            let value = (u32::from(group[0]) << 18)
                | (u32::from(group[1]) << 12)
                | (u32::from(group[2]) << 6)
                | u32::from(group[3]);
            bytes.push((value >> 16) as u8);
            if padding < 2 {
                bytes.push((value >> 8) as u8);
            }
            if padding == 0 {
                bytes.push(value as u8);
            }
            count = 0;
        }
    }
    (count == 0).then_some(bytes)
}

fn read_ber_depth<'a>(reader: &mut Reader<'a>, depth: usize) -> Option<Element<'a>> {
    if depth > MAXIMUM_BER_DEPTH {
        return None;
    }
    let start = reader.rest;
    let (&tag, rest) = start.split_first()?;
    let (&first, after_length) = rest.split_first()?;
    if usize::from(first) != SHORT_LENGTH {
        return reader.read();
    }
    // Indefinite length is only allowed on constructed tags (bit 5 set).
    if tag & 0x20 == 0 {
        return None;
    }
    let mut inner = Reader::new(after_length);
    let body_start = inner.rest;
    while !inner.rest.starts_with(&[0, 0]) {
        read_ber_depth(&mut inner, depth + 1)?;
    }
    let body_length = body_start.len() - inner.rest.len();
    let remaining = &inner.rest[2..];
    let used = start.len() - remaining.len();
    reader.rest = remaining;
    Some(Element {
        tag,
        body: &body_start[..body_length],
        full: &start[..used],
    })
}
