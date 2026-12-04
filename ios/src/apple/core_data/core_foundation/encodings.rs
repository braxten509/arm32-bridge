//! CoreFoundation string encoding tables, UTF/single-byte codecs, and IANA encoding lookups.
//!
//! Used by `super::mod` (which re-exports `cf_encoding`, `MAC_ROMAN_HIGH`, and
//! `WINDOWS_LATIN1_HIGH`), `super::strings`, `super::register`, and `core_data::string`.
//! Uses `crate::apple::core_data::string`, `crate::apple_objects::runtime::Id`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `CFStringEncoding` constants and single-byte tables, `cf_encoding`,
//! `register`, internal encode/decode routines, and C encoding-conversion functions.

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

// `CFStringEncoding` values.
pub(super) const CF_MAC_ROMAN: u32 = 0;
pub(super) const CF_WINDOWS_LATIN1: u32 = 0x0500;
pub(super) const CF_ISO_LATIN1: u32 = 0x0201;
pub(super) const CF_ASCII: u32 = 0x0600;
pub(super) const CF_UTF8: u32 = 0x0800_0100;
pub(super) const CF_UTF16: u32 = 0x0100;
pub(super) const CF_UTF16_BE: u32 = 0x1000_0100;
pub(super) const CF_UTF16_LE: u32 = 0x1400_0100;
pub(super) const CF_UTF32: u32 = 0x0c00_0100;
pub(super) const CF_UTF32_BE: u32 = 0x1800_0100;
pub(super) const CF_UTF32_LE: u32 = 0x1c00_0100;
pub(super) const CF_NON_LOSSY_ASCII: u32 = 0x0BFF;
pub(super) const CF_INVALID: u32 = 0xFFFF_FFFF;

/// Unicode code points for bytes `0x80..=0xFF` in Apple's Mac Roman encoding (euro at `0xDB`).
pub(crate) const MAC_ROMAN_HIGH: [u16; 128] = [
    0x00C4, 0x00C5, 0x00C7, 0x00C9, 0x00D1, 0x00D6, 0x00DC, 0x00E1, 0x00E0, 0x00E2, 0x00E4, 0x00E3, 0x00E5, 0x00E7,
    0x00E9, 0x00E8, 0x00EA, 0x00EB, 0x00ED, 0x00EC, 0x00EE, 0x00EF, 0x00F1, 0x00F3, 0x00F2, 0x00F4, 0x00F6, 0x00F5,
    0x00FA, 0x00F9, 0x00FB, 0x00FC, 0x2020, 0x00B0, 0x00A2, 0x00A3, 0x00A7, 0x2022, 0x00B6, 0x00DF, 0x00AE, 0x00A9,
    0x2122, 0x00B4, 0x00A8, 0x2260, 0x00C6, 0x00D8, 0x221E, 0x00B1, 0x2264, 0x2265, 0x00A5, 0x00B5, 0x2202, 0x2211,
    0x220F, 0x03C0, 0x222B, 0x00AA, 0x00BA, 0x03A9, 0x00E6, 0x00F8, 0x00BF, 0x00A1, 0x00AC, 0x221A, 0x0192, 0x2248,
    0x2206, 0x00AB, 0x00BB, 0x2026, 0x00A0, 0x00C0, 0x00C3, 0x00D5, 0x0152, 0x0153, 0x2013, 0x2014, 0x201C, 0x201D,
    0x2018, 0x2019, 0x00F7, 0x25CA, 0x00FF, 0x0178, 0x2044, 0x20AC, 0x2039, 0x203A, 0xFB01, 0xFB02, 0x2021, 0x00B7,
    0x201A, 0x201E, 0x2030, 0x00C2, 0x00CA, 0x00C1, 0x00CB, 0x00C8, 0x00CD, 0x00CE, 0x00CF, 0x00CC, 0x00D3, 0x00D4,
    0xF8FF, 0x00D2, 0x00DA, 0x00DB, 0x00D9, 0x0131, 0x02C6, 0x02DC, 0x00AF, 0x02D8, 0x02D9, 0x02DA, 0x00B8, 0x02DD,
    0x02DB, 0x02C7,
];

/// Unicode code points for bytes `0x80..=0xFF` in Windows Latin-1 (cp1252; `0` means unused).
pub(crate) const WINDOWS_LATIN1_HIGH: [u16; 128] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0, 0,
    0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x00AA, 0x00AB, 0x00AC, 0x00AD,
    0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7, 0x00B8, 0x00B9, 0x00BA, 0x00BB,
    0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5, 0x00C6, 0x00C7, 0x00C8, 0x00C9,
    0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF, 0x00D0, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7,
    0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5,
    0x00E6, 0x00E7, 0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF, 0x00F0, 0x00F1, 0x00F2, 0x00F3,
    0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD, 0x00FE, 0x00FF,
];

/// Converts an `NSStringEncoding` value into its Apple `CFStringEncoding` counterpart.
pub fn cf_encoding(foundation_encoding: u64) -> u32 {
    if foundation_encoding & 0x8000_0000 != 0 {
        // High-bit Foundation encodings embed the CoreFoundation encoding directly.
        return (foundation_encoding & 0x7FFF_FFFF) as u32;
    }
    match foundation_encoding {
        1 => CF_ASCII,
        2 => 0x0B01, // NEXTSTEP
        3 => 0x0920, // EUC-JP
        4 => CF_UTF8,
        5 => CF_ISO_LATIN1,
        6 => 0x0021, // Mac Symbol
        7 => CF_NON_LOSSY_ASCII,
        8 => 0x0A01, // Shift JIS (Windows)
        9 => 0x0202, // ISO Latin 2
        10 => CF_UTF16,
        11 => 0x0502, // Windows Cyrillic
        12 => CF_WINDOWS_LATIN1,
        13 => 0x0503, // Windows Greek
        14 => 0x0504, // Windows Turkish
        15 => 0x0501, // Windows Latin 2
        21 => 0x0820, // ISO-2022-JP
        30 => CF_MAC_ROMAN,
        _ => CF_INVALID,
    }
}

/// Registers CoreFoundation string-encoding conversion and inspection functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFStringConvertNSStringEncodingToEncoding",
        cf_string_convert_ns_encoding as usize,
    );
    registry.function(
        "CFStringConvertEncodingToNSStringEncoding",
        cf_string_convert_encoding_to_ns as usize,
    );
    registry.function(
        "CFStringConvertIANACharSetNameToEncoding",
        cf_string_convert_iana_char_set_name_to_encoding as usize,
    );
    registry.function("CFStringGetFastestEncoding", cf_string_get_fastest_encoding as usize);
    registry.function(
        "CFStringGetMaximumSizeForEncoding",
        cf_string_get_maximum_size_for_encoding as usize,
    );
}

/// Encodes an `NSString` into bytes for `encoding`, returning `None` if unrepresentable.
pub(super) fn encoded(object: Id, encoding: u32) -> Option<Vec<u8>> {
    let text = string::get(object);
    match encoding {
        CF_ASCII if !text.is_ascii() => return None,
        CF_ISO_LATIN1 if text.chars().any(|character| character as u32 > 0xFF) => return None,
        CF_MAC_ROMAN => return single_byte(&text, &MAC_ROMAN_HIGH),
        CF_WINDOWS_LATIN1 => return single_byte(&text, &WINDOWS_LATIN1_HIGH),
        CF_UTF16_BE => return Some(text.encode_utf16().flat_map(|unit| unit.to_be_bytes()).collect()),
        CF_UTF32_BE => {
            return Some(
                text.chars()
                    .flat_map(|character| (character as u32).to_be_bytes())
                    .collect(),
            )
        }
        _ => {}
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    match ns_encoding(encoding) {
        Some(foundation_encoding) => Some(string::encode(&units, foundation_encoding as usize)),
        None => {
            crate::log!("CFString encoding {encoding:#x} not known");
            None
        }
    }
}

/// Encodes one Unicode character (one UTF-16 unit or surrogate pair) in `encoding`.
pub(super) fn encode_character(units: &[u16], encoding: u32) -> Option<Vec<u8>> {
    let character = char::decode_utf16(units.iter().copied()).next()?.ok();
    let single = |high: &[u16; 128]| -> Option<Vec<u8>> {
        let code = character? as u32;
        match code {
            0..=0x7F => Some(vec![code as u8]),
            _ => high
                .iter()
                .position(|&mapped| mapped != 0 && mapped as u32 == code)
                .map(|i| vec![0x80 + i as u8]),
        }
    };
    Some(match encoding {
        CF_UTF8 => character?.to_string().into_bytes(),
        CF_UTF16 | CF_UTF16_LE => units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        CF_UTF16_BE => units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
        CF_UTF32 | CF_UTF32_LE => (character? as u32).to_le_bytes().to_vec(),
        CF_UTF32_BE => (character? as u32).to_be_bytes().to_vec(),
        CF_ASCII => vec![u8::try_from(character? as u32).ok().filter(|byte| *byte < 0x80)?],
        CF_ISO_LATIN1 => vec![u8::try_from(character? as u32).ok()?],
        CF_MAC_ROMAN => single(&MAC_ROMAN_HIGH)?,
        CF_WINDOWS_LATIN1 => single(&WINDOWS_LATIN1_HIGH)?,
        _ => return None,
    })
}

/// Decodes raw bytes in `encoding` into UTF-16 units, returning `None` if invalid.
///
/// Matches Apple's BOM handling: non-external `CF_UTF16` keeps `U+FEFF` as host-order units,
/// external `CF_UTF16` and `CF_UTF32` strip a leading BOM (defaulting to big-endian), fixed-order
/// encodings keep `U+FEFF`, UTF-8 strips a leading BOM, and trailing partial units are dropped.
pub(super) fn decoded(bytes: &[u8], encoding: u32, external: bool) -> Option<Vec<u16>> {
    let from_table = |high: &[u16; 128]| {
        bytes
            .iter()
            .map(|&byte| {
                if byte < 0x80 {
                    byte as u16
                } else {
                    high[byte as usize - 0x80]
                }
            })
            .collect()
    };
    let utf16 = |slice: &[u8], big_endian: bool| -> Vec<u16> {
        slice
            .chunks_exact(2)
            .map(|chunk| {
                if big_endian {
                    u16::from_be_bytes([chunk[0], chunk[1]])
                } else {
                    u16::from_le_bytes([chunk[0], chunk[1]])
                }
            })
            .collect()
    };
    let utf32 = |slice: &[u8], big_endian: bool| -> Option<Vec<u16>> {
        let text: Option<String> = slice
            .chunks_exact(4)
            .map(|chunk| {
                char::from_u32(if big_endian {
                    u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
                } else {
                    u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
                })
            })
            .collect();
        Some(text?.encode_utf16().collect())
    };
    Some(match encoding {
        CF_UTF8 => std::str::from_utf8(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes))
            .ok()?
            .encode_utf16()
            .collect(),
        CF_ASCII if bytes.is_ascii() => bytes.iter().map(|&byte| byte as u16).collect(),
        CF_ASCII => return None,
        CF_ISO_LATIN1 => bytes.iter().map(|&byte| byte as u16).collect(),
        CF_MAC_ROMAN => from_table(&MAC_ROMAN_HIGH),
        // cp1252's five unused bytes keep their raw byte value, matching Windows and Apple.
        CF_WINDOWS_LATIN1 => bytes
            .iter()
            .map(|&byte| match byte {
                0..=0x7F => byte as u16,
                _ => match WINDOWS_LATIN1_HIGH[byte as usize - 0x80] {
                    0 => byte as u16,
                    mapped => mapped,
                },
            })
            .collect(),
        CF_UTF16 if !external => utf16(bytes, false),
        CF_UTF16 => match bytes {
            [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
            [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
            _ => utf16(bytes, true),
        },
        CF_UTF16_BE => utf16(bytes, true),
        CF_UTF16_LE => utf16(bytes, false),
        CF_UTF32 => match bytes {
            [0, 0, 0xFE, 0xFF, rest @ ..] => utf32(rest, true)?,
            [0xFF, 0xFE, 0, 0, rest @ ..] => utf32(rest, false)?,
            _ => utf32(bytes, true)?,
        },
        CF_UTF32_BE => utf32(bytes, true)?,
        CF_UTF32_LE => utf32(bytes, false)?,
        _ => {
            crate::log!("CFString encoding {encoding:#x} not known");
            return None;
        }
    })
}

pub(super) extern "C" fn cf_string_convert_encoding_to_ns(encoding: u32) -> u64 {
    match encoding {
        CF_UTF16_BE => 0x9000_0100,
        CF_UTF32_BE => 0x9800_0100,
        CF_UTF16_LE => 0x9400_0100,
        CF_UTF32_LE => 0x9c00_0100,
        CF_UTF32 => 0x8c00_0100,
        CF_UTF16 => 10,
        _ => (1..=30)
            .find(|&foundation_encoding| cf_encoding(foundation_encoding) == encoding)
            .unwrap_or(0),
    }
}

/// Maps IANA character-set names known to Apple into `CFStringEncoding` values.
pub(super) extern "C" fn cf_string_convert_iana_char_set_name_to_encoding(name: Id) -> u32 {
    match string::get(name).to_ascii_lowercase().as_str() {
        "utf-8" | "utf8" => CF_UTF8,
        "us-ascii" | "ascii" | "ansi_x3.4-1968" => CF_ASCII,
        "iso-8859-1" | "iso_8859-1" | "latin1" | "l1" => CF_ISO_LATIN1,
        "macintosh" | "x-mac-roman" | "mac" => CF_MAC_ROMAN,
        "windows-1252" | "cp1252" => CF_WINDOWS_LATIN1,
        "utf-16" => CF_UTF16,
        "utf-16be" => CF_UTF16_BE,
        "utf-16le" => CF_UTF16_LE,
        "utf-32" => CF_UTF32,
        "utf-32be" => CF_UTF32_BE,
        "utf-32le" => CF_UTF32_LE,
        "iso-8859-2" => 0x0202,
        "windows-1250" => 0x0501,
        "windows-1251" => 0x0502,
        "shift_jis" => 0x0A01,
        "euc-jp" => 0x0920,
        "iso-2022-jp" => 0x0820,
        _ => CF_INVALID,
    }
}

/// Reports ASCII for pure-ASCII strings (Apple's 8-bit fast path) and UTF-16 otherwise.
pub(super) extern "C" fn cf_string_get_fastest_encoding(text: Id) -> u32 {
    if string::get(text).is_ascii() {
        CF_ASCII
    } else {
        CF_UTF16
    }
}

/// Returns the upper bound in bytes for `length` UTF-16 units in `encoding`, or `-1` if invalid.
pub(super) extern "C" fn cf_string_get_maximum_size_for_encoding(length: isize, encoding: u32) -> isize {
    let per_unit = match encoding {
        CF_INVALID => return -1,
        CF_UTF8 => 3,
        CF_UTF16 | CF_UTF16_BE | CF_UTF16_LE => 2,
        CF_UTF32 | CF_UTF32_BE | CF_UTF32_LE => 4,
        CF_NON_LOSSY_ASCII => 6,
        CF_ASCII | CF_ISO_LATIN1 | CF_MAC_ROMAN | CF_WINDOWS_LATIN1 => 1,
        // Other byte encodings never exceed 4 bytes per UTF-16 unit.
        _ => 4,
    };
    length.checked_mul(per_unit).unwrap_or(-1)
}

/// Maps `CFStringEncoding` to the `NSStringEncoding` values supported by `core_data::string`.
fn ns_encoding(encoding: u32) -> Option<u64> {
    Some(match encoding {
        CF_ASCII => 1,
        CF_UTF8 => 4,
        CF_ISO_LATIN1 => 5,
        CF_UTF16 | CF_UTF16_LE => 0x9400_0100,
        CF_UTF32 | CF_UTF32_LE => 0x9c00_0100,
        CF_UTF16_BE | CF_UTF32_BE | CF_NON_LOSSY_ASCII => return None,
        _ => return None,
    })
}

/// Encodes `text` using a single-byte `0x80..=0xFF` lookup table; returns `None` if unmapped.
fn single_byte(text: &str, high: &[u16; 128]) -> Option<Vec<u8>> {
    text.chars()
        .map(|character| match character as u32 {
            ascii @ 0..=0x7F => Some(ascii as u8),
            code => high
                .iter()
                .position(|&mapped| mapped != 0 && mapped as u32 == code)
                .map(|i| 0x80 + i as u8),
        })
        .collect()
}

extern "C" fn cf_string_convert_ns_encoding(encoding: u64) -> u32 {
    cf_encoding(encoding)
}
