//! CoreFoundation `CFAttributedString` bridge with per-range attribute runs over `NSAttributedString`.
//!
//! Used by `super::register` at startup to expose all 20 `CFAttributedString*` functions while
//! preserving toll-free bridging with `NSAttributedString` and `NSMutableAttributedString`.
//!
//! Uses `super::strings_extras`, `super::CFRange`,
//! `crate::apple::core_data::{attributed, collections, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `AttributeRun` storage, `register`, run coalescing and editing helpers,
//! and all 20 `CFAttributedString*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::strings_extras::{clamp_range, utf16_units};
use super::CFRange;
use crate::apple::core_data::{attributed, collections, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

#[derive(Clone)]
struct AttributeRun {
    start: usize,
    end: usize,
    attributes: HashMap<String, Id>,
}

static ATTRIBUTED_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn attribute_runs() -> &'static Mutex<HashMap<Id, Vec<AttributeRun>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<AttributeRun>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 20 `CFAttributedString*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let attributed_class = runtime::class_named("NSAttributedString");
    if attributed_class != 0 {
        ATTRIBUTED_TYPE_ID.set(type_ids::register(attributed_class)).ok();
    }
    registry.function(
        "CFAttributedStringBeginEditing",
        cf_attributed_string_begin_editing as usize,
    );
    registry.function("CFAttributedStringCreate", cf_attributed_string_create as usize);
    registry.function(
        "CFAttributedStringCreateCopy",
        cf_attributed_string_create_copy as usize,
    );
    registry.function(
        "CFAttributedStringCreateMutable",
        cf_attributed_string_create_mutable as usize,
    );
    registry.function(
        "CFAttributedStringCreateMutableCopy",
        cf_attributed_string_create_mutable_copy as usize,
    );
    registry.function(
        "CFAttributedStringCreateWithSubstring",
        cf_attributed_string_create_with_substring as usize,
    );
    registry.function(
        "CFAttributedStringEndEditing",
        cf_attributed_string_end_editing as usize,
    );
    registry.function(
        "CFAttributedStringGetAttribute",
        cf_attributed_string_get_attribute as usize,
    );
    registry.function(
        "CFAttributedStringGetAttributeAndLongestEffectiveRange",
        cf_attributed_string_get_attribute_longest as usize,
    );
    registry.function(
        "CFAttributedStringGetAttributes",
        cf_attributed_string_get_attributes as usize,
    );
    registry.function(
        "CFAttributedStringGetAttributesAndLongestEffectiveRange",
        cf_attributed_string_get_attributes_longest as usize,
    );
    registry.function("CFAttributedStringGetLength", cf_attributed_string_get_length as usize);
    registry.function(
        "CFAttributedStringGetMutableString",
        cf_attributed_string_get_mutable_string as usize,
    );
    registry.function("CFAttributedStringGetString", cf_attributed_string_get_string as usize);
    registry.function("CFAttributedStringGetTypeID", cf_attributed_string_get_type_id as usize);
    registry.function(
        "CFAttributedStringRemoveAttribute",
        cf_attributed_string_remove_attribute as usize,
    );
    registry.function(
        "CFAttributedStringReplaceAttributedString",
        cf_attributed_string_replace_attributed_string as usize,
    );
    registry.function(
        "CFAttributedStringReplaceString",
        cf_attributed_string_replace_string as usize,
    );
    registry.function(
        "CFAttributedStringSetAttribute",
        cf_attributed_string_set_attribute as usize,
    );
    registry.function(
        "CFAttributedStringSetAttributes",
        cf_attributed_string_set_attributes as usize,
    );
}

fn dict_to_map(dictionary: Id) -> HashMap<String, Id> {
    let mut map = HashMap::new();
    if dictionary == 0 {
        return map;
    }
    for (key, value) in collections::dictionary_pairs(dictionary) {
        if key != 0 && value != 0 {
            counted::keep(value);
            map.insert(string::get(key), value);
        }
    }
    map
}

fn map_to_dict(map: &HashMap<String, Id>) -> Id {
    let pairs: Vec<(Id, Id)> = map.iter().map(|(key, &value)| (string::hand_out(key), value)).collect();
    collections::dictionary_from(&pairs)
}

fn attributed_length(object: Id) -> usize {
    if object == 0 {
        0
    } else {
        attributed::text(object).encode_utf16().count()
    }
}

fn coalesce_runs(runs: Vec<AttributeRun>) -> Vec<AttributeRun> {
    let mut merged: Vec<AttributeRun> = Vec::new();
    for run in runs {
        if run.start >= run.end {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if last.end == run.start && last.attributes == run.attributes {
                last.end = run.end;
                continue;
            }
        }
        merged.push(run);
    }
    merged
}

fn current_runs(object: Id) -> Vec<AttributeRun> {
    let total = attributed_length(object);
    if let Some(existing) = attribute_runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .cloned()
    {
        return existing;
    }
    if total == 0 {
        return Vec::new();
    }
    let mut range = string::Range { location: 0, length: 0 };
    let attrs = runtime::send(
        object,
        "attributesAtIndex:effectiveRange:",
        &[0, &mut range as *mut string::Range as usize],
    );
    vec![AttributeRun {
        start: 0,
        end: total,
        attributes: dict_to_map(attrs),
    }]
}

fn store_runs(object: Id, runs: Vec<AttributeRun>) {
    let coalesced = coalesce_runs(runs);
    attribute_runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, coalesced);
}

fn edit_runs(object: Id, range: CFRange, mut transform: impl FnMut(&mut HashMap<String, Id>)) {
    let total = attributed_length(object);
    let (start, end) = clamp_range(total, range);
    if start >= end {
        return;
    }
    let existing = current_runs(object);
    let mut updated = Vec::new();
    for run in existing {
        if run.end <= start || run.start >= end {
            updated.push(run);
            continue;
        }
        if run.start < start {
            updated.push(AttributeRun {
                start: run.start,
                end: start,
                attributes: run.attributes.clone(),
            });
        }
        let overlap_start = run.start.max(start);
        let overlap_end = run.end.min(end);
        let mut middle = run.attributes.clone();
        transform(&mut middle);
        updated.push(AttributeRun {
            start: overlap_start,
            end: overlap_end,
            attributes: middle,
        });
        if run.end > end {
            updated.push(AttributeRun {
                start: end,
                end: run.end,
                attributes: run.attributes,
            });
        }
    }
    store_runs(object, updated);
}

extern "C" fn cf_attributed_string_get_type_id() -> usize {
    *ATTRIBUTED_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_attributed_string_begin_editing(_attributed_string: Id) {}

extern "C" fn cf_attributed_string_end_editing(_attributed_string: Id) {}

extern "C" fn cf_attributed_string_create(_allocator: usize, text: Id, attributes: Id) -> Id {
    let object = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    let initialized = runtime::send(object, "initWithString:attributes:", &[text, attributes]);
    let length = attributed_length(initialized);
    if length > 0 {
        store_runs(
            initialized,
            vec![AttributeRun {
                start: 0,
                end: length,
                attributes: dict_to_map(attributes),
            }],
        );
    } else {
        store_runs(initialized, Vec::new());
    }
    initialized
}

extern "C" fn cf_attributed_string_create_copy(_allocator: usize, source: Id) -> Id {
    if source == 0 {
        return 0;
    }
    let copy = runtime::send(source, "copyWithZone:", &[0]);
    store_runs(copy, current_runs(source));
    copy
}

extern "C" fn cf_attributed_string_create_mutable(_allocator: usize, _max_length: isize) -> Id {
    let object = runtime::send(runtime::class_named("NSMutableAttributedString"), "alloc", &[]);
    let initialized = runtime::send(object, "init", &[]);
    store_runs(initialized, Vec::new());
    initialized
}

extern "C" fn cf_attributed_string_create_mutable_copy(_allocator: usize, _max_length: isize, source: Id) -> Id {
    if source == 0 {
        return cf_attributed_string_create_mutable(0, 0);
    }
    let copy = runtime::send(source, "mutableCopyWithZone:", &[0]);
    store_runs(copy, current_runs(source));
    copy
}

extern "C" fn cf_attributed_string_create_with_substring(_allocator: usize, source: Id, range: CFRange) -> Id {
    if source == 0 {
        return 0;
    }
    let units = utf16_units(runtime::send(source, "string", &[]));
    let (start, end) = clamp_range(units.len(), range);
    let sub_text = string::make(&String::from_utf16_lossy(&units[start..end]));
    let result = cf_attributed_string_create(0, sub_text, 0);
    let sliced: Vec<AttributeRun> = current_runs(source)
        .into_iter()
        .filter_map(|run| {
            let overlap_start = run.start.max(start);
            let overlap_end = run.end.min(end);
            (overlap_start < overlap_end).then_some(AttributeRun {
                start: overlap_start - start,
                end: overlap_end - start,
                attributes: run.attributes,
            })
        })
        .collect();
    store_runs(result, sliced);
    result
}

extern "C" fn cf_attributed_string_get_length(source: Id) -> isize {
    attributed_length(source) as isize
}

extern "C" fn cf_attributed_string_get_string(source: Id) -> Id {
    if source == 0 {
        0
    } else {
        runtime::send(source, "string", &[])
    }
}

extern "C" fn cf_attributed_string_get_mutable_string(source: Id) -> Id {
    if source == 0 {
        0
    } else {
        runtime::send(source, "mutableString", &[])
    }
}

extern "C" fn cf_attributed_string_get_attributes(source: Id, location: isize, effective_range: *mut CFRange) -> Id {
    if source == 0 || location < 0 {
        return collections::dictionary_from(&[]);
    }
    let index = location as usize;
    let runs = current_runs(source);
    if let Some(run) = runs.iter().find(|run| index >= run.start && index < run.end) {
        if !effective_range.is_null() {
            unsafe {
                *effective_range = CFRange {
                    location: run.start as isize,
                    length: (run.end - run.start) as isize,
                };
            }
        }
        return map_to_dict(&run.attributes);
    }
    if !effective_range.is_null() {
        unsafe {
            *effective_range = CFRange { location, length: 0 };
        }
    }
    collections::dictionary_from(&[])
}

extern "C" fn cf_attributed_string_get_attributes_longest(
    source: Id,
    location: isize,
    range_limit: CFRange,
    longest_range: *mut CFRange,
) -> Id {
    let mut effective = CFRange { location, length: 0 };
    let attrs = cf_attributed_string_get_attributes(source, location, &mut effective);
    if !longest_range.is_null() {
        let limit_start = range_limit.location.max(0);
        let limit_end = limit_start.saturating_add(range_limit.length.max(0));
        let start = effective.location.max(limit_start);
        let end = (effective.location + effective.length).min(limit_end);
        unsafe {
            *longest_range = CFRange {
                location: start,
                length: (end - start).max(0),
            };
        }
    }
    attrs
}

extern "C" fn cf_attributed_string_get_attribute(
    source: Id,
    location: isize,
    attribute_name: Id,
    effective_range: *mut CFRange,
) -> Id {
    if source == 0 || attribute_name == 0 || location < 0 {
        return 0;
    }
    let key = string::get(attribute_name);
    let index = location as usize;
    let runs = current_runs(source);
    let Some(run_index) = runs.iter().position(|run| index >= run.start && index < run.end) else {
        return 0;
    };
    let value = runs[run_index].attributes.get(&key).copied().unwrap_or(0);
    let mut start = runs[run_index].start;
    let mut end = runs[run_index].end;
    let mut back = run_index;
    while back > 0 && runs[back - 1].attributes.get(&key).copied().unwrap_or(0) == value {
        back -= 1;
        start = runs[back].start;
    }
    let mut forward = run_index + 1;
    while forward < runs.len() && runs[forward].attributes.get(&key).copied().unwrap_or(0) == value {
        end = runs[forward].end;
        forward += 1;
    }
    if !effective_range.is_null() {
        unsafe {
            *effective_range = CFRange {
                location: start as isize,
                length: (end - start) as isize,
            };
        }
    }
    value
}

extern "C" fn cf_attributed_string_get_attribute_longest(
    source: Id,
    location: isize,
    attribute_name: Id,
    range_limit: CFRange,
    longest_range: *mut CFRange,
) -> Id {
    let mut effective = CFRange { location, length: 0 };
    let value = cf_attributed_string_get_attribute(source, location, attribute_name, &mut effective);
    if !longest_range.is_null() {
        let limit_start = range_limit.location.max(0);
        let limit_end = limit_start.saturating_add(range_limit.length.max(0));
        let start = effective.location.max(limit_start);
        let end = (effective.location + effective.length).min(limit_end);
        unsafe {
            *longest_range = CFRange {
                location: start,
                length: (end - start).max(0),
            };
        }
    }
    value
}

extern "C" fn cf_attributed_string_set_attribute(target: Id, range: CFRange, attribute_name: Id, value: Id) {
    if target == 0 || attribute_name == 0 {
        return;
    }
    let key = string::get(attribute_name);
    if value != 0 {
        counted::keep(value);
    }
    edit_runs(target, range, |attrs| {
        if value == 0 {
            attrs.remove(&key);
        } else {
            attrs.insert(key.clone(), value);
        }
    });
    if value != 0 {
        let foundation_range = string::Range {
            location: range.location.max(0) as usize,
            length: range.length.max(0) as usize,
        };
        let method: extern "C" fn(Id, runtime::Sel, Id, Id, string::Range) = unsafe {
            std::mem::transmute(runtime::imp_for(target, runtime::sel("addAttribute:value:range:")).unwrap_or(0))
        };
        if method as usize != 0 {
            method(
                target,
                runtime::sel("addAttribute:value:range:"),
                attribute_name,
                value,
                foundation_range,
            );
        }
    }
}

extern "C" fn cf_attributed_string_set_attributes(
    target: Id,
    range: CFRange,
    replacement: Id,
    clear_other_attributes: bool,
) {
    if target == 0 {
        return;
    }
    let incoming = dict_to_map(replacement);
    edit_runs(target, range, |attrs| {
        if clear_other_attributes {
            attrs.clear();
        }
        for (key, &value) in &incoming {
            attrs.insert(key.clone(), value);
        }
    });
}

extern "C" fn cf_attributed_string_remove_attribute(target: Id, range: CFRange, attribute_name: Id) {
    if target == 0 || attribute_name == 0 {
        return;
    }
    let key = string::get(attribute_name);
    edit_runs(target, range, |attrs| {
        attrs.remove(&key);
    });
}

fn replace_attributed_runs(
    target: Id,
    start: usize,
    end: usize,
    inserted_runs: Vec<AttributeRun>,
    inserted_len: usize,
) {
    let existing = current_runs(target);
    let mut updated = Vec::new();
    for run in &existing {
        if run.end <= start {
            updated.push(run.clone());
        } else if run.start < start {
            updated.push(AttributeRun {
                start: run.start,
                end: start,
                attributes: run.attributes.clone(),
            });
        }
    }
    for mut run in inserted_runs {
        run.start += start;
        run.end += start;
        updated.push(run);
    }
    let delta = inserted_len as isize - (end - start) as isize;
    for run in existing {
        if run.start >= end {
            updated.push(AttributeRun {
                start: (run.start as isize + delta) as usize,
                end: (run.end as isize + delta) as usize,
                attributes: run.attributes,
            });
        } else if run.end > end {
            updated.push(AttributeRun {
                start: start + inserted_len,
                end: (run.end as isize + delta) as usize,
                attributes: run.attributes,
            });
        }
    }
    store_runs(target, updated);
}

extern "C" fn cf_attributed_string_replace_string(target: Id, range: CFRange, replacement: Id) {
    if target == 0 {
        return;
    }
    let units = utf16_units(runtime::send(target, "string", &[]));
    let (start, end) = clamp_range(units.len(), range);
    let inserted_len = utf16_units(replacement).len();
    let existing = current_runs(target);
    let inherited = existing
        .iter()
        .find(|run| start >= run.start && start < run.end)
        .or_else(|| existing.last())
        .map(|run| run.attributes.clone())
        .unwrap_or_default();
    let inserted_runs = if inserted_len > 0 {
        vec![AttributeRun {
            start: 0,
            end: inserted_len,
            attributes: inherited,
        }]
    } else {
        Vec::new()
    };
    let foundation_range = string::Range {
        location: start,
        length: end - start,
    };
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    if let Some(imp) = runtime::imp_for(target, selector) {
        let method: extern "C" fn(Id, runtime::Sel, string::Range, Id) = unsafe { std::mem::transmute(imp) };
        method(target, selector, foundation_range, replacement);
    }
    replace_attributed_runs(target, start, end, inserted_runs, inserted_len);
}

extern "C" fn cf_attributed_string_replace_attributed_string(target: Id, range: CFRange, replacement: Id) {
    if target == 0 {
        return;
    }
    let units = utf16_units(runtime::send(target, "string", &[]));
    let (start, end) = clamp_range(units.len(), range);
    let replacement_text = if replacement == 0 {
        string::make("")
    } else {
        runtime::send(replacement, "string", &[])
    };
    let inserted_len = utf16_units(replacement_text).len();
    let inserted_runs = if replacement == 0 {
        Vec::new()
    } else {
        current_runs(replacement)
    };
    let foundation_range = string::Range {
        location: start,
        length: end - start,
    };
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    if let Some(imp) = runtime::imp_for(target, selector) {
        let method: extern "C" fn(Id, runtime::Sel, string::Range, Id) = unsafe { std::mem::transmute(imp) };
        method(target, selector, foundation_range, replacement_text);
    }
    replace_attributed_runs(target, start, end, inserted_runs, inserted_len);
}
