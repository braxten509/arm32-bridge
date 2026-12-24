//! How `NSString` compares two texts and finds one inside another, following Apple's options.
//!
//! Used by `super::{operations, operations_extras}` for every comparing, searching, splitting and
//! replacing method, and by `core_foundation` through those methods. Uses `text_rules` for case,
//! accents and character forms.
//!
//! Apple compares characters, not units: `é` written as one unit equals `e` plus an accent, and a
//! search never ends in the middle of an accented character. Plain ASCII text skips all of that.
//!
//! Main parts, in order: the option constants, `compare`, `matches` and `first_match`, the common
//! prefix, and the preparation of a text into comparable characters.

use std::cmp::Ordering;

use super::Range;
use crate::apple::core_data::text_rules::{self, Form};

pub(crate) const CASE_INSENSITIVE: usize = 1;
pub(crate) const LITERAL: usize = 2;
pub(crate) const BACKWARDS: usize = 4;
pub(crate) const ANCHORED: usize = 8;
pub(crate) const NUMERIC: usize = 64;
pub(crate) const DIACRITIC_INSENSITIVE: usize = 128;
pub(crate) const WIDTH_INSENSITIVE: usize = 256;
pub(super) const FORCED_ORDERING: usize = 512;
/// Options that change which characters count as equal.
const LOOSE: usize = CASE_INSENSITIVE | DIACRITIC_INSENSITIVE | WIDTH_INSENSITIVE;

/// Accents are only dropped from Latin, Greek and Cyrillic letters, which end here.
const ACCENTED_SCRIPTS_END: u32 = 0x0510;
/// The full-width and half-width forms of ordinary letters.
const WIDTH_FORMS: std::ops::Range<u16> = 0xFF00..0xFFF0;
const HIGH_SURROGATES: std::ops::Range<u16> = 0xD800..0xDC00;
const LOW_SURROGATES: std::ops::Range<u16> = 0xDC00..0xE000;

/// A text made ready for comparing: its characters, and which source character each came from.
struct Prepared {
    characters: Vec<u32>,
    /// For every source character: its first unit, and its first entry in `characters`.
    sources: Vec<(usize, usize)>,
    units: usize,
}

/// Orders two texts as `compare:options:` does: -1, 0 or 1.
pub(crate) fn compare(first: &[u16], second: &[u16], options: usize) -> isize {
    let mut longer_number = Ordering::Equal;
    let order = if is_simple(first, options) && is_simple(second, options) {
        let ignoring_case = options & CASE_INSENSITIVE != 0;
        if options & NUMERIC != 0 {
            let ready =
                |units: &[u16]| -> Vec<u32> { units.iter().map(|&unit| simple_unit(unit, ignoring_case)).collect() };
            order_characters(&ready(first), &ready(second), options, &mut longer_number)
        } else if ignoring_case {
            let ready = |&unit: &u16| simple_unit(unit, true);
            first.iter().map(ready).cmp(second.iter().map(ready))
        } else {
            first.cmp(second)
        }
    } else {
        let (first, second) = (prepare(first, options), prepare(second, options));
        order_characters(&first.characters, &second.characters, options, &mut longer_number)
    };
    let forced = || {
        if options & FORCED_ORDERING != 0 {
            longer_number.then_with(|| first.cmp(second))
        } else {
            Ordering::Equal
        }
    };
    order.then_with(forced) as isize
}

/// Every place `needle` occurs in `range`, without overlaps, in the order they stand.
pub(crate) fn matches(haystack: &[u16], needle: &[u16], options: usize, range: Range) -> Vec<Range> {
    let mut found = search(haystack, needle, options, range, usize::MAX);
    if options & BACKWARDS != 0 {
        found.reverse();
    }
    found
}

/// The first place `needle` occurs in `range`, or the last one when searching backwards.
pub(crate) fn first_match(haystack: &[u16], needle: &[u16], options: usize, range: Range) -> Option<Range> {
    search(haystack, needle, options, range, 1).pop()
}

/// How many units at the start of `first` are the same characters as the start of `second`.
///
/// The shared part never ends in the middle of an accented character of either text.
pub(super) fn common_prefix(first: &[u16], second: &[u16], options: usize) -> usize {
    let (first, second) = (prepare(first, options), prepare(second, options));
    let same = first
        .characters
        .iter()
        .zip(&second.characters)
        .take_while(|(one, other)| one == other)
        .count();
    let literal = options & LITERAL != 0;
    (1..=same)
        .rev()
        .filter(|&count| second.unit_after(count, literal).is_some())
        .find_map(|count| first.unit_after(count, literal))
        .unwrap_or(0)
}

/// Text whose units can be compared one by one under these options.
fn is_simple(units: &[u16], options: usize) -> bool {
    options & (LITERAL | LOOSE) == LITERAL || text_rules::is_ascii(units)
}

fn simple_unit(unit: u16, ignoring_case: bool) -> u32 {
    if ignoring_case {
        text_rules::lower_ascii(unit) as u32
    } else {
        unit as u32
    }
}

/// Orders prepared characters; with `NUMERIC`, runs of digits compare by their value.
///
/// `longer_number` receives which side wrote the first equal number with more leading zeros.
fn order_characters(first: &[u32], second: &[u32], options: usize, longer_number: &mut Ordering) -> Ordering {
    let digits = |characters: &[u32]| {
        characters
            .iter()
            .take_while(|&&character| (b'0' as u32..=b'9' as u32).contains(&character))
            .count()
    };
    let (mut left, mut right) = (first, second);
    while let (Some(&one), Some(&other)) = (left.first(), right.first()) {
        if options & NUMERIC != 0 {
            let (left_digits, right_digits) = (digits(left), digits(right));
            if left_digits > 0 && right_digits > 0 {
                let zeros = |run: &[u32]| run.iter().take_while(|&&digit| digit == b'0' as u32).count();
                let left_value = &left[zeros(&left[..left_digits])..left_digits];
                let right_value = &right[zeros(&right[..right_digits])..right_digits];
                let order = left_value
                    .len()
                    .cmp(&right_value.len())
                    .then_with(|| left_value.cmp(right_value));
                if order != Ordering::Equal {
                    return order;
                }
                *longer_number = longer_number.then(left_digits.cmp(&right_digits));
                (left, right) = (&left[left_digits..], &right[right_digits..]);
                continue;
            }
        }
        if one != other {
            return one.cmp(&other);
        }
        (left, right) = (&left[1..], &right[1..]);
    }
    left.len().cmp(&right.len())
}

/// Finds up to `limit` matches; backwards searches list the last one first.
fn search(haystack: &[u16], needle: &[u16], options: usize, range: Range, limit: usize) -> Vec<Range> {
    let end = range.location.saturating_add(range.length).min(haystack.len());
    let begin = range.location.min(end);
    let window = &haystack[begin..end];
    if needle.is_empty() || window.is_empty() {
        return Vec::new();
    }
    let found = if is_simple(window, options) && is_simple(needle, options) {
        search_units(window, needle, options, limit)
    } else {
        search_characters(&prepare(window, options), &prepare(needle, options), options, limit)
    };
    found
        .into_iter()
        .map(|(start, stop)| Range {
            location: begin + start,
            length: stop - start,
        })
        .collect()
}

fn search_units(window: &[u16], needle: &[u16], options: usize, limit: usize) -> Vec<(usize, usize)> {
    let Some(last) = window.len().checked_sub(needle.len()) else {
        return Vec::new();
    };
    let ignoring_case = options & CASE_INSENSITIVE != 0;
    let matches_at = |start: usize| {
        let candidate = &window[start..start + needle.len()];
        if ignoring_case {
            candidate
                .iter()
                .zip(needle)
                .all(|(&one, &other)| text_rules::lower_ascii(one) == text_rules::lower_ascii(other))
        } else {
            candidate == needle
        }
    };
    let ending = |start: usize| matches_at(start).then_some(start + needle.len());
    walk(0..=last, window.len(), options, limit, |start| start, ending)
}

fn search_characters(window: &Prepared, needle: &Prepared, options: usize, limit: usize) -> Vec<(usize, usize)> {
    if window.sources.is_empty() || needle.characters.is_empty() {
        return Vec::new();
    }
    let literal = options & LITERAL != 0;
    // The unit after the match, when the characters match and stop between two whole characters.
    let ending = |source: usize| {
        // A dropped accent belongs to the letter before it, so no match starts there.
        if window.characters_of(source).is_empty() {
            return None;
        }
        let first = window.sources[source].1;
        let after = first + needle.characters.len();
        if window.characters.get(first..after)? != needle.characters {
            return None;
        }
        window.unit_after(after, literal)
    };
    let last = window.sources.len() - 1;
    walk(
        0..=last,
        window.units,
        options,
        limit,
        |source| window.sources[source].0,
        ending,
    )
}

/// Tries every start in the direction and with the anchor the options ask for, skipping overlaps.
///
/// `whole` is how many units the searched text has: where a backwards anchored match must end.
fn walk(
    starts: std::ops::RangeInclusive<usize>,
    whole: usize,
    options: usize,
    limit: usize,
    unit_of: impl Fn(usize) -> usize,
    ending: impl Fn(usize) -> Option<usize>,
) -> Vec<(usize, usize)> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    let anchored = options & ANCHORED != 0;
    if options & BACKWARDS == 0 {
        let mut free_from = 0;
        for start in starts {
            let unit = unit_of(start);
            if unit < free_from {
                continue;
            }
            if let Some(end) = ending(start).filter(|&end| end > unit) {
                found.push((unit, end));
                free_from = end;
            } else if anchored {
                break;
            }
            if found.len() >= limit {
                break;
            }
        }
        return found;
    }
    let mut free_until = whole;
    for start in starts.rev() {
        let unit = unit_of(start);
        let fits = |&end: &usize| end > unit && (end == free_until || !anchored && end < free_until);
        if let Some(end) = ending(start).filter(fits) {
            found.push((unit, end));
            free_until = unit;
        }
        if found.len() >= limit {
            break;
        }
    }
    found
}

/// Breaks a text into the characters the options compare by.
fn prepare(units: &[u16], options: usize) -> Prepared {
    let mut prepared = Prepared {
        characters: Vec::with_capacity(units.len()),
        sources: Vec::with_capacity(units.len()),
        units: units.len(),
    };
    let mut accents_drop = false;
    let mut at = 0;
    while at < units.len() {
        let pair =
            HIGH_SURROGATES.contains(&units[at]) && units.get(at + 1).is_some_and(|unit| LOW_SURROGATES.contains(unit));
        let width = if pair { 2 } else { 1 };
        prepared.sources.push((at, prepared.characters.len()));
        let source = &units[at..at + width];
        if source[0] < 0x80 {
            prepared
                .characters
                .push(simple_unit(source[0], options & CASE_INSENSITIVE != 0));
            accents_drop = true;
        } else {
            for code in code_points(&loosened(source, options)) {
                if !text_rules::is_mark(code) {
                    accents_drop = code < ACCENTED_SCRIPTS_END;
                } else if accents_drop && options & DIACRITIC_INSENSITIVE != 0 {
                    continue;
                }
                prepared.characters.push(code);
            }
        }
        at += width;
    }
    prepared
}

/// One source character after folding its width and case and taking its accents apart.
fn loosened(source: &[u16], options: usize) -> Vec<u16> {
    let mut value = source.to_vec();
    if options & WIDTH_INSENSITIVE != 0 && WIDTH_FORMS.contains(&source[0]) {
        value = text_rules::normalized(&value, Form::CompatibilityDecomposed);
    }
    if options & CASE_INSENSITIVE != 0 {
        value = text_rules::folded_case(&value);
    }
    if options & LITERAL == 0 || options & DIACRITIC_INSENSITIVE != 0 {
        value = text_rules::normalized(&value, Form::Decomposed);
    }
    value
}

fn code_points(units: &[u16]) -> Vec<u32> {
    char::decode_utf16(units.iter().copied())
        .map(|decoded| match decoded {
            Ok(character) => character as u32,
            Err(lone) => lone.unpaired_surrogate() as u32,
        })
        .collect()
}

impl Prepared {
    fn first_character(&self, source: usize) -> usize {
        self.sources.get(source).map_or(self.characters.len(), |known| known.1)
    }

    fn characters_of(&self, source: usize) -> &[u32] {
        &self.characters[self.first_character(source)..self.first_character(source + 1)]
    }

    /// The unit after the first `count` characters, when they stop between two whole characters.
    ///
    /// `literal` also lets them stop between a letter and its accent.
    fn unit_after(&self, count: usize, literal: bool) -> Option<usize> {
        let splits_character = || {
            self.characters
                .get(count)
                .is_some_and(|&character| text_rules::is_mark(character))
        };
        let mut next = self.sources.partition_point(|&(_, character)| character < count);
        if self.first_character(next) != count || !literal && splits_character() {
            return None;
        }
        // Accents dropped by the options left no character behind; they belong to what came before.
        while next < self.sources.len() && self.characters_of(next).is_empty() {
            next += 1;
        }
        Some(self.sources.get(next).map_or(self.units, |known| known.0))
    }
}
