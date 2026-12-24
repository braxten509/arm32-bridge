//! `CFAutorelease` and CoreFoundation's public hashing calls for bytes and strings.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::string` (the `__CFStringHash`
//! mixing shared with `-[NSString hash]`), `super::encodings` (MacRoman, the system encoding of
//! 8-bit C strings), `crate::apple::shared::counted`, and `crate::loader::symbols`.
//!
//! Main parts, in order: ELF-hash constants, `register`, and the four C entry points.

use super::encodings::MAC_ROMAN_HIGH;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// The bits of the running ELF hash that are folded back and cleared.
const ELF_TOP_BITS: u32 = 0xF000_0000;
const ELF_SHIFT: u32 = 4;
const ELF_FOLD_SHIFT: u32 = 24;
const ASCII_LIMIT: u8 = 0x80;

/// Registers `CFAutorelease`, `CFHashBytes`, `CFStringHashCString`, and `CFStringHashNSString`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFAutorelease", cf_autorelease as usize);
    registry.function("CFHashBytes", cf_hash_bytes as usize);
    registry.function("CFStringHashCString", cf_string_hash_characters as usize);
    registry.function("CFStringHashNSString", cf_string_hash_object as usize);
}

extern "C" fn cf_autorelease(object: Id) -> Id {
    counted::autorelease(object)
}

/// CoreFoundation's ELF hash over `length` bytes.
unsafe extern "C" fn cf_hash_bytes(bytes: *const u8, length: isize) -> usize {
    if bytes.is_null() || length <= 0 {
        return 0;
    }
    let mut hash = 0u32;
    for &byte in std::slice::from_raw_parts(bytes, length as usize) {
        let mut next = (hash << ELF_SHIFT).wrapping_add(byte as u32);
        let top = next & ELF_TOP_BITS;
        next ^= top >> ELF_FOLD_SHIFT;
        hash = next & !top;
    }
    hash as usize
}

/// The hash a `CFString` holding these 8-bit (MacRoman) characters would have.
unsafe extern "C" fn cf_string_hash_characters(bytes: *const u8, length: isize) -> usize {
    if bytes.is_null() || length <= 0 {
        return 0;
    }
    let units: Vec<u16> = std::slice::from_raw_parts(bytes, length as usize)
        .iter()
        .map(|&byte| {
            if byte < ASCII_LIMIT {
                byte as u16
            } else {
                MAC_ROMAN_HIGH[(byte - ASCII_LIMIT) as usize]
            }
        })
        .collect();
    string::cf_hash_units(&units) as usize
}

/// The `CFString` hash of any `NSString`, read through its own methods when it is a game class.
extern "C" fn cf_string_hash_object(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    if string::plain_units(object).is_some() {
        return string::cf_hash(object) as usize;
    }
    let length = runtime::send(object, "length", &[]);
    let units: Vec<u16> = (0..length)
        .map(|index| runtime::send(object, "characterAtIndex:", &[index]) as u16)
        .collect();
    string::cf_hash_units(&units) as usize
}
