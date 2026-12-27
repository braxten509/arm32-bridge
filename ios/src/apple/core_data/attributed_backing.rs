//! Run splicing, backing mutable string proxy, and mutable editing methods for `NSAttributedString`.
//!
//! Used by `super::attributed` and `super::attributed_runs` to keep `attributed_runs.rs` and
//! `attributed.rs` under the line limit while isolating in-place run splicing and backing-string
//! mutation forwarding.
//!
//! Uses `super::{attributed, attributed_runs, collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: run splicing (`splice_stored_runs`, `update_stored_range`), backing
//! mutable string proxy registration and callbacks, and mutable attributed-string editing methods.

use std::collections::HashMap;

use super::attributed::{checked_range, run_pairs_of, store, units_of_attributed};
use super::attributed_runs::{
    backing_string, has_entry, normalize_runs, raise_index_exception, save_units_and_runs, sets_equal,
    slice_stored_runs, stored_length, AttributeSet, AttributedEntry, RUN_TABLES,
};
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const BACKING_STRING_CLASS: &str = "_GBAttributedMutableString";
const STRING_INSTANCE_SIZE: usize = 16;

/// Splices only the runs overlapping `start..end` with `inserted` runs (whose lengths sum to `added_len`).
///
/// Updates run offsets, coalesces only at the splice boundaries outside the lock, and never drops
/// any `AttributeSet` while holding `RUN_TABLES`.
pub(super) fn splice_stored_runs(
    this: Id,
    start: usize,
    end: usize,
    inserted: Vec<(usize, AttributeSet)>,
    added_len: usize,
) {
    let inserted = normalize_runs(inserted);
    let delta = added_len as isize - (end - start) as isize;
    loop {
        let (version, first_index, last_index, left_keep, right_keep, left_neighbor, right_neighbor) = {
            let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = guard
                .get_or_insert_with(HashMap::new)
                .entry(this)
                .or_insert_with(|| AttributedEntry::new(0, Vec::new()));
            let version = entry.version;
            let (first_index, last_index) = overlap_bounds(entry, start, end);
            let left_keep = if first_index < last_index && entry.runs[first_index].start < start {
                Some((
                    start - entry.runs[first_index].start,
                    entry.runs[first_index].attributes.clone(),
                ))
            } else {
                None
            };
            let right_keep = if first_index < last_index && entry.runs[last_index - 1].end() > end {
                Some((
                    entry.runs[last_index - 1].end() - end,
                    entry.runs[last_index - 1].attributes.clone(),
                ))
            } else {
                None
            };
            let left_neighbor = if left_keep.is_none() && first_index > 0 {
                Some(entry.runs[first_index - 1].attributes.clone())
            } else {
                None
            };
            let right_neighbor = if right_keep.is_none() && last_index < entry.runs.len() {
                Some(entry.runs[last_index].attributes.clone())
            } else {
                None
            };
            (
                version,
                first_index,
                last_index,
                left_keep,
                right_keep,
                left_neighbor,
                right_neighbor,
            )
        };

        // Build replacement piece outside the lock so `isEqual:` is safe.
        let mut piece: Vec<(usize, AttributeSet)> = Vec::with_capacity(inserted.len() + 2);
        if let Some(left) = left_keep {
            piece.push(left);
        }
        for run in &inserted {
            piece.push((run.length, run.attributes.clone()));
        }
        if let Some(right) = right_keep {
            piece.push(right);
        }
        let mut piece = normalize_runs(piece);

        let merge_left = match (&left_neighbor, piece.first()) {
            (Some(neighbor), Some(first_piece)) => sets_equal(neighbor, &first_piece.attributes),
            _ => false,
        };
        let merge_right = match (&right_neighbor, piece.last()) {
            (Some(neighbor), Some(last_piece)) => sets_equal(neighbor, &last_piece.attributes),
            _ => false,
        };
        let merge_across = match (&left_neighbor, &right_neighbor) {
            (Some(left), Some(right)) if piece.is_empty() => sets_equal(left, right),
            _ => false,
        };

        let mut retired: Vec<AttributeSet> = Vec::new();
        let committed = {
            let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = guard
                .get_or_insert_with(HashMap::new)
                .entry(this)
                .or_insert_with(|| AttributedEntry::new(0, Vec::new()));
            if entry.version != version {
                false
            } else {
                let mut splice_start = first_index;
                let mut splice_end = last_index;
                let base_start = if first_index < last_index {
                    entry.runs[first_index].start
                } else {
                    start
                };

                if merge_across {
                    let right_len = entry.runs[last_index].length;
                    entry.runs[first_index - 1].length += right_len;
                    splice_end = last_index + 1;
                } else {
                    if merge_left {
                        let first_len = piece[0].length;
                        entry.runs[first_index - 1].length += first_len;
                        let removed = piece.remove(0);
                        retired.push(removed.attributes);
                    }
                    if merge_right && !piece.is_empty() {
                        let last_piece = piece.pop().unwrap();
                        let next_run = &mut entry.runs[last_index];
                        next_run.length += last_piece.length;
                        retired.push(last_piece.attributes);
                    } else if merge_right && piece.is_empty() && merge_left {
                        let right_len = entry.runs[last_index].length;
                        entry.runs[first_index - 1].length += right_len;
                        splice_end = last_index + 1;
                    }
                }

                let mut cursor = if merge_left {
                    entry.runs[first_index - 1].end()
                } else {
                    base_start
                };
                for run in &mut piece {
                    run.start = cursor;
                    cursor += run.length;
                }

                if merge_right && splice_end == last_index {
                    entry.runs[last_index].start = cursor;
                }

                let inserted_count = piece.len();
                for removed in entry.runs.splice(splice_start..splice_end, piece) {
                    retired.push(removed.attributes);
                }

                let trailing_start = if merge_right && splice_end == last_index {
                    splice_start + inserted_count + 1
                } else {
                    splice_start + inserted_count
                };
                if delta != 0 {
                    for run in &mut entry.runs[trailing_start..] {
                        run.start = run.start.wrapping_add_signed(delta);
                    }
                }
                splice_start = splice_start.saturating_sub(1);
                entry.total_length = entry.total_length.wrapping_add_signed(delta);
                entry.last_run = splice_start.min(entry.runs.len().saturating_sub(1));
                entry.version = entry.version.wrapping_add(1);
                true
            }
        };
        drop(retired);
        if committed {
            return;
        }
    }
}

/// Applies `transform` to each distinct run inside `start..end` and splices the result back.
pub(super) fn update_stored_range(
    this: Id,
    start: usize,
    end: usize,
    mut transform: impl FnMut(&AttributeSet) -> AttributeSet,
) {
    if start >= end {
        return;
    }
    let slice = slice_stored_runs(this, start, end);
    let mut updated = Vec::with_capacity(slice.len());
    for (length, set) in slice {
        updated.push((length, transform(&set)));
    }
    splice_stored_runs(this, start, end, updated, end - start);
}

/// Registers the private `NSMutableString` proxy returned by `-[NSMutableAttributedString mutableString]`.
pub(super) fn register_backing_string() {
    let backing = define_class(BACKING_STRING_CLASS, "NSMutableString", STRING_INSTANCE_SIZE);
    methods(
        backing,
        &[
            (
                "replaceCharactersInRange:withString:",
                backing_replace_characters as usize,
            ),
            ("setString:", backing_set_string as usize),
            ("appendString:", backing_append_string as usize),
            ("insertString:atIndex:", backing_insert_string as usize),
            ("deleteCharactersInRange:", backing_delete_characters as usize),
        ],
    );
}

/// Returns a linked mutable backing string that forwards mutations back into `owner`'s runs.
pub(super) fn backing_mutable_string(owner: Id) -> Id {
    let existing = backing_string(owner);
    let backing_class = runtime::class_named(BACKING_STRING_CLASS);
    if existing != 0 && backing_class != 0 && unsafe { *(existing as *const usize) } == backing_class {
        return existing;
    }
    let units = string::units(existing);
    let created = make_proxy_string(owner, units);
    let retired_backing = {
        let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard
            .get_or_insert_with(HashMap::new)
            .entry(owner)
            .or_insert_with(|| AttributedEntry::new(0, Vec::new()));
        let previous = entry.backing;
        entry.backing = created;
        previous
    };
    if retired_backing != 0 {
        release_backing(retired_backing);
    }
    created
}

pub(super) fn is_mutable_attributed(this: Id) -> bool {
    let mutable = runtime::class_named("NSMutableAttributedString");
    if mutable == 0 {
        return false;
    }
    let class = unsafe { *(this as *const usize) };
    class == mutable || runtime::lock().is_subclass(class, mutable)
}

pub(super) fn make_backing_for(owner: Id, units: Vec<u16>) -> Id {
    if is_mutable_attributed(owner) {
        make_proxy_string(owner, units)
    } else {
        string::make_units(units)
    }
}

fn make_proxy_string(owner: Id, units: Vec<u16>) -> Id {
    let backing_class = runtime::class_named(BACKING_STRING_CLASS);
    let allocated = runtime::alloc_instance(backing_class);
    string::mutate_units_in_place(allocated, |buffer| *buffer = units);
    property_set(allocated, "attributedOwner", owner as u64);
    allocated
}

pub(super) fn release_backing(backing: Id) {
    property_set(backing, "attributedOwner", 0);
    counted::release(backing);
}

fn overlap_bounds(entry: &mut AttributedEntry, start: usize, end: usize) -> (usize, usize) {
    if entry.runs.is_empty() {
        return (0, 0);
    }
    if start == end {
        if start >= entry.total_length {
            return (entry.runs.len(), entry.runs.len());
        }
        let index = entry.find_run(start).unwrap_or(entry.runs.len());
        if index < entry.runs.len() && entry.runs[index].start < start {
            return (index, index + 1);
        }
        return (index, index);
    }
    let first = entry.find_run(start).unwrap_or(entry.runs.len());
    let last_hit = entry.find_run(end - 1).unwrap_or(entry.runs.len().saturating_sub(1));
    (first, (last_hit + 1).min(entry.runs.len()))
}

fn super_replace_characters(this: Id, range: Range, replacement: Id) {
    let mutable_class = runtime::class_named("NSMutableString");
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    let imp = runtime::lock().lookup(mutable_class, selector);
    if let Some(imp) = imp {
        let function: extern "C" fn(Id, Sel, Range, Id) = unsafe { std::mem::transmute(imp) };
        function(this, selector, range, replacement);
    }
}

fn forward_owner_replace(this: Id, range: Range, replacement: Id) {
    let owner = property_get(this, "attributedOwner").unwrap_or(0) as Id;
    if owner == 0 {
        super_replace_characters(this, range, replacement);
        return;
    }
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    if let Some(imp) = runtime::imp_for(owner, selector) {
        let function: extern "C" fn(Id, Sel, Range, Id) = unsafe { std::mem::transmute(imp) };
        function(owner, selector, range, replacement);
    }
}

extern "C" fn backing_replace_characters(this: Id, _: Sel, range: Range, replacement: Id) {
    forward_owner_replace(this, range, replacement);
}

extern "C" fn backing_set_string(this: Id, _: Sel, replacement: Id) {
    let length = string::units_len(this);
    forward_owner_replace(this, Range { location: 0, length }, replacement);
}

extern "C" fn backing_append_string(this: Id, _: Sel, suffix: Id) {
    let length = string::units_len(this);
    forward_owner_replace(
        this,
        Range {
            location: length,
            length: 0,
        },
        suffix,
    );
}

extern "C" fn backing_insert_string(this: Id, _: Sel, inserted: Id, index: usize) {
    forward_owner_replace(
        this,
        Range {
            location: index,
            length: 0,
        },
        inserted,
    );
}

extern "C" fn backing_delete_characters(this: Id, _: Sel, range: Range) {
    let empty = string::make("");
    forward_owner_replace(this, range, empty);
    counted::release(empty);
}

pub(super) extern "C" fn insert_attributed(this: Id, _: Sel, other: Id, index: usize) {
    let total = stored_length(this);
    if index > total {
        raise_index_exception(
            "NSMutableAttributedString insertAttributedString:atIndex:",
            index,
            total,
        );
        return;
    }
    if other == 0 {
        return;
    }
    let other_string = if has_entry(other) {
        backing_string(other)
    } else {
        runtime::send(other, "string", &[])
    };
    let added_len = string::units_len(other_string);
    let inserted = run_pairs_of(other);
    let backing = backing_string(this);
    string::replace_units_in_place(backing, index, index, other_string);
    splice_stored_runs(this, index, index, inserted, added_len);
}

pub(super) extern "C" fn delete_characters(this: Id, _: Sel, range: Range) {
    let Some((start, end)) = checked_range(this, "NSMutableAttributedString deleteCharactersInRange:", range) else {
        return;
    };
    if start >= end {
        return;
    }
    let backing = backing_string(this);
    string::replace_units_in_place(backing, start, end, 0);
    splice_stored_runs(this, start, end, Vec::new(), 0);
}

pub(super) extern "C" fn replace_characters_attributed(this: Id, _: Sel, range: Range, other: Id) {
    let Some((start, end)) = checked_range(
        this,
        "NSMutableAttributedString replaceCharactersInRange:withAttributedString:",
        range,
    ) else {
        return;
    };
    let (other_string, added_len, inserted) = if other == 0 {
        (0, 0, Vec::new())
    } else {
        let string_object = if has_entry(other) {
            backing_string(other)
        } else {
            runtime::send(other, "string", &[])
        };
        (string_object, string::units_len(string_object), run_pairs_of(other))
    };
    let backing = backing_string(this);
    string::replace_units_in_place(backing, start, end, other_string);
    splice_stored_runs(this, start, end, inserted, added_len);
}

pub(super) extern "C" fn set_attributed(this: Id, _: Sel, other: Id) {
    if other == 0 {
        store(this, 0, 0);
    } else {
        let units = units_of_attributed(other);
        let runs = run_pairs_of(other);
        save_units_and_runs(this, units, runs);
    }
}

pub(super) extern "C" fn editing_noop(_this: Id, _: Sel) {}
