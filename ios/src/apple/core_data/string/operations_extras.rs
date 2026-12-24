//! Extended `NSString` comparison, line/paragraph ranges, composed characters, and folding.
//!
//! Companion module to `operations` registered by `super::register`. Adds localized and ranged
//! comparisons (including `NSNumericSearch`), `commonPrefixWithString:options:`, line and paragraph
//! boundary queries, composed-character sequences, folding, normalization, and substring iteration.
//!
//! Uses `super::{get, make, set, units, Range}`, `crate::apple::shared::object::methods`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: search/enumeration constants, `register_methods`, comparison and prefix
//! helpers, line/paragraph and composed-character range functions, folding, and enumeration.

use super::{get, make, set, units, Range};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OPTION_CASE_INSENSITIVE: usize = 1;
const OPTION_NUMERIC: usize = 64;
const OPTION_DIACRITIC_INSENSITIVE: usize = 128;
const ENUMERATION_BY_LINES: usize = 0;
const ENUMERATION_BY_PARAGRAPHS: usize = 1;
const ENUMERATION_BY_COMPOSED_CHARACTERS: usize = 2;
const ENUMERATION_BY_WORDS: usize = 3;
const ENUMERATION_BY_MASK: usize = 0xFF;
const ENUMERATION_REVERSE: usize = 1 << 8;
const ENUMERATION_SUBSTRING_NOT_REQUIRED: usize = 1 << 9;

const LINE_FEED: u16 = 0x0A;
const CARRIAGE_RETURN: u16 = 0x0D;
const NEXT_LINE: u16 = 0x85;
const LINE_SEPARATOR: u16 = 0x2028;
const PARAGRAPH_SEPARATOR: u16 = 0x2029;
const HIGH_SURROGATE_START: u16 = 0xD800;
const LOW_SURROGATE_START: u16 = 0xDC00;
const SURROGATE_END: u16 = 0xE000;
const COMBINING_START: u16 = 0x0300;
const COMBINING_END: u16 = 0x036F;

/// Registers extended comparison, boundary, folding, and substring-enumeration methods on `NSString`.
pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("compare:options:range:", compare_options_range as usize),
            ("compare:options:range:locale:", compare_options_range_locale as usize),
            ("localizedCompare:", localized_compare as usize),
            (
                "localizedCaseInsensitiveCompare:",
                localized_case_insensitive_compare as usize,
            ),
            ("localizedStandardCompare:", localized_standard_compare as usize),
            ("containsString:", contains_string as usize),
            (
                "localizedCaseInsensitiveContainsString:",
                localized_case_insensitive_contains_string as usize,
            ),
            (
                "localizedStandardContainsString:",
                localized_standard_contains_string as usize,
            ),
            ("rangeOfString:options:range:locale:", range_of_string_locale as usize),
            ("commonPrefixWithString:options:", common_prefix as usize),
            ("lineRangeForRange:", line_range as usize),
            ("getLineStart:end:contentsEnd:forRange:", get_line_bounds as usize),
            ("paragraphRangeForRange:", paragraph_range as usize),
            (
                "getParagraphStart:end:contentsEnd:forRange:",
                get_paragraph_bounds as usize,
            ),
            (
                "rangeOfComposedCharacterSequenceAtIndex:",
                composed_sequence_at as usize,
            ),
            (
                "rangeOfComposedCharacterSequencesForRange:",
                composed_sequences_for_range as usize,
            ),
            ("stringByFoldingWithOptions:locale:", folding_with_options as usize),
            ("lowercaseStringWithLocale:", lowercase_locale as usize),
            ("uppercaseStringWithLocale:", uppercase_locale as usize),
            ("capitalizedStringWithLocale:", capitalized_locale as usize),
            ("precomposedStringWithCanonicalMapping", identity_copy as usize),
            ("decomposedStringWithCanonicalMapping", identity_copy as usize),
            ("precomposedStringWithCompatibilityMapping", identity_copy as usize),
            ("decomposedStringWithCompatibilityMapping", identity_copy as usize),
            (
                "enumerateSubstringsInRange:options:usingBlock:",
                enumerate_substrings as usize,
            ),
        ],
    );
}

fn strip_latin_diacritic(character: char) -> char {
    const ACCENTED: &str = "àáâãäåāăąçćčďèéêëēėęěìíîïīįłñńňòóôõöøōőŕřśšşťùúûüūůűųýÿźżžÀÁÂÃÄÅĀĂĄÇĆČĎÈÉÊËĒĖĘĚÌÍÎÏĪĮŁÑŃŇÒÓÔÕÖØŌŐŔŘŚŠŞŤÙÚÛÜŪŮŰŲÝŸŹŻŽ";
    const PLAIN: &str = "aaaaaaaaacccdeeeeeeeeiiiiiilnnnoooooooorrsssstuuuuuuuuyyzzzAAAAAAAAACCCDEEEEEEEEIIIIIILNNNOOOOOOOORRSSSTUUUUUUUUYYZZZ";
    ACCENTED
        .chars()
        .position(|candidate| candidate == character)
        .and_then(|index| PLAIN.chars().nth(index))
        .unwrap_or(character)
}

fn fold_text(text: &str, options: usize) -> String {
    let mut output: String = if options & OPTION_DIACRITIC_INSENSITIVE != 0 {
        text.chars().map(strip_latin_diacritic).collect()
    } else {
        text.to_string()
    };
    if options & OPTION_CASE_INSENSITIVE != 0 {
        output = output.to_lowercase();
    }
    output
}

fn compare_numeric(first: &str, second: &str) -> isize {
    let (left_bytes, right_bytes) = (first.as_bytes(), second.as_bytes());
    let (mut left_index, mut right_index) = (0usize, 0usize);
    while left_index < left_bytes.len() && right_index < right_bytes.len() {
        if left_bytes[left_index].is_ascii_digit() && right_bytes[right_index].is_ascii_digit() {
            let left_start = left_index;
            let right_start = right_index;
            while left_index < left_bytes.len() && left_bytes[left_index].is_ascii_digit() {
                left_index += 1;
            }
            while right_index < right_bytes.len() && right_bytes[right_index].is_ascii_digit() {
                right_index += 1;
            }
            let left_trimmed = first[left_start..left_index].trim_start_matches('0');
            let right_trimmed = second[right_start..right_index].trim_start_matches('0');
            let ordering = left_trimmed
                .len()
                .cmp(&right_trimmed.len())
                .then_with(|| left_trimmed.cmp(right_trimmed))
                .then_with(|| (left_index - left_start).cmp(&(right_index - right_start)));
            if ordering != std::cmp::Ordering::Equal {
                return ordering as isize;
            }
        } else {
            let left_char = first[left_index..].chars().next().unwrap();
            let right_char = second[right_index..].chars().next().unwrap();
            if left_char != right_char {
                return if left_char < right_char { -1 } else { 1 };
            }
            left_index += left_char.len_utf8();
            right_index += right_char.len_utf8();
        }
    }
    left_bytes.len().cmp(&right_bytes.len()) as isize
}

fn compare_slice(first: &[u16], second: &[u16], options: usize) -> isize {
    let left = fold_text(&String::from_utf16_lossy(first), options);
    let right = fold_text(&String::from_utf16_lossy(second), options);
    if options & OPTION_NUMERIC != 0 {
        compare_numeric(&left, &right)
    } else {
        left.cmp(&right) as isize
    }
}

extern "C" fn compare_options_range(this: Id, _: Sel, other: Id, options: usize, range: Range) -> isize {
    let all = units(this);
    let end = range.location.saturating_add(range.length).min(all.len());
    let start = range.location.min(end);
    compare_slice(&all[start..end], &units(other), options)
}

extern "C" fn compare_options_range_locale(
    this: Id,
    selector: Sel,
    other: Id,
    options: usize,
    range: Range,
    _locale: Id,
) -> isize {
    compare_options_range(this, selector, other, options, range)
}

extern "C" fn localized_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_slice(&units(this), &units(other), 0)
}

extern "C" fn localized_case_insensitive_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_slice(&units(this), &units(other), OPTION_CASE_INSENSITIVE)
}

extern "C" fn localized_standard_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_slice(
        &units(this),
        &units(other),
        OPTION_CASE_INSENSITIVE | OPTION_NUMERIC | OPTION_DIACRITIC_INSENSITIVE,
    )
}

extern "C" fn contains_string(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let needle = units(other);
    !needle.is_empty()
        && units(this)
            .windows(needle.len())
            .any(|window| window == needle.as_slice())
}

extern "C" fn localized_case_insensitive_contains_string(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let needle = fold_text(&get(other), OPTION_CASE_INSENSITIVE);
    !needle.is_empty() && fold_text(&get(this), OPTION_CASE_INSENSITIVE).contains(&needle)
}

extern "C" fn localized_standard_contains_string(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let options = OPTION_CASE_INSENSITIVE | OPTION_DIACRITIC_INSENSITIVE;
    let needle = fold_text(&get(other), options);
    !needle.is_empty() && fold_text(&get(this), options).contains(&needle)
}

extern "C" fn range_of_string_locale(this: Id, _: Sel, other: Id, options: usize, range: Range, _locale: Id) -> Range {
    let selector = runtime::sel("rangeOfString:options:range:");
    let implementation = runtime::imp_for(this, selector).expect("NSString rangeOfString:options:range:");
    let call: extern "C" fn(Id, Sel, Id, usize, Range) -> Range = unsafe { std::mem::transmute(implementation) };
    call(this, selector, other, options, range)
}

extern "C" fn common_prefix(this: Id, _: Sel, other: Id, options: usize) -> Id {
    let first = units(this);
    let second = units(other);
    let case_insensitive = options & OPTION_CASE_INSENSITIVE != 0;
    let diacritic = options & OPTION_DIACRITIC_INSENSITIVE != 0;
    let mut matched = 0usize;
    let first_text = String::from_utf16_lossy(&first);
    let second_text = String::from_utf16_lossy(&second);
    for (left_char, right_char) in first_text.chars().zip(second_text.chars()) {
        let mut left = left_char;
        let mut right = right_char;
        if diacritic {
            left = strip_latin_diacritic(left);
            right = strip_latin_diacritic(right);
        }
        let equal = if case_insensitive {
            left.to_lowercase().eq(right.to_lowercase())
        } else {
            left == right
        };
        if !equal {
            break;
        }
        matched += left_char.len_utf16();
    }
    let object = make("");
    set(object, first[..matched.min(first.len())].to_vec());
    object
}

fn break_width(units: &[u16], index: usize, paragraph_only: bool) -> usize {
    match units[index] {
        CARRIAGE_RETURN if units.get(index + 1) == Some(&LINE_FEED) => 2,
        LINE_FEED | CARRIAGE_RETURN | PARAGRAPH_SEPARATOR => 1,
        NEXT_LINE | LINE_SEPARATOR if !paragraph_only => 1,
        _ => 0,
    }
}

fn compute_bounds(all: &[u16], range: Range, paragraph_only: bool) -> (usize, usize, usize) {
    let clamped_start = range.location.min(all.len());
    let clamped_end = range.location.saturating_add(range.length).min(all.len());

    let mut line_start = clamped_start;
    while line_start > 0 {
        if line_start >= 2 && all[line_start - 2] == CARRIAGE_RETURN && all[line_start - 1] == LINE_FEED {
            break;
        }
        if break_width(all, line_start - 1, paragraph_only) > 0
            && !(all[line_start - 1] == CARRIAGE_RETURN && all.get(line_start) == Some(&LINE_FEED))
        {
            break;
        }
        line_start -= 1;
    }

    let search_from = if clamped_end > clamped_start {
        clamped_end - 1
    } else {
        clamped_start
    };
    let mut contents_end = search_from;
    let mut line_end = all.len();
    if search_from < all.len() {
        // Handle landing on the LF half of a CRLF sequence.
        if search_from > 0 && all[search_from] == LINE_FEED && all[search_from - 1] == CARRIAGE_RETURN {
            contents_end = search_from - 1;
            line_end = search_from + 1;
        } else {
            while contents_end < all.len() {
                let width = break_width(all, contents_end, paragraph_only);
                if width > 0 {
                    line_end = contents_end + width;
                    break;
                }
                contents_end += 1;
            }
        }
    }
    (line_start, line_end, contents_end)
}

fn write_optional(slot: *mut usize, value: usize) {
    if !slot.is_null() {
        unsafe { *slot = value };
    }
}

extern "C" fn get_line_bounds(
    this: Id,
    _: Sel,
    start_out: *mut usize,
    end_out: *mut usize,
    contents_end_out: *mut usize,
    range: Range,
) {
    let (start, end, contents_end) = compute_bounds(&units(this), range, false);
    write_optional(start_out, start);
    write_optional(end_out, end);
    write_optional(contents_end_out, contents_end);
}

extern "C" fn line_range(this: Id, _: Sel, range: Range) -> Range {
    let (start, end, _) = compute_bounds(&units(this), range, false);
    Range {
        location: start,
        length: end - start,
    }
}

extern "C" fn get_paragraph_bounds(
    this: Id,
    _: Sel,
    start_out: *mut usize,
    end_out: *mut usize,
    contents_end_out: *mut usize,
    range: Range,
) {
    let (start, end, contents_end) = compute_bounds(&units(this), range, true);
    write_optional(start_out, start);
    write_optional(end_out, end);
    write_optional(contents_end_out, contents_end);
}

extern "C" fn paragraph_range(this: Id, _: Sel, range: Range) -> Range {
    let (start, end, _) = compute_bounds(&units(this), range, true);
    Range {
        location: start,
        length: end - start,
    }
}

fn is_high_surrogate(unit: u16) -> bool {
    (HIGH_SURROGATE_START..LOW_SURROGATE_START).contains(&unit)
}

fn is_low_surrogate(unit: u16) -> bool {
    (LOW_SURROGATE_START..SURROGATE_END).contains(&unit)
}

fn is_combining_mark(unit: u16) -> bool {
    (COMBINING_START..=COMBINING_END).contains(&unit)
}

fn sequence_bounds_at(all: &[u16], index: usize) -> (usize, usize) {
    if all.is_empty() {
        return (0, 0);
    }
    let mut start = index.min(all.len() - 1);
    if start > 0 && all[start] == LINE_FEED && all[start - 1] == CARRIAGE_RETURN {
        return (start - 1, start + 1);
    }
    if all[start] == CARRIAGE_RETURN && all.get(start + 1) == Some(&LINE_FEED) {
        return (start, start + 2);
    }
    while start > 0 && is_combining_mark(all[start]) {
        start -= 1;
    }
    if start > 0 && is_low_surrogate(all[start]) && is_high_surrogate(all[start - 1]) {
        start -= 1;
    }
    let mut end = start + 1;
    if is_high_surrogate(all[start]) && all.get(end).is_some_and(|&unit| is_low_surrogate(unit)) {
        end += 1;
    }
    while end < all.len() && is_combining_mark(all[end]) {
        end += 1;
    }
    (start, end)
}

extern "C" fn composed_sequence_at(this: Id, _: Sel, index: usize) -> Range {
    let all = units(this);
    let (start, end) = sequence_bounds_at(&all, index);
    Range {
        location: start,
        length: end - start,
    }
}

extern "C" fn composed_sequences_for_range(this: Id, _: Sel, range: Range) -> Range {
    let all = units(this);
    if all.is_empty() {
        return Range { location: 0, length: 0 };
    }
    let clamped_start = range.location.min(all.len());
    if range.length == 0 {
        if clamped_start >= all.len() {
            return Range {
                location: all.len(),
                length: 0,
            };
        }
        let (start, end) = sequence_bounds_at(&all, clamped_start);
        return Range {
            location: start,
            length: end - start,
        };
    }
    let clamped_end = range.location.saturating_add(range.length).min(all.len());
    let (start, _) = sequence_bounds_at(&all, clamped_start);
    let (_, end) = sequence_bounds_at(&all, clamped_end.saturating_sub(1));
    Range {
        location: start,
        length: end.saturating_sub(start),
    }
}

extern "C" fn folding_with_options(this: Id, _: Sel, options: usize, _locale: Id) -> Id {
    make(&fold_text(&get(this), options))
}

extern "C" fn lowercase_locale(this: Id, _: Sel, _locale: Id) -> Id {
    make(&get(this).to_lowercase())
}

extern "C" fn uppercase_locale(this: Id, _: Sel, _locale: Id) -> Id {
    make(&get(this).to_uppercase())
}

extern "C" fn capitalized_locale(this: Id, _: Sel, _locale: Id) -> Id {
    runtime::send(this, "capitalizedString", &[])
}

extern "C" fn identity_copy(this: Id, _: Sel) -> Id {
    let object = make("");
    set(object, units(this));
    object
}

extern "C" fn enumerate_substrings(this: Id, _: Sel, range: Range, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let all = units(this);
    let end = range.location.saturating_add(range.length).min(all.len());
    let start = range.location.min(end);
    let mut entries: Vec<(Range, Range)> = Vec::new();
    let mode = options & ENUMERATION_BY_MASK;
    let mut cursor = start;
    match mode {
        ENUMERATION_BY_LINES | ENUMERATION_BY_PARAGRAPHS => {
            let paragraph_only = mode == ENUMERATION_BY_PARAGRAPHS;
            while cursor < end {
                let (line_start, line_end, contents_end) = compute_bounds(
                    &all[..end],
                    Range {
                        location: cursor,
                        length: 0,
                    },
                    paragraph_only,
                );
                let safe_start = line_start.max(cursor);
                let safe_contents = contents_end.max(safe_start).min(end);
                let safe_end = line_end.max(safe_contents).min(end);
                entries.push((
                    Range {
                        location: safe_start,
                        length: safe_contents - safe_start,
                    },
                    Range {
                        location: safe_start,
                        length: safe_end - safe_start,
                    },
                ));
                cursor = safe_end.max(cursor + 1);
            }
        }
        ENUMERATION_BY_WORDS => {
            let slice = String::from_utf16_lossy(&all[start..end]);
            let mut unit_offset = start;
            let mut word_start: Option<usize> = None;
            for character in slice.chars() {
                let width = character.len_utf16();
                if character.is_alphanumeric() {
                    if word_start.is_none() {
                        word_start = Some(unit_offset);
                    }
                } else if let Some(begin) = word_start.take() {
                    let word_range = Range {
                        location: begin,
                        length: unit_offset - begin,
                    };
                    entries.push((word_range, word_range));
                }
                unit_offset += width;
            }
            if let Some(begin) = word_start {
                let word_range = Range {
                    location: begin,
                    length: unit_offset - begin,
                };
                entries.push((word_range, word_range));
            }
        }
        ENUMERATION_BY_COMPOSED_CHARACTERS => {
            while cursor < end {
                let (sequence_start, sequence_end) = sequence_bounds_at(&all[..end], cursor);
                let sequence_range = Range {
                    location: sequence_start,
                    length: (sequence_end.min(end)).saturating_sub(sequence_start),
                };
                entries.push((sequence_range, sequence_range));
                cursor = sequence_end.max(cursor + 1);
            }
        }
        _ => {
            if start < end {
                let whole = Range {
                    location: start,
                    length: end - start,
                };
                entries.push((whole, whole));
            }
        }
    }
    if options & ENUMERATION_REVERSE != 0 {
        entries.reverse();
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let omit_text = options & ENUMERATION_SUBSTRING_NOT_REQUIRED != 0;
    let mut stop = 0u8;
    for (substring_range, enclosing_range) in entries {
        let substring = if omit_text {
            0
        } else {
            let object = make("");
            let slice_end = substring_range.location + substring_range.length;
            set(object, all[substring_range.location..slice_end].to_vec());
            object
        };
        invoke(block, substring, substring_range, enclosing_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
