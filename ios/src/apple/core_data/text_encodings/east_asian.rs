//! Japanese, Chinese and Korean encodings that take one to four bytes for a letter.
//!
//! Used by `super::codec`, and by `super::seven_bits`, whose letters are the same ones in other bytes.
//! Uses `encoding_rs` for the letters, and a few exceptions of Apple's own encodings.
//!
//! Main parts, in order: an encoding with its exceptions, choosing it, and reading and writing.

use encoding_rs::{Encoding, BIG5, EUC_JP, EUC_KR, GB18030, GBK, SHIFT_JIS};

use super::Codec;

/// A single byte that Apple's encoding reads another way.
type Exception = (u8, &'static str);

/// What the bytes a Mac kept free stand for.
const MAC_JAPANESE: &[Exception] = &[
    (0x5C, "\u{A5}"),
    (0x80, "\\"),
    (0xA0, "\u{A0}"),
    (0xFD, "\u{A9}"),
    (0xFE, "\u{2122}"),
    (0xFF, "\u{2026}\u{F87F}"),
];
const SHIFT_JIS_MAC: &[Exception] = &[(0x5C, "\u{A5}"), (0x80, "\\")];
const MAC_TRADITIONAL: &[Exception] = &[
    (0x80, "\\\u{F87F}"),
    (0x81, "\u{F881}"),
    (0x82, "\u{F882}"),
    (0xA0, "\u{A0}"),
    (0xFD, "\u{A9}"),
    (0xFE, "\u{2122}"),
    (0xFF, "\u{2026}"),
];
const MAC_KOREAN: &[Exception] = &[
    (0x80, "\u{A0}"),
    (0x81, "\u{20A9}"),
    (0x82, "\u{2013}\u{F87F}"),
    (0x83, "\u{A9}"),
    (0x84, "\u{FF3F}\u{F87F}"),
    (0xFF, "\u{2026}\u{F87F}"),
];
const MAC_SIMPLIFIED: &[Exception] = &[
    (0x80, "\u{FC}"),
    (0x81, "\u{F881}"),
    (0x82, "\u{F882}"),
    (0xA0, "\u{A0}"),
    (0xFD, "\u{A9}"),
    (0xFE, "\u{2122}"),
    (0xFF, "\u{2026}\u{F87F}"),
];

pub(super) struct Letters {
    encoding: &'static Encoding,
    exceptions: &'static [Exception],
}

pub(super) fn letters(encoding: u32) -> Option<Letters> {
    let (encoding, exceptions): (_, &[Exception]) = match encoding {
        0x0420 => (SHIFT_JIS, &[]),
        0x0A01 => (SHIFT_JIS, SHIFT_JIS_MAC),
        0x0001 => (SHIFT_JIS, MAC_JAPANESE),
        0x0002 => (BIG5, MAC_TRADITIONAL),
        0x0003 => (EUC_KR, MAC_KOREAN),
        0x0019 => (GBK, MAC_SIMPLIFIED),
        0x0421 | 0x0930 => (GBK, &[]),
        0x0422 | 0x0940 => (EUC_KR, &[]),
        0x0423 | 0x0A03 | 0x0A06 => (BIG5, &[]),
        0x0632 => (GB18030, &[]),
        0x0920 => (EUC_JP, &[]),
        _ => return None,
    };
    Some(Letters { encoding, exceptions })
}

/// The letter of a pair of bytes in one of the plain two-byte encodings.
pub(super) fn letter_of(encoding: &'static Encoding, bytes: &[u8]) -> Option<char> {
    let text = encoding.decode_without_bom_handling_and_without_replacement(bytes)?;
    let mut letters = text.chars();
    letters.next().filter(|_| letters.next().is_none())
}

/// The bytes of one letter in `encoding`.
pub(super) fn bytes_of(encoding: &'static Encoding, letter: char) -> Option<Vec<u8>> {
    let mut place = [0; 4];
    let (bytes, _, failed) = encoding.encode(letter.encode_utf8(&mut place));
    (!failed).then(|| bytes.into_owned())
}

impl Letters {
    /// The bytes of a letter, unless a Mac reads the first of them as something else.
    fn usual_bytes_of(&self, letter: char) -> Option<Vec<u8>> {
        let bytes = bytes_of(self.encoding, letter)?;
        let is_taken = self.exceptions.iter().any(|(single, _)| bytes.first() == Some(single));
        (!is_taken).then_some(bytes)
    }

    fn is_first_of_two(&self, byte: u8) -> bool {
        if self.encoding == SHIFT_JIS {
            matches!(byte, 0x81..=0x9F | 0xE0..=0xFC)
        } else {
            byte >= 0x81 && self.exceptions.iter().all(|&(single, _)| single != byte)
        }
    }

    fn read_exceptions(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        let mut text = Vec::new();
        let mut rest = bytes;
        while let Some(&first) = rest.first() {
            if let Some((_, letter)) = self.exceptions.iter().find(|&&(single, _)| single == first) {
                text.extend(letter.encode_utf16());
                rest = &rest[1..];
                continue;
            }
            let length = 1 + usize::from(self.is_first_of_two(first));
            text.extend(
                letter_of(self.encoding, rest.get(..length)?)?
                    .encode_utf16(&mut [0; 2])
                    .iter(),
            );
            rest = &rest[length..];
        }
        Some(text)
    }
}

impl Codec for Letters {
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        if !self.exceptions.is_empty() {
            return self.read_exceptions(bytes);
        }
        let text = self
            .encoding
            .decode_without_bom_handling_and_without_replacement(bytes)?;
        Some(text.encode_utf16().collect())
    }

    fn write(&self, text: &str, loosely: bool) -> Option<Vec<u8>> {
        if self.exceptions.is_empty() {
            let (bytes, _, failed) = self.encoding.encode(text);
            if !failed {
                return Some(bytes.into_owned());
            }
            if !loosely {
                return None;
            }
        }
        let mut bytes = Vec::with_capacity(text.len());
        for letter in text.chars() {
            let own = self.exceptions.iter().find(|(_, own)| {
                let mut letters = own.chars();
                letters.next() == Some(letter) && letters.next().is_none()
            });
            match own
                .map(|&(single, _)| vec![single])
                .or_else(|| self.usual_bytes_of(letter))
            {
                Some(found) => bytes.extend(found),
                None if loosely => bytes.extend(std::iter::repeat_n(b'?', letter.len_utf16())),
                None => return None,
            }
        }
        Some(bytes)
    }
}
