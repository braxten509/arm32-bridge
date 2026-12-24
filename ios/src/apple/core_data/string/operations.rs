//! `NSString` comparison, searching, slicing, case conversion, trimming, and numeric parsing.
//!
//! Used by `super::register` to register text operations on `NSString`, by `super::creation`
//! for `NSMutableString` occurrence replacement, and by `super::plain_units` to verify `is_equal`.
//!
//! Uses `super` helpers, `crate::apple::core_data::{collections, regex, scanner}`,
//! `crate::apple::shared::object::methods`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: compare option constants, sibling `register_methods` and `is_equal`,
//! comparison/case/slice/search handlers, numeric parsers, and splitting/replacing/trimming.

use super::{get, is_string, make, set, units, Range};
use crate::apple::core_data::{collections, regex, scanner};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OPTION_CASE_INSENSITIVE: usize = 1;
const OPTION_BACKWARDS: usize = 4;
const OPTION_ANCHORED: usize = 8;
/// `NSRegularExpressionSearch`: what is searched for is a pattern.
const OPTION_PATTERN: usize = 1024;
const ASCII_CASE_DELTA: u16 = 32;
const NOT_FOUND: usize = isize::MAX as usize;
const LINE_FEED: u16 = 0x0A;
const CARRIAGE_RETURN: u16 = 0x0D;
const NEXT_LINE: u16 = 0x85;
const LINE_SEPARATOR: u16 = 0x2028;
const PARAGRAPH_SEPARATOR: u16 = 0x2029;

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("isEqualToString:", is_equal_to_string as usize),
            ("isEqual:", is_equal as usize),
            ("compare:", compare as usize),
            ("compare:options:", compare_options as usize),
            ("caseInsensitiveCompare:", case_insensitive_compare as usize),
            ("hasPrefix:", has_prefix as usize),
            ("hasSuffix:", has_suffix as usize),
            ("stringByAppendingString:", by_appending_string as usize),
            ("lowercaseString", lowercase as usize),
            ("uppercaseString", uppercase as usize),
            ("capitalizedString", capitalized as usize),
            ("substringFromIndex:", substring_from as usize),
            ("substringToIndex:", substring_to as usize),
            ("substringWithRange:", substring_with_range as usize),
            ("rangeOfString:", range_of_string as usize),
            ("rangeOfString:options:", range_of_string_options as usize),
            ("rangeOfString:options:range:", range_of_string_in as usize),
            ("stringByPaddingToLength:withString:startingAtIndex:", padding as usize),
            (
                "stringByReplacingCharactersInRange:withString:",
                replacing_range as usize,
            ),
            ("enumerateLinesUsingBlock:", enumerate_lines as usize),
            ("intValue", int_value as usize),
            ("integerValue", integer_value as usize),
            ("longLongValue", integer_value as usize),
            ("floatValue", float_value as usize),
            ("doubleValue", double_value as usize),
            ("boolValue", bool_value as usize),
            ("componentsSeparatedByString:", components_separated_by_string as usize),
            (
                "stringByReplacingOccurrencesOfString:withString:",
                by_replacing_occurrences as usize,
            ),
            (
                "stringByReplacingOccurrencesOfString:withString:options:range:",
                by_replacing_occurrences_options as usize,
            ),
            ("stringByTrimmingCharactersInSet:", by_trimming as usize),
        ],
    );
}

pub(super) extern "C" fn is_equal(this: Id, selector: Sel, other: Id) -> bool {
    is_equal_to_string(this, selector, other)
}

/// Replaces non-overlapping UTF-16 occurrences of `target` in `range`, returning new units and count.
pub(super) fn replace_occurrences_in_units(
    haystack: &[u16],
    target: &[u16],
    replacement: &[u16],
    options: usize,
    range: Range,
) -> (Vec<u16>, usize) {
    if options & OPTION_PATTERN != 0 && !target.is_empty() {
        let pattern = String::from_utf16_lossy(target);
        let (compiling, matching) = pattern_options(options);
        return regex::replaced_units(haystack, &pattern, replacement, compiling, matching, range);
    }
    let end = range.location.saturating_add(range.length).min(haystack.len());
    let begin = range.location.min(end);
    if target.is_empty() || target.len() > end - begin {
        return (haystack.to_vec(), 0);
    }
    let case_insensitive = options & OPTION_CASE_INSENSITIVE != 0;
    let backwards = options & OPTION_BACKWARDS != 0;
    let anchored = options & OPTION_ANCHORED != 0;
    let matches_at = |position: usize| {
        target.iter().enumerate().all(|(offset, &expected)| {
            fold_ascii_unit(haystack[position + offset], case_insensitive)
                == fold_ascii_unit(expected, case_insensitive)
        })
    };
    let mut positions = Vec::new();
    if anchored {
        let candidate = if backwards { end - target.len() } else { begin };
        if matches_at(candidate) {
            positions.push(candidate);
        }
    } else if backwards {
        let mut cursor = end;
        while cursor >= begin + target.len() {
            let candidate = cursor - target.len();
            if matches_at(candidate) {
                positions.push(candidate);
                cursor = candidate;
            } else {
                cursor -= 1;
            }
        }
        positions.reverse();
    } else {
        let mut cursor = begin;
        while cursor + target.len() <= end {
            if matches_at(cursor) {
                positions.push(cursor);
                cursor += target.len();
            } else {
                cursor += 1;
            }
        }
    }
    if positions.is_empty() {
        return (haystack.to_vec(), 0);
    }
    let mut output = Vec::with_capacity(haystack.len());
    let mut copied_until = 0;
    for &position in &positions {
        output.extend_from_slice(&haystack[copied_until..position]);
        output.extend_from_slice(replacement);
        copied_until = position + target.len();
    }
    output.extend_from_slice(&haystack[copied_until..]);
    (output, positions.len())
}

/// The compiling and matching options of `regex` that a pattern search's options stand for.
fn pattern_options(options: usize) -> (usize, usize) {
    let choose = |asked: usize, meaning: usize| if options & asked != 0 { meaning } else { 0 };
    (
        choose(OPTION_CASE_INSENSITIVE, regex::CASE_INSENSITIVE),
        choose(OPTION_ANCHORED, regex::MATCH_ANCHORED),
    )
}

extern "C" fn is_equal_to_string(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 || !is_string(other) {
        return false;
    }
    units(this) == units(other)
}

fn fold_ascii_unit(unit: u16, case_insensitive: bool) -> u16 {
    if case_insensitive && (b'A' as u16..=b'Z' as u16).contains(&unit) {
        unit + ASCII_CASE_DELTA
    } else {
        unit
    }
}

fn compare_units(first: &[u16], second: &[u16], case_insensitive: bool) -> isize {
    for (left, right) in first.iter().zip(second.iter()) {
        let (left, right) = (
            fold_ascii_unit(*left, case_insensitive),
            fold_ascii_unit(*right, case_insensitive),
        );
        if left != right {
            return if left < right { -1 } else { 1 };
        }
    }
    (first.len() as isize - second.len() as isize).signum()
}

extern "C" fn compare(this: Id, _: Sel, other: Id) -> isize {
    compare_units(&units(this), &units(other), false)
}

extern "C" fn compare_options(this: Id, _: Sel, other: Id, options: usize) -> isize {
    compare_units(&units(this), &units(other), options & OPTION_CASE_INSENSITIVE != 0)
}

extern "C" fn case_insensitive_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_units(&units(this), &units(other), true)
}

extern "C" fn has_prefix(this: Id, _: Sel, other: Id) -> bool {
    let prefix = units(other);
    !prefix.is_empty() && units(this).starts_with(&prefix)
}

extern "C" fn has_suffix(this: Id, _: Sel, other: Id) -> bool {
    let suffix = units(other);
    !suffix.is_empty() && units(this).ends_with(&suffix)
}

extern "C" fn by_appending_string(this: Id, _: Sel, other: Id) -> Id {
    let mut value = units(this);
    value.extend(units(other));
    let object = make("");
    set(object, value);
    object
}

extern "C" fn lowercase(this: Id, _: Sel) -> Id {
    make(&get(this).to_lowercase())
}

extern "C" fn uppercase(this: Id, _: Sel) -> Id {
    make(&get(this).to_uppercase())
}

/// Capitalizes words split by whitespace (spaces, tabs, and line endings), matching Apple.
extern "C" fn capitalized(this: Id, _: Sel) -> Id {
    let mut output = String::new();
    let mut word_start = true;
    for character in get(this).chars() {
        if word_start {
            output.extend(character.to_uppercase());
        } else {
            output.extend(character.to_lowercase());
        }
        word_start = character.is_whitespace();
    }
    make(&output)
}

/// Raises `NSRangeException` for a range past the end of a string, worded like Apple's.
fn out_of_bounds(method: &str, location: usize, length: usize, count: usize) {
    collections::raise_named(
        "NSRangeException",
        format!("-[__NSCFString {method}]: Range {{{location}, {length}}} out of bounds; string length {count}"),
    );
}

/// Slices UTF-16 units from `start` to `end`, raising `NSRangeException` and returning nil if out of range.
fn substring(this: Id, method: &str, start: usize, end: usize) -> Id {
    let value = units(this);
    if start > end || end > value.len() {
        out_of_bounds(method, start, end.saturating_sub(start), value.len());
        return 0;
    }
    let object = make("");
    set(object, value[start..end].to_vec());
    object
}

extern "C" fn substring_from(this: Id, _: Sel, index: usize) -> Id {
    let length = units(this).len();
    substring(this, "substringFromIndex:", index, length.max(index))
}

extern "C" fn substring_to(this: Id, _: Sel, index: usize) -> Id {
    substring(this, "substringToIndex:", 0, index)
}

extern "C" fn substring_with_range(this: Id, _: Sel, range: Range) -> Id {
    substring(
        this,
        "substringWithRange:",
        range.location,
        range.location.saturating_add(range.length),
    )
}

/// Truncates to `length` or pads by repeating `pad` starting at offset `start`.
extern "C" fn padding(this: Id, _: Sel, length: usize, pad: Id, start: usize) -> Id {
    let mut value = units(this);
    let pad_units = units(pad);
    if value.len() >= length || pad_units.is_empty() {
        value.truncate(length);
    } else {
        let mut at = start % pad_units.len();
        while value.len() < length {
            value.push(pad_units[at]);
            at = (at + 1) % pad_units.len();
        }
    }
    let object = make("");
    set(object, value);
    object
}

extern "C" fn replacing_range(this: Id, _: Sel, range: Range, with: Id) -> Id {
    let mut value = units(this);
    let start = range.location.min(value.len());
    let end = range.location.saturating_add(range.length).min(value.len());
    value.splice(start..end, units(with));
    let object = make("");
    set(object, value);
    object
}

/// Invokes `block(line, &stop)` for each line; a trailing line break produces no empty final line.
extern "C" fn enumerate_lines(this: Id, _: Sel, block: usize) {
    let value = units(this);
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    let mut start = 0;
    let mut i = 0;
    while i < value.len() {
        let ending = match value[i] {
            CARRIAGE_RETURN if value.get(i + 1) == Some(&LINE_FEED) => 2,
            LINE_FEED | CARRIAGE_RETURN | NEXT_LINE | LINE_SEPARATOR | PARAGRAPH_SEPARATOR => 1,
            _ => 0,
        };
        if ending == 0 {
            i += 1;
            continue;
        }
        let line = make("");
        set(line, value[start..i].to_vec());
        invoke(block, line, &mut stop);
        if stop != 0 {
            return;
        }
        i += ending;
        start = i;
    }
    if start < value.len() {
        let line = make("");
        set(line, value[start..].to_vec());
        invoke(block, line, &mut stop);
    }
}

extern "C" fn range_of_string(this: Id, selector: Sel, other: Id) -> Range {
    range_of_string_options(this, selector, other, 0)
}

extern "C" fn range_of_string_options(this: Id, selector: Sel, other: Id, options: usize) -> Range {
    range_of_string_in(
        this,
        selector,
        other,
        options,
        Range {
            location: 0,
            length: units(this).len(),
        },
    )
}

/// Searches for `other` inside `range` using `NSStringCompareOptions`.
///
/// Honours bit 1 (ASCII case-insensitive), bit 4 (backwards), and bit 8 (anchored at start or
/// end); literal bit 2 requires no extra handling on plain UTF-16 units.
extern "C" fn range_of_string_in(this: Id, _: Sel, other: Id, options: usize, range: Range) -> Range {
    if options & OPTION_PATTERN != 0 {
        let (compiling, matching) = pattern_options(options);
        let pattern = Some(units(other)).filter(|pattern| !pattern.is_empty());
        let found = pattern.and_then(|_| regex::first_range(&units(this), &get(other), compiling, matching, range));
        return found.unwrap_or(Range {
            location: NOT_FOUND,
            length: 0,
        });
    }
    let case_insensitive = options & OPTION_CASE_INSENSITIVE != 0;
    let backwards = options & OPTION_BACKWARDS != 0;
    let anchored = options & OPTION_ANCHORED != 0;
    let haystack: Vec<u16> = units(this)
        .into_iter()
        .map(|unit| fold_ascii_unit(unit, case_insensitive))
        .collect();
    let needle: Vec<u16> = units(other)
        .into_iter()
        .map(|unit| fold_ascii_unit(unit, case_insensitive))
        .collect();
    let end = range.location.saturating_add(range.length).min(haystack.len());
    let begin = range.location.min(end);
    let not_found = Range {
        location: NOT_FOUND,
        length: 0,
    };
    if needle.is_empty() || needle.len() > end - begin {
        return not_found;
    }
    let last = end - needle.len();
    let starts: Vec<usize> = match (backwards, anchored) {
        (false, false) => (begin..=last).collect(),
        (true, false) => (begin..=last).rev().collect(),
        (false, true) => vec![begin],
        (true, true) => vec![last],
    };
    starts
        .into_iter()
        .find(|&start| haystack[start..start + needle.len()] == needle[..])
        .map(|location| Range {
            location,
            length: needle.len(),
        })
        .unwrap_or(not_found)
}

extern "C" fn int_value(this: Id, _: Sel) -> i32 {
    leading_number(&get(this)) as i32
}

extern "C" fn integer_value(this: Id, _: Sel) -> isize {
    leading_number(&get(this)) as isize
}

extern "C" fn float_value(this: Id, _: Sel) -> f32 {
    leading_float(&get(this)) as f32
}

extern "C" fn double_value(this: Id, _: Sel) -> f64 {
    leading_float(&get(this))
}

/// Returns true for `Y`/`y`/`T`/`t`/`1`..=`9` after whitespace, an optional sign, and leading zeros.
extern "C" fn bool_value(this: Id, _: Sel) -> bool {
    let text = get(this);
    let trimmed = text.trim_start();
    let trimmed = trimmed
        .strip_prefix(['+', '-'])
        .unwrap_or(trimmed)
        .trim_start_matches('0');
    matches!(trimmed.chars().next(), Some('Y' | 'y' | 'T' | 't' | '1'..='9'))
}

fn leading_number(text: &str) -> i64 {
    let trimmed = text.trim_start();
    let end = trimmed
        .char_indices()
        .take_while(|(i, character)| {
            character.is_ascii_digit() || (*i == 0 && (*character == '-' || *character == '+'))
        })
        .count();
    trimmed[..end].parse().unwrap_or(0)
}

fn leading_float(text: &str) -> f64 {
    let trimmed = text.trim_start();
    let mut end = 0;
    for (i, character) in trimmed.char_indices() {
        if character.is_ascii_digit()
            || character == '.'
            || ((character == '-' || character == '+') && (i == 0 || matches!(trimmed.as_bytes()[i - 1], b'e' | b'E')))
            || character == 'e'
            || character == 'E'
        {
            end = i + character.len_utf8();
        } else {
            break;
        }
    }
    let mut slice = &trimmed[..end];
    while !slice.is_empty() && slice.parse::<f64>().is_err() {
        slice = &slice[..slice.len() - 1];
    }
    slice.parse().unwrap_or(0.0)
}

extern "C" fn components_separated_by_string(this: Id, _: Sel, separator: Id) -> Id {
    let value = get(this);
    let separator_text = get(separator);
    let parts: Vec<Id> = if separator_text.is_empty() {
        vec![make(&value)]
    } else {
        value.split(separator_text.as_str()).map(make).collect()
    };
    collections::array_from(&parts)
}

extern "C" fn by_replacing_occurrences(this: Id, _: Sel, target: Id, replacement: Id) -> Id {
    let target_text = get(target);
    if target_text.is_empty() {
        return make(&get(this));
    }
    make(&get(this).replace(target_text.as_str(), &get(replacement)))
}

extern "C" fn by_replacing_occurrences_options(
    this: Id,
    _: Sel,
    target: Id,
    replacement: Id,
    options: usize,
    range: Range,
) -> Id {
    let (updated, _) = replace_occurrences_in_units(&units(this), &units(target), &units(replacement), options, range);
    let object = make("");
    set(object, updated);
    object
}

/// Removes characters belonging to `characters` from both ends without dropping other characters.
extern "C" fn by_trimming(this: Id, _: Sel, characters: Id) -> Id {
    let object = make("");
    set(object, scanner::trim(&units(this), &scanner::set(characters)));
    object
}
