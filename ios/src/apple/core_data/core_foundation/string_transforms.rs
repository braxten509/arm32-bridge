//! CoreFoundation string line/paragraph bounds, composed-character ranges, folding, and transforms.
//!
//! Used by `super::register` at startup to complement `super::strings_search` with text folding,
//! trimming, padding, script/diacritic transforms, and line/paragraph boundary analysis.
//!
//! Uses `super::{strings_extras, strings_search, CFRange}`, `crate::apple::core_data::string`,
//! `crate::apple_objects::runtime::Id`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: surrogate/kana constants, `register`, boundary helper, and the 11
//! transform/bounds `CFString*` C entry points.

use super::strings_extras::{clamp_range, set_mutable_units, utf16_units};
use super::strings_search::{
    fold_unit, COMBINING_DIACRITICAL_END, COMBINING_DIACRITICAL_START, COMPARE_DIACRITIC_INSENSITIVE,
    FULLWIDTH_ASCII_OFFSET, FULLWIDTH_SPACE,
};
use super::CFRange;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const NOT_FOUND: isize = -1;
const UTF16_HIGH_SURROGATE_START: u16 = 0xD800;
const UTF16_HIGH_SURROGATE_END: u16 = 0xDBFF;
const UTF16_LOW_SURROGATE_START: u16 = 0xDC00;
const UTF16_LOW_SURROGATE_END: u16 = 0xDFFF;
const HIRAGANA_START: u32 = 0x3041;
const HIRAGANA_END: u32 = 0x3096;
const KATAKANA_START: u32 = 0x30A1;
const KATAKANA_END: u32 = 0x30F6;
const KANA_OFFSET: u32 = 0x60;

/// Registers the 11 folding, trimming, padding, transform, and bounds `CFString*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFStringFold", cf_string_fold as usize);
    registry.function(
        "CFStringGetHyphenationLocationBeforeIndex",
        cf_string_get_hyphenation_location as usize,
    );
    registry.function("CFStringGetLineBounds", cf_string_get_line_bounds as usize);
    registry.function("CFStringGetParagraphBounds", cf_string_get_paragraph_bounds as usize);
    registry.function(
        "CFStringGetRangeOfComposedCharactersAtIndex",
        cf_string_get_range_of_composed_characters as usize,
    );
    registry.function(
        "CFStringIsHyphenationAvailableForLocale",
        cf_string_is_hyphenation_available as usize,
    );
    registry.function("CFStringNormalize", cf_string_normalize as usize);
    registry.function("CFStringPad", cf_string_pad as usize);
    registry.function("CFStringTransform", cf_string_transform as usize);
    registry.function("CFStringTrim", cf_string_trim as usize);
    registry.function("CFStringTrimWhitespace", cf_string_trim_whitespace as usize);
}

fn is_line_break_unit(unit: u16) -> bool {
    matches!(unit, 0x000A | 0x000D | 0x0085 | 0x2028 | 0x2029)
}

fn is_paragraph_break_unit(unit: u16) -> bool {
    matches!(unit, 0x000A | 0x000D | 0x2029)
}

fn compute_bounds(
    units: &[u16],
    range: CFRange,
    is_break: fn(u16) -> bool,
    begin_out: *mut isize,
    end_out: *mut isize,
    contents_end_out: *mut isize,
) {
    let (start, end) = clamp_range(units.len(), range);
    let mut begin = start;
    while begin > 0 {
        let previous = units[begin - 1];
        if is_break(previous) {
            break;
        }
        begin -= 1;
    }
    let mut cursor = end.max(begin);
    if cursor == begin && cursor < units.len() && is_break(units[cursor]) {
        // Range begins directly on a line terminator; it owns just that terminator.
    } else {
        while cursor < units.len() && !is_break(units[cursor]) {
            cursor += 1;
        }
    }
    let contents_end = cursor;
    let mut full_end = contents_end;
    if full_end < units.len() && is_break(units[full_end]) {
        if units[full_end] == 0x000D && full_end + 1 < units.len() && units[full_end + 1] == 0x000A {
            full_end += 2;
        } else {
            full_end += 1;
        }
    }
    unsafe {
        if !begin_out.is_null() {
            *begin_out = begin as isize;
        }
        if !end_out.is_null() {
            *end_out = full_end as isize;
        }
        if !contents_end_out.is_null() {
            *contents_end_out = contents_end as isize;
        }
    }
}

extern "C" fn cf_string_fold(text: Id, flags: usize, _locale: Id) {
    if text == 0 {
        return;
    }
    let units = utf16_units(text);
    let folded: Vec<u16> = units
        .into_iter()
        .filter(|&unit| {
            flags & COMPARE_DIACRITIC_INSENSITIVE == 0
                || !(COMBINING_DIACRITICAL_START..=COMBINING_DIACRITICAL_END).contains(&unit)
        })
        .map(|unit| fold_unit(unit, flags))
        .collect();
    set_mutable_units(text, &folded);
}

extern "C" fn cf_string_get_hyphenation_location(
    _text: Id,
    _location: isize,
    _limit_range: CFRange,
    _options: usize,
    _locale: Id,
    _character: *mut u32,
) -> isize {
    NOT_FOUND
}

extern "C" fn cf_string_get_line_bounds(
    text: Id,
    range: CFRange,
    line_begin: *mut isize,
    line_end: *mut isize,
    contents_end: *mut isize,
) {
    let units = utf16_units(text);
    compute_bounds(&units, range, is_line_break_unit, line_begin, line_end, contents_end);
}

extern "C" fn cf_string_get_paragraph_bounds(
    text: Id,
    range: CFRange,
    paragraph_begin: *mut isize,
    paragraph_end: *mut isize,
    contents_end: *mut isize,
) {
    let units = utf16_units(text);
    compute_bounds(
        &units,
        range,
        is_paragraph_break_unit,
        paragraph_begin,
        paragraph_end,
        contents_end,
    );
}

extern "C" fn cf_string_get_range_of_composed_characters(text: Id, index: isize) -> CFRange {
    let units = utf16_units(text);
    if units.is_empty() || index < 0 || index as usize >= units.len() {
        return CFRange {
            location: index.max(0),
            length: 0,
        };
    }
    let mut start = index as usize;
    if (UTF16_LOW_SURROGATE_START..=UTF16_LOW_SURROGATE_END).contains(&units[start])
        && start > 0
        && (UTF16_HIGH_SURROGATE_START..=UTF16_HIGH_SURROGATE_END).contains(&units[start - 1])
    {
        start -= 1;
    }
    while start > 0 && (COMBINING_DIACRITICAL_START..=COMBINING_DIACRITICAL_END).contains(&units[start]) {
        start -= 1;
    }
    let mut end = start + 1;
    if (UTF16_HIGH_SURROGATE_START..=UTF16_HIGH_SURROGATE_END).contains(&units[start])
        && end < units.len()
        && (UTF16_LOW_SURROGATE_START..=UTF16_LOW_SURROGATE_END).contains(&units[end])
    {
        end += 1;
    }
    while end < units.len() && (COMBINING_DIACRITICAL_START..=COMBINING_DIACRITICAL_END).contains(&units[end]) {
        end += 1;
    }
    CFRange {
        location: start as isize,
        length: (end - start) as isize,
    }
}

extern "C" fn cf_string_is_hyphenation_available(_locale: Id) -> bool {
    false
}

extern "C" fn cf_string_normalize(_text: Id, _form: isize) {}

extern "C" fn cf_string_pad(text: Id, pad_string: Id, target_length: isize, index_into_pad: isize) {
    if text == 0 || target_length < 0 {
        return;
    }
    let mut units = utf16_units(text);
    let wanted = target_length as usize;
    if units.len() >= wanted {
        units.truncate(wanted);
        set_mutable_units(text, &units);
        return;
    }
    let pad_units = utf16_units(pad_string);
    if pad_units.is_empty() {
        return;
    }
    let mut pad_index = (index_into_pad.max(0) as usize) % pad_units.len();
    while units.len() < wanted {
        units.push(pad_units[pad_index]);
        pad_index = (pad_index + 1) % pad_units.len();
    }
    set_mutable_units(text, &units);
}

extern "C" fn cf_string_transform(text: Id, range_pointer: *mut CFRange, transform: Id, reverse: bool) -> bool {
    if text == 0 || transform == 0 {
        return false;
    }
    let mut units = utf16_units(text);
    let full = CFRange {
        location: 0,
        length: units.len() as isize,
    };
    let range = if range_pointer.is_null() {
        full
    } else {
        unsafe { *range_pointer }
    };
    let (start, end) = clamp_range(units.len(), range);
    let slice = String::from_utf16_lossy(&units[start..end]);
    let transform_name = string::get(transform);
    let transformed = if transform_name.contains("StripCombiningMarks") || transform_name.contains("StripDiacritics") {
        slice
            .chars()
            .filter(|&character| {
                let code = character as u32;
                !(COMBINING_DIACRITICAL_START as u32..=COMBINING_DIACRITICAL_END as u32).contains(&code)
            })
            .collect::<String>()
    } else if transform_name.contains("FullwidthHalfwidth") {
        slice
            .chars()
            .map(|character| {
                let code = character as u32;
                if !reverse && (0xFF01..=0xFF5E).contains(&code) {
                    char::from_u32(code - FULLWIDTH_ASCII_OFFSET).unwrap_or(character)
                } else if !reverse && character == FULLWIDTH_SPACE {
                    ' '
                } else if reverse && (0x21..=0x7E).contains(&code) {
                    char::from_u32(code + FULLWIDTH_ASCII_OFFSET).unwrap_or(character)
                } else if reverse && character == ' ' {
                    FULLWIDTH_SPACE
                } else {
                    character
                }
            })
            .collect::<String>()
    } else if transform_name.contains("HiraganaKatakana") {
        slice
            .chars()
            .map(|character| {
                let code = character as u32;
                if !reverse && (HIRAGANA_START..=HIRAGANA_END).contains(&code) {
                    char::from_u32(code + KANA_OFFSET).unwrap_or(character)
                } else if reverse && (KATAKANA_START..=KATAKANA_END).contains(&code) {
                    char::from_u32(code - KANA_OFFSET).unwrap_or(character)
                } else {
                    character
                }
            })
            .collect::<String>()
    } else if transform_name.contains("ToXMLHex") {
        slice
            .chars()
            .map(|character| {
                if character.is_ascii() {
                    character.to_string()
                } else {
                    format!("&#x{:X};", character as u32)
                }
            })
            .collect::<String>()
    } else {
        slice
    };
    let replacement: Vec<u16> = transformed.encode_utf16().collect();
    let new_length = replacement.len() as isize;
    units.splice(start..end, replacement);
    set_mutable_units(text, &units);
    if !range_pointer.is_null() {
        unsafe {
            *range_pointer = CFRange {
                location: start as isize,
                length: new_length,
            };
        }
    }
    true
}

extern "C" fn cf_string_trim(text: Id, trim_string: Id) {
    if text == 0 || trim_string == 0 {
        return;
    }
    let units = utf16_units(text);
    let trim_units = utf16_units(trim_string);
    if trim_units.is_empty() {
        return;
    }
    let mut start = 0usize;
    let mut end = units.len();
    while end - start >= trim_units.len() && units[start..start + trim_units.len()] == trim_units[..] {
        start += trim_units.len();
    }
    while end - start >= trim_units.len() && units[end - trim_units.len()..end] == trim_units[..] {
        end -= trim_units.len();
    }
    set_mutable_units(text, &units[start..end]);
}

extern "C" fn cf_string_trim_whitespace(text: Id) {
    if text == 0 {
        return;
    }
    let trimmed = string::get(text).trim().to_string();
    let units: Vec<u16> = trimmed.encode_utf16().collect();
    set_mutable_units(text, &units);
}
