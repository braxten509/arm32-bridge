//! Alphabets that take one byte for each letter.
//!
//! Used by `super::codec`.
//! Uses the list `one_byte_letters.tsv`: a line for each encoding with its upper 128 letters, or with all 256 where
//! the lower half isn't ASCII. A letter is its number in base 16, `-` where there is none.
//!
//! Main parts, in order: the table of an encoding, finding it, and reading and writing with it.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::Codec;

const HALF: usize = 128;

/// The letters of one alphabet, by byte. Most are one unit long; an empty place has no letter.
pub(super) struct Table {
    letters: &'static [Vec<u16>],
    /// Whether a lost letter of two units leaves one mark, not two.
    marks_once: bool,
}

/// These leave one mark for a letter, however long it is.
const MARKING_ONCE: [u32; 12] = [
    0x203, 0x204, 0x411, 0x413, 0x415, 0x417, 0x418, 0x419, 0x41A, 0x41C, 0xA08, 0xC02,
];

fn tables() -> &'static HashMap<u32, Vec<Vec<u16>>> {
    static TABLES: OnceLock<HashMap<u32, Vec<Vec<u16>>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        let lines = include_str!("one_byte_letters.tsv").lines();
        lines
            .filter_map(|line| {
                let (encoding, letters) = line.split_once('\t')?;
                let units = |cell: &str| -> Vec<u16> {
                    cell.split('+')
                        .filter_map(|unit| u16::from_str_radix(unit, 16).ok())
                        .collect()
                };
                let upper: Vec<Vec<u16>> = letters.split(' ').map(units).collect();
                let ascii = (0..HALF as u16).filter(|_| upper.len() == HALF).map(|unit| vec![unit]);
                let all = ascii.chain(upper.iter().cloned()).collect();
                Some((u32::from_str_radix(encoding, 16).ok()?, all))
            })
            .collect()
    })
}

pub(super) fn table(encoding: u32) -> Option<Table> {
    tables().get(&encoding).map(|letters| Table {
        letters,
        marks_once: MARKING_ONCE.contains(&encoding),
    })
}

impl Codec for Table {
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        let mut text = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            let letter = &self.letters[byte as usize];
            if letter.is_empty() {
                return None;
            }
            text.extend_from_slice(letter);
        }
        Some(text)
    }

    fn write(&self, text: &str, loosely: bool) -> Option<Vec<u8>> {
        let plain = self.letters[b'a' as usize] == [u16::from(b'a')];
        let mut bytes = Vec::with_capacity(text.len());
        let mut units = [0; 2];
        for letter in text.chars() {
            if plain && letter.is_ascii() {
                bytes.push(letter as u8);
                continue;
            }
            let units = &*letter.encode_utf16(&mut units);
            match self.letters.iter().position(|known| known == units) {
                Some(byte) => bytes.push(byte as u8),
                None if loosely && self.marks_once => bytes.push(b'?'),
                None if loosely => bytes.extend(units.iter().map(|_| b'?')),
                None => return None,
            }
        }
        Some(bytes)
    }
}
