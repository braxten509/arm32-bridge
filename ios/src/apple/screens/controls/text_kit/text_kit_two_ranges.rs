//! TextKit 2 text locations, ranges, elements, paragraphs, and list elements.
//!
//! Used by `super::register` and sibling TextKit 2 modules. Implements the internal
//! `NSTextLocation` offset object plus `NSTextRange`, `NSTextElement`, `NSTextParagraph`, and
//! `NSTextListElement`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: location/range helpers, `register`, `NSTextRange`, and `NSTextElement` /
//! `NSTextParagraph` / `NSTextListElement`.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const LOCATION_CLASS: &str = "GamebridgeTextLocation";
const OFFSET_KEY: &str = "tk2LocationOffset";

/// Allocates an autoreleased `NSTextLocation`-conforming offset object.
pub(super) fn make_location(offset: usize) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named(LOCATION_CLASS));
    property_set(instance, OFFSET_KEY, offset as u64);
    counted::autorelease(instance)
}

/// Reads the UTF-16 offset stored in a text location object.
pub(super) fn location_offset(location: Id) -> usize {
    if location == 0 {
        return 0;
    }
    property_get(location, OFFSET_KEY).unwrap_or(0) as usize
}

/// Allocates an autoreleased `NSTextRange` covering `[start, end)`.
pub(super) fn make_text_range(start: usize, end: usize) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("NSTextRange"));
    let initialized = range_init_locations(instance, 0, make_location(start), make_location(end.max(start)));
    counted::autorelease(initialized)
}

/// Reads `(start, end)` UTF-16 offsets of an `NSTextRange`.
pub(super) fn text_range_offsets(range: Id) -> (usize, usize) {
    if range == 0 {
        return (0, 0);
    }
    let start = location_offset(range_location(range, 0));
    let end = location_offset(range_end_location(range, 0));
    (start, end.max(start))
}

/// Registers TextKit 2 location, range, element, paragraph, and list element classes.
pub(super) fn register() {
    let location = define_class(LOCATION_CLASS, "NSObject", INSTANCE_SIZE);
    let location_protocol = register_empty_protocol("NSTextLocation");
    runtime::add_protocols(location, &[location_protocol]);
    methods(
        location,
        &[
            ("compare:", location_compare as usize),
            ("isEqual:", location_is_equal as usize),
            ("hash", location_hash as usize),
        ],
    );

    let range = define_class("NSTextRange", "NSObject", INSTANCE_SIZE);
    methods(
        range,
        &[
            ("initWithLocation:", range_init_single as usize),
            ("initWithLocation:endLocation:", range_init_locations as usize),
            ("location", range_location as usize),
            ("endLocation", range_end_location as usize),
            ("isEmpty", range_is_empty as usize),
            ("isEqualToTextRange:", range_is_equal_range as usize),
            ("isEqual:", range_is_equal_range as usize),
            ("containsLocation:", range_contains_location as usize),
            ("containsRange:", range_contains_range as usize),
            ("intersectsWithTextRange:", range_intersects as usize),
            ("textRangeByIntersectingWithTextRange:", range_intersect as usize),
            ("textRangeByFormingUnionWithTextRange:", range_union as usize),
        ],
    );

    let element = define_class("NSTextElement", "NSObject", INSTANCE_SIZE);
    methods(
        element,
        &[
            ("initWithTextContentManager:", element_init_manager as usize),
            ("textContentManager", element_manager as usize),
            ("setTextContentManager:", element_set_manager as usize),
            ("elementRange", element_range as usize),
            ("setElementRange:", element_set_range as usize),
            ("childElements", element_children as usize),
            ("parentElement", element_parent as usize),
            ("isRepresentedElement", element_is_represented as usize),
        ],
    );

    let paragraph = define_class("NSTextParagraph", "NSTextElement", INSTANCE_SIZE);
    methods(
        paragraph,
        &[
            ("initWithAttributedString:", paragraph_init as usize),
            ("attributedString", paragraph_attributed as usize),
            ("paragraphContentRange", paragraph_content_range as usize),
            ("paragraphSeparatorRange", paragraph_separator_range as usize),
        ],
    );

    let list_element = define_class("NSTextListElement", "NSTextParagraph", INSTANCE_SIZE);
    class_methods(
        list_element,
        &[
            (
                "textListElementWithContents:markerAttributes:textList:childElements:",
                list_element_with_contents as usize,
            ),
            (
                "textListElementWithChildElements:textList:nestingLevel:",
                list_element_with_children as usize,
            ),
        ],
    );
    methods(
        list_element,
        &[
            (
                "initWithParentElement:textList:contents:markerAttributes:childElements:",
                list_element_init as usize,
            ),
            ("textList", list_element_list as usize),
            ("contents", list_element_contents as usize),
            ("markerAttributes", list_element_marker_attributes as usize),
            ("attributedString", list_element_attributed as usize),
            ("childElements", element_children as usize),
            ("parentElement", element_parent as usize),
        ],
    );
}

extern "C" fn location_compare(this: Id, _: Sel, other: Id) -> isize {
    match location_offset(this).cmp(&location_offset(other)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

extern "C" fn location_is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && location_offset(this) == location_offset(other)
}

extern "C" fn location_hash(this: Id, _: Sel) -> usize {
    location_offset(this)
}

extern "C" fn range_init_single(this: Id, _: Sel, location: Id) -> Id {
    range_init_locations(this, 0, location, location)
}

extern "C" fn range_init_locations(this: Id, _: Sel, start: Id, end: Id) -> Id {
    if start == 0 {
        return 0;
    }
    let resolved_end = if end == 0 { start } else { end };
    if location_compare(resolved_end, 0, start) < 0 {
        return 0;
    }
    property_set_object(this, "tk2RangeStart", start);
    property_set_object(this, "tk2RangeEnd", resolved_end);
    this
}

pub(super) extern "C" fn range_location(this: Id, _: Sel) -> Id {
    property_get(this, "tk2RangeStart").unwrap_or(0) as Id
}

pub(super) extern "C" fn range_end_location(this: Id, _: Sel) -> Id {
    property_get(this, "tk2RangeEnd").unwrap_or(0) as Id
}

extern "C" fn range_is_empty(this: Id, _: Sel) -> bool {
    let (start, end) = text_range_offsets(this);
    start == end
}

extern "C" fn range_is_equal_range(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && text_range_offsets(this) == text_range_offsets(other)
}

extern "C" fn range_contains_location(this: Id, _: Sel, location: Id) -> bool {
    let (start, end) = text_range_offsets(this);
    let offset = location_offset(location);
    offset >= start && (offset < end || (start == end && offset == start))
}

extern "C" fn range_contains_range(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let (start, end) = text_range_offsets(this);
    let (other_start, other_end) = text_range_offsets(other);
    other_start >= start && other_end <= end
}

extern "C" fn range_intersects(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let (start, end) = text_range_offsets(this);
    let (other_start, other_end) = text_range_offsets(other);
    start < other_end && other_start < end
}

extern "C" fn range_intersect(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        return 0;
    }
    let (start, end) = text_range_offsets(this);
    let (other_start, other_end) = text_range_offsets(other);
    let low = start.max(other_start);
    let high = end.min(other_end);
    if low > high {
        return 0;
    }
    make_text_range(low, high)
}

extern "C" fn range_union(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        return this;
    }
    let (start, end) = text_range_offsets(this);
    let (other_start, other_end) = text_range_offsets(other);
    make_text_range(start.min(other_start), end.max(other_end))
}

extern "C" fn element_init_manager(this: Id, _: Sel, manager: Id) -> Id {
    property_set(this, "tk2ElemManager", manager as u64);
    this
}

extern "C" fn element_manager(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ElemManager").unwrap_or(0) as Id
}

pub(super) extern "C" fn element_set_manager(this: Id, _: Sel, manager: Id) {
    property_set(this, "tk2ElemManager", manager as u64);
}

pub(super) extern "C" fn element_range(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ElemRange").unwrap_or(0) as Id
}

pub(super) extern "C" fn element_set_range(this: Id, _: Sel, range: Id) {
    property_set_object(this, "tk2ElemRange", range);
}

extern "C" fn element_children(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2ElemChildren").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn element_parent(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ElemParent").unwrap_or(0) as Id
}

extern "C" fn element_is_represented(this: Id, _: Sel) -> bool {
    element_range(this, 0) != 0
}

extern "C" fn paragraph_init(this: Id, _: Sel, attributed: Id) -> Id {
    let copied = if attributed == 0 {
        0
    } else {
        runtime::send(attributed, "copy", &[])
    };
    property_set_object(this, "tk2ParagraphAttr", copied);
    if copied != 0 {
        counted::release(copied);
    }
    this
}

extern "C" fn paragraph_attributed(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2ParagraphAttr").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "init", &[]))
}

extern "C" fn paragraph_content_range(this: Id, _: Sel) -> Id {
    let full = element_range(this, 0);
    if full == 0 {
        return 0;
    }
    let (start, end) = text_range_offsets(full);
    let text = string::get(runtime::send(paragraph_attributed(this, 0), "string", &[]));
    if text.ends_with('\n') && end > start {
        make_text_range(start, end - 1)
    } else {
        full
    }
}

extern "C" fn paragraph_separator_range(this: Id, _: Sel) -> Id {
    let full = element_range(this, 0);
    if full == 0 {
        return 0;
    }
    let (start, end) = text_range_offsets(full);
    let text = string::get(runtime::send(paragraph_attributed(this, 0), "string", &[]));
    if text.ends_with('\n') && end > start {
        make_text_range(end - 1, end)
    } else {
        make_text_range(end, end)
    }
}

extern "C" fn list_element_init(
    this: Id,
    _: Sel,
    parent: Id,
    text_list: Id,
    contents: Id,
    marker_attributes: Id,
    children: Id,
) -> Id {
    paragraph_init(this, 0, contents);
    property_set(this, "tk2ElemParent", parent as u64);
    property_set_object(this, "tk2ListObject", text_list);
    property_set_object(this, "tk2ListMarkerAttrs", marker_attributes);
    property_set_object(this, "tk2ElemChildren", children);
    this
}

extern "C" fn list_element_with_contents(
    class: Class,
    _: Sel,
    contents: Id,
    marker_attributes: Id,
    text_list: Id,
    children: Id,
) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(list_element_init(
        instance,
        0,
        0,
        text_list,
        contents,
        marker_attributes,
        children,
    ))
}

extern "C" fn list_element_with_children(class: Class, _: Sel, children: Id, text_list: Id, _nesting: usize) -> Id {
    list_element_with_contents(class, 0, 0, 0, text_list, children)
}

extern "C" fn list_element_list(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ListObject").unwrap_or(0) as Id
}

extern "C" fn list_element_contents(this: Id, _: Sel) -> Id {
    paragraph_attributed(this, 0)
}

extern "C" fn list_element_marker_attributes(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ListMarkerAttrs").unwrap_or(0) as Id
}

extern "C" fn list_element_attributed(this: Id, _: Sel) -> Id {
    paragraph_attributed(this, 0)
}
