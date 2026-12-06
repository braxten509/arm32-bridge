//! CoreFoundation string comparison, search, replace, splitting, line bounds, and transforms.
//!
//! Used by `super::register` at startup to provide the search, range-analysis, trimming,
//! padding, folding, normalization, and transform portions of `CFString.h`.
//!
//! Uses `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{collections, scanner, string}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFStringCompareFlags` constants, `register`, UTF-16 range/matching
//! helpers, and `CFString*` C entry points.

use super::strings_extras::{clamp_range, set_mutable_units, utf16_units};
use super::CFRange;
use crate::apple::core_data::{collections, scanner, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const COMPARE_CASE_INSENSITIVE: usize = 1;
const COMPARE_BACKWARDS: usize = 4;
const COMPARE_ANCHORED: usize = 8;
const COMPARE_NUMERICALLY: usize = 64;
pub(super) const COMPARE_DIACRITIC_INSENSITIVE: usize = 128;
const COMPARE_WIDTH_INSENSITIVE: usize = 256;
const NOT_FOUND: isize = -1;
pub(super) const COMBINING_DIACRITICAL_START: u16 = 0x0300;
pub(super) const COMBINING_DIACRITICAL_END: u16 = 0x036F;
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

pub(super) fn fold_unit(unit: u16, options: usize) -> u16 {
    let mut value = unit;
    if options & COMPARE_WIDTH_INSENSITIVE != 0 {
        if value == FULLWIDTH_SPACE as u16 {
            value = b' ' as u16;
        } else if (0xFF01..=0xFF5E).contains(&value) {
            value -= FULLWIDTH_ASCII_OFFSET as u16;
        }
    }
    if options & COMPARE_CASE_INSENSITIVE != 0 {
        if let Some(character) = char::from_u32(value as u32) {
            if let Some(lower) = character.to_lowercase().next() {
                if (lower as u32) <= 0xFFFF {
                    value = lower as u16;
                }
            }
        }
    }
    value
}

fn units_match_at(haystack: &[u16], offset: usize, needle: &[u16], options: usize) -> bool {
    if offset + needle.len() > haystack.len() {
        return false;
    }
    for i in 0..needle.len() {
        if fold_unit(haystack[offset + i], options) != fold_unit(needle[i], options) {
            return false;
        }
    }
    true
}

fn find_in_units(haystack: &[u16], needle: &[u16], start: usize, end: usize, options: usize) -> Option<CFRange> {
    if needle.is_empty() || needle.len() > end.saturating_sub(start) {
        return None;
    }
    let backwards = options & COMPARE_BACKWARDS != 0;
    let anchored = options & COMPARE_ANCHORED != 0;
    if anchored {
        let candidate = if backwards { end - needle.len() } else { start };
        return units_match_at(haystack, candidate, needle, options).then_some(CFRange {
            location: candidate as isize,
            length: needle.len() as isize,
        });
    }
    if backwards {
        for offset in (start..=end - needle.len()).rev() {
            if units_match_at(haystack, offset, needle, options) {
                return Some(CFRange {
                    location: offset as isize,
                    length: needle.len() as isize,
                });
            }
        }
    } else {
        for offset in start..=end - needle.len() {
            if units_match_at(haystack, offset, needle, options) {
                return Some(CFRange {
                    location: offset as isize,
                    length: needle.len() as isize,
                });
            }
        }
    }
    None
}

fn compare_numeric_slices(left: &str, right: &str) -> std::cmp::Ordering {
    let (left_bytes, right_bytes) = (left.as_bytes(), right.as_bytes());
    let (mut left_index, mut right_index) = (0usize, 0usize);
    while left_index < left_bytes.len() && right_index < right_bytes.len() {
        if left_bytes[left_index].is_ascii_digit() && right_bytes[right_index].is_ascii_digit() {
            let left_end = left_index
                + left_bytes[left_index..]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit())
                    .count();
            let right_end = right_index
                + right_bytes[right_index..]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit())
                    .count();
            let left_number = left[left_index..left_end].trim_start_matches('0');
            let right_number = right[right_index..right_end].trim_start_matches('0');
            let ordering = left_number
                .len()
                .cmp(&right_number.len())
                .then_with(|| left_number.cmp(right_number));
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_index = left_end;
            right_index = right_end;
        } else {
            let ordering = left_bytes[left_index].cmp(&right_bytes[right_index]);
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_index += 1;
            right_index += 1;
        }
    }
    left_bytes.len().cmp(&right_bytes.len())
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
    let left_slice = &first_units[start..end];
    let right_units = utf16_units(second);
    let normalize = |units: &[u16]| -> String {
        let folded: Vec<u16> = units
            .iter()
            .filter(|&&unit| {
                options & COMPARE_DIACRITIC_INSENSITIVE == 0
                    || !(COMBINING_DIACRITICAL_START..=COMBINING_DIACRITICAL_END).contains(&unit)
            })
            .map(|&unit| fold_unit(unit, options))
            .collect();
        String::from_utf16_lossy(&folded)
    };
    let left_text = normalize(left_slice);
    let right_text = normalize(&right_units);
    let ordering = if options & COMPARE_NUMERICALLY != 0 {
        compare_numeric_slices(&left_text, &right_text)
    } else {
        left_text.cmp(&right_text)
    };
    ordering as isize
}

extern "C" fn cf_string_create_array_by_separating(_allocator: usize, text: Id, separator: Id) -> Id {
    let source = string::get(text);
    let delimiter = string::get(separator);
    let parts: Vec<Id> = if delimiter.is_empty() {
        vec![string::make(&source)]
    } else {
        source.split(&delimiter).map(string::make).collect()
    };
    collections::array_from(&parts)
}

extern "C" fn cf_string_create_array_with_find_results(
    _allocator: usize,
    text: Id,
    needle: Id,
    range: CFRange,
    options: usize,
) -> Id {
    let haystack = utf16_units(text);
    let needle_units = utf16_units(needle);
    if needle_units.is_empty() {
        return 0;
    }
    let (mut start, mut end) = clamp_range(haystack.len(), range);
    let backwards = options & COMPARE_BACKWARDS != 0;
    let mut matches: Vec<usize> = Vec::new();
    while start <= end {
        let Some(found) = find_in_units(&haystack, &needle_units, start, end, options) else {
            break;
        };
        let boxed = Box::into_raw(Box::new(found)) as usize;
        matches.push(boxed);
        if backwards {
            end = found.location as usize;
            if end == 0 {
                break;
            }
        } else {
            start = (found.location + found.length) as usize;
        }
    }
    if matches.is_empty() {
        return 0;
    }
    collections::array_from_raw(&matches)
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
    let needle_units = utf16_units(needle);
    if needle_units.is_empty() {
        return 0;
    }
    let replacement_units = if replacement == 0 {
        Vec::new()
    } else {
        utf16_units(replacement)
    };
    let (mut start, mut end) = clamp_range(units.len(), range);
    let backwards = options & COMPARE_BACKWARDS != 0;
    let mut count = 0isize;
    while start <= end {
        let Some(found) = find_in_units(&units, &needle_units, start, end, options) else {
            break;
        };
        let match_start = found.location as usize;
        let match_end = match_start + found.length as usize;
        units.splice(match_start..match_end, replacement_units.iter().copied());
        count += 1;
        if backwards {
            end = match_start;
            if end == 0 {
                break;
            }
        } else {
            let delta = replacement_units.len() as isize - found.length;
            end = (end as isize + delta).max(0) as usize;
            start = match_start + replacement_units.len();
        }
    }
    if count > 0 {
        set_mutable_units(text, &units);
    }
    count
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
    let backwards = options & COMPARE_BACKWARDS != 0;
    let anchored = options & COMPARE_ANCHORED != 0;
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
    let haystack = utf16_units(text);
    let needle_units = utf16_units(needle);
    let (start, end) = clamp_range(haystack.len(), range);
    match find_in_units(&haystack, &needle_units, start, end, options) {
        Some(found) => {
            if !result.is_null() {
                unsafe { *result = found };
            }
            true
        }
        None => false,
    }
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
