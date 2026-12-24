//! Turns a document's bytes, arriving in pieces, into UTF-8 text.
//!
//! Used by `super::document`. The encoding is found as libxml2 finds it (byte order mark, the
//! look of UTF-16, or the XML declaration); line ends become "\n" and characters XML forbids are
//! faults. Uses `super::tokens::Fault` and the Windows-1252 letters of `xml`.
//!
//! Main parts, in order: constants, `Encoding`, `Input`, finding the encoding and decoding.

use super::tokens::Fault;
use crate::apple::core_data::xml::windows_1252;

/// `XML_ERR_INVALID_CHAR` and `XML_ERR_UNSUPPORTED_ENCODING`.
const INVALID_CHARACTER: i32 = 9;
const UNSUPPORTED_ENCODING: i32 = 32;
/// The longest XML declaration waited for while looking for the encoding.
const DECLARATION_LIMIT: usize = 200;
/// Bytes needed to tell a byte order mark or UTF-16 apart.
const SNIFF_LENGTH: usize = 4;

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Utf16 { big_endian: bool },
    Latin1,
    Windows1252,
}

#[derive(Default)]
pub(super) struct Input {
    /// Bytes not yet decoded.
    raw: Vec<u8>,
    encoding: Option<Encoding>,
    after_return: bool,
    /// The decoded text; the parser removes what it has read.
    pub text: String,
    /// Why decoding stopped, to report once the text before it has been read.
    pub fault: Option<Fault>,
}

impl Input {
    pub(super) fn add_bytes(&mut self, bytes: &[u8]) {
        self.raw.extend_from_slice(bytes);
    }

    /// Whether bytes wait that are not text yet.
    pub(super) fn holds_bytes(&self) -> bool {
        !self.raw.is_empty()
    }

    /// Decodes what can be decoded; `complete` means no more bytes will come.
    pub(super) fn decode(&mut self, complete: bool) {
        if self.fault.is_some() {
            return;
        }
        if self.encoding.is_none() && !self.raw.is_empty() {
            self.find_encoding(complete);
        }
        let Some(encoding) = self.encoding else { return };
        let raw = std::mem::take(&mut self.raw);
        let used = match encoding {
            Encoding::Utf8 => self.decode_utf8(&raw, complete),
            Encoding::Utf16 { big_endian } => self.decode_utf16(&raw, big_endian, complete),
            Encoding::Latin1 => {
                raw.iter().all(|&byte| self.append(char::from(byte)));
                raw.len()
            }
            Encoding::Windows1252 => {
                raw.iter().all(|&byte| self.append(windows_1252(byte)));
                raw.len()
            }
        };
        self.raw = raw[used..].to_vec();
    }

    fn find_encoding(&mut self, complete: bool) {
        if !complete && self.raw.len() < SNIFF_LENGTH {
            return;
        }
        let (encoding, skip) = match self.raw.as_slice() {
            [0xEF, 0xBB, 0xBF, ..] => (Encoding::Utf8, 3),
            [0xFF, 0xFE, ..] => (Encoding::Utf16 { big_endian: false }, 2),
            [0xFE, 0xFF, ..] => (Encoding::Utf16 { big_endian: true }, 2),
            [b'<', 0, ..] => (Encoding::Utf16 { big_endian: false }, 0),
            [0, b'<', ..] => (Encoding::Utf16 { big_endian: true }, 0),
            raw => {
                if !complete && b"<?xml".starts_with(raw) {
                    return;
                }
                let declaration_end = raw.windows(2).position(|pair| pair == b"?>");
                if raw.starts_with(b"<?xml") {
                    if declaration_end.is_none() && !complete && raw.len() < DECLARATION_LIMIT {
                        return;
                    }
                    let head = String::from_utf8_lossy(&raw[..declaration_end.unwrap_or(0)]);
                    match declared_encoding(&head) {
                        Ok(encoding) => (encoding, 0),
                        Err(name) => {
                            self.fault = Some(Fault::new(
                                UNSUPPORTED_ENCODING,
                                format!("Unsupported encoding: {name}\n"),
                            ));
                            return;
                        }
                    }
                } else {
                    (Encoding::Utf8, 0)
                }
            }
        };
        self.encoding = Some(encoding);
        self.raw.drain(..skip);
    }

    /// Returns how many bytes were used; an unfinished character waits for the next piece.
    fn decode_utf8(&mut self, raw: &[u8], complete: bool) -> usize {
        let (valid, broken) = match std::str::from_utf8(raw) {
            Ok(text) => (text, false),
            Err(error) => {
                let valid = std::str::from_utf8(&raw[..error.valid_up_to()]).unwrap_or("");
                (valid, error.error_len().is_some() || complete)
            }
        };
        if valid.chars().all(|character| self.append(character)) && broken {
            self.fault = Some(Fault::new(
                INVALID_CHARACTER,
                "Input is not proper UTF-8, indicate encoding !\n".into(),
            ));
        }
        valid.len()
    }

    fn decode_utf16(&mut self, raw: &[u8], big_endian: bool, complete: bool) -> usize {
        let mut units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|pair| {
                if big_endian {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        // The first half of a pair waits for the second.
        if !complete && units.last().is_some_and(|unit| (0xD800..0xDC00).contains(unit)) {
            units.pop();
        }
        for character in char::decode_utf16(units.iter().copied()) {
            let Ok(character) = character else {
                self.fault = Some(Fault::new(INVALID_CHARACTER, "Input is not proper UTF-16\n".into()));
                break;
            };
            if !self.append(character) {
                break;
            }
        }
        units.len() * 2
    }

    /// Adds one character; false (and a fault) if XML forbids it.
    fn append(&mut self, character: char) -> bool {
        if !is_xml_character(character) {
            let code = u32::from(character);
            self.fault = Some(Fault::new(
                INVALID_CHARACTER,
                format!("PCDATA invalid Char value {code}\n"),
            ));
            return false;
        }
        let after_return = std::mem::replace(&mut self.after_return, character == '\r');
        match character {
            '\r' => self.text.push('\n'),
            '\n' if after_return => {}
            _ => self.text.push(character),
        }
        true
    }
}

/// The characters XML 1.0 allows (surrogates are already impossible in a `char`).
pub(super) fn is_xml_character(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\r') || (character >= ' ' && !matches!(character, '\u{FFFE}' | '\u{FFFF}'))
}

/// The encoding an XML declaration names, or the unknown name.
fn declared_encoding(declaration: &str) -> Result<Encoding, String> {
    let name = declaration
        .split_once("encoding")
        .and_then(|(_, after)| after.trim_start().strip_prefix('='))
        .and_then(|value| {
            let value = value.trim_start();
            let quote = value.chars().next().filter(|&mark| mark == '"' || mark == '\'')?;
            value[1..].split(quote).next()
        });
    let Some(name) = name else { return Ok(Encoding::Utf8) };
    match name.to_ascii_lowercase().as_str() {
        // A declaration that reads as single bytes cannot be UTF-16, so the bytes are believed.
        "utf-8" | "utf8" | "us-ascii" | "ascii" | "utf-16" => Ok(Encoding::Utf8),
        "iso-8859-1" | "latin1" | "iso_8859-1" | "iso-latin-1" => Ok(Encoding::Latin1),
        "windows-1252" | "cp1252" => Ok(Encoding::Windows1252),
        _ => Err(name.to_string()),
    }
}
