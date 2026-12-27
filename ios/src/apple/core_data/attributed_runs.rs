//! Shared immutable attribute sets and indexed UTF-16 run storage for `NSAttributedString`.
//!
//! Used by `super::attributed`, `super::attributed_archives`, `super::attributed_documents`,
//! `super::attributed_saving`, and `super::text_storage` to store, slice, splice, and query
//! attribute runs without copying unchanged runs or text.
//!
//! Uses `super::{collections, string}`, `crate::apple::shared::{counted, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `AttributeSet` and `AttributeRun` types, lock-safe storage
//! table, query and edit primitives, backing mutable string proxy, and equality/range helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub(super) use super::attributed_backing::{
    backing_mutable_string, register_backing_string, splice_stored_runs, update_stored_range,
};
use super::attributed_backing::{is_mutable_attributed, make_backing_for, release_backing};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

struct AttributeSetInner {
    pairs: Vec<(String, Id)>,
    dictionary: AtomicUsize,
}

impl Drop for AttributeSetInner {
    fn drop(&mut self) {
        let cached = self.dictionary.swap(0, Ordering::AcqRel);
        if cached != 0 {
            counted::release(cached);
        }
        for (_, value) in self.pairs.drain(..) {
            if value != 0 {
                counted::release(value);
            }
        }
    }
}

/// Reference-counted immutable set of attribute `(key, value)` pairs shared across runs.
///
/// The cached immutable `NSDictionary` is created on first demand and reused on later reads.
/// Never drop an `AttributeSet` while `RUN_TABLES` is locked; move displaced sets into a local
/// retirement vector and drop them after unlocking.
#[derive(Clone)]
pub(super) struct AttributeSet {
    inner: Arc<AttributeSetInner>,
}

impl AttributeSet {
    /// Shared empty attribute set.
    pub(super) fn empty() -> Self {
        static EMPTY: OnceLock<AttributeSet> = OnceLock::new();
        EMPTY
            .get_or_init(|| Self {
                inner: Arc::new(AttributeSetInner {
                    pairs: Vec::new(),
                    dictionary: AtomicUsize::new(0),
                }),
            })
            .clone()
    }

    /// Builds an immutable attribute set from sorted or unsorted `(key, value)` pairs.
    pub(super) fn from_pairs(mut pairs: Vec<(String, Id)>) -> Self {
        pairs.retain(|(_, value)| *value != 0);
        if pairs.is_empty() {
            return Self::empty();
        }
        pairs.sort_by(|left, right| left.0.cmp(&right.0));
        pairs.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                earlier.1 = later.1;
                true
            } else {
                false
            }
        });
        for &(_, value) in &pairs {
            counted::keep(value);
        }
        Self {
            inner: Arc::new(AttributeSetInner {
                pairs,
                dictionary: AtomicUsize::new(0),
            }),
        }
    }

    /// Builds an immutable attribute set from an Objective-C dictionary.
    pub(super) fn from_dictionary(dictionary: Id) -> Self {
        if dictionary == 0 {
            return Self::empty();
        }
        Self::from_pairs(pairs_from_dictionary(dictionary))
    }

    /// Sorted `(key, value)` pairs owned by this attribute set.
    pub(super) fn pairs(&self) -> &[(String, Id)] {
        &self.inner.pairs
    }

    /// Looks up an attribute value by name using binary search.
    pub(super) fn lookup(&self, name: &str) -> Option<Id> {
        self.inner
            .pairs
            .binary_search_by(|(key, _)| key.as_str().cmp(name))
            .ok()
            .map(|index| self.inner.pairs[index].1)
    }

    /// Returns the cached immutable `NSDictionary` owned by this set without autoreleasing it.
    pub(super) fn cached_dictionary(&self) -> Id {
        let existing = self.inner.dictionary.load(Ordering::Acquire);
        if existing != 0 {
            return existing;
        }
        let created = dictionary_from_pairs(&self.inner.pairs);
        match self
            .inner
            .dictionary
            .compare_exchange(0, created, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => created,
            Err(winner) => {
                counted::release(created);
                winner
            }
        }
    }

    /// Returns the cached immutable `NSDictionary` retained and autoreleased for callers.
    pub(super) fn handed_out_dictionary(&self) -> Id {
        let dictionary = self.cached_dictionary();
        counted::autorelease(counted::retain(dictionary))
    }

    /// Returns a new set with `name` set to `value`, reusing `self` when unchanged.
    pub(super) fn with_added(&self, name: &str, value: Id) -> Self {
        if value == 0 {
            return self.clone();
        }
        if self.lookup(name) == Some(value) {
            return self.clone();
        }
        let mut pairs = self.inner.pairs.clone();
        set_pair(&mut pairs, name.to_string(), value);
        Self::from_pairs(pairs)
    }

    /// Returns a new set with all `(key, value)` pairs applied.
    pub(super) fn with_added_all(&self, added: &[(String, Id)]) -> Self {
        if added.is_empty() {
            return self.clone();
        }
        let mut pairs = self.inner.pairs.clone();
        for (key, value) in added {
            if *value != 0 {
                set_pair(&mut pairs, key.clone(), *value);
            }
        }
        Self::from_pairs(pairs)
    }

    /// Returns a new set without `name`, reusing `self` when absent.
    pub(super) fn with_removed(&self, name: &str) -> Self {
        if self.lookup(name).is_none() {
            return self.clone();
        }
        let mut pairs = self.inner.pairs.clone();
        pairs.retain(|(existing, _)| existing != name);
        Self::from_pairs(pairs)
    }

    /// Fast pointer-identity check before value comparison.
    pub(super) fn same_allocation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// One contiguous UTF-16 run of characters sharing an immutable `AttributeSet`.
#[derive(Clone)]
pub(super) struct AttributeRun {
    pub(super) start: usize,
    pub(super) length: usize,
    pub(super) attributes: AttributeSet,
}

impl AttributeRun {
    pub(super) fn end(&self) -> usize {
        self.start + self.length
    }
}

pub(super) struct AttributedEntry {
    pub(super) total_length: usize,
    pub(super) runs: Vec<AttributeRun>,
    pub(super) last_run: usize,
    pub(super) backing: Id,
    pub(super) version: u64,
}

impl AttributedEntry {
    pub(super) fn new(backing: Id, runs: Vec<AttributeRun>) -> Self {
        let total_length = runs.last().map_or(0, AttributeRun::end);
        Self {
            total_length,
            runs,
            last_run: 0,
            backing,
            version: 0,
        }
    }

    /// Finds the run containing `index` using the remembered last position or binary search.
    pub(super) fn find_run(&mut self, index: usize) -> Option<usize> {
        let count = self.runs.len();
        if count == 0 || index >= self.total_length {
            return None;
        }
        if self.last_run < count {
            let current = &self.runs[self.last_run];
            if index >= current.start && index < current.end() {
                return Some(self.last_run);
            }
            if self.last_run + 1 < count {
                let next = &self.runs[self.last_run + 1];
                if index >= next.start && index < next.end() {
                    self.last_run += 1;
                    return Some(self.last_run);
                }
            }
            if self.last_run > 0 {
                let previous = &self.runs[self.last_run - 1];
                if index >= previous.start && index < previous.end() {
                    self.last_run -= 1;
                    return Some(self.last_run);
                }
            }
        }
        let found = self.runs.partition_point(|run| run.end() <= index);
        if found < count {
            self.last_run = found;
            Some(found)
        } else {
            None
        }
    }
}

pub(super) static RUN_TABLES: Mutex<Option<HashMap<Id, AttributedEntry>>> = Mutex::new(None);

/// Extracts sorted `(key, value)` pairs from an Objective-C dictionary.
pub(super) fn pairs_from_dictionary(dictionary: Id) -> Vec<(String, Id)> {
    if dictionary == 0 {
        return Vec::new();
    }
    let mut pairs: Vec<(String, Id)> = collections::dictionary_pairs(dictionary)
        .into_iter()
        .filter(|&(key, value)| key != 0 && value != 0)
        .map(|(key, value)| (string::get(key), value))
        .collect();
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

/// Creates a retained immutable `NSDictionary` from `(key, value)` pairs without leaking keys.
pub(super) fn dictionary_from_pairs(pairs: &[(String, Id)]) -> Id {
    let items: Vec<(Id, Id)> = pairs.iter().map(|(key, value)| (string::make(key), *value)).collect();
    let dictionary = collections::dictionary_from(&items);
    for (key, _) in items {
        counted::release(key);
    }
    dictionary
}

pub(super) fn values_equal(left: Id, right: Id) -> bool {
    if left == right {
        return true;
    }
    if left == 0 || right == 0 {
        return false;
    }
    runtime::send(left, "isEqual:", &[right]) & 0xFF != 0
}

pub(super) fn sets_equal(left: &AttributeSet, right: &AttributeSet) -> bool {
    if left.same_allocation(right) {
        return true;
    }
    let left_pairs = left.pairs();
    let right_pairs = right.pairs();
    left_pairs.len() == right_pairs.len()
        && left_pairs
            .iter()
            .zip(right_pairs.iter())
            .all(|((left_key, left_value), (right_key, right_value))| {
                left_key == right_key && values_equal(*left_value, *right_value)
            })
}

pub(super) fn set_pair(pairs: &mut Vec<(String, Id)>, name: String, value: Id) {
    match pairs.binary_search_by(|(key, _)| key.cmp(&name)) {
        Ok(index) => pairs[index].1 = value,
        Err(index) => pairs.insert(index, (name, value)),
    }
}

/// Normalizes runs by dropping empty runs, coalescing adjacent equal sets, and setting starts.
pub(super) fn normalize_runs(input: Vec<(usize, AttributeSet)>) -> Vec<AttributeRun> {
    let mut output: Vec<AttributeRun> = Vec::with_capacity(input.len());
    let mut cursor = 0usize;
    for (length, attributes) in input {
        if length == 0 {
            continue;
        }
        if let Some(last) = output.last_mut() {
            if sets_equal(&last.attributes, &attributes) {
                last.length += length;
                cursor += length;
                continue;
            }
        }
        output.push(AttributeRun {
            start: cursor,
            length,
            attributes,
        });
        cursor += length;
    }
    output
}

/// Returns the stored UTF-16 length without decoding or copying the backing string.
pub(super) fn stored_length(this: Id) -> usize {
    RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).map(|entry| entry.total_length))
        .unwrap_or(0)
}

/// Returns the backing `NSString` for `this`, lazily creating an empty one if missing.
pub(super) fn backing_string(this: Id) -> Id {
    let existing = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).map(|entry| entry.backing))
        .unwrap_or(0);
    if existing != 0 {
        return existing;
    }
    let created = make_backing_for(this, Vec::new());
    let mut retired_backing = 0;
    {
        let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard
            .get_or_insert_with(HashMap::new)
            .entry(this)
            .or_insert_with(|| AttributedEntry::new(0, Vec::new()));
        if entry.backing == 0 {
            entry.backing = created;
        } else {
            retired_backing = created;
        }
    }
    if retired_backing != 0 {
        release_backing(retired_backing);
        return backing_string(this);
    }
    created
}

/// Returns whether `this` has a stored entry in `RUN_TABLES`.
pub(super) fn has_entry(this: Id) -> bool {
    RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.contains_key(&this))
}

/// Replaces the entire text and run list for `this` from raw UTF-16 units.
pub(super) fn save_units_and_runs(this: Id, units: Vec<u16>, raw_runs: Vec<(usize, AttributeSet)>) {
    let normalized = normalize_runs(raw_runs);
    let total = units.len();
    let existing_backing = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).map(|entry| entry.backing))
        .unwrap_or(0);

    let (backing, new_backing) = if existing_backing != 0 && is_mutable_attributed(this) {
        string::mutate_units_in_place(existing_backing, |buffer| *buffer = units);
        (existing_backing, 0)
    } else {
        let created = make_backing_for(this, units);
        (created, created)
    };

    let mut retired_sets: Vec<AttributeSet> = Vec::new();
    let mut retired_backing = 0;
    {
        let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(entry) = table.get_mut(&this) {
            if new_backing != 0 && entry.backing != 0 && entry.backing != new_backing {
                retired_backing = entry.backing;
            }
            entry.backing = backing;
            entry.total_length = total;
            entry.last_run = 0;
            entry.version = entry.version.wrapping_add(1);
            for old in entry.runs.drain(..) {
                retired_sets.push(old.attributes);
            }
            entry.runs = normalized;
        } else {
            let mut entry = AttributedEntry::new(backing, normalized);
            entry.total_length = total;
            table.insert(this, entry);
        }
    }
    drop(retired_sets);
    if retired_backing != 0 {
        release_backing(retired_backing);
    }
}

/// Convenience wrapper for callers that already hold UTF-8 text.
pub(super) fn save_runs(this: Id, plain: &str, runs: Vec<(usize, AttributeSet)>) {
    save_units_and_runs(this, plain.encode_utf16().collect(), runs);
}

/// Returns a cloned snapshot of all runs for `this` without holding the lock after return.
pub(super) fn runs_snapshot(this: Id) -> Vec<AttributeRun> {
    RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).map(|entry| entry.runs.clone()))
        .unwrap_or_default()
}

/// Looks up the single run containing `index`, returning its range and shared attribute set.
pub(super) fn run_at_index(this: Id, index: usize) -> Option<(Range, AttributeSet)> {
    let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.as_mut()?.get_mut(&this)?;
    let run_index = entry.find_run(index)?;
    let run = &entry.runs[run_index];
    Some((
        Range {
            location: run.start,
            length: run.length,
        },
        run.attributes.clone(),
    ))
}

/// Finds the value and effective range for `name` at `index`, expanding only within `limit`.
pub(super) fn attribute_at_index(this: Id, name: &str, index: usize, limit: Option<Range>) -> Option<(Range, Id)> {
    let (target_value, mut range_start, mut range_end, limit_start, limit_end) = {
        let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard.as_mut()?.get_mut(&this)?;
        let run_index = entry.find_run(index)?;
        let target = entry.runs[run_index].attributes.lookup(name).unwrap_or(0);
        let limit_start = limit.map_or(0, |bounds| bounds.location);
        let limit_end = limit.map_or(entry.total_length, |bounds| bounds.location + bounds.length);

        let mut left = run_index;
        while left > 0 && entry.runs[left - 1].end() > limit_start {
            if entry.runs[left - 1].attributes.lookup(name).unwrap_or(0) == target {
                left -= 1;
            } else {
                break;
            }
        }
        let mut right = run_index;
        while right + 1 < entry.runs.len() && entry.runs[right + 1].start < limit_end {
            if entry.runs[right + 1].attributes.lookup(name).unwrap_or(0) == target {
                right += 1;
            } else {
                break;
            }
        }
        (
            target,
            entry.runs[left].start,
            entry.runs[right].end(),
            limit_start,
            limit_end,
        )
    };

    if target_value != 0 {
        while range_start > limit_start {
            let neighbor = {
                let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.as_mut().and_then(|table| {
                    let entry = table.get_mut(&this)?;
                    let run_index = entry.find_run(range_start - 1)?;
                    let run = &entry.runs[run_index];
                    Some((
                        run.start,
                        run.attributes.lookup(name).unwrap_or(0),
                        run.attributes.clone(),
                    ))
                })
            };
            let Some((neighbor_start, candidate, _keep)) = neighbor else {
                break;
            };
            if candidate != 0 && values_equal(target_value, candidate) {
                range_start = neighbor_start;
            } else {
                break;
            }
        }
        while range_end < limit_end {
            let neighbor = {
                let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.as_mut().and_then(|table| {
                    let entry = table.get_mut(&this)?;
                    let run_index = entry.find_run(range_end)?;
                    let run = &entry.runs[run_index];
                    Some((
                        run.end(),
                        run.attributes.lookup(name).unwrap_or(0),
                        run.attributes.clone(),
                    ))
                })
            };
            let Some((neighbor_end, candidate, _keep)) = neighbor else {
                break;
            };
            if candidate != 0 && values_equal(target_value, candidate) {
                range_end = neighbor_end;
            } else {
                break;
            }
        }
    }

    let effective = Range {
        location: range_start,
        length: range_end - range_start,
    };
    let final_range = match limit {
        Some(bounds) => intersect_range(effective, bounds),
        None => effective,
    };
    Some((final_range, target_value))
}

/// Copies only the runs overlapping `start..end`, clipped to that range, with starts relative to 0.
pub(super) fn slice_stored_runs(this: Id, start: usize, end: usize) -> Vec<(usize, AttributeSet)> {
    if start >= end {
        return Vec::new();
    }
    let mut guard = RUN_TABLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entry) = guard.as_mut().and_then(|table| table.get_mut(&this)) else {
        return Vec::new();
    };
    let Some(first) = entry.find_run(start) else {
        return Vec::new();
    };
    let mut output = Vec::new();
    for run in &entry.runs[first..] {
        if run.start >= end {
            break;
        }
        let overlap_start = start.max(run.start);
        let overlap_end = end.min(run.end());
        if overlap_start < overlap_end {
            output.push((overlap_end - overlap_start, run.attributes.clone()));
        }
    }
    output
}

/// Releases all runs and the backing string when `this` is deallocated.
pub(super) fn remove_runs(this: Id) {
    let previous = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(entry) = previous {
        drop(entry.runs);
        if entry.backing != 0 {
            release_backing(entry.backing);
        }
    }
}

pub(super) fn intersect_range(first: Range, second: Range) -> Range {
    let start = first.location.max(second.location);
    let first_end = first.location.saturating_add(first.length);
    let second_end = second.location.saturating_add(second.length);
    let end = first_end.min(second_end).max(start);
    Range {
        location: start,
        length: end - start,
    }
}

/// Raises `NSRangeException` for an out-of-bounds index or range.
pub(super) fn raise_range_exception(method: &str, range: Range, total: usize) {
    let Range { location, length } = range;
    collections::raise_named(
        "NSRangeException",
        format!("*** -[{method}]: Range {{{location}, {length}}} out of bounds; string length {total}"),
    );
}

/// Raises `NSRangeException` for an out-of-bounds character index.
pub(super) fn raise_index_exception(method: &str, index: usize, total: usize) {
    collections::raise_named(
        "NSRangeException",
        format!("*** -[{method}]: Index {index} out of bounds; string length {total}"),
    );
}
