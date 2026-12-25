//! `NSIndexSet` by whole ranges: counting, searching, testing and shifting.
//!
//! Used by `super::register`; Swift's `IndexSet` walks a set by its ranges. Uses
//! `super::index_set` for the ranges themselves.
//!
//! Main parts, in order: `register`, asking about ranges, calling blocks, and shifting.

use super::index_set::{index_set, indexes, Ranges, ENUMERATION_REVERSE};
use super::NOT_FOUND;
use crate::apple::core_data::string::Range;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const EVERYTHING: Range = Range {
    location: 0,
    length: usize::MAX,
};

pub(super) fn register() {
    methods(
        runtime::class_named("NSIndexSet"),
        &[
            ("rangeCount", range_count as usize),
            ("rangeAtIndex:", range_at as usize),
            ("_indexOfRangeContainingIndex:", range_holding as usize),
            ("indexGreaterThanOrEqualToIndex:", at_or_after as usize),
            ("indexLessThanOrEqualToIndex:", at_or_before as usize),
            ("containsIndexesInRange:", contains_range as usize),
            ("intersectsIndexesInRange:", meets_range as usize),
            ("countOfIndexesInRange:", count_in_range as usize),
            ("getIndexes:maxCount:inIndexRange:", copy_indexes as usize),
            ("indexesPassingTest:", all_passing as usize),
            ("indexesWithOptions:passingTest:", all_passing_with_options as usize),
            ("indexesInRange:options:passingTest:", all_passing_in_range as usize),
            ("indexPassingTest:", first_passing as usize),
            ("indexWithOptions:passingTest:", first_passing_with_options as usize),
            ("indexInRange:options:passingTest:", first_passing_in_range as usize),
            ("enumerateIndexesInRange:options:usingBlock:", each_in_range as usize),
            ("enumerateRangesUsingBlock:", each_range as usize),
            (
                "enumerateRangesWithOptions:usingBlock:",
                each_range_with_options as usize,
            ),
            (
                "enumerateRangesInRange:options:usingBlock:",
                each_range_in_range as usize,
            ),
            ("hash", hash as usize),
        ],
    );
    methods(
        runtime::class_named("NSMutableIndexSet"),
        &[("shiftIndexesStartingAtIndex:by:", shift as usize)],
    );
}

/// The part of the set that lies in `range`.
fn within(this: Id, range: Range) -> Ranges {
    let (start, end) = (range.location, range.location.saturating_add(range.length));
    let mut part = Ranges::default();
    for (first, last) in indexes(this).ranges() {
        part.add(first.max(start), last.min(end));
    }
    part
}

extern "C" fn range_count(this: Id, _: Sel) -> usize {
    indexes(this).ranges().count()
}

extern "C" fn range_at(this: Id, _: Sel, position: usize) -> Range {
    let (location, end) = indexes(this).ranges().nth(position).unwrap_or((NOT_FOUND, NOT_FOUND));
    Range {
        location,
        length: end - location,
    }
}

extern "C" fn range_holding(this: Id, _: Sel, index: usize) -> usize {
    let mut ranges = indexes(this).ranges();
    ranges
        .position(|(start, end)| (start..end).contains(&index))
        .unwrap_or(NOT_FOUND)
}

extern "C" fn at_or_after(this: Id, _: Sel, index: usize) -> usize {
    let mut ranges = indexes(this).ranges();
    ranges
        .find(|&(_, end)| end > index)
        .map_or(NOT_FOUND, |(start, _)| start.max(index))
}

extern "C" fn at_or_before(this: Id, _: Sel, index: usize) -> usize {
    let ranges = indexes(this).ranges();
    let last = ranges.take_while(|&(start, _)| start <= index).last();
    last.map_or(NOT_FOUND, |(_, end)| (end - 1).min(index))
}

extern "C" fn contains_range(this: Id, _: Sel, range: Range) -> bool {
    range.length != 0 && within(this, range).count() == range.length
}

extern "C" fn meets_range(this: Id, _: Sel, range: Range) -> bool {
    within(this, range).count() != 0
}

extern "C" fn count_in_range(this: Id, _: Sel, range: Range) -> usize {
    within(this, range).count()
}

/// Fills `output` with indexes of `range`, which then starts after the last one written.
extern "C" fn copy_indexes(this: Id, _: Sel, output: *mut usize, most: usize, range: *mut Range) -> usize {
    if output.is_null() {
        return 0;
    }
    let wanted = unsafe { range.as_ref() }.copied().unwrap_or(EVERYTHING);
    let mut written = 0;
    for index in within(this, wanted).iter().take(most) {
        unsafe { *output.add(written) = index };
        written += 1;
    }
    // As Apple's, it leaves the range alone when nothing in it was found.
    if let (Some(range), true) = (unsafe { range.as_mut() }, written != 0) {
        let next = unsafe { *output.add(written - 1) }.saturating_add(1);
        range.length = range.location.saturating_add(range.length).saturating_sub(next);
        range.location = next;
    }
    written
}

/// Hands each value to the block, until `work` or the block stops it. `work` gets each value
/// and the block's answer.
fn call_each<T: Copy>(mut values: impl Iterator<Item = T>, block: usize, mut work: impl FnMut(T, bool) -> bool) {
    if block == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, T, *mut u8) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = 0u8;
    values.all(|value: T| {
        let answer = invoke(block, value, &mut stop);
        work(value, answer) && stop == 0
    });
}

/// The indexes in the order the options ask for, each looked up only when its turn comes.
fn in_order(part: &Ranges, options: usize) -> Box<dyn Iterator<Item = usize> + '_> {
    if options & ENUMERATION_REVERSE == 0 {
        Box::new(part.iter())
    } else {
        Box::new(part.iter_down())
    }
}

fn passing(this: Id, range: Range, options: usize, block: usize, only_one: bool) -> Ranges {
    let part = within(this, range);
    let mut found = Ranges::default();
    call_each(in_order(&part, options), block, |index, passes| {
        if passes {
            found.add(index, index + 1);
        }
        !(passes && only_one)
    });
    found
}

fn new_set(ranges: Ranges) -> Id {
    let made = runtime::send(runtime::class_named("NSIndexSet"), "indexSet", &[]);
    *indexes(made) = ranges;
    made
}

extern "C" fn all_passing(this: Id, _: Sel, block: usize) -> Id {
    new_set(passing(this, EVERYTHING, 0, block, false))
}

extern "C" fn all_passing_with_options(this: Id, _: Sel, options: usize, block: usize) -> Id {
    new_set(passing(this, EVERYTHING, options, block, false))
}

extern "C" fn all_passing_in_range(this: Id, _: Sel, range: Range, options: usize, block: usize) -> Id {
    new_set(passing(this, range, options, block, false))
}

fn first_of(found: &Ranges) -> usize {
    found.iter().next().unwrap_or(NOT_FOUND)
}

extern "C" fn first_passing(this: Id, _: Sel, block: usize) -> usize {
    first_of(&passing(this, EVERYTHING, 0, block, true))
}

extern "C" fn first_passing_with_options(this: Id, _: Sel, options: usize, block: usize) -> usize {
    first_of(&passing(this, EVERYTHING, options, block, true))
}

extern "C" fn first_passing_in_range(this: Id, _: Sel, range: Range, options: usize, block: usize) -> usize {
    first_of(&passing(this, range, options, block, true))
}

extern "C" fn each_in_range(this: Id, _: Sel, range: Range, options: usize, block: usize) {
    let part = within(this, range);
    call_each(in_order(&part, options), block, |_, _| true);
}

extern "C" fn each_range(this: Id, selector: Sel, block: usize) {
    each_range_in_range(this, selector, EVERYTHING, 0, block);
}

extern "C" fn each_range_with_options(this: Id, selector: Sel, options: usize, block: usize) {
    each_range_in_range(this, selector, EVERYTHING, options, block);
}

extern "C" fn each_range_in_range(this: Id, _: Sel, range: Range, options: usize, block: usize) {
    let part = within(this, range);
    let ranges: Vec<Range> = part
        .ranges()
        .map(|(start, end)| Range {
            location: start,
            length: end - start,
        })
        .collect();
    if options & ENUMERATION_REVERSE == 0 {
        call_each(ranges.into_iter(), block, |_, _| true);
    } else {
        call_each(ranges.into_iter().rev(), block, |_, _| true);
    }
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let set = indexes(this);
    set.count().wrapping_add(first_of(set))
}

/// Moves the indexes from `first` on. Down, they replace the ones they pass over.
extern "C" fn shift(this: Id, _: Sel, first: usize, by: isize) {
    let old = index_set(this);
    let kept_end = if by < 0 { first.saturating_add_signed(by) } else { first };
    let mut moved = Ranges::default();
    for (start, end) in old.ranges() {
        moved.add(start, end.min(kept_end));
        if end > first {
            moved.add(
                start.max(first).saturating_add_signed(by),
                end.saturating_add_signed(by),
            );
        }
    }
    *indexes(this) = moved;
}
