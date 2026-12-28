//! Text encodings beyond the few common ones: the Mac, Windows, DOS and ISO alphabets, and the East Asian ones.
//!
//! Used by `core_data::string::encoding` and `core_data::core_foundation::{encodings, string_encodings}`, which
//! handle ASCII, Latin 1, UTF-8, UTF-16 and UTF-32 themselves.
//!
//! Uses its own files, `encoding_rs`, and two lists: `one_byte_letters.tsv` holds the letters of each alphabet with
//! one byte a letter (the upper 128 or all 256), `names.tsv` holds each encoding's name on the internet and its
//! Windows number.
//!
//! Main parts, in order: reading, writing, the choice between the kinds, and names.

mod east_asian;
mod one_byte;
mod seven_bits;
#[cfg(feature = "own_tests")]
mod tests;

use std::collections::HashMap;
use std::sync::OnceLock;

/// `kCFStringEncodingInvalidId`.
const UNKNOWN: u32 = 0xFFFF_FFFF;
/// iOS knows the number of this Windows page, but cannot read it.
const KOREAN_JOHAB: (u32, u32) = (1361, 0x0510);
const ESCAPED_ASCII: u32 = 0x0BFF;
const UTF_7: u32 = 0x0400_0100;

/// One encoding's way to read and to write.
trait Codec {
    /// The text of `bytes`, or nothing when they are not text in this encoding.
    fn read(&self, bytes: &[u8]) -> Option<Vec<u16>>;
    /// The bytes of `text`. Letters without a place become `?` when `loosely`, and otherwise there are no bytes.
    fn write(&self, text: &str, loosely: bool) -> Option<Vec<u8>>;
}

fn codec(encoding: u32) -> Option<Box<dyn Codec>> {
    if let Some(table) = one_byte::table(encoding) {
        return Some(Box::new(table));
    }
    if let Some(letters) = east_asian::letters(encoding) {
        return Some(Box::new(letters));
    }
    Some(match encoding {
        ESCAPED_ASCII => Box::new(seven_bits::Escaped),
        UTF_7 => Box::new(seven_bits::Utf7),
        _ => Box::new(seven_bits::switching(encoding)?),
    })
}

/// Whether this Core Foundation encoding is one of these.
pub fn is_known(encoding: u32) -> bool {
    codec(encoding).is_some()
}

/// The text of `bytes` in a Core Foundation encoding.
pub fn read(bytes: &[u8], encoding: u32) -> Option<Vec<u16>> {
    codec(encoding)?.read(bytes)
}

/// The bytes of `units`; with `loosely`, letters without a place become `?`.
pub fn write(units: &[u16], encoding: u32, loosely: bool) -> Option<Vec<u8>> {
    let text = if loosely {
        String::from_utf16_lossy(units)
    } else {
        String::from_utf16(units).ok()?
    };
    codec(encoding)?.write(&text, loosely)
}

struct Name {
    encoding: u32,
    internet: &'static str,
    page: Option<u32>,
}

fn names() -> &'static [Name] {
    static NAMES: OnceLock<Vec<Name>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let lines = include_str!("names.tsv").lines();
        lines
            .filter_map(|line| {
                let mut cells = line.split('\t');
                Some(Name {
                    encoding: u32::from_str_radix(cells.next()?, 16).ok()?,
                    internet: cells.next()?,
                    page: cells.next()?.parse().ok(),
                })
            })
            .collect()
    })
}

/// Other names the internet knows, and the encoding's Core Foundation number.
const OTHER_NAMES: [(&str, u32); 62] = [
    ("ascii", 0x600),
    ("ansi_x3.4-1968", 0x600),
    ("iso646-us", 0x600),
    ("utf8", 0x0800_0100),
    ("unicode-1-1-utf-8", 0x0800_0100),
    ("iso_8859-1", 0x201),
    ("latin1", 0x201),
    ("l1", 0x201),
    ("cp819", 0x201),
    ("iso_8859-2", 0x202),
    ("latin2", 0x202),
    ("l2", 0x202),
    ("latin3", 0x203),
    ("latin4", 0x204),
    ("cyrillic", 0x205),
    ("arabic", 0x206),
    ("greek", 0x207),
    ("greek8", 0x207),
    ("hebrew", 0x208),
    ("latin5", 0x209),
    ("latin6", 0x20A),
    ("latin-9", 0x20F),
    ("tis-620", 0x20B),
    ("ibm437", 0x400),
    ("437", 0x400),
    ("ibm775", 0x406),
    ("ibm850", 0x410),
    ("850", 0x410),
    ("ibm852", 0x412),
    ("ibm855", 0x413),
    ("ibm866", 0x41B),
    ("866", 0x41B),
    ("windows-874", 0x41D),
    ("shift-jis", 0x420),
    ("sjis", 0x420),
    ("x-sjis", 0x420),
    ("ms_kanji", 0x420),
    ("windows-31j", 0x420),
    ("gbk", 0x421),
    ("ms936", 0x421),
    ("windows-936", 0x421),
    ("ks_c_5601-1987", 0x422),
    ("ks_c_5601", 0x422),
    ("ksc_5601", 0x422),
    ("korean", 0x422),
    ("uhc", 0x422),
    ("windows-949", 0x422),
    ("windows-950", 0x423),
    ("cp1250", 0x501),
    ("cp1251", 0x502),
    ("cp1252", 0x500),
    ("cp1253", 0x503),
    ("cp1254", 0x504),
    ("cp1255", 0x505),
    ("cp1256", 0x506),
    ("cp1257", 0x507),
    ("cp1258", 0x508),
    ("x-euc-jp", 0x920),
    ("big5-hkscs:2004", 0xA06),
    ("koi8", 0xA02),
    ("mac", 0),
    ("x-mac-roman", 0),
];

/// The encoding with this name on the internet, in any case.
pub fn named(name: &str) -> Option<u32> {
    static ALL: OnceLock<HashMap<String, u32>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let first = OTHER_NAMES.iter().map(|&(name, encoding)| (name.to_string(), encoding));
        let known = names().iter().filter(|name| !name.internet.is_empty());
        first
            .chain(known.map(|name| (name.internet.to_string(), name.encoding)))
            .collect()
    });
    all.get(&name.to_ascii_lowercase()).copied()
}

/// The encoding's own name on the internet.
pub fn internet_name(encoding: u32) -> Option<&'static str> {
    let found = names().iter().find(|name| name.encoding == encoding)?;
    (!found.internet.is_empty()).then_some(found.internet)
}

/// The number Windows has for an encoding.
pub fn windows_page(encoding: u32) -> Option<u32> {
    names().iter().find(|name| name.encoding == encoding)?.page
}

/// The encoding with this number on Windows.
pub fn encoding_of_page(page: u32) -> Option<u32> {
    if page == KOREAN_JOHAB.0 {
        return Some(KOREAN_JOHAB.1);
    }
    names()
        .iter()
        .find(|name| name.page == Some(page))
        .map(|name| name.encoding)
}

/// Every encoding this phone can read, by its Core Foundation number.
pub fn all() -> impl Iterator<Item = u32> {
    names()
        .iter()
        .map(|name| name.encoding)
        .filter(|&encoding| encoding != UNKNOWN)
}
