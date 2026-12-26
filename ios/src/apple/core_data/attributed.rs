//! `NSAttributedString` and `NSMutableAttributedString` with per-range UTF-16 attribute runs.
//!
//! Used by `crate::apple::register` to register attributed strings, `NSParagraphStyle` (via
//! `super::paragraphs`, `super::text_storage`, and `super::text_attachment`), and
//! attribute-name symbols, and by text-drawing code to read runs.
//!
//! Uses `super::{collections, attributed_documents, paragraphs, string}`,
//! `crate::apple::shared::{object, properties}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute-name constants, `AttributeRun` storage table, public `register`
//! and query helpers, run-splitting and merging helpers, and Objective-C method handlers.

use crate::apple::core_data::attributed_runs::{
    attribute_run_at, dictionary_from_pairs, intersect_range, lookup_attribute, pairs_equal, pairs_from_dictionary,
    remove_runs, run_at_index, runs_of as load_runs, save_runs, set_pair, slice_runs, splice_runs, values_equal,
    AttributeRun,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::paragraphs;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

const ATTRIBUTED_INSTANCE_SIZE: usize = 8;
const ENUMERATION_REVERSE: usize = 1 << 1;

/// Attribute key symbols and their string values, matching Apple's Foundation constants.
const ATTRIBUTE_NAMES: [(&str, &str); 6] = [
    ("NSFontAttributeName", "NSFont"),
    ("NSForegroundColorAttributeName", "NSColor"),
    ("NSBackgroundColorAttributeName", "NSBackgroundColor"),
    ("NSShadowAttributeName", "NSShadow"),
    ("NSParagraphStyleAttributeName", "NSParagraphStyle"),
    ("NSKernAttributeName", "NSKern"),
];

/// Registers `NSAttributedString`, `NSMutableAttributedString`, `NSParagraphStyle`, and symbols.
pub fn register(registry: &mut Registry) {
    let class = define_class("NSAttributedString", "NSObject", ATTRIBUTED_INSTANCE_SIZE);
    let mutable = define_class(
        "NSMutableAttributedString",
        "NSAttributedString",
        ATTRIBUTED_INSTANCE_SIZE,
    );
    class_methods(
        class,
        &[(
            "supportsSecureCoding",
            crate::apple::shared::stubs::return_true as usize,
        )],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithString:", init_with_string as usize),
            ("initWithString:attributes:", init_with_string_attributes as usize),
            ("initWithAttributedString:", init_with_attributed as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("dealloc", dealloc as usize),
            ("string", get_string as usize),
            ("length", length as usize),
            ("attributesAtIndex:effectiveRange:", attributes_at as usize),
            (
                "attributesAtIndex:longestEffectiveRange:inRange:",
                attributes_at_longest as usize,
            ),
            ("attribute:atIndex:effectiveRange:", attribute_at as usize),
            (
                "attribute:atIndex:longestEffectiveRange:inRange:",
                attribute_at_longest as usize,
            ),
            ("attributedSubstringFromRange:", attributed_substring as usize),
            (
                "enumerateAttributesInRange:options:usingBlock:",
                enumerate_attributes as usize,
            ),
            (
                "enumerateAttribute:inRange:options:usingBlock:",
                enumerate_attribute as usize,
            ),
            ("copyWithZone:", copy_with_zone as usize),
            ("mutableCopyWithZone:", mutable_copy_with_zone as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("isEqualToAttributedString:", is_equal as usize),
            ("description", description as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("addAttribute:value:range:", add_attribute as usize),
            ("addAttributes:range:", add_attributes as usize),
            ("setAttributes:range:", set_attributes_range as usize),
            ("removeAttribute:range:", remove_attribute as usize),
            ("appendAttributedString:", append as usize),
            ("insertAttributedString:atIndex:", insert_attributed as usize),
            ("deleteCharactersInRange:", delete_characters as usize),
            ("replaceCharactersInRange:withString:", replace_characters as usize),
            (
                "replaceCharactersInRange:withAttributedString:",
                replace_characters_attributed as usize,
            ),
            ("setAttributedString:", set_attributed as usize),
            ("beginEditing", editing_noop as usize),
            ("endEditing", editing_noop as usize),
            ("mutableString", mutable_string as usize),
        ],
    );
    super::attributed_runs::register_backing_string();
    paragraphs::register();
    super::attributed_documents::register(registry);
    super::attributed_saving::register();
    super::text_storage::register(registry);
    super::text_attachment::register();
    super::file_wrapper::register();
    for (name, value) in ATTRIBUTE_NAMES {
        registry.data(name, leak(string::make(value)));
    }
}

/// Returns the first value of attribute `name` (`"NSFont"`, `"NSColor"`, ...) in `text`, or 0.
pub fn attribute(text: Id, name: &str) -> Id {
    let runs = runs_of(text);
    for run in runs {
        if let Some(value) = lookup_attribute(&run.attributes, name) {
            return value;
        }
    }
    0
}

/// Returns the plain text stored inside an attributed string.
pub fn text(text: Id) -> String {
    match property_get(text, "string") {
        Some(stored) if stored != 0 => string::get(stored as Id),
        _ => String::new(),
    }
}

pub(super) fn runs_of(this: Id) -> Vec<AttributeRun> {
    load_runs(this, text(this).encode_utf16().count())
}

fn store(this: Id, text_object: Id, attributes: Id) {
    let plain = if text_object == 0 {
        String::new()
    } else {
        string::get(text_object)
    };
    let units = plain.encode_utf16().count();
    let runs = if units == 0 {
        Vec::new()
    } else {
        vec![AttributeRun {
            length: units,
            attributes: pairs_from_dictionary(attributes),
        }]
    };
    save_runs(this, &plain, runs);
}

fn update_runs_in_range(this: Id, range: Range, mut edit: impl FnMut(&mut Vec<(String, Id)>)) {
    let plain = text(this);
    let total = plain.encode_utf16().count();
    let start = range.location.min(total);
    let end = range.location.saturating_add(range.length).min(total);
    if start >= end {
        return;
    }
    let current = runs_of(this);
    let mut middle = slice_runs(&current, start, end);
    for run in &mut middle {
        edit(&mut run.attributes);
    }
    save_runs(this, &plain, splice_runs(&current, start, end, middle));
}

fn clamp_range(this: Id, limit: Range) -> Range {
    let total = length(this, 0);
    let end = limit.location.saturating_add(limit.length).min(total);
    let start = limit.location.min(end);
    Range {
        location: start,
        length: end - start,
    }
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    store(this, 0, 0);
    this
}

extern "C" fn init_with_string(this: Id, _: Sel, text_object: Id) -> Id {
    store(this, text_object, 0);
    this
}

extern "C" fn init_with_string_attributes(this: Id, _: Sel, text_object: Id, attributes: Id) -> Id {
    store(this, text_object, attributes);
    this
}

extern "C" fn init_with_attributed(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        store(this, 0, 0);
    } else {
        save_runs(this, &text(other), runs_of(other));
    }
    this
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    let put = |key, value| runtime::send(coder, "encodeObject:forKey:", &[value, string::make(key)]);
    put("NSString", get_string(this, 0));
    let runs = runs_of(this);
    let dictionaries: Vec<_> = runs
        .iter()
        .map(|run| {
            let entries: Vec<_> = run
                .attributes
                .iter()
                .map(|(key, value)| (string::make(key), *value))
                .collect();
            collections::dictionary_from(&entries)
        })
        .collect();
    match dictionaries.as_slice() {
        [] => {}
        [attributes] => {
            put("NSAttributes", *attributes);
        }
        _ => {
            put("NSAttributes", collections::array_from(&dictionaries));
            super::packed_integers::encode(
                coder,
                "NSAttributeInfo",
                runs.iter().enumerate().flat_map(|(index, run)| [run.length, index]),
            );
        }
    }
}

/// Restores all UTF-16 runs and accepts older nibs without run lengths.
extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let text = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSString"), string::make("NSString")],
    );
    let mut attributes = decode_attributes(coder);
    if runtime::send(coder, "containsValueForKey:", &[string::make("NSAttributeInfo")]) & 0xff != 0 {
        let plain = string::get(text);
        let Some(runs) = decode_attribute_runs(coder, attributes, plain.encode_utf16().count()) else {
            return 0;
        };
        save_runs(this, &plain, runs);
        return this;
    }
    if attributes != 0 && !runtime::responds(attributes, "objectForKey:") {
        attributes = if runtime::responds(attributes, "objectAtIndex:") && runtime::send(attributes, "count", &[]) > 0 {
            runtime::send(attributes, "objectAtIndex:", &[0])
        } else {
            0
        };
    }
    store(this, text, attributes);
    this
}

fn decode_attributes(coder: Id) -> Id {
    let key = string::make("NSAttributes");
    if !runtime::responds(coder, "requiresSecureCoding")
        || runtime::send(coder, "requiresSecureCoding", &[]) & 0xff == 0
    {
        return runtime::send(coder, "decodeObjectForKey:", &[key]);
    }
    let allowed = runtime::send(coder, "allowedClasses", &[]);
    let mut classes = collections::array_items(runtime::send(allowed, "allObjects", &[]));
    classes.extend(["NSArray", "NSDictionary", "NSString", "NSNumber", "NSURL"].map(runtime::class_named));
    let allowed = runtime::send(
        runtime::class_named("NSSet"),
        "setWithArray:",
        &[collections::array_from(&classes)],
    );
    runtime::send(coder, "decodeObjectOfClasses:forKey:", &[allowed, key])
}

fn decode_attribute_runs(coder: Id, attributes: Id, mut remaining: usize) -> Option<Vec<AttributeRun>> {
    let pairs = super::packed_integers::decode(coder, "NSAttributeInfo")?;
    let dictionaries = collections::array_items(attributes);
    let mut runs = Vec::new();
    for pair in pairs.chunks_exact(2) {
        let [length, index] = [pair[0], pair[1]];
        let &dictionary = dictionaries
            .get(index)
            .filter(|&&value| collections::is_dictionary(value))?;
        if length == 0 {
            return None;
        }
        remaining = remaining.checked_sub(length)?;
        runs.push(AttributeRun {
            length,
            attributes: pairs_from_dictionary(dictionary),
        });
    }
    (remaining == 0 && pairs.len() % 2 == 0).then_some(runs)
}

extern "C" fn dealloc(this: Id, _: Sel) {
    remove_runs(this);
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    property_get(this, "string").unwrap_or(0) as Id
}

extern "C" fn length(this: Id, _: Sel) -> usize {
    text(this).encode_utf16().count()
}

extern "C" fn attributes_at(this: Id, _: Sel, index: usize, range: *mut Range) -> Id {
    let runs = runs_of(this);
    if let Some((effective, pairs)) = run_at_index(&runs, index) {
        if !range.is_null() {
            unsafe { *range = effective };
        }
        return dictionary_from_pairs(pairs);
    }
    if !range.is_null() {
        unsafe { *range = Range { location: 0, length: 0 } };
    }
    collections::dictionary_from(&[])
}

extern "C" fn attributes_at_longest(this: Id, _: Sel, index: usize, range: *mut Range, limit: Range) -> Id {
    let runs = runs_of(this);
    let clipped_limit = clamp_range(this, limit);
    if let Some((effective, pairs)) = run_at_index(&runs, index) {
        if !range.is_null() {
            unsafe { *range = intersect_range(effective, clipped_limit) };
        }
        return dictionary_from_pairs(pairs);
    }
    if !range.is_null() {
        unsafe {
            *range = Range {
                location: clipped_limit.location,
                length: 0,
            }
        };
    }
    collections::dictionary_from(&[])
}

extern "C" fn attribute_at(this: Id, _: Sel, name: Id, index: usize, range: *mut Range) -> Id {
    let runs = runs_of(this);
    if let Some((effective, value)) = attribute_run_at(&runs, &string::get(name), index) {
        if !range.is_null() {
            unsafe { *range = effective };
        }
        return value;
    }
    if !range.is_null() {
        unsafe { *range = Range { location: 0, length: 0 } };
    }
    0
}

extern "C" fn attribute_at_longest(this: Id, _: Sel, name: Id, index: usize, range: *mut Range, limit: Range) -> Id {
    let runs = runs_of(this);
    let clipped_limit = clamp_range(this, limit);
    if let Some((effective, value)) = attribute_run_at(&runs, &string::get(name), index) {
        if !range.is_null() {
            unsafe { *range = intersect_range(effective, clipped_limit) };
        }
        return value;
    }
    if !range.is_null() {
        unsafe {
            *range = Range {
                location: clipped_limit.location,
                length: 0,
            }
        };
    }
    0
}

fn copy_into(this: Id, class: Class) -> Id {
    let copy = runtime::send(class, "alloc", &[]);
    init_with_attributed(copy, runtime::sel("initWithAttributedString:"), this)
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSAttributedString"))
}

extern "C" fn mutable_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSMutableAttributedString"))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 || !runtime::responds(other, "attributesAtIndex:effectiveRange:") || text(this) != text(other) {
        return false;
    }
    let (left, right) = (runs_of(this), runs_of(other));
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(first, second)| first.length == second.length && pairs_equal(&first.attributes, &second.attributes))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    text(this).len()
}

/// Each stretch of text followed by its attributes, like Apple's.
extern "C" fn description(this: Id, _: Sel) -> Id {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let mut written = String::new();
    let mut start = 0;
    for run in runs_of(this) {
        let end = (start + run.length).min(units.len());
        written.push_str(&String::from_utf16_lossy(&units[start..end]));
        written.push_str(&string::describe(dictionary_from_pairs(&run.attributes)));
        start = end;
    }
    string::make(&written)
}

extern "C" fn add_attribute(this: Id, _: Sel, name: Id, value: Id, range: Range) {
    if name == 0 || value == 0 {
        return;
    }
    let key = string::get(name);
    update_runs_in_range(this, range, |pairs| set_pair(pairs, key.clone(), value));
}

extern "C" fn add_attributes(this: Id, _: Sel, attributes: Id, range: Range) {
    let added = pairs_from_dictionary(attributes);
    if added.is_empty() {
        return;
    }
    update_runs_in_range(this, range, |pairs| {
        for (key, value) in &added {
            set_pair(pairs, key.clone(), *value);
        }
    });
}

extern "C" fn set_attributes_range(this: Id, _: Sel, attributes: Id, range: Range) {
    let replacement = pairs_from_dictionary(attributes);
    update_runs_in_range(this, range, |pairs| *pairs = replacement.clone());
}

extern "C" fn remove_attribute(this: Id, _: Sel, name: Id, range: Range) {
    if name == 0 {
        return;
    }
    let key = string::get(name);
    update_runs_in_range(this, range, |pairs| pairs.retain(|(existing, _)| existing != &key));
}

extern "C" fn append(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    let joined = text(this) + &text(other);
    let mut combined = runs_of(this);
    combined.extend(runs_of(other));
    save_runs(this, &joined, combined);
}

extern "C" fn replace_characters(this: Id, _: Sel, range: Range, with: Id) {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let start = range.location.min(units.len());
    let end = range.location.saturating_add(range.length).min(units.len());
    let replacement = if with == 0 { String::new() } else { string::get(with) };
    let replacement_units = replacement.encode_utf16().count();
    let current = runs_of(this);
    let inherited = if start < units.len() {
        run_at_index(&current, start).map(|(_, pairs)| pairs.to_vec())
    } else if start > 0 {
        run_at_index(&current, start - 1).map(|(_, pairs)| pairs.to_vec())
    } else {
        None
    }
    .unwrap_or_default();
    let inserted = if replacement_units == 0 {
        Vec::new()
    } else {
        vec![AttributeRun {
            length: replacement_units,
            attributes: inherited,
        }]
    };
    let mut joined = String::from_utf16_lossy(&units[..start]);
    joined += &replacement;
    joined += &String::from_utf16_lossy(&units[end..]);
    save_runs(this, &joined, splice_runs(&current, start, end, inserted));
}

extern "C" fn mutable_string(this: Id, _: Sel) -> Id {
    super::attributed_runs::backing_mutable_string(this)
}

extern "C" fn attributed_substring(this: Id, _: Sel, range: Range) -> Id {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let end = range.location.saturating_add(range.length).min(units.len());
    let start = range.location.min(end);
    let slice = String::from_utf16_lossy(&units[start..end]);
    let copy = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    save_runs(copy, &slice, slice_runs(&runs_of(this), start, end));
    copy
}

extern "C" fn enumerate_attributes(this: Id, _: Sel, range: Range, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let span = clamp_range(this, range);
    if span.length == 0 {
        return;
    }
    let sliced = slice_runs(&runs_of(this), span.location, span.location + span.length);
    let mut entries = Vec::with_capacity(sliced.len());
    let mut cursor = span.location;
    for run in sliced {
        entries.push((
            Range {
                location: cursor,
                length: run.length,
            },
            dictionary_from_pairs(&run.attributes),
        ));
        cursor += run.length;
    }
    if options & ENUMERATION_REVERSE != 0 {
        entries.reverse();
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (run_range, attributes) in entries {
        invoke(block, attributes, run_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn enumerate_attribute(this: Id, _: Sel, name: Id, range: Range, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let span = clamp_range(this, range);
    if span.length == 0 {
        return;
    }
    let key = string::get(name);
    let sliced = slice_runs(&runs_of(this), span.location, span.location + span.length);
    let mut entries: Vec<(Range, Id)> = Vec::new();
    let mut cursor = span.location;
    for run in sliced {
        let value = lookup_attribute(&run.attributes, &key).unwrap_or(0);
        if let Some(last) = entries.last_mut() {
            if values_equal(last.1, value) {
                last.0.length += run.length;
                cursor += run.length;
                continue;
            }
        }
        entries.push((
            Range {
                location: cursor,
                length: run.length,
            },
            value,
        ));
        cursor += run.length;
    }
    if options & ENUMERATION_REVERSE != 0 {
        entries.reverse();
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (run_range, value) in entries {
        invoke(block, value, run_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn insert_attributed(this: Id, _: Sel, other: Id, index: usize) {
    if other == 0 {
        return;
    }
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let at = index.min(units.len());
    let mut joined = String::from_utf16_lossy(&units[..at]);
    joined += &text(other);
    joined += &String::from_utf16_lossy(&units[at..]);
    let combined = splice_runs(&runs_of(this), at, at, runs_of(other));
    save_runs(this, &joined, combined);
}

extern "C" fn delete_characters(this: Id, selector: Sel, range: Range) {
    replace_characters(this, selector, range, string::make(""));
}

extern "C" fn replace_characters_attributed(this: Id, _: Sel, range: Range, other: Id) {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let start = range.location.min(units.len());
    let end = range.location.saturating_add(range.length).min(units.len());
    let (replacement, inserted) = if other == 0 {
        (String::new(), Vec::new())
    } else {
        (text(other), runs_of(other))
    };
    let mut joined = String::from_utf16_lossy(&units[..start]);
    joined += &replacement;
    joined += &String::from_utf16_lossy(&units[end..]);
    let combined = splice_runs(&runs_of(this), start, end, inserted);
    save_runs(this, &joined, combined);
}

extern "C" fn set_attributed(this: Id, _: Sel, other: Id) {
    if other == 0 {
        store(this, 0, 0);
    } else {
        save_runs(this, &text(other), runs_of(other));
    }
}

extern "C" fn editing_noop(_this: Id, _: Sel) {}
