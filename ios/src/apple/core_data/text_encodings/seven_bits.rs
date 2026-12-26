//! Encodings that stay within seven bits: the mail encodings of East Asia, UTF-7, and ASCII with escapes.
//!
//! Used by `super::codec`. Uses `super::east_asian` for the letters.
//!
//! Main parts, in order: the sets of letters and how a text switches between them, the encodings that switch,
//! UTF-7, and ASCII with escapes.

use encoding_rs::{Encoding, EUC_JP, EUC_KR, GBK};

use super::east_asian::{bytes_of, letter_of};
use super::Codec;

const ESCAPE: u8 = 0x1B;
const SHIFT_OUT: u8 = 0x0E;
const SHIFT_IN: u8 = 0x0F;
const TOP_BIT: u8 = 0x80;
/// Goes before a half-width Japanese letter in `EUC-JP`, and before one of the extra ones.
const HALF_WIDTH: u8 = 0x8E;
const EXTRA: u8 = 0x8F;

#[derive(Clone, Copy, PartialEq)]
enum Set {
    Ascii,
    /// ASCII with a yen sign and a line above.
    JapaneseLatin,
    HalfWidth,
    Japanese,
    JapaneseExtra,
    Chinese,
    Korean,
    /// The upper half of Latin 1, a letter at a time.
    Latin,
}

impl Set {
    fn double(self) -> bool {
        matches!(self, Set::Japanese | Set::JapaneseExtra | Set::Chinese | Set::Korean)
    }

    /// The encoding that holds the same letters with the top bit set, and what goes before them there.
    fn counterpart(self) -> Option<(&'static Encoding, &'static [u8])> {
        Some(match self {
            Set::HalfWidth => (EUC_JP, &[HALF_WIDTH]),
            Set::Japanese => (EUC_JP, &[]),
            Set::JapaneseExtra => (EUC_JP, &[EXTRA]),
            Set::Chinese => (GBK, &[]),
            Set::Korean => (EUC_KR, &[]),
            Set::Ascii | Set::JapaneseLatin | Set::Latin => return None,
        })
    }

    fn read(self, bytes: &[u8]) -> Option<char> {
        match self {
            Set::JapaneseLatin if bytes == [b'\\'] => return Some('\u{A5}'),
            Set::JapaneseLatin if bytes == [b'~'] => return Some('\u{203E}'),
            Set::Latin => return Some(char::from(bytes[0] | TOP_BIT)),
            _ => {}
        }
        let Some((encoding, before)) = self.counterpart() else {
            return Some(char::from(bytes[0]));
        };
        let mut whole = before.to_vec();
        whole.extend(bytes.iter().map(|byte| byte | TOP_BIT));
        letter_of(encoding, &whole)
    }

    fn write(self, letter: char) -> Option<Vec<u8>> {
        if self == Set::Latin {
            return matches!(letter, '\u{A0}'..='\u{FF}').then(|| vec![letter as u8 & !TOP_BIT]);
        }
        if self == Set::JapaneseExtra {
            return extra_japanese(letter);
        }
        let Some((encoding, before)) = self.counterpart() else {
            return letter.is_ascii().then(|| vec![letter as u8]);
        };
        let whole = bytes_of(encoding, letter)?;
        let rest = whole.strip_prefix(before)?;
        let wanted = if self.double() { 2 } else { 1 };
        // Only the letters of the original two-byte table have the top bit in both bytes.
        (rest.len() == wanted && rest.iter().all(|&byte| byte > 0xA0))
            .then(|| rest.iter().map(|byte| byte & !TOP_BIT).collect())
    }
}

/// `encoding_rs` reads these letters but never writes them, so they are looked up the other way around.
fn extra_japanese(letter: char) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static ALL: OnceLock<HashMap<char, [u8; 2]>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let places = (0x21..=0x7Eu8).flat_map(|row| (0x21..=0x7Eu8).map(move |cell| [row, cell]));
        places
            .filter_map(|place| Some((Set::JapaneseExtra.read(&place)?, place)))
            .collect()
    });
    all.get(&letter).map(|place| place.to_vec())
}

/// An encoding that switches between sets with short codes.
pub(super) struct Switching {
    /// The sets to write with, the first that has a letter wins, and the code that switches to each.
    sets: &'static [(Set, &'static [u8])],
    /// Whether the code only names the set, and other bytes go in and out of it.
    shifts: bool,
    /// What every text starts with.
    header: &'static [u8],
    /// Whether a line's end forgets the set that was named.
    lines_start_over: bool,
    chinese_mail: bool,
    /// Whether bytes past ASCII are read as Latin 1, where others refuse them.
    keeps_latin: bool,
}

/// Codes that name a set, for reading. Every encoding reads the same ones.
const CODES: [(&[u8], Set); 13] = [
    (b"(B", Set::Ascii),
    (b"(J", Set::JapaneseLatin),
    (b"(I", Set::HalfWidth),
    (b"$@", Set::Japanese),
    (b"$B", Set::Japanese),
    (b"$(B", Set::Japanese),
    (b"$(D", Set::JapaneseExtra),
    (b"$A", Set::Chinese),
    (b"$(A", Set::Chinese),
    (b"$)A", Set::Chinese),
    (b"$(C", Set::Korean),
    (b"$)C", Set::Korean),
    (b".A", Set::Latin),
];
const TO_ASCII: &[u8] = b"\x1B(B";
const TO_JAPANESE: (Set, &[u8]) = (Set::Japanese, b"\x1B$B");
const TO_HALF_WIDTH: (Set, &[u8]) = (Set::HalfWidth, b"\x1B(I");
const TO_EXTRA: (Set, &[u8]) = (Set::JapaneseExtra, b"\x1B$(D");
const TO_CHINESE: (Set, &[u8]) = (Set::Chinese, b"\x1B$A");
const TO_KOREAN: (Set, &[u8]) = (Set::Korean, b"\x1B$(C");
const TO_LATIN: (Set, &[u8]) = (Set::Latin, b"\x1B.A");

pub(super) fn switching(encoding: u32) -> Option<Switching> {
    let escapes = |sets| Switching {
        sets,
        shifts: false,
        header: &[],
        lines_start_over: false,
        chinese_mail: false,
        keeps_latin: false,
    };
    Some(match encoding {
        0x0820 => Switching {
            keeps_latin: true,
            ..escapes(&[TO_JAPANESE, TO_HALF_WIDTH])
        },
        0x0821 => escapes(&[TO_JAPANESE, TO_LATIN, TO_CHINESE, TO_KOREAN, TO_EXTRA]),
        0x0822 => escapes(&[TO_JAPANESE, TO_EXTRA]),
        0x0830 => Switching {
            shifts: true,
            lines_start_over: true,
            ..escapes(&[(Set::Chinese, b"\x1B$)A")])
        },
        0x0840 => Switching {
            shifts: true,
            header: b"\x1B$)C",
            keeps_latin: true,
            ..escapes(&[(Set::Korean, b"")])
        },
        0x0A05 => Switching {
            chinese_mail: true,
            ..escapes(&[(Set::Chinese, b"~{")])
        },
        _ => return None,
    })
}

impl Codec for Switching {
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        if self.chinese_mail {
            return read_chinese_mail(bytes);
        }
        let mut text = String::new();
        let (mut set, mut named, mut inside) = (Set::Ascii, Set::Ascii, false);
        let mut rest = bytes;
        while let Some(&first) = rest.first() {
            match first {
                ESCAPE if rest.get(1) == Some(&b'N') => {
                    text.push(Set::Latin.read(rest.get(2..3)?)?);
                    rest = &rest[3..];
                    continue;
                }
                ESCAPE => {
                    let (code, found) = CODES.iter().find(|(code, _)| rest[1..].starts_with(code))?;
                    if *found != Set::Latin {
                        (named, set) = (*found, if self.shifts { set } else { *found });
                    }
                    rest = &rest[1 + code.len()..];
                    continue;
                }
                SHIFT_OUT | SHIFT_IN if self.shifts => {
                    inside = first == SHIFT_OUT;
                    rest = &rest[1..];
                    continue;
                }
                SHIFT_OUT | SHIFT_IN if !self.keeps_latin => return None,
                TOP_BIT.. if self.keeps_latin => {
                    text.push(char::from(first));
                    rest = &rest[1..];
                    continue;
                }
                _ => {}
            }
            let now = match (self.shifts, inside) {
                (true, true) => named,
                (true, false) => Set::Ascii,
                (false, _) => set,
            };
            let length = if now.double() && first > b' ' { 2 } else { 1 };
            let piece = rest.get(..length)?;
            if piece.iter().any(|&byte| byte >= TOP_BIT) {
                return None;
            }
            text.push(if first <= b' ' {
                char::from(first)
            } else {
                now.read(piece)?
            });
            rest = &rest[length..];
        }
        Some(text.encode_utf16().collect())
    }

    fn write(&self, text: &str, loosely: bool) -> Option<Vec<u8>> {
        let mut bytes = if text.is_empty() {
            Vec::new()
        } else {
            self.header.to_vec()
        };
        let (mut set, mut named) = (Set::Ascii, false);
        let back: &[u8] = match (self.shifts, self.chinese_mail) {
            (true, _) => &[SHIFT_IN],
            (_, true) => b"~}",
            _ => TO_ASCII,
        };
        for letter in text.chars() {
            let found = if letter.is_ascii() {
                Some((Set::Ascii, back, vec![letter as u8]))
            } else {
                self.sets
                    .iter()
                    .find_map(|&(set, code)| Some((set, code, set.write(letter)?)))
            };
            let (wanted, code, letters) = match found {
                Some(found) => found,
                None if loosely => (Set::Ascii, back, vec![b'?'; letter.len_utf16()]),
                None => return None,
            };
            if wanted == Set::Latin {
                // This set is named once, and each of its letters says that it is from there.
                if !named {
                    bytes.extend_from_slice(code);
                    named = true;
                }
                bytes.extend([ESCAPE, b'N', letters[0]]);
                continue;
            }
            if wanted != set {
                if self.shifts && wanted != Set::Ascii {
                    if !named {
                        bytes.extend_from_slice(code);
                        named = true;
                    }
                    bytes.push(SHIFT_OUT);
                } else {
                    bytes.extend_from_slice(code);
                }
                set = wanted;
            }
            if self.chinese_mail && letter == '~' {
                bytes.push(b'~');
            }
            bytes.extend(letters);
            named &= !(self.lines_start_over && letter == '\n');
        }
        if set != Set::Ascii {
            bytes.extend_from_slice(back);
        }
        Some(bytes)
    }
}

/// `HZ`: Chinese between `~{` and `~}`, and `~~` for the sign itself.
fn read_chinese_mail(bytes: &[u8]) -> Option<Vec<u16>> {
    let mut text = String::new();
    let mut chinese = false;
    let mut rest = bytes;
    while let Some(&first) = rest.first() {
        let length = match (first, rest.get(1)) {
            (b'~', Some(b'{')) => {
                chinese = true;
                2
            }
            (b'~', Some(b'}')) => {
                chinese = false;
                2
            }
            (b'~', Some(b'~')) if !chinese => {
                text.push('~');
                2
            }
            (b'~', Some(b'\n')) if !chinese => 2,
            (b'~', _) if !chinese => return None,
            _ if chinese && first > b' ' => {
                text.push(Set::Chinese.read(rest.get(..2)?)?);
                2
            }
            _ => {
                text.push(char::from(first));
                1
            }
        };
        rest = &rest[length..];
    }
    Some(text.encode_utf16().collect())
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const DIGIT_BITS: u32 = 6;

/// `UTF-7`: ASCII, with everything else packed six bits to a letter after a `+`.
pub(super) struct Utf7;

fn digit(byte: u8) -> Option<u32> {
    DIGITS.iter().position(|&known| known == byte).map(|place| place as u32)
}

impl Codec for Utf7 {
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        let mut text = Vec::new();
        let mut place = 0;
        while let Some(&byte) = bytes.get(place) {
            place += 1;
            if byte != b'+' {
                if byte >= TOP_BIT || matches!(byte, b'\\' | b'~') || (byte < b' ' && !b"\t\n\r".contains(&byte)) {
                    return None;
                }
                text.push(u16::from(byte));
                continue;
            }
            if bytes.get(place) == Some(&b'-') {
                text.push(u16::from(b'+'));
                place += 1;
                continue;
            }
            let (mut held, mut bits) = (0u32, 0);
            while let Some(value) = bytes.get(place).and_then(|&byte| digit(byte)) {
                held = held << DIGIT_BITS | value;
                bits += DIGIT_BITS;
                place += 1;
                if bits >= u16::BITS {
                    bits -= u16::BITS;
                    text.push((held >> bits) as u16);
                    held &= (1 << bits) - 1;
                }
            }
            if bytes.get(place) == Some(&b'-') {
                place += 1;
            }
        }
        Some(text)
    }

    fn write(&self, text: &str, _loosely: bool) -> Option<Vec<u8>> {
        let direct = |letter: char| letter.is_ascii() && !matches!(letter, '+' | '\\' | '~') && letter >= '\t';
        let mut bytes = Vec::new();
        let letters: Vec<char> = text.chars().collect();
        let mut place = 0;
        while place < letters.len() {
            if direct(letters[place]) {
                bytes.push(letters[place] as u8);
                place += 1;
                continue;
            }
            let packed = letters[place..].iter().take_while(|&&letter| !direct(letter));
            let run: Vec<char> = packed.copied().collect();
            place += run.len();
            bytes.push(b'+');
            if run == ['+'] {
                bytes.push(b'-');
                continue;
            }
            let (mut held, mut bits) = (0u32, 0);
            for unit in run.iter().collect::<String>().encode_utf16() {
                held = held << u16::BITS | u32::from(unit);
                bits += u16::BITS;
                while bits >= DIGIT_BITS {
                    bits -= DIGIT_BITS;
                    bytes.push(DIGITS[(held >> bits) as usize & 63]);
                    held &= (1 << bits) - 1;
                }
            }
            if bits > 0 {
                bytes.push(DIGITS[(held << (DIGIT_BITS - bits)) as usize & 63]);
            }
            // Only a letter that could belong to the packed ones needs the mark between.
            let next = letters.get(place);
            if next.is_none_or(|&letter| letter == '-' || digit(letter as u8).is_some()) {
                bytes.push(b'-');
            }
        }
        Some(bytes)
    }
}

/// ASCII, with `\351` for a letter of Latin 1 and `\u4e2d` for all others.
pub(super) struct Escaped;

impl Codec for Escaped {
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        let mut text = Vec::new();
        let mut place = 0;
        let number = |digits: Option<&[u8]>, base| u16::from_str_radix(std::str::from_utf8(digits?).ok()?, base).ok();
        while let Some(&byte) = bytes.get(place) {
            place += 1;
            if byte >= TOP_BIT {
                return None;
            }
            if byte != b'\\' {
                text.push(u16::from(byte));
                continue;
            }
            match bytes.get(place)? {
                b'\\' => {
                    text.push(u16::from(b'\\'));
                    place += 1;
                }
                b'u' => {
                    text.push(number(bytes.get(place + 1..place + 5), 16)?);
                    place += 5;
                }
                _ => {
                    text.push(number(bytes.get(place..place + 3), 8)?);
                    place += 3;
                }
            }
        }
        Some(text)
    }

    fn write(&self, text: &str, _loosely: bool) -> Option<Vec<u8>> {
        let mut written = String::new();
        for unit in text.encode_utf16() {
            match unit {
                0x5C => written.push_str("\\\\"),
                0..=0x7F => written.push(char::from(unit as u8)),
                0x80..=0xFF => written.push_str(&format!("\\{unit:03o}")),
                _ => written.push_str(&format!("\\u{unit:04x}")),
            }
        }
        Some(written.into_bytes())
    }
}
