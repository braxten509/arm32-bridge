//! UTF-16 attribute-run storage, slicing, splicing, and lookup helpers for `NSAttributedString`.
//!
//! Used by `super::attributed` to keep `attributed.rs` concise while preserving distinct attribute
//! dictionaries across insertions, replacements, copies, and substring extraction.
//!
//! Uses `super::{collections, string}`, `crate::apple::shared::properties`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `AttributeRun` type and run table, dictionary conversion helpers, run
//! slicing/splicing helpers, and per-index / per-attribute effective-range lookup.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const BACKING_STRING_CLASS: &str = "_GBAttributedMutableString";
const STRING_INSTANCE_SIZE: usize = 16;

thread_local! {
    static SYNCING_BACKING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone)]
pub(super) struct AttributeRun {
    pub(super) length: usize,
    pub(super) attributes: Vec<(String, Id)>,
}

static RUN_TABLES: Mutex<Option<HashMap<Id, Vec<AttributeRun>>>> = Mutex::new(None);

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

pub(super) fn dictionary_from_pairs(pairs: &[(String, Id)]) -> Id {
    let items: Vec<(Id, Id)> = pairs.iter().map(|(key, value)| (string::make(key), *value)).collect();
    collections::dictionary_from(&items)
}

pub(super) fn lookup_attribute(pairs: &[(String, Id)], name: &str) -> Option<Id> {
    pairs.iter().find(|(key, _)| key == name).map(|(_, value)| *value)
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

pub(super) fn pairs_equal(left: &[(String, Id)], right: &[(String, Id)]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|((left_key, left_value), (right_key, right_value))| {
                left_key == right_key && values_equal(*left_value, *right_value)
            })
}

pub(super) fn set_pair(pairs: &mut Vec<(String, Id)>, name: String, value: Id) {
    if let Some(existing) = pairs.iter_mut().find(|(key, _)| *key == name) {
        existing.1 = value;
    } else {
        pairs.push((name, value));
        pairs.sort_by(|left, right| left.0.cmp(&right.0));
    }
}

pub(super) fn normalize_runs(input: Vec<AttributeRun>) -> Vec<AttributeRun> {
    let mut output: Vec<AttributeRun> = Vec::new();
    for run in input {
        if run.length == 0 {
            continue;
        }
        if let Some(last) = output.last_mut() {
            if pairs_equal(&last.attributes, &run.attributes) {
                last.length += run.length;
                continue;
            }
        }
        output.push(run);
    }
    output
}

pub(super) fn runs_of(this: Id, total: usize) -> Vec<AttributeRun> {
    let stored = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned());
    match stored {
        Some(runs) => {
            let sum: usize = runs.iter().map(|run| run.length).sum();
            if sum == total {
                runs
            } else if total == 0 {
                Vec::new()
            } else if sum > total {
                slice_runs(&runs, 0, total)
            } else {
                let mut adjusted = runs;
                let extra = total - sum;
                if let Some(last) = adjusted.last_mut() {
                    last.length += extra;
                } else {
                    adjusted.push(AttributeRun {
                        length: extra,
                        attributes: Vec::new(),
                    });
                }
                adjusted
            }
        }
        None if total == 0 => Vec::new(),
        None => vec![AttributeRun {
            length: total,
            attributes: Vec::new(),
        }],
    }
}

fn retain_runs(runs: &[AttributeRun]) {
    for run in runs {
        for &(_, value) in &run.attributes {
            if value != 0 {
                counted::keep(value);
            }
        }
    }
}

fn release_runs(runs: Vec<AttributeRun>) {
    for run in runs {
        for (_, value) in run.attributes {
            if value != 0 {
                counted::release(value);
            }
        }
    }
}

pub(super) fn save_runs(this: Id, plain: &str, runs: Vec<AttributeRun>) {
    let existing_text = property_get(this, "string").unwrap_or(0) as Id;
    if existing_text == 0 || string::get(existing_text) != plain {
        let mutable_class = runtime::class_named("NSMutableString");
        let updated = if existing_text != 0
            && mutable_class != 0
            && runtime::send(existing_text, "isKindOfClass:", &[mutable_class]) & 0xFF != 0
        {
            SYNCING_BACKING.with(|flag| {
                let previous = flag.replace(true);
                super_set_string(existing_text, string::make(plain));
                flag.set(previous);
            });
            existing_text
        } else {
            string::make(plain)
        };
        if updated != existing_text {
            property_set_object(this, "string", updated);
        }
    }
    let normalized = normalize_runs(runs);
    retain_runs(&normalized);
    let previous = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, normalized);
    if let Some(old) = previous {
        release_runs(old);
    }
}

pub(super) fn remove_runs(this: Id) {
    let previous = RUN_TABLES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(old) = previous {
        release_runs(old);
    }
    let existing = property_get(this, "string").unwrap_or(0) as Id;
    if existing != 0 {
        property_set(existing, "attributedOwner", 0);
    }
    property_set_object(this, "string", 0);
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

/// Returns a linked mutable backing string that forwards mutations back into `owner`'s attribute runs.
pub(super) fn backing_mutable_string(owner: Id) -> Id {
    let existing = property_get(owner, "string").unwrap_or(0) as Id;
    let backing_class = runtime::class_named(BACKING_STRING_CLASS);
    if existing != 0 && backing_class != 0 && runtime::send(existing, "isKindOfClass:", &[backing_class]) & 0xFF != 0 {
        return existing;
    }
    let text = if existing == 0 {
        String::new()
    } else {
        string::get(existing)
    };
    let allocated = runtime::alloc_instance(backing_class);
    let initialized = super_init_with_string(allocated, string::make(&text));
    property_set(initialized, "attributedOwner", owner as u64);
    property_set_object(owner, "string", initialized);
    initialized
}

fn super_init_with_string(this: Id, text: Id) -> Id {
    let mutable_class = runtime::class_named("NSMutableString");
    let selector = runtime::sel("initWithString:");
    let imp = runtime::lock().lookup(mutable_class, selector);
    if let Some(imp) = imp {
        let function: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(imp) };
        function(this, selector, text)
    } else {
        this
    }
}

fn super_set_string(this: Id, text: Id) {
    let mutable_class = runtime::class_named("NSMutableString");
    let selector = runtime::sel("setString:");
    let imp = runtime::lock().lookup(mutable_class, selector);
    if let Some(imp) = imp {
        let function: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(imp) };
        function(this, selector, text);
    }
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
    if owner == 0 || SYNCING_BACKING.with(|flag| flag.get()) {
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
    let length = runtime::send(this, "length", &[]);
    forward_owner_replace(this, Range { location: 0, length }, replacement);
}

extern "C" fn backing_append_string(this: Id, _: Sel, suffix: Id) {
    let length = runtime::send(this, "length", &[]);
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
    forward_owner_replace(this, range, string::make(""));
}

pub(super) fn slice_runs(runs: &[AttributeRun], start: usize, end: usize) -> Vec<AttributeRun> {
    let mut output = Vec::new();
    let mut cursor = 0usize;
    for run in runs {
        let run_end = cursor + run.length;
        let overlap_start = start.max(cursor);
        let overlap_end = end.min(run_end);
        if overlap_start < overlap_end {
            output.push(AttributeRun {
                length: overlap_end - overlap_start,
                attributes: run.attributes.clone(),
            });
        }
        cursor = run_end;
    }
    normalize_runs(output)
}

pub(super) fn splice_runs(
    runs: &[AttributeRun],
    start: usize,
    end: usize,
    inserted: Vec<AttributeRun>,
) -> Vec<AttributeRun> {
    let total: usize = runs.iter().map(|run| run.length).sum();
    let mut output = slice_runs(runs, 0, start);
    output.extend(inserted);
    output.extend(slice_runs(runs, end, total));
    normalize_runs(output)
}

pub(super) fn run_at_index(runs: &[AttributeRun], index: usize) -> Option<(Range, &[(String, Id)])> {
    let mut cursor = 0usize;
    for run in runs {
        let run_end = cursor + run.length;
        if index >= cursor && index < run_end {
            return Some((
                Range {
                    location: cursor,
                    length: run.length,
                },
                &run.attributes,
            ));
        }
        cursor = run_end;
    }
    None
}

pub(super) fn attribute_run_at(runs: &[AttributeRun], name: &str, index: usize) -> Option<(Range, Id)> {
    let mut cursor = 0usize;
    let mut entries: Vec<(usize, usize, Id)> = Vec::new();
    for run in runs {
        let value = lookup_attribute(&run.attributes, name).unwrap_or(0);
        let run_end = cursor + run.length;
        if let Some(last) = entries.last_mut() {
            if values_equal(last.2, value) {
                last.1 = run_end;
                cursor = run_end;
                continue;
            }
        }
        entries.push((cursor, run_end, value));
        cursor = run_end;
    }
    entries
        .into_iter()
        .find(|&(start, end, _)| index >= start && index < end)
        .map(|(start, end, value)| {
            (
                Range {
                    location: start,
                    length: end - start,
                },
                value,
            )
        })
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
