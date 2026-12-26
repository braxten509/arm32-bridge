//! Extended `NSString` comparison, line/paragraph ranges, and composed characters.
//!
//! Companion module to `operations` registered by `super::register`. Adds localized and ranged
//! comparisons (including `NSNumericSearch`), `commonPrefixWithString:options:`, line and paragraph
//! boundary queries, composed-character sequences, and substring iteration.
//!
//! Uses `super::compare`, `text_rules` for alphabetical order, `crate::apple::shared::object::methods`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: search/enumeration constants, `register_methods`, comparison and prefix
//! helpers, line/paragraph and composed-character range functions, and enumeration.

use super::{compare, hand_out_units, operations, units, Range};
use crate::apple::core_data::core_foundation::string_transforms::cf_string_transform;
use crate::apple::core_data::text_rules::{self, Order};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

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
/// The first unit that can belong to the character before it.
const FIRST_JOINING_UNIT: u16 = 0x0300;
/// How far around a place its character is looked for, in units.
const LONGEST_CHARACTER: usize = 64;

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
            ("localizedStandardRangeOfString:", localized_standard_range as usize),
            ("stringByApplyingTransform:reverse:", applying_transform as usize),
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
            (
                "enumerateSubstringsInRange:options:usingBlock:",
                enumerate_substrings as usize,
            ),
        ],
    );
}

/// Compares alphabetically, or character by character without the host's library.
fn compare_in_order(this: Id, other: Id, order: Order, otherwise: usize) -> isize {
    if other == 0 {
        return 1;
    }
    let (first, second) = (units(this), units(other));
    text_rules::in_order(&first, &second, order).unwrap_or_else(|| compare::compare(&first, &second, otherwise))
}

extern "C" fn compare_options_range(this: Id, _: Sel, other: Id, options: usize, range: Range) -> isize {
    let all = units(this);
    let end = range.location.saturating_add(range.length).min(all.len());
    let start = range.location.min(end);
    if other == 0 {
        return 1;
    }
    compare::compare(&all[start..end], &units(other), options)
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
    compare_in_order(this, other, Order::Alphabetical, 0)
}

extern "C" fn localized_case_insensitive_compare(this: Id, _: Sel, other: Id) -> isize {
    compare_in_order(this, other, Order::AlphabeticalIgnoringCase, compare::CASE_INSENSITIVE)
}

/// Texts that only differ in ways the order ignores (leading zeros, width) still get a fixed order.
extern "C" fn localized_standard_compare(this: Id, _: Sel, other: Id) -> isize {
    let forced = compare::NUMERIC | compare::FORCED_ORDERING;
    match compare_in_order(this, other, Order::Standard, compare::CASE_INSENSITIVE | forced) {
        0 => compare::compare(&units(this), &units(other), forced),
        order => order,
    }
}

extern "C" fn contains_string(this: Id, _: Sel, other: Id) -> bool {
    operations::contains(this, other, 0)
}

extern "C" fn localized_case_insensitive_contains_string(this: Id, _: Sel, other: Id) -> bool {
    operations::contains(this, other, compare::CASE_INSENSITIVE)
}

extern "C" fn localized_standard_contains_string(this: Id, _: Sel, other: Id) -> bool {
    operations::contains(this, other, compare::CASE_INSENSITIVE | compare::DIACRITIC_INSENSITIVE)
}

extern "C" fn localized_standard_range(this: Id, selector: Sel, other: Id) -> Range {
    let whole = Range {
        location: 0,
        length: units(this).len(),
    };
    let options = compare::CASE_INSENSITIVE | compare::DIACRITIC_INSENSITIVE;
    range_of_string_locale(this, selector, other, options, whole, 0)
}

/// A changed copy, or nil when the change is one this phone does not know.
extern "C" fn applying_transform(this: Id, _: Sel, transform: Id, reverse: u8) -> Id {
    let copy = runtime::send(this, "mutableCopy", &[]);
    let known = cf_string_transform(copy, std::ptr::null_mut(), transform, reverse != 0);
    let copy = runtime::send(copy, "autorelease", &[]);
    if known {
        copy
    } else {
        0
    }
}

extern "C" fn range_of_string_locale(this: Id, _: Sel, other: Id, options: usize, range: Range, _locale: Id) -> Range {
    let selector = runtime::sel("rangeOfString:options:range:");
    let implementation = runtime::imp_for(this, selector).expect("NSString rangeOfString:options:range:");
    let call: extern "C" fn(Id, Sel, Id, usize, Range) -> Range = unsafe { std::mem::transmute(implementation) };
    call(this, selector, other, options, range)
}

extern "C" fn common_prefix(this: Id, _: Sel, other: Id, options: usize) -> Id {
    let mut first = units(this);
    first.truncate(compare::common_prefix(&first, &units(other), options));
    hand_out_units(first)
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

/// Where the character a person sees at `index` starts and ends (a flag or a family is one).
///
/// Only the text around `index` is looked at, so stepping through a long text stays quick.
pub(crate) fn character_bounds(all: &[u16], index: usize) -> (usize, usize) {
    if all.is_empty() {
        return (0, 0);
    }
    let index = index.min(all.len() - 1);
    let joins = |at: usize| all.get(at).is_some_and(|&unit| unit >= FIRST_JOINING_UNIT);
    let breaks_line = all[index] == LINE_FEED || all[index] == CARRIAGE_RETURN;
    if !joins(index) && !joins(index + 1) && !breaks_line {
        return (index, index + 1);
    }
    let from = (index.saturating_sub(LONGEST_CHARACTER)..index)
        .rev()
        .find(|&at| !joins(at))
        .unwrap_or(index.saturating_sub(LONGEST_CHARACTER));
    let until = (index + LONGEST_CHARACTER).min(all.len());
    text_rules::characters(&all[from..until])
        .into_iter()
        .map(|(start, end)| (from + start, from + end))
        .find(|&(_, end)| end > index)
        .unwrap_or((index, index + 1))
}

extern "C" fn composed_sequence_at(this: Id, _: Sel, index: usize) -> Range {
    let all = units(this);
    let (start, end) = character_bounds(&all, index);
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
        let (start, end) = character_bounds(&all, clamped_start);
        return Range {
            location: start,
            length: end - start,
        };
    }
    let clamped_end = range.location.saturating_add(range.length).min(all.len());
    let (start, _) = character_bounds(&all, clamped_start);
    let (_, end) = character_bounds(&all, clamped_end.saturating_sub(1));
    Range {
        location: start,
        length: end.saturating_sub(start),
    }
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
            entries.extend(text_rules::words(&all[start..end]).into_iter().map(|(first, last)| {
                let word = Range {
                    location: start + first,
                    length: last - first,
                };
                (word, word)
            }));
        }
        ENUMERATION_BY_COMPOSED_CHARACTERS => {
            while cursor < end {
                let (sequence_start, sequence_end) = character_bounds(&all[..end], cursor);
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
            let slice_end = substring_range.location + substring_range.length;
            hand_out_units(all[substring_range.location..slice_end].to_vec())
        };
        invoke(block, substring, substring_range, enclosing_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
