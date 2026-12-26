//! `NSIndexSet`, `NSMutableIndexSet`, and range-coalescing `Ranges` storage.
//!
//! Used by `super::register`, `super::array_operations` (for index-set indexing and removal), and
//! external callers via `super::{Ranges, index_set}`. Stores disjoint half-open intervals so huge
//! ranges take O(1) entries.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `Ranges` type and methods, public `index_set`, sibling `indexes` and
//! `register`, and Objective-C `NSIndexSet`/`NSMutableIndexSet` methods.

use std::collections::BTreeMap;

use super::{COLLECTION_INSTANCE_SIZE, NOT_FOUND, PAYLOAD_OFFSET};
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `NSEnumerationReverse`.
pub(super) const ENUMERATION_REVERSE: usize = 2;

/// Disjoint, non-adjacent half-open intervals `[start, end)`, matching Apple's `NSIndexSet`.
#[derive(Clone, Default, PartialEq)]
pub struct Ranges(BTreeMap<usize, usize>);

impl Ranges {
    /// Iterates lazily over every index in ascending order without materializing huge ranges.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().flat_map(|(&start, &end)| start..end)
    }

    /// The same from the last index down.
    pub fn iter_down(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().rev().flat_map(|(&start, &end)| (start..end).rev())
    }

    /// Iterates over every stored `[start, end)` range in ascending order.
    pub fn ranges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.0.iter().map(|(&start, &end)| (start, end))
    }

    pub(super) fn add(&mut self, mut start: usize, mut end: usize) {
        if start >= end {
            return;
        }
        // Merge every existing interval that overlaps or touches `[start, end)`.
        let touching: Vec<(usize, usize)> = self
            .0
            .range(..=end)
            .rev()
            .take_while(|&(_, &existing_end)| existing_end >= start)
            .map(|(&existing_start, &existing_end)| (existing_start, existing_end))
            .collect();
        for (existing_start, existing_end) in touching {
            self.0.remove(&existing_start);
            start = start.min(existing_start);
            end = end.max(existing_end);
        }
        self.0.insert(start, end);
    }

    pub(super) fn contains(&self, index: usize) -> bool {
        self.0.range(..=index).next_back().is_some_and(|(_, &end)| index < end)
    }

    pub(super) fn last(&self) -> Option<usize> {
        self.0.last_key_value().map(|(_, &end)| end - 1)
    }

    fn remove(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let overlapping: Vec<(usize, usize)> = self
            .0
            .range(..end)
            .rev()
            .take_while(|&(_, &existing_end)| existing_end > start)
            .map(|(&existing_start, &existing_end)| (existing_start, existing_end))
            .collect();
        for (existing_start, existing_end) in overlapping {
            self.0.remove(&existing_start);
            if existing_start < start {
                self.0.insert(existing_start, start);
            }
            if existing_end > end {
                self.0.insert(end, existing_end);
            }
        }
    }

    pub(super) fn count(&self) -> usize {
        self.0
            .iter()
            .fold(0usize, |total, (start, end)| total.saturating_add(end - start))
    }

    fn first(&self) -> Option<usize> {
        self.0.first_key_value().map(|(&start, _)| start)
    }

    /// Returns the smallest index strictly greater than `index`.
    fn after(&self, index: usize) -> Option<usize> {
        let next = index.checked_add(1)?;
        if self.contains(next) {
            return Some(next);
        }
        self.0.range(next..).next().map(|(&start, _)| start)
    }

    /// Returns the largest index strictly less than `index`.
    fn before(&self, index: usize) -> Option<usize> {
        let previous = index.checked_sub(1)?;
        self.0
            .range(..=previous)
            .next_back()
            .map(|(_, &end)| (end - 1).min(previous))
    }
}

/// Returns a cloned snapshot of an `NSIndexSet`'s ranges (empty for nil).
pub fn index_set(object: Id) -> Ranges {
    if object == 0 {
        return Ranges::default();
    }
    indexes(object).clone()
}

pub(super) fn indexes(object: Id) -> &'static mut Ranges {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Ranges;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

pub(super) fn register() {
    let index_set_class = define_class("NSIndexSet", "NSObject", COLLECTION_INSTANCE_SIZE);
    let mutable_index_set_class = define_class("NSMutableIndexSet", "NSIndexSet", COLLECTION_INSTANCE_SIZE);
    class_methods(
        index_set_class,
        &[
            ("indexSet", index_set_empty as usize),
            (
                "supportsSecureCoding",
                crate::apple::shared::stubs::return_true as usize,
            ),
            ("indexSetWithIndex:", index_set_with_index as usize),
            ("indexSetWithIndexesInRange:", index_set_with_range as usize),
        ],
    );
    methods(
        index_set_class,
        &[
            ("init", index_set_init as usize),
            ("encodeWithCoder:", index_set_encode as usize),
            ("initWithCoder:", index_set_decode as usize),
            ("initWithIndex:", index_set_init_with_index as usize),
            ("initWithIndexesInRange:", index_set_init_with_range as usize),
            ("initWithIndexSet:", index_set_init_with_set as usize),
            ("count", index_set_count as usize),
            ("firstIndex", index_set_first as usize),
            ("lastIndex", index_set_last as usize),
            ("indexGreaterThanIndex:", index_set_greater as usize),
            ("indexLessThanIndex:", index_set_less as usize),
            ("containsIndex:", index_set_contains as usize),
            ("containsIndexes:", index_set_contains_set as usize),
            ("isEqualToIndexSet:", index_set_is_equal as usize),
            ("isEqual:", index_set_is_equal as usize),
            ("enumerateIndexesUsingBlock:", index_set_enumerate as usize),
            (
                "enumerateIndexesWithOptions:usingBlock:",
                index_set_enumerate_options as usize,
            ),
            ("copyWithZone:", index_set_copy as usize),
            ("mutableCopyWithZone:", index_set_mutable_copy as usize),
            ("description", index_set_description as usize),
        ],
    );
    methods(
        mutable_index_set_class,
        &[
            ("addIndex:", index_set_add as usize),
            ("removeIndex:", index_set_remove as usize),
            ("addIndexesInRange:", index_set_add_range as usize),
            ("removeIndexesInRange:", index_set_remove_range as usize),
            ("addIndexes:", index_set_add_set as usize),
            ("removeIndexes:", index_set_remove_set as usize),
            ("removeAllIndexes", index_set_remove_all as usize),
        ],
    );
}

extern "C" fn index_set_encode(this: Id, _: Sel, coder: Id) {
    let ranges = index_set(this);
    let count = ranges.0.len();
    let number = |key, value| {
        runtime::send(coder, "encodeInteger:forKey:", &[value, string::make(key)]);
    };
    number("NSRangeCount", count);
    if count == 1 {
        if let Some((start, end)) = ranges.ranges().next() {
            number("NSLocation", start);
            number("NSLength", end - start);
        }
    } else if count > 1 {
        super::super::packed_integers::encode(
            coder,
            "NSRangeData",
            ranges.ranges().flat_map(|(start, end)| [start, end - start]),
        );
    }
}

extern "C" fn index_set_decode(this: Id, _: Sel, coder: Id) -> Id {
    let number = |key| runtime::send(coder, "decodeIntegerForKey:", &[string::make(key)]);
    let values = match number("NSRangeCount") {
        0 => Vec::new(),
        1 => vec![number("NSLocation"), number("NSLength")],
        count => match super::super::packed_integers::decode(coder, "NSRangeData") {
            Some(values) if values.len() % 2 == 0 && values.len() / 2 == count => values,
            _ => return 0,
        },
    };
    let mut ranges = Ranges::default();
    for pair in values.chunks_exact(2) {
        let Some(end) = pair[0].checked_add(pair[1]) else {
            return 0;
        };
        ranges.add(pair[0], end);
    }
    *indexes(this) = ranges;
    this
}

/// Converts an `NSRange` into half-open `[start, end)` with saturating end.
fn range_ends(range: Range) -> (usize, usize) {
    (range.location, range.location.saturating_add(range.length))
}

extern "C" fn index_set_empty(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    indexes(object);
    object
}

extern "C" fn index_set_with_index(class: Class, selector: Sel, index: usize) -> Id {
    let object = index_set_empty(class, selector);
    indexes(object).add(index, index.saturating_add(1));
    object
}

extern "C" fn index_set_with_range(class: Class, selector: Sel, range: Range) -> Id {
    let object = index_set_empty(class, selector);
    let (start, end) = range_ends(range);
    indexes(object).add(start, end);
    object
}

extern "C" fn index_set_init(this: Id, _: Sel) -> Id {
    indexes(this);
    this
}

extern "C" fn index_set_init_with_index(this: Id, _: Sel, index: usize) -> Id {
    indexes(this).add(index, index.saturating_add(1));
    this
}

extern "C" fn index_set_init_with_range(this: Id, _: Sel, range: Range) -> Id {
    let (start, end) = range_ends(range);
    indexes(this).add(start, end);
    this
}

extern "C" fn index_set_init_with_set(this: Id, _: Sel, other: Id) -> Id {
    *indexes(this) = index_set(other);
    this
}

extern "C" fn index_set_count(this: Id, _: Sel) -> usize {
    indexes(this).count()
}

extern "C" fn index_set_first(this: Id, _: Sel) -> usize {
    indexes(this).first().unwrap_or(NOT_FOUND)
}

extern "C" fn index_set_last(this: Id, _: Sel) -> usize {
    indexes(this).last().unwrap_or(NOT_FOUND)
}

extern "C" fn index_set_greater(this: Id, _: Sel, index: usize) -> usize {
    indexes(this).after(index).unwrap_or(NOT_FOUND)
}

extern "C" fn index_set_less(this: Id, _: Sel, index: usize) -> usize {
    indexes(this).before(index).unwrap_or(NOT_FOUND)
}

extern "C" fn index_set_contains(this: Id, _: Sel, index: usize) -> bool {
    indexes(this).contains(index)
}

extern "C" fn index_set_contains_set(this: Id, _: Sel, other: Id) -> bool {
    let mine = indexes(this);
    index_set(other).ranges().all(|(start, end)| {
        mine.0
            .range(..=start)
            .next_back()
            .is_some_and(|(_, &limit)| limit >= end)
    })
}

extern "C" fn index_set_is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && *indexes(this) == index_set(other)
}

extern "C" fn index_set_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSIndexSet"));
    *indexes(object) = indexes(this).clone();
    object
}

extern "C" fn index_set_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSMutableIndexSet"));
    *indexes(object) = indexes(this).clone();
    object
}

/// Invokes `block(index, &stop)` for each index in ascending order.
extern "C" fn index_set_enumerate(this: Id, _: Sel, block: usize) {
    each_index(block, index_set(this).iter());
}

/// The same, from the last index down if the options say so; "concurrent" is only permission.
extern "C" fn index_set_enumerate_options(this: Id, _: Sel, options: usize, block: usize) {
    let set = index_set(this);
    if options & ENUMERATION_REVERSE == 0 {
        each_index(block, set.iter());
    } else {
        each_index(block, set.iter_down());
    }
}

fn each_index(block: usize, indexes: impl Iterator<Item = usize>) {
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, usize, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in indexes {
        invoke(block, index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn index_set_description(this: Id, _: Sel) -> Id {
    let set = index_set(this);
    let parts: Vec<String> = set
        .ranges()
        .map(|(start, end)| {
            if end - start == 1 {
                start.to_string()
            } else {
                format!("{start}-{}", end - 1)
            }
        })
        .collect();
    string::make(&format!(
        "<{}: {this:#x}>[number of indexes: {} (in {} ranges), indexes: ({})]",
        string::describe_class_of(this),
        set.count(),
        parts.len(),
        parts.join(" ")
    ))
}

extern "C" fn index_set_add(this: Id, _: Sel, index: usize) {
    indexes(this).add(index, index.saturating_add(1));
}

extern "C" fn index_set_remove(this: Id, _: Sel, index: usize) {
    indexes(this).remove(index, index.saturating_add(1));
}

extern "C" fn index_set_add_range(this: Id, _: Sel, range: Range) {
    let (start, end) = range_ends(range);
    indexes(this).add(start, end);
}

extern "C" fn index_set_remove_range(this: Id, _: Sel, range: Range) {
    let (start, end) = range_ends(range);
    indexes(this).remove(start, end);
}

extern "C" fn index_set_add_set(this: Id, _: Sel, other: Id) {
    for (start, end) in index_set(other).ranges() {
        indexes(this).add(start, end);
    }
}

extern "C" fn index_set_remove_set(this: Id, _: Sel, other: Id) {
    for (start, end) in index_set(other).ranges() {
        indexes(this).remove(start, end);
    }
}

extern "C" fn index_set_remove_all(this: Id, _: Sel) {
    *indexes(this) = Ranges::default();
}
