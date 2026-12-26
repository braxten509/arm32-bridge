//! The tables Rich Text needs: alphabets, line styles and signs with names.
//!
//! Used by `super::{reader, writer, web_writer}`.
//! Uses `crate::apple::core_data::text_encodings`.
//!
//! Main parts, in order: alphabets by number, line styles, signs, and list markers.

use crate::apple::core_data::text_encodings;

/// The Core Foundation number of Windows' alphabet for western Europe.
pub(super) const WINDOWS_LATIN: u32 = 0x0500;

/// The Windows alphabet of a font's `\fcharset`.
pub(super) fn page_of_character_set(set: i32) -> Option<u32> {
    Some(match set {
        77 => 10000,
        128 => 932,
        129 => 949,
        130 => 1361,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178..=180 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        255 => 437,
        _ => return None,
    })
}

/// The text of `bytes` in a Windows alphabet.
pub(super) fn text_of(bytes: &[u8], page: u32) -> String {
    let encoding = match page {
        65001 => return String::from_utf8_lossy(bytes).into_owned(),
        10000 => 0,
        page => text_encodings::encoding_of_page(page).unwrap_or(WINDOWS_LATIN),
    };
    let read = |bytes: &[u8]| text_encodings::read(bytes, encoding).map(|units| String::from_utf16_lossy(&units));
    // A letter cut off at the end is left out.
    read(bytes)
        .or_else(|| read(&bytes[..bytes.len().saturating_sub(1)]))
        .unwrap_or_default()
}

/// The name of a line under the letters, and Apple's number for it.
pub(super) const LINES: [(&str, i64); 17] = [
    ("ul", 0x1),
    ("uldb", 0x9),
    ("ulth", 0x2),
    ("uld", 0x101),
    ("uldash", 0x201),
    ("uldashd", 0x301),
    ("uldashdd", 0x401),
    ("ulw", 0x8001),
    ("ulthd", 0x102),
    ("ulthdash", 0x202),
    ("ulthdashd", 0x302),
    ("ulthdashdd", 0x402),
    ("ulwave", 0x1),
    ("ulhwave", 0x2),
    ("ululdbwave", 0x9),
    ("ulldash", 0x201),
    ("ulthldash", 0x202),
];

/// The sign that a word without a number stands for.
pub(super) fn sign(word: &str) -> Option<&'static str> {
    Some(match word {
        "par" | "sect" | "cell" | "nestcell" | "\n" | "\r" => "\n",
        "line" | "lbr" => "\u{2028}",
        "page" | "column" => "\u{000C}",
        "tab" => "\t",
        "lquote" => "\u{2018}",
        "rquote" => "\u{2019}",
        "ldblquote" => "\u{201C}",
        "rdblquote" => "\u{201D}",
        "bullet" => "\u{2022}",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "enspace" => "\u{2002}",
        "emspace" => "\u{2003}",
        "qmspace" => "\u{2005}",
        "zwj" => "\u{200D}",
        "zwnj" => "\u{200C}",
        "zwbo" => "\u{200B}",
        "zwnbo" => "\u{2060}",
        "ltrmark" => "\u{200E}",
        "rtlmark" => "\u{200F}",
        "~" => "\u{00A0}",
        "_" => "\u{2011}",
        "{" => "{",
        "}" => "}",
        "\\" => "\\",
        _ => return None,
    })
}

/// The marker of a list by the number Rich Text has for its kind (`\levelnfc`).
pub(super) fn marker_of_kind(kind: i32) -> &'static str {
    match kind {
        1 => "{upper-roman}.",
        2 => "{lower-roman}.",
        3 => "{upper-alpha}.",
        4 => "{lower-alpha}.",
        23 | 255 => "{disc}",
        _ => "{decimal}.",
    }
}

/// What Rich Text calls a list whose markers do not count.
pub(super) const BULLET_KIND: i32 = 23;

/// The other way around, for writing.
pub(super) fn kind_of_marker(marker: &str) -> i32 {
    [
        ("{upper-roman}", 1),
        ("{lower-roman}", 2),
        ("{upper-alpha}", 3),
        ("{upper-latin}", 3),
        ("{lower-alpha}", 4),
        ("{lower-latin}", 4),
        ("{decimal}", 0),
        ("{octal}", 0),
        ("{lower-hexadecimal}", 0),
        ("{upper-hexadecimal}", 0),
    ]
    .iter()
    .find(|(name, _)| marker.contains(name))
    .map_or(BULLET_KIND, |&(_, kind)| kind)
}
