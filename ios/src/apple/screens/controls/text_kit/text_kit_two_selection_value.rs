//! TextKit 2 `NSTextSelection` value class.
//!
//! Used by `super::register` and `super::text_kit_two_selection`. Stores text ranges, affinity,
//! granularity, logical/visual flags, anchor offset, secondary location, and typing attributes.
//!
//! Uses `super::text_kit_two_content`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, selection creation helpers, and `NSTextSelection` methods.

use super::text_kit_two_content::{location_offset, make_text_range, text_range_offsets};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
pub(super) const AFFINITY_UPSTREAM: isize = 0;
pub(super) const AFFINITY_DOWNSTREAM: isize = 1;

/// Registers `NSTextSelection`.
pub(super) fn register() {
    let selection = define_class("NSTextSelection", "NSObject", INSTANCE_SIZE);
    methods(
        selection,
        &[
            ("initWithRanges:affinity:granularity:", selection_init_ranges as usize),
            ("initWithRange:affinity:granularity:", selection_init_range as usize),
            ("initWithLocation:affinity:", selection_init_location as usize),
            ("textRanges", selection_ranges as usize),
            ("granularity", selection_granularity as usize),
            ("affinity", selection_affinity as usize),
            ("isTransient", selection_is_transient as usize),
            ("anchorPositionOffset", selection_anchor_offset as usize),
            ("setAnchorPositionOffset:", selection_set_anchor_offset as usize),
            ("isLogical", selection_is_logical as usize),
            ("setLogical:", selection_set_logical as usize),
            ("secondarySelectionLocation", selection_secondary_location as usize),
            (
                "setSecondarySelectionLocation:",
                selection_set_secondary_location as usize,
            ),
            ("typingAttributes", selection_typing_attributes as usize),
            ("setTypingAttributes:", selection_set_typing_attributes as usize),
            ("textSelectionWithTextRanges:", selection_with_ranges as usize),
        ],
    );
}

/// Reads the `(start, end)` UTF-16 offsets of a selection's first range.
pub(super) fn first_selection_offsets(selection: Id) -> (usize, usize) {
    let ranges = collections::array_items(selection_ranges(selection, 0));
    ranges.first().copied().map_or((0, 0), text_range_offsets)
}

/// Allocates an autoreleased `NSTextSelection` over `[start, end)`.
pub(super) fn make_selection(start: usize, end: usize, affinity: isize, granularity: isize) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("NSTextSelection"));
    counted::autorelease(selection_init_range(
        made,
        0,
        make_text_range(start, end.max(start)),
        affinity,
        granularity,
    ))
}

extern "C" fn selection_init_ranges(this: Id, _: Sel, ranges: Id, affinity: isize, granularity: isize) -> Id {
    let copied = if ranges == 0 {
        collections::array_from(&[])
    } else {
        runtime::send(ranges, "copy", &[])
    };
    property_set_object(this, "tk2SelRanges", copied);
    property_set(this, "tk2SelAffinity", affinity as u64);
    property_set(this, "tk2SelGranularity", granularity as u64);
    property_set(this, "tk2SelLogical", 1);
    this
}

extern "C" fn selection_init_range(this: Id, _: Sel, range: Id, affinity: isize, granularity: isize) -> Id {
    let ranges = if range == 0 {
        collections::array_from(&[])
    } else {
        collections::array_from(&[range])
    };
    selection_init_ranges(this, 0, ranges, affinity, granularity)
}

extern "C" fn selection_init_location(this: Id, _: Sel, location: Id, affinity: isize) -> Id {
    let offset = location_offset(location);
    let range = make_text_range(offset, offset);
    selection_init_range(this, 0, range, affinity, 0)
}

extern "C" fn selection_ranges(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2SelRanges").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn selection_granularity(this: Id, _: Sel) -> isize {
    property_get(this, "tk2SelGranularity").unwrap_or(0) as isize
}

extern "C" fn selection_affinity(this: Id, _: Sel) -> isize {
    property_get(this, "tk2SelAffinity").unwrap_or(AFFINITY_DOWNSTREAM as u64) as isize
}

extern "C" fn selection_is_transient(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn selection_anchor_offset(this: Id, _: Sel) -> f64 {
    property_get(this, "tk2SelAnchorOffset").map_or(0.0, f64::from_bits)
}

extern "C" fn selection_set_anchor_offset(this: Id, _: Sel, value: f64) {
    property_set(this, "tk2SelAnchorOffset", value.to_bits());
}

extern "C" fn selection_is_logical(this: Id, _: Sel) -> bool {
    property_get(this, "tk2SelLogical").unwrap_or(1) != 0
}

extern "C" fn selection_set_logical(this: Id, _: Sel, logical: bool) {
    property_set(this, "tk2SelLogical", u64::from(logical));
}

extern "C" fn selection_secondary_location(this: Id, _: Sel) -> Id {
    property_get(this, "tk2SelSecondary").unwrap_or(0) as Id
}

extern "C" fn selection_set_secondary_location(this: Id, _: Sel, location: Id) {
    property_set_object(this, "tk2SelSecondary", location);
}

extern "C" fn selection_typing_attributes(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2SelTypingAttrs").unwrap_or(0) as Id;
    if stored == 0 {
        collections::dictionary_from(&[])
    } else {
        stored
    }
}

extern "C" fn selection_set_typing_attributes(this: Id, _: Sel, attributes: Id) {
    property_set_object(this, "tk2SelTypingAttrs", attributes);
}

extern "C" fn selection_with_ranges(this: Id, _: Sel, ranges: Id) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("NSTextSelection"));
    counted::autorelease(selection_init_ranges(
        instance,
        0,
        ranges,
        selection_affinity(this, 0),
        selection_granularity(this, 0),
    ))
}
