//! `NSString` comparison, searching, slicing, splitting, replacing and trimming.
//!
//! Used by `super::register` to register text operations on `NSString`, by `super::creation`
//! for `NSMutableString` occurrence replacement, and by `super::plain_units` to verify `is_equal`.
//!
//! Uses `super::compare` for what counts as the same text, `super` helpers,
//! `crate::apple::core_data::{collections, regex, scanner}`, `crate::apple::shared::object::methods`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: constants, sibling `register_methods`, `is_equal` and replacing, then the
//! comparison, slice, search and splitting handlers.

use super::{compare, hand_out_units, make_units, raise_argument, units, Range};
use crate::apple::core_data::{collections, regex, scanner};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `NSRegularExpressionSearch`: what is searched for is a pattern.
const OPTION_PATTERN: usize = 1024;
const NOT_FOUND: Range = Range {
    location: isize::MAX as usize,
    length: 0,
};
const LINE_FEED: u16 = 0x0A;
const CARRIAGE_RETURN: u16 = 0x0D;
const NEXT_LINE: u16 = 0x85;
const LINE_SEPARATOR: u16 = 0x2028;
const PARAGRAPH_SEPARATOR: u16 = 0x2029;
/// The method every search ends in, which Apple names when the text to find is nil.
const SEARCH_METHOD: &str = "rangeOfString:options:range:locale:";
const REPLACE_METHOD: &str = "stringByReplacingOccurrencesOfString:withString:options:range:";

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("isEqualToString:", is_equal_to_string as usize),
            ("isEqual:", is_equal as usize),
            ("compare:", compare_plainly as usize),
            ("compare:options:", compare_options as usize),
            ("caseInsensitiveCompare:", case_insensitive_compare as usize),
            ("hasPrefix:", has_prefix as usize),
            ("hasSuffix:", has_suffix as usize),
            ("stringByAppendingString:", by_appending_string as usize),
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

/// Replaces non-overlapping occurrences of `target` in `range`, returning new units and count.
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
    let found = compare::matches(haystack, target, options, range);
    if found.is_empty() {
        return (haystack.to_vec(), 0);
    }
    let mut output = Vec::with_capacity(haystack.len());
    let mut copied_until = 0;
    for place in &found {
        output.extend_from_slice(&haystack[copied_until..place.location]);
        output.extend_from_slice(replacement);
        copied_until = place.location + place.length;
    }
    output.extend_from_slice(&haystack[copied_until..]);
    (output, found.len())
}

/// Finds text the way `rangeOfString:options:range:` does, for sibling methods.
pub(super) fn find(this: Id, other: Id, options: usize, range: Range) -> Range {
    let haystack = units(this);
    if other == 0 {
        raise_argument(&format!("*** -[__NSCFString {SEARCH_METHOD}]: nil argument"));
        return NOT_FOUND;
    }
    if range.location.saturating_add(range.length) > haystack.len() {
        let Range { location, length } = range;
        let count = haystack.len();
        collections::raise_named(
            "NSRangeException",
            format!(
                "*** -[__NSCFString {SEARCH_METHOD}]: Range {{{location}, {length}}} out of bounds; string length {count}"
            ),
        );
        return NOT_FOUND;
    }
    let needle = units(other);
    let found = if options & OPTION_PATTERN != 0 {
        let (compiling, matching) = pattern_options(options);
        let pattern = String::from_utf16_lossy(&needle);
        (!needle.is_empty())
            .then(|| regex::first_range(&haystack, &pattern, compiling, matching, range))
            .flatten()
    } else {
        compare::first_match(&haystack, &needle, options, range)
    };
    found.unwrap_or(NOT_FOUND)
}

/// Whether `other` stands anywhere in the string under these options.
pub(super) fn contains(this: Id, other: Id, options: usize) -> bool {
    find(this, other, options, whole(this)).location != NOT_FOUND.location
}

/// The compiling and matching options of `regex` that a pattern search's options stand for.
fn pattern_options(options: usize) -> (usize, usize) {
    let choose = |asked: usize, meaning: usize| if options & asked != 0 { meaning } else { 0 };
    (
        choose(compare::CASE_INSENSITIVE, regex::CASE_INSENSITIVE),
        choose(compare::ANCHORED, regex::MATCH_ANCHORED),
    )
}

fn whole(this: Id) -> Range {
    Range {
        location: 0,
        length: units(this).len(),
    }
}

extern "C" fn is_equal_to_string(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 || !super::is_string(other) {
        return false;
    }
    units(this) == units(other)
}

extern "C" fn compare_plainly(this: Id, selector: Sel, other: Id) -> isize {
    compare_options(this, selector, other, 0)
}

/// Any text comes after nil.
extern "C" fn compare_options(this: Id, _: Sel, other: Id, options: usize) -> isize {
    if other == 0 {
        return 1;
    }
    compare::compare(&units(this), &units(other), options)
}

extern "C" fn case_insensitive_compare(this: Id, selector: Sel, other: Id) -> isize {
    compare_options(this, selector, other, compare::CASE_INSENSITIVE)
}

/// Prefixes and suffixes compare unit by unit, so `é` as one unit is no prefix of `e` plus accent.
extern "C" fn has_prefix(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        raise_argument(&format!("*** -[__NSCFString {SEARCH_METHOD}]: nil argument"));
        return false;
    }
    let prefix = units(other);
    !prefix.is_empty() && units(this).starts_with(&prefix)
}

extern "C" fn has_suffix(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        raise_argument(&format!("*** -[__NSCFString {SEARCH_METHOD}]: nil argument"));
        return false;
    }
    let suffix = units(other);
    !suffix.is_empty() && units(this).ends_with(&suffix)
}

extern "C" fn by_appending_string(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        raise_argument("*** -[__NSCFString stringByAppendingString:]: nil argument");
        return this;
    }
    let mut value = units(this);
    value.extend(units(other));
    hand_out_units(value)
}

/// Raises for a range past the end of a string, with the name and words Apple uses.
fn out_of_bounds(method: &str, range: Range, count: usize) {
    let Range { location, length } = range;
    collections::raise_named(
        "NSInvalidArgumentException",
        format!("-[__NSCFString {method}]: Range {{{location}, {length}}} out of bounds; string length {count}"),
    );
}

/// Raises `NSRangeException` for one index past the end of a string, worded like Apple's.
fn index_out_of_bounds(method: &str, index: usize, count: usize) {
    collections::raise_named(
        "NSRangeException",
        format!("*** -[__NSCFString {method}]: Index {index} out of bounds; string length {count}"),
    );
}

extern "C" fn substring_from(this: Id, _: Sel, index: usize) -> Id {
    let value = units(this);
    if index > value.len() {
        index_out_of_bounds("substringFromIndex:", index, value.len());
        return 0;
    }
    hand_out_units(value[index..].to_vec())
}

extern "C" fn substring_to(this: Id, _: Sel, index: usize) -> Id {
    let mut value = units(this);
    if index > value.len() {
        index_out_of_bounds("substringToIndex:", index, value.len());
        return 0;
    }
    value.truncate(index);
    hand_out_units(value)
}

extern "C" fn substring_with_range(this: Id, _: Sel, range: Range) -> Id {
    let value = units(this);
    let end = range.location.saturating_add(range.length);
    if end > value.len() {
        out_of_bounds("substringWithRange:", range, value.len());
        return 0;
    }
    hand_out_units(value[range.location..end].to_vec())
}

/// Truncates to `length` or pads by repeating `pad` starting at offset `start`.
extern "C" fn padding(this: Id, _: Sel, length: usize, pad: Id, start: usize) -> Id {
    let mut value = units(this);
    let pad_units = units(pad);
    if value.len() >= length {
        value.truncate(length);
    } else if pad_units.is_empty() {
        raise_argument(
            "*** -[__NSCFString stringByPaddingToLength:withString:startingAtIndex:]: nil or empty padString",
        );
    } else {
        let mut at = start % pad_units.len();
        while value.len() < length {
            value.push(pad_units[at]);
            at = (at + 1) % pad_units.len();
        }
    }
    hand_out_units(value)
}

extern "C" fn replacing_range(this: Id, _: Sel, range: Range, with: Id) -> Id {
    let mut value = units(this);
    let end = range.location.saturating_add(range.length);
    if end > value.len() {
        raise_argument("-[__NSCFString replaceCharactersInRange:withString:]: Range or index out of bounds");
        return this;
    }
    value.splice(range.location..end, units(with));
    hand_out_units(value)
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
        invoke(block, hand_out_units(value[start..i].to_vec()), &mut stop);
        if stop != 0 {
            return;
        }
        i += ending;
        start = i;
    }
    if start < value.len() {
        invoke(block, hand_out_units(value[start..].to_vec()), &mut stop);
    }
}

extern "C" fn range_of_string(this: Id, _: Sel, other: Id) -> Range {
    find(this, other, 0, whole(this))
}

extern "C" fn range_of_string_options(this: Id, _: Sel, other: Id, options: usize) -> Range {
    find(this, other, options, whole(this))
}

extern "C" fn range_of_string_in(this: Id, _: Sel, other: Id, options: usize, range: Range) -> Range {
    find(this, other, options, range)
}

extern "C" fn components_separated_by_string(this: Id, _: Sel, separator: Id) -> Id {
    if separator == 0 {
        raise_argument(&format!("*** -[__NSCFString {SEARCH_METHOD}]: nil argument"));
        return collections::array_from(&[this]);
    }
    let value = units(this);
    let mut parts = Vec::new();
    let mut start = 0;
    for place in compare::matches(&value, &units(separator), 0, whole(this)) {
        parts.push(make_units(value[start..place.location].to_vec()));
        start = place.location + place.length;
    }
    parts.push(make_units(value[start..].to_vec()));
    let array = collections::array_from(&parts);
    // The array keeps them now.
    parts.into_iter().for_each(counted::release);
    array
}

extern "C" fn by_replacing_occurrences(this: Id, selector: Sel, target: Id, replacement: Id) -> Id {
    by_replacing_occurrences_options(this, selector, target, replacement, 0, whole(this))
}

extern "C" fn by_replacing_occurrences_options(
    this: Id,
    _: Sel,
    target: Id,
    replacement: Id,
    options: usize,
    range: Range,
) -> Id {
    if target == 0 || replacement == 0 {
        raise_argument(&format!("*** -[__NSCFString {REPLACE_METHOD}]: nil argument"));
        return this;
    }
    let (updated, _) = replace_occurrences_in_units(&units(this), &units(target), &units(replacement), options, range);
    hand_out_units(updated)
}

/// Removes characters belonging to `characters` from both ends without dropping other characters.
extern "C" fn by_trimming(this: Id, _: Sel, characters: Id) -> Id {
    if characters == 0 {
        raise_argument("*** -[__NSCFString stringByTrimmingCharactersInSet:]: nil argument");
        return this;
    }
    hand_out_units(scanner::trim(&units(this), &scanner::set(characters)))
}
