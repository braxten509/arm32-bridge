//! Apple `_DefaultRuneLocale` character classification tables and ASCII case helpers.
//!
//! Used by `super::register` and `crate::loader::cxx` (via `maskrune`). Uses
//! `crate::loader::symbols::{leak, Registry}` to allocate the permanent `_RuneLocale` table.
//!
//! Main parts, in order: Darwin rune flag bit constants, `maskrune` and `register`, and
//! internal ASCII classification and table-building helpers.

use crate::loader::symbols::{leak, Registry};

pub(super) const RUNE_ALPHA: u32 = 0x100;
pub(super) const RUNE_CONTROL: u32 = 0x200;
pub(super) const RUNE_DIGIT: u32 = 0x400;
pub(super) const RUNE_GRAPHIC: u32 = 0x800;
pub(super) const RUNE_LOWER: u32 = 0x1000;
pub(super) const RUNE_PUNCTUATION: u32 = 0x2000;
pub(super) const RUNE_SPACE: u32 = 0x4000;
pub(super) const RUNE_UPPER: u32 = 0x8000;
pub(super) const RUNE_HEX: u32 = 0x10000;
pub(super) const RUNE_BLANK: u32 = 0x20000;
pub(super) const RUNE_PRINT: u32 = 0x40000;
pub(super) const RUNE_IDEOGRAM: u32 = 0x80000;
pub(super) const RUNE_SPECIAL: u32 = 0x10_0000;
pub(super) const RUNE_PHONOGRAM: u32 = 0x20_0000;
pub(super) const RUNE_WIDTH_ONE: u32 = 0x4000_0000;

pub(crate) extern "C" fn maskrune(code: i32, mask: u64) -> u64 {
    if (0..128).contains(&code) {
        u64::from(rune_flags(code as u32)) & mask
    } else {
        0
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("__maskrune", maskrune as usize);
    registry.function("__toupper", apple_toupper as usize);
    registry.function("__tolower", apple_tolower as usize);
    registry.function("isprint", is_printable as usize);
    registry.function("isxdigit", is_hex_digit as usize);
    registry.data("_DefaultRuneLocale", default_rune_locale());
}

fn rune_flags(code: u32) -> u32 {
    if code > 127 {
        return 0;
    }
    let byte = code as u8;
    let mut flags = 0;
    if byte.is_ascii_alphabetic() {
        flags |= RUNE_ALPHA;
    }
    if byte.is_ascii_control() {
        flags |= RUNE_CONTROL;
    }
    if byte.is_ascii_digit() {
        flags |= RUNE_DIGIT | (code - u32::from(b'0'));
    }
    if byte.is_ascii_graphic() {
        flags |= RUNE_GRAPHIC;
    }
    if byte.is_ascii_lowercase() {
        flags |= RUNE_LOWER;
    }
    if byte.is_ascii_punctuation() {
        flags |= RUNE_PUNCTUATION;
    }
    if matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
        flags |= RUNE_SPACE;
    }
    if byte.is_ascii_uppercase() {
        flags |= RUNE_UPPER;
    }
    if byte.is_ascii_hexdigit() {
        flags |= RUNE_HEX;
        if !byte.is_ascii_digit() {
            flags |= u32::from(byte.to_ascii_lowercase() - b'a' + 10);
        }
    }
    if byte == b' ' || byte == b'\t' {
        flags |= RUNE_BLANK;
    }
    if (0x20..0x7F).contains(&byte) {
        flags |= RUNE_PRINT | RUNE_WIDTH_ONE;
    }
    flags
}

/// Apple's _RuneLocale: runetype table at 60, maplower at 1084, mapupper at 2108.
fn default_rune_locale() -> usize {
    let table = leak([0u8; 4096]) as *mut u8;
    unsafe {
        std::ptr::copy_nonoverlapping(b"RuneMagA".as_ptr(), table, 8);
        std::ptr::copy_nonoverlapping(b"NONE".as_ptr(), table.add(8), 4);
        *(table.add(56) as *mut i32) = 0xFFFD;
        for code in 0..256u32 {
            *(table.add(60 + code as usize * 4) as *mut u32) = rune_flags(code);
            let lower = if code < 128 {
                (code as u8).to_ascii_lowercase() as u32
            } else {
                code
            };
            let upper = if code < 128 {
                (code as u8).to_ascii_uppercase() as u32
            } else {
                code
            };
            *(table.add(1084 + code as usize * 4) as *mut u32) = lower;
            *(table.add(2108 + code as usize * 4) as *mut u32) = upper;
        }
    }
    table as usize
}

pub(super) extern "C" fn apple_toupper(code: i32) -> i32 {
    if (0..128).contains(&code) {
        (code as u8).to_ascii_uppercase() as i32
    } else {
        code
    }
}

pub(super) extern "C" fn apple_tolower(code: i32) -> i32 {
    if (0..128).contains(&code) {
        (code as u8).to_ascii_lowercase() as i32
    } else {
        code
    }
}

extern "C" fn is_printable(character: i32) -> i32 {
    i32::from(maskrune(character, u64::from(RUNE_PRINT)) != 0)
}

extern "C" fn is_hex_digit(character: i32) -> i32 {
    i32::from(maskrune(character, u64::from(RUNE_HEX)) != 0)
}
