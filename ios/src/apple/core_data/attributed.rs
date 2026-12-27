//! `NSAttributedString` and `NSMutableAttributedString` with per-range UTF-16 attribute runs.
//!
//! Used by `crate::apple::register` to register attributed strings, `NSParagraphStyle` (via
//! `super::paragraphs`, `super::text_storage`, and `super::text_attachment`), and
//! attribute-name symbols, and by text-drawing code to read runs.
//!
//! Uses `super::{attributed_documents, attributed_runs, collections, paragraphs, string}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute-name constants, public `register` and query helpers, range
//! checking and storage helpers, and Objective-C method handlers.

use crate::apple::core_data::attributed_archives::{encode_with_coder, init_with_coder};
use crate::apple::core_data::attributed_backing::{
    delete_characters, editing_noop, insert_attributed, replace_characters_attributed, set_attributed,
};
use crate::apple::core_data::attributed_runs::{
    attribute_at_index, backing_mutable_string, backing_string, has_entry, intersect_range, pairs_from_dictionary,
    raise_index_exception, raise_range_exception, register_backing_string, remove_runs, run_at_index, runs_snapshot,
    save_units_and_runs, sets_equal, slice_stored_runs, splice_stored_runs, stored_length, update_stored_range,
    values_equal, AttributeRun, AttributeSet,
};
use crate::apple::core_data::paragraphs;
use crate::apple::core_data::string::{self, Range};
use crate::apple::core_data::text_attachment;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::{
    font, is_symbol_image, resolve_symbol_image_override, symbol_configuration_for_font,
};
use crate::apple::screens::views::{image_info, image_points};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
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
    sweeper::sweep_releasing_class(class, |_| {});
    sweeper::sweep_releasing_class(mutable, |_| {});
    runtime::on_object_finished(remove_runs);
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
    register_backing_string();
    paragraphs::register();
    super::attributed_documents::register(registry);
    super::attributed_saving::register();
    super::text_storage::register(registry);
    super::text_attachment::register();
    super::adaptive_image_glyph::register();
    super::file_wrapper::register();
    for (name, value) in ATTRIBUTE_NAMES {
        registry.data(name, leak(string::make(value)));
    }
}

/// Returns the first value of attribute `name` (`"NSFont"`, `"NSColor"`, ...) in `text`, or 0.
pub fn attribute(text: Id, name: &str) -> Id {
    for run in runs_snapshot(text) {
        if let Some(value) = run.attributes.lookup(name) {
            return value;
        }
    }
    0
}

/// Returns the plain text stored inside an attributed string.
pub fn text(text: Id) -> String {
    if text == 0 {
        return String::new();
    }
    if has_entry(text) {
        return string::get(backing_string(text));
    }
    let stored = runtime::send(text, "string", &[]);
    if stored == 0 {
        String::new()
    } else {
        string::get(stored)
    }
}

/// Tells each part of an attributed string that has the same attributes, with its letters, in order.
/// A program's own kind of attributed string is asked by message, as it may keep its text elsewhere.
pub(crate) fn each_run(this: Id, mut tell: impl FnMut(&[u16], &[(String, Id)])) {
    if this == 0 {
        return;
    }
    let units = string::units(runtime::send(this, "string", &[]));
    let mut start = 0;
    while start < units.len() {
        let mut range = Range { location: 0, length: 0 };
        let attributes = runtime::send(
            this,
            "attributesAtIndex:effectiveRange:",
            &[start, std::ptr::from_mut(&mut range) as usize],
        );
        let end = range
            .location
            .saturating_add(range.length)
            .clamp(start + 1, units.len());
        tell(&units[start..end], &pairs_from_dictionary(attributes));
        start = end;
    }
}

/// The room an attachment wants in a line and the `UIImage` it shows there, sizing symbol images to `font_object` or
/// `font_spec` and positioning them on their measured baseline when the attachment leaves sizing to the default.
pub(crate) fn attachment_look_for_font(attachment: Id, font_object: Id, font_spec: &(String, f64)) -> (Rect, Id) {
    let bounds = text_attachment::asked_bounds(attachment);
    let picture = text_attachment::asked_picture(attachment, bounds);
    if picture != 0 && is_symbol_image(picture) && text_attachment::uses_default_bounds(attachment) {
        let font_id = if font_object != 0 {
            font_object
        } else {
            font(&font_spec.0, font_spec.1)
        };
        let configuration = symbol_configuration_for_font(font_id);
        let resolved = resolve_symbol_image_override(picture, configuration);
        let baseline = image_info(resolved).and_then(|info| info.baseline).unwrap_or(0.0);
        let symbol_bounds = Rect {
            origin: Point { x: 0.0, y: -baseline },
            size: image_points(resolved),
        };
        return (symbol_bounds, resolved);
    }
    (bounds, picture)
}

pub(super) fn runs_of(this: Id) -> Vec<AttributeRun> {
    if has_entry(this) {
        return runs_snapshot(this);
    }
    if this == 0 {
        return Vec::new();
    }
    let total = string::units_len(runtime::send(this, "string", &[]));
    let mut runs = Vec::new();
    let mut cursor = 0;
    while cursor < total {
        let mut range = Range { location: 0, length: 0 };
        let dictionary = runtime::send(
            this,
            "attributesAtIndex:effectiveRange:",
            &[cursor, std::ptr::from_mut(&mut range) as usize],
        );
        let end = range.location.saturating_add(range.length).clamp(cursor + 1, total);
        runs.push(AttributeRun {
            start: cursor,
            length: end - cursor,
            attributes: AttributeSet::from_dictionary(dictionary),
        });
        cursor = end;
    }
    runs
}

pub(super) fn store(this: Id, text_object: Id, attributes: Id) {
    let units = if text_object == 0 {
        Vec::new()
    } else {
        string::units(text_object)
    };
    let count = units.len();
    let runs = if count == 0 {
        Vec::new()
    } else {
        vec![(count, AttributeSet::from_dictionary(attributes))]
    };
    save_units_and_runs(this, units, runs);
}

pub(super) fn checked_range(this: Id, method: &str, range: Range) -> Option<(usize, usize)> {
    let total = stored_length(this);
    let Some(end) = range.location.checked_add(range.length) else {
        raise_range_exception(method, range, total);
        return None;
    };
    if end > total {
        raise_range_exception(method, range, total);
        return None;
    }
    Some((range.location, end))
}

fn checked_index(this: Id, method: &str, index: usize) -> bool {
    let total = stored_length(this);
    if index >= total {
        raise_index_exception(method, index, total);
        return false;
    }
    true
}

fn copy_into(this: Id, class: Class) -> Id {
    let copy = runtime::send(class, "alloc", &[]);
    init_with_attributed(copy, runtime::sel("initWithAttributedString:"), this)
}

pub(super) fn units_of_attributed(other: Id) -> Vec<u16> {
    if other == 0 {
        return Vec::new();
    }
    if has_entry(other) {
        return string::units(backing_string(other));
    }
    string::units(runtime::send(other, "string", &[]))
}

pub(super) fn run_pairs_of(other: Id) -> Vec<(usize, AttributeSet)> {
    runs_of(other)
        .into_iter()
        .map(|run| (run.length, run.attributes))
        .collect()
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
        let units = units_of_attributed(other);
        let runs = run_pairs_of(other);
        save_units_and_runs(this, units, runs);
    }
    this
}

extern "C" fn dealloc(this: Id, _: Sel) {
    remove_runs(this);
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    backing_string(this)
}

extern "C" fn length(this: Id, _: Sel) -> usize {
    stored_length(this)
}

extern "C" fn attributes_at(this: Id, _: Sel, index: usize, range: *mut Range) -> Id {
    if !checked_index(this, "NSAttributedString attributesAtIndex:effectiveRange:", index) {
        return 0;
    }
    let Some((effective, attributes)) = run_at_index(this, index) else {
        return 0;
    };
    if !range.is_null() {
        unsafe { *range = effective };
    }
    attributes.handed_out_dictionary()
}

extern "C" fn attributes_at_longest(this: Id, _: Sel, index: usize, range: *mut Range, limit: Range) -> Id {
    let method = "NSAttributedString attributesAtIndex:longestEffectiveRange:inRange:";
    if !checked_index(this, method, index) || checked_range(this, method, limit).is_none() {
        return 0;
    }
    let Some((effective, attributes)) = run_at_index(this, index) else {
        return 0;
    };
    if !range.is_null() {
        unsafe { *range = intersect_range(effective, limit) };
    }
    attributes.handed_out_dictionary()
}

extern "C" fn attribute_at(this: Id, _: Sel, name: Id, index: usize, range: *mut Range) -> Id {
    if !checked_index(this, "NSAttributedString attribute:atIndex:effectiveRange:", index) {
        return 0;
    }
    let key = string::get(name);
    let Some((effective, value)) = attribute_at_index(this, &key, index, None) else {
        return 0;
    };
    if !range.is_null() {
        unsafe { *range = effective };
    }
    value
}

extern "C" fn attribute_at_longest(this: Id, _: Sel, name: Id, index: usize, range: *mut Range, limit: Range) -> Id {
    let method = "NSAttributedString attribute:atIndex:longestEffectiveRange:inRange:";
    if !checked_index(this, method, index) || checked_range(this, method, limit).is_none() {
        return 0;
    }
    let key = string::get(name);
    let Some((effective, value)) = attribute_at_index(this, &key, index, Some(limit)) else {
        return 0;
    };
    if !range.is_null() {
        unsafe { *range = effective };
    }
    value
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSAttributedString"))
}

extern "C" fn mutable_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSMutableAttributedString"))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::responds(other, "attributesAtIndex:effectiveRange:") {
        return false;
    }
    let this_string = backing_string(this);
    let other_string = if has_entry(other) {
        backing_string(other)
    } else {
        runtime::send(other, "string", &[])
    };
    if !string::units_equal(this_string, other_string) {
        return false;
    }
    let (left, right) = (runs_of(this), runs_of(other));
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(first, second)| first.length == second.length && sets_equal(&first.attributes, &second.attributes))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    stored_length(this)
}

/// Each stretch of text followed by its attributes, like Apple's.
extern "C" fn description(this: Id, _: Sel) -> Id {
    let units = string::units(backing_string(this));
    let mut written = String::new();
    for run in runs_snapshot(this) {
        let end = run.end().min(units.len());
        let start = run.start.min(end);
        written.push_str(&String::from_utf16_lossy(&units[start..end]));
        written.push_str(&string::describe(run.attributes.cached_dictionary()));
    }
    string::hand_out(&written)
}

extern "C" fn add_attribute(this: Id, _: Sel, name: Id, value: Id, range: Range) {
    let Some((start, end)) = checked_range(this, "NSMutableAttributedString addAttribute:value:range:", range) else {
        return;
    };
    if name == 0 || value == 0 || start >= end {
        return;
    }
    let key = string::get(name);
    update_stored_range(this, start, end, |set| set.with_added(&key, value));
}

extern "C" fn add_attributes(this: Id, _: Sel, attributes: Id, range: Range) {
    let Some((start, end)) = checked_range(this, "NSMutableAttributedString addAttributes:range:", range) else {
        return;
    };
    let added = pairs_from_dictionary(attributes);
    if added.is_empty() || start >= end {
        return;
    }
    update_stored_range(this, start, end, |set| set.with_added_all(&added));
}

extern "C" fn set_attributes_range(this: Id, _: Sel, attributes: Id, range: Range) {
    let Some((start, end)) = checked_range(this, "NSMutableAttributedString setAttributes:range:", range) else {
        return;
    };
    if start >= end {
        return;
    }
    let replacement = AttributeSet::from_dictionary(attributes);
    splice_stored_runs(this, start, end, vec![(end - start, replacement)], end - start);
}

extern "C" fn remove_attribute(this: Id, _: Sel, name: Id, range: Range) {
    let Some((start, end)) = checked_range(this, "NSMutableAttributedString removeAttribute:range:", range) else {
        return;
    };
    if name == 0 || start >= end {
        return;
    }
    let key = string::get(name);
    update_stored_range(this, start, end, |set| set.with_removed(&key));
}

extern "C" fn append(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    let total = stored_length(this);
    let other_string = if has_entry(other) {
        backing_string(other)
    } else {
        runtime::send(other, "string", &[])
    };
    let added_len = string::units_len(other_string);
    let inserted = run_pairs_of(other);
    let backing = backing_string(this);
    string::append_units_in_place(backing, other_string);
    splice_stored_runs(this, total, total, inserted, added_len);
}

extern "C" fn replace_characters(this: Id, _: Sel, range: Range, with: Id) {
    let Some((start, end)) = checked_range(
        this,
        "NSMutableAttributedString replaceCharactersInRange:withString:",
        range,
    ) else {
        return;
    };
    let total = stored_length(this);
    let inherited = if end > start {
        run_at_index(this, start).map(|(_, set)| set)
    } else if start > 0 {
        run_at_index(this, start - 1).map(|(_, set)| set)
    } else if total > 0 {
        run_at_index(this, 0).map(|(_, set)| set)
    } else {
        None
    }
    .unwrap_or_else(AttributeSet::empty);
    let added_len = string::units_len(with);
    let backing = backing_string(this);
    string::replace_units_in_place(backing, start, end, with);
    let inserted = if added_len == 0 {
        Vec::new()
    } else {
        vec![(added_len, inherited)]
    };
    splice_stored_runs(this, start, end, inserted, added_len);
}

extern "C" fn mutable_string(this: Id, _: Sel) -> Id {
    backing_mutable_string(this)
}

extern "C" fn attributed_substring(this: Id, _: Sel, range: Range) -> Id {
    let Some((start, end)) = checked_range(this, "NSAttributedString attributedSubstringFromRange:", range) else {
        return 0;
    };
    let slice = string::slice_units(backing_string(this), start, end);
    let runs = slice_stored_runs(this, start, end);
    let copy = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    save_units_and_runs(copy, slice, runs);
    counted::autorelease(copy)
}

extern "C" fn enumerate_attributes(this: Id, _: Sel, range: Range, options: usize, block: usize) {
    let Some((start, end)) = checked_range(
        this,
        "NSAttributedString enumerateAttributesInRange:options:usingBlock:",
        range,
    ) else {
        return;
    };
    if block == 0 || start >= end {
        return;
    }
    let sliced = slice_stored_runs(this, start, end);
    let mut entries = Vec::with_capacity(sliced.len());
    let mut cursor = start;
    for (run_length, set) in sliced {
        entries.push((
            Range {
                location: cursor,
                length: run_length,
            },
            set,
        ));
        cursor += run_length;
    }
    if options & ENUMERATION_REVERSE != 0 {
        entries.reverse();
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (run_range, set) in entries {
        invoke(block, set.handed_out_dictionary(), run_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn enumerate_attribute(this: Id, _: Sel, name: Id, range: Range, options: usize, block: usize) {
    let Some((start, end)) = checked_range(
        this,
        "NSAttributedString enumerateAttribute:inRange:options:usingBlock:",
        range,
    ) else {
        return;
    };
    if block == 0 || start >= end {
        return;
    }
    let key = string::get(name);
    let sliced = slice_stored_runs(this, start, end);
    let mut entries: Vec<(Range, Id, Vec<AttributeSet>)> = Vec::new();
    let mut cursor = start;
    for (run_length, set) in sliced {
        let value = set.lookup(&key).unwrap_or(0);
        if let Some(last) = entries.last_mut() {
            if values_equal(last.1, value) {
                last.0.length += run_length;
                last.2.push(set);
                cursor += run_length;
                continue;
            }
        }
        entries.push((
            Range {
                location: cursor,
                length: run_length,
            },
            value,
            vec![set],
        ));
        cursor += run_length;
    }
    if options & ENUMERATION_REVERSE != 0 {
        entries.reverse();
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for (run_range, value, _keep) in entries {
        invoke(block, value, run_range, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
