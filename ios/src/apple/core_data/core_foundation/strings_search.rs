//! CoreFoundation string comparison, search, replace, splitting, line bounds, and transforms.
//!
//! Used by `super::register` at startup to provide the search, range-analysis, trimming,
//! padding, folding, normalization, and transform portions of `CFString.h`.
//!
//! Uses `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{collections, scanner, string}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: constants, `register`, a search helper, and `CFString*` C entry points. The
//! comparing and searching itself is `string::compare`, whose option bits are `CFStringCompareFlags`.

use super::strings_extras::{clamp_range, set_mutable_units, utf16_units};
use super::CFRange;
use crate::apple::core_data::string::{self, compare};
use crate::apple::core_data::{collections, scanner};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const NOT_FOUND: isize = -1;
pub(super) const FULLWIDTH_ASCII_OFFSET: u32 = 0xFEE0;
pub(super) const FULLWIDTH_SPACE: char = '\u{3000}';

/// Registers `CFString*` search, replace, split/join, trim/pad, bounds, and transform calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFStringCompareWithOptions", cf_string_compare_with_options as usize);
    registry.function(
        "CFStringCompareWithOptionsAndLocale",
        cf_string_compare_with_options_and_locale as usize,
    );
    registry.function(
        "CFStringCreateArrayBySeparatingStrings",
        cf_string_create_array_by_separating as usize,
    );
    registry.function(
        "CFStringCreateArrayWithFindResults",
        cf_string_create_array_with_find_results as usize,
    );
    registry.function(
        "CFStringCreateByCombiningStrings",
        cf_string_create_by_combining as usize,
    );
    registry.function("CFStringFind", cf_string_find as usize);
    registry.function("CFStringFindAndReplace", cf_string_find_and_replace as usize);
    registry.function(
        "CFStringFindCharacterFromSet",
        cf_string_find_character_from_set as usize,
    );
    registry.function("CFStringFindWithOptions", cf_string_find_with_options as usize);
    registry.function(
        "CFStringFindWithOptionsAndLocale",
        cf_string_find_with_options_and_locale as usize,
    );
    registry.function("CFStringHasPrefix", cf_string_has_prefix as usize);
    registry.function("CFStringHasSuffix", cf_string_has_suffix as usize);
}

/// Finds `needle` in the part of `haystack` a `CFRange` names, clamped to the text.
fn find_in_range(haystack: &[u16], needle: &[u16], range: CFRange, options: usize) -> Vec<CFRange> {
    let (start, end) = clamp_range(haystack.len(), range);
    let range = string::Range {
        location: start,
        length: end - start,
    };
    let mut found = compare::matches(haystack, needle, options, range);
    if options & compare::BACKWARDS != 0 {
        found.reverse();
    }
    found
        .into_iter()
        .map(|place| CFRange {
            location: place.location as isize,
            length: place.length as isize,
        })
        .collect()
}

extern "C" fn cf_string_compare_with_options(first: Id, second: Id, range: CFRange, options: usize) -> isize {
    cf_string_compare_with_options_and_locale(first, second, range, options, 0)
}

extern "C" fn cf_string_compare_with_options_and_locale(
    first: Id,
    second: Id,
    range: CFRange,
    options: usize,
    _locale: Id,
) -> isize {
    let first_units = utf16_units(first);
    let (start, end) = clamp_range(first_units.len(), range);
    compare::compare(&first_units[start..end], &utf16_units(second), options)
}

extern "C" fn cf_string_create_array_by_separating(_allocator: usize, text: Id, separator: Id) -> Id {
    runtime::send(text, "componentsSeparatedByString:", &[separator])
}

extern "C" fn cf_string_create_array_with_find_results(
    _allocator: usize,
    text: Id,
    needle: Id,
    range: CFRange,
    options: usize,
) -> Id {
    let found = find_in_range(&utf16_units(text), &utf16_units(needle), range, options);
    if found.is_empty() {
        return 0;
    }
    let boxed: Vec<usize> = found
        .into_iter()
        .map(|place| Box::into_raw(Box::new(place)) as usize)
        .collect();
    collections::array_from_raw(&boxed)
}

extern "C" fn cf_string_create_by_combining(_allocator: usize, array: Id, separator: Id) -> Id {
    let delimiter = string::get(separator);
    let parts: Vec<String> = collections::array_items(array).into_iter().map(string::get).collect();
    string::make(&parts.join(&delimiter))
}

extern "C" fn cf_string_find(text: Id, needle: Id, options: usize) -> CFRange {
    let units = utf16_units(text);
    let range = CFRange {
        location: 0,
        length: units.len() as isize,
    };
    let mut found = CFRange {
        location: NOT_FOUND,
        length: 0,
    };
    if cf_string_find_with_options(text, needle, range, options, &mut found) {
        found
    } else {
        CFRange {
            location: NOT_FOUND,
            length: 0,
        }
    }
}

extern "C" fn cf_string_find_and_replace(
    text: Id,
    needle: Id,
    replacement: Id,
    range: CFRange,
    options: usize,
) -> isize {
    if text == 0 || needle == 0 {
        return 0;
    }
    let mut units = utf16_units(text);
    let replacement_units = utf16_units(replacement);
    let mut found = find_in_range(&units, &utf16_units(needle), range, options);
    // Replaced from the end, so the places still to come keep their positions.
    found.sort_by_key(|place| std::cmp::Reverse(place.location));
    for place in &found {
        let start = place.location as usize;
        units.splice(start..start + place.length as usize, replacement_units.iter().copied());
    }
    if !found.is_empty() {
        set_mutable_units(text, &units);
    }
    found.len() as isize
}

extern "C" fn cf_string_find_character_from_set(
    text: Id,
    character_set: Id,
    range: CFRange,
    options: usize,
    result: *mut CFRange,
) -> bool {
    if text == 0 || character_set == 0 {
        return false;
    }
    let units = utf16_units(text);
    let (start, end) = clamp_range(units.len(), range);
    if start >= end {
        return false;
    }
    let set = scanner::set(character_set);
    let backwards = options & compare::BACKWARDS != 0;
    let anchored = options & compare::ANCHORED != 0;
    let found = if anchored {
        let index = if backwards { end - 1 } else { start };
        set.contains_unit(units[index]).then_some(index)
    } else if backwards {
        (start..end).rev().find(|&index| set.contains_unit(units[index]))
    } else {
        (start..end).find(|&index| set.contains_unit(units[index]))
    };
    match found {
        Some(location) => {
            if !result.is_null() {
                unsafe {
                    *result = CFRange {
                        location: location as isize,
                        length: 1,
                    };
                }
            }
            true
        }
        None => false,
    }
}

extern "C" fn cf_string_find_with_options(
    text: Id,
    needle: Id,
    range: CFRange,
    options: usize,
    result: *mut CFRange,
) -> bool {
    cf_string_find_with_options_and_locale(text, needle, range, options, 0, result)
}

extern "C" fn cf_string_find_with_options_and_locale(
    text: Id,
    needle: Id,
    range: CFRange,
    options: usize,
    _locale: Id,
    result: *mut CFRange,
) -> bool {
    let (haystack, needle) = (utf16_units(text), utf16_units(needle));
    let (start, end) = clamp_range(haystack.len(), range);
    let range = string::Range {
        location: start,
        length: end - start,
    };
    let Some(found) = compare::first_match(&haystack, &needle, options, range) else {
        return false;
    };
    if !result.is_null() {
        unsafe {
            *result = CFRange {
                location: found.location as isize,
                length: found.length as isize,
            }
        };
    }
    true
}

extern "C" fn cf_string_has_prefix(text: Id, prefix: Id) -> bool {
    if text == 0 || prefix == 0 {
        return false;
    }
    string::get(text).starts_with(&string::get(prefix))
}

extern "C" fn cf_string_has_suffix(text: Id, suffix: Id) -> bool {
    if text == 0 || suffix == 0 {
        return false;
    }
    string::get(text).ends_with(&string::get(suffix))
}
