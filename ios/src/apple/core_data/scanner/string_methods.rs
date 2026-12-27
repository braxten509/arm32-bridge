//! `NSString` methods that search, split, or percent-encode using an `NSCharacterSet`.
//!
//! Used by `super::register` to attach character-set-aware selectors onto `NSString` after both
//! `NSString` and `NSCharacterSet` are defined.
//!
//! Uses `super::character_set::set`, `super::sets::member_at`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object::methods`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: search option and surrogate constants, `register`, and the `NSString`
//! range, component-splitting, and percent-encoding handlers.

use super::character_set::set;
use super::sets::member_at;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const BACKWARDS: usize = 4;
const HIGH_SURROGATE_START: u16 = 0xD800;
const LOW_SURROGATE_START: u16 = 0xDC00;
const SURROGATE_END: u16 = 0xE000;
const NOT_FOUND: usize = i64::MAX as usize;

pub(super) fn register() {
    let string_class = runtime::class_named("NSString");
    methods(
        string_class,
        &[
            ("rangeOfCharacterFromSet:", range_of_character as usize),
            ("rangeOfCharacterFromSet:options:", range_of_character_options as usize),
            ("rangeOfCharacterFromSet:options:range:", range_of_character_in as usize),
            (
                "componentsSeparatedByCharactersInSet:",
                components_separated_by_set as usize,
            ),
            (
                "stringByAddingPercentEncodingWithAllowedCharacters:",
                by_adding_percent_encoding as usize,
            ),
        ],
    );
}

fn units_of(text: Id) -> Vec<u16> {
    string::get(text).encode_utf16().collect()
}

extern "C" fn range_of_character_options(this: Id, _: Sel, characters: Id, options: usize) -> string::Range {
    let units = units_of(this);
    let full = string::Range {
        location: 0,
        length: units.len(),
    };
    range_of_character_in(this, 0, characters, options, full)
}

extern "C" fn range_of_character(this: Id, selector: Sel, characters: Id) -> string::Range {
    range_of_character_options(this, selector, characters, 0)
}

extern "C" fn range_of_character_in(
    this: Id,
    _: Sel,
    characters: Id,
    options: usize,
    range: string::Range,
) -> string::Range {
    let units = units_of(this);
    let target_set = set(characters);
    let end = (range.location + range.length).min(units.len());
    let start = range.location.min(end);
    let positions: Vec<usize> = if options & BACKWARDS != 0 {
        (start..end).rev().collect()
    } else {
        (start..end).collect()
    };
    for index in positions {
        if (LOW_SURROGATE_START..SURROGATE_END).contains(&units[index])
            && index > start
            && (HIGH_SURROGATE_START..LOW_SURROGATE_START).contains(&units[index - 1])
        {
            continue;
        }
        let (inside, width) = member_at(&target_set, &units, index);
        if inside {
            return string::Range {
                location: index,
                length: width,
            };
        }
    }
    string::Range {
        location: NOT_FOUND,
        length: 0,
    }
}

extern "C" fn components_separated_by_set(this: Id, _: Sel, characters: Id) -> Id {
    let units = units_of(this);
    let separators = set(characters);
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < units.len() {
        let (inside, width) = member_at(&separators, &units, index);
        if inside {
            parts.push(string::hand_out(&String::from_utf16_lossy(&units[start..index])));
            start = index + width;
        }
        index += width;
    }
    parts.push(string::hand_out(&String::from_utf16_lossy(&units[start..])));
    collections::array_from(&parts)
}

extern "C" fn by_adding_percent_encoding(this: Id, _: Sel, allowed: Id) -> Id {
    let allowed_set = set(allowed);
    let mut output = String::new();
    for character in string::get(this).chars() {
        // Whatever the set allows, only ASCII may stay as it is.
        if character.is_ascii() && allowed_set.contains(character as u32) {
            output.push(character);
        } else {
            let mut buffer = [0u8; 4];
            for byte in character.encode_utf8(&mut buffer).bytes() {
                output.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    string::make(&output)
}
