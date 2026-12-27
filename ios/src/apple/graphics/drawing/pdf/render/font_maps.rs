//! What character codes stand for: the standard encodings and the `CMap` streams of fonts.
//!
//! Used by `fonts`. Uses `pdf::parser` to read the strings and numbers of a `CMap`.
//!
//! Main parts, in order: `base_character`, then `CharacterMap` and its reading.

use std::collections::HashMap;

use crate::apple::graphics::drawing::pdf::parser::{parse_pdf_value, read_token, skip_pdf_whitespace, PdfValue};

/// The codes above ASCII that the standard encoding gives a character.
const STANDARD_HIGH: &str = "161¡162¢163£164⁄165¥166ƒ167§168¤169'170“171«172‹173›174ﬁ175ﬂ177–178†179‡180·182¶\
    183•184‚185„186”187»188…189‰191¿193`194´195ˆ196˜197¯198˘199˙200¨202˚203¸205˝206˛207ˇ208—225Æ227ª232Ł\
    233Ø234Œ235º241æ245ı248ł249ø250œ251ß";
/// No map lists more codes than this one by one.
const MOST_ENTRIES: u32 = 1 << 17;

/// The character of `code` in the encoding called `base`; an empty name is the standard one.
pub(super) fn base_character(base: &str, code: u8) -> Option<char> {
    let decoded = |encoding: &'static encoding_rs::Encoding| {
        let bytes = [code];
        let (text, _) = encoding.decode_without_bom_handling(&bytes);
        text.chars().next().filter(|character| !character.is_control())
    };
    match base {
        "WinAnsiEncoding" => decoded(encoding_rs::WINDOWS_1252),
        "MacRomanEncoding" => decoded(encoding_rs::MACINTOSH),
        _ => match code {
            0x27 => Some('’'),
            0x60 => Some('‘'),
            0x20..=0x7E => Some(code.into()),
            _ => {
                // The table writes each code's number just before its character.
                let mark = format!("{code}");
                let place = STANDARD_HIGH.find(&mark)?;
                STANDARD_HIGH[place + mark.len()..].chars().next()
            }
        },
    }
}

/// A `CMap`: a composite font's codes, or a `ToUnicode` map.
#[derive(Default)]
pub(super) struct CharacterMap {
    /// Lengths of codes by the span their first bytes fall in.
    spaces: Vec<(usize, u32, u32)>,
    /// Runs of codes and the character ID of the first of each.
    identifiers: Vec<(u32, u32, u32)>,
    characters: HashMap<u32, char>,
    /// The codes of this predefined map are Unicode themselves.
    pub(super) codes_are_unicode: bool,
}

/// A hex string's value and its length in bytes.
fn code_of(value: &PdfValue) -> Option<(u32, usize)> {
    let PdfValue::String(bytes) = value else { return None };
    let code = bytes.iter().take(4).fold(0, |code, &byte| code << 8 | u32::from(byte));
    Some((code, bytes.len()))
}

/// The first character of a UTF-16 string.
fn text_of(bytes: &[u8]) -> Option<char> {
    let units = bytes
        .chunks(2)
        .map(|pair| pair.iter().fold(0u16, |unit, &byte| unit << 8 | u16::from(byte)));
    char::decode_utf16(units).next()?.ok()
}

impl CharacterMap {
    pub(super) fn read(bytes: &[u8]) -> Self {
        let mut map = Self::default();
        let mut operands: Vec<PdfValue> = Vec::new();
        let mut cursor = 0;
        loop {
            skip_pdf_whitespace(bytes, &mut cursor);
            if cursor >= bytes.len() {
                break;
            }
            if let Some(value) = parse_pdf_value(bytes, &mut cursor) {
                operands.push(value);
                continue;
            }
            let Some(word) = read_token(bytes, &mut cursor) else {
                cursor += 1;
                continue;
            };
            match word.as_str() {
                "endcodespacerange" => {
                    for pair in operands.chunks_exact(2) {
                        if let (Some((low, length)), Some((high, _))) = (code_of(&pair[0]), code_of(&pair[1])) {
                            map.spaces.push((length.clamp(1, 4), low, high));
                        }
                    }
                }
                "endcidrange" => {
                    for triple in operands.chunks_exact(3) {
                        let (low, high) = (code_of(&triple[0]), code_of(&triple[1]));
                        if let (Some((low, _)), Some((high, _)), PdfValue::Integer(first)) = (low, high, &triple[2]) {
                            map.identifiers.push((low, high, *first as u32));
                        }
                    }
                }
                "endcidchar" => {
                    for pair in operands.chunks_exact(2) {
                        if let (Some((code, _)), PdfValue::Integer(identifier)) = (code_of(&pair[0]), &pair[1]) {
                            map.identifiers.push((code, code, *identifier as u32));
                        }
                    }
                }
                "endbfchar" => {
                    for pair in operands.chunks_exact(2) {
                        if let (Some((code, _)), PdfValue::String(text)) = (code_of(&pair[0]), &pair[1]) {
                            if let Some(character) = text_of(text) {
                                map.characters.insert(code, character);
                            }
                        }
                    }
                }
                "endbfrange" => {
                    for triple in operands.chunks_exact(3) {
                        map.read_range(triple);
                    }
                }
                word if word.starts_with("begin") => {}
                _ => {}
            }
            operands.clear();
        }
        map
    }

    fn read_range(&mut self, triple: &[PdfValue]) {
        let (Some((low, _)), Some((high, _))) = (code_of(&triple[0]), code_of(&triple[1])) else {
            return;
        };
        let last = high.min(low.saturating_add(MOST_ENTRIES));
        match &triple[2] {
            // One string for the first code, counting up from there.
            PdfValue::String(text) => {
                let Some(first) = text_of(text) else { return };
                for code in low..=last {
                    if let Some(character) = char::from_u32(u32::from(first).saturating_add(code - low)) {
                        self.characters.insert(code, character);
                    }
                }
            }
            PdfValue::Array(items) => {
                for (code, item) in (low..=last).zip(items) {
                    if let PdfValue::String(text) = item {
                        if let Some(character) = text_of(text) {
                            self.characters.insert(code, character);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// How many bytes the code at the start of `text` takes, if the map says.
    pub(super) fn code_length(&self, text: &[u8]) -> Option<usize> {
        self.spaces.iter().find_map(|&(length, low, high)| {
            let code = text
                .get(..length)?
                .iter()
                .fold(0, |code, &byte| code << 8 | u32::from(byte));
            (code >= low && code <= high).then_some(length)
        })
    }

    /// The character ID of `code`; codes no run holds stand for themselves.
    pub(super) fn identifier(&self, code: u32) -> u32 {
        let run = self.identifiers.iter().find(|run| code >= run.0 && code <= run.1);
        run.map_or(code, |run| run.2.saturating_add(code - run.0))
    }

    pub(super) fn character(&self, code: u32) -> Option<char> {
        self.characters.get(&code).copied()
    }
}
