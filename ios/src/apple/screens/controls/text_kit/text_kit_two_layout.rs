//! TextKit 2 `NSTextLayoutManager` backed by our text layout engine.
//!
//! Used by `super::register`, `super::text_kit_two_lines`, and `super::text_kit_two_selection`.
//! Lays out paragraphs from `NSTextContentStorage` through `graphics::drawing::lay_out` with
//! container padding, line limits, and paragraph spacing, and exposes `NSTextLayoutManager`
//! queries, segments, editing, and rendering attributes.
//!
//! Uses `super::{text_kit_two_content, text_kit_two_fragments, text_kit_two_lines}`,
//! `crate::apple::core_data`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared`, `crate::apple_objects`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: layout cache and container helpers, `register`, `ensure_fragments`,
//! `NSTextLayoutManager` queries/enumeration, and rendering attributes.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::text_kit_two_content::{location_offset, make_location, make_text_range, text_range_offsets};
use super::text_kit_two_fragments::{
    collect_fragment_attachments, fragment_range, layout_fragments, LayoutFragmentRecord,
};
use super::text_kit_two_lines::{build_line_fragment, LineFragmentRecord};
use super::text_kit_two_segments::{
    layout_manager_add_rendering_attribute, layout_manager_enumerate_rendering_attributes,
    layout_manager_enumerate_segments, layout_manager_invalidate_rendering_attributes,
    layout_manager_link_attributes_for, layout_manager_remove_rendering_attribute, layout_manager_replace_attributed,
    layout_manager_replace_elements, layout_manager_set_rendering_attributes,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::Range;
use crate::apple::graphics::drawing::{lay_out, Heights, Rich, Room, Style};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const INSTANCE_SIZE: usize = 8;
pub(super) const DEFAULT_CONTAINER_WIDTH: f64 = 320.0;
pub(super) const DEFAULT_LINE_HEIGHT: f64 = 13.80;
const DEFAULT_PADDING: f64 = 5.0;

#[derive(Clone, Copy)]
struct CachedLayout {
    usage_bounds: Rect,
}

fn layout_cache() -> &'static Mutex<HashMap<Id, CachedLayout>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, CachedLayout>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NSTextLayoutManager` and its TextKit 2 data-source protocols.
pub(super) fn register() {
    let class = define_class("NSTextLayoutManager", "NSObject", INSTANCE_SIZE);
    let data_source = register_empty_protocol("NSTextSelectionDataSource");
    let orientation = register_empty_protocol("NSTextLayoutOrientationProvider");
    runtime::add_protocols(class, &[data_source, orientation]);
    class_methods(
        class,
        &[("linkRenderingAttributes", layout_manager_link_attributes as usize)],
    );
    methods(
        class,
        &[
            ("init", layout_manager_init as usize),
            ("delegate", layout_manager_delegate as usize),
            ("setDelegate:", layout_manager_set_delegate as usize),
            ("textContentManager", layout_manager_content_manager as usize),
            ("replaceTextContentManager:", layout_manager_replace_content as usize),
            ("documentRange", layout_manager_document_range as usize),
            (
                "locationFromLocation:withOffset:",
                layout_manager_location_offset as usize,
            ),
            ("offsetFromLocation:toLocation:", layout_manager_offset_between as usize),
            (
                "baseWritingDirectionAtLocation:",
                layout_manager_writing_direction as usize,
            ),
            ("textLayoutOrientationAtLocation:", layout_manager_orientation as usize),
            ("layoutOrientation", layout_manager_orientation_self as usize),
            ("textContainer", layout_manager_text_container as usize),
            ("setTextContainer:", layout_manager_set_text_container as usize),
            ("usageBoundsForTextContainer", layout_manager_usage_bounds as usize),
            ("usesFontLeading", layout_manager_uses_leading as usize),
            ("setUsesFontLeading:", layout_manager_set_uses_leading as usize),
            (
                "limitsLayoutForSuspiciousContents",
                layout_manager_limits_suspicious as usize,
            ),
            (
                "setLimitsLayoutForSuspiciousContents:",
                layout_manager_set_limits_suspicious as usize,
            ),
            ("usesHyphenation", layout_manager_uses_hyphenation as usize),
            ("setUsesHyphenation:", layout_manager_set_uses_hyphenation as usize),
            (
                "resolvesNaturalAlignmentWithBaseWritingDirection",
                layout_manager_resolves_alignment as usize,
            ),
            (
                "setResolvesNaturalAlignmentWithBaseWritingDirection:",
                layout_manager_set_resolves_alignment as usize,
            ),
            ("layoutQueue", layout_manager_layout_queue as usize),
            ("setLayoutQueue:", layout_manager_set_layout_queue as usize),
            ("textViewportLayoutController", layout_manager_viewport as usize),
            ("textSelections", layout_manager_text_selections as usize),
            ("setTextSelections:", layout_manager_set_text_selections as usize),
            ("textSelectionNavigation", layout_manager_selection_navigation as usize),
            (
                "setTextSelectionNavigation:",
                layout_manager_set_selection_navigation as usize,
            ),
            ("ensureLayoutForRange:", layout_manager_ensure_range as usize),
            ("ensureLayoutForBounds:", layout_manager_ensure_bounds as usize),
            ("invalidateLayoutForRange:", layout_manager_invalidate_range as usize),
            (
                "textLayoutFragmentForPosition:",
                layout_manager_fragment_at_point as usize,
            ),
            (
                "textLayoutFragmentForLocation:",
                layout_manager_fragment_at_location as usize,
            ),
            (
                "enumerateTextLayoutFragmentsFromLocation:options:usingBlock:",
                layout_manager_enumerate_fragments as usize,
            ),
            (
                "enumerateTextSegmentsInRange:type:options:usingBlock:",
                layout_manager_enumerate_segments as usize,
            ),
            (
                "replaceContentsInRange:withTextElements:",
                layout_manager_replace_elements as usize,
            ),
            (
                "replaceContentsInRange:withAttributedString:",
                layout_manager_replace_attributed as usize,
            ),
            (
                "renderingAttributesForLink:atLocation:",
                layout_manager_link_attributes_for as usize,
            ),
            (
                "enumerateRenderingAttributesFromLocation:reverse:usingBlock:",
                layout_manager_enumerate_rendering_attributes as usize,
            ),
            (
                "setRenderingAttributes:forTextRange:",
                layout_manager_set_rendering_attributes as usize,
            ),
            (
                "addRenderingAttribute:value:forTextRange:",
                layout_manager_add_rendering_attribute as usize,
            ),
            (
                "removeRenderingAttribute:forTextRange:",
                layout_manager_remove_rendering_attribute as usize,
            ),
            (
                "invalidateRenderingAttributesForTextRange:",
                layout_manager_invalidate_rendering_attributes as usize,
            ),
        ],
    );
}

pub(super) struct ContainerMetrics {
    pub(super) width: f64,
    pub(super) padding: f64,
    pub(super) max_lines: usize,
    pub(super) line_break: isize,
}

pub(super) fn container_metrics(layout_manager: Id) -> ContainerMetrics {
    let container = layout_manager_text_container(layout_manager, 0);
    if container == 0 {
        return ContainerMetrics {
            width: DEFAULT_CONTAINER_WIDTH,
            padding: DEFAULT_PADDING,
            max_lines: 0,
            line_break: 0,
        };
    }
    let selector = runtime::sel("size");
    let size = match runtime::imp_for(container, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
            method(container, selector)
        }
        None => Size {
            width: DEFAULT_CONTAINER_WIDTH,
            height: 0.0,
        },
    };
    let padding = property_get(container, "lineFragmentPadding").map_or(DEFAULT_PADDING, f64::from_bits);
    let max_lines = property_get(container, "maximumNumberOfLines").unwrap_or(0) as usize;
    let line_break = property_get(container, "lineBreakMode").unwrap_or(0) as isize;
    ContainerMetrics {
        width: if size.width > 1.0 {
            size.width
        } else {
            DEFAULT_CONTAINER_WIDTH
        },
        padding,
        max_lines,
        line_break,
    }
}

/// Ensures layout has been computed for `layout_manager` and returns its fragments.
pub(super) fn ensure_fragments(layout_manager: Id) -> Vec<Id> {
    let content_manager = layout_manager_content_manager(layout_manager, 0);
    if content_manager == 0 {
        return Vec::new();
    }
    let document_range = runtime::send(content_manager, "documentRange", &[]);
    let elements_array = runtime::send(content_manager, "textElementsForRange:", &[document_range]);
    let elements = collections::array_items(elements_array);
    let metrics = container_metrics(layout_manager);
    let content_width = (metrics.width - 2.0 * metrics.padding).max(1.0);
    let uses_leading = layout_manager_uses_leading(layout_manager, 0);

    if elements.is_empty() {
        let usage = Rect::new(metrics.padding, 0.0, 0.0, DEFAULT_LINE_HEIGHT);
        layout_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(layout_manager, CachedLayout { usage_bounds: usage });
        return Vec::new();
    }

    let mut vertical_cursor = 0.0f64;
    let mut min_used_left = f64::INFINITY;
    let mut max_used_right = 0.0f64;
    let mut remaining_lines = metrics.max_lines;
    let mut results = Vec::new();
    let total_elements = elements.len();

    for (index, element) in elements.into_iter().enumerate() {
        if metrics.max_lines > 0 && remaining_lines == 0 {
            break;
        }
        let range = runtime::send(element, "elementRange", &[]);
        let attributed = if runtime::responds(element, "attributedString") {
            runtime::send(element, "attributedString", &[])
        } else {
            0
        };
        let rich = if attributed != 0 {
            Rich::of_attributed(attributed, Style::default())
        } else {
            Rich::plain("", Style::default())
        };
        let units = rich.units.clone();
        let trailing_newline = units.last() == Some(&(b'\n' as u16));
        let mut room = Room::wide(content_width);
        room.heights = Heights::All { gaps: uses_leading };
        if metrics.max_lines > 0 {
            room.lines = remaining_lines;
            room.cuts_last = Some(metrics.line_break);
        }
        let laid = lay_out(&rich, &room);
        let mut laid_lines = laid.lines;
        if metrics.max_lines > 0 {
            remaining_lines = remaining_lines.saturating_sub(laid_lines.len());
        }
        if laid_lines.is_empty() {
            continue;
        }
        let min_left = laid_lines.iter().map(|line| line.left).fold(f64::INFINITY, f64::min);
        let max_right = laid_lines
            .iter()
            .map(|line| line.left + line.width)
            .fold(0.0f64, f64::max);
        let fragment_left = if min_left.is_finite() { min_left } else { 0.0 };
        let fragment_width = (max_right - fragment_left).max(0.0);
        let mut line_objects = Vec::new();
        let mut fragment_height = 0.0f64;
        let last_line_height = laid_lines.last().map_or(DEFAULT_LINE_HEIGHT, |line| line.height);
        let last_line_baseline = laid_lines
            .last()
            .map_or(13.0, |line| (line.baseline - line.top).max(0.0));

        for line in laid_lines.drain(..) {
            let line_bounds = Rect::new(
                (line.left - fragment_left).max(0.0),
                line.top,
                line.width.max(0.0),
                line.height.max(1.0),
            );
            let line_range = Range {
                location: line.units.start,
                length: line.units.len(),
            };
            let glyph_origin = Point {
                x: 0.0,
                y: (line.baseline - line.top).max(0.0),
            };
            fragment_height = fragment_height.max(line.row.0 + line.row.1);
            line_objects.push(build_line_fragment(LineFragmentRecord {
                attributed,
                character_range: line_range,
                typographic_bounds: line_bounds,
                glyph_origin,
                fragment_left,
                laid_line: Some(line),
                units: units.clone(),
            }));
        }

        // Apple appends an empty extra line fragment when the last paragraph ends with '\n'.
        if index + 1 == total_elements && trailing_newline && metrics.max_lines == 0 {
            let extra_y = fragment_height;
            line_objects.push(build_line_fragment(LineFragmentRecord {
                attributed,
                character_range: Range {
                    location: units.len(),
                    length: 0,
                },
                typographic_bounds: Rect::new(0.0, extra_y, 0.0, last_line_height),
                glyph_origin: Point {
                    x: 0.0,
                    y: last_line_baseline,
                },
                fragment_left,
                laid_line: None,
                units: units.clone(),
            }));
            fragment_height += last_line_height;
        }

        let frame = Rect::new(
            metrics.padding + fragment_left,
            vertical_cursor,
            fragment_width,
            fragment_height.max(1.0),
        );
        vertical_cursor += frame.size.height;
        min_used_left = min_used_left.min(frame.origin.x);
        max_used_right = max_used_right.max(frame.origin.x + frame.size.width);

        let element_start = location_offset(runtime::send(range, "location", &[]));
        let attachments = collect_fragment_attachments(layout_manager, attributed, element_start, &line_objects);
        let fragment = runtime::alloc_instance(runtime::class_named("NSTextLayoutFragment"));
        layout_fragments()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                fragment,
                LayoutFragmentRecord {
                    layout_manager,
                    text_element: element,
                    range_in_element: range,
                    frame,
                    lines: line_objects,
                    attachments,
                },
            );
        results.push(counted::autorelease(fragment));
    }

    let used_x = if min_used_left.is_finite() {
        min_used_left
    } else {
        metrics.padding
    };
    let usage = Rect::new(used_x, 0.0, (max_used_right - used_x).max(0.0), vertical_cursor);
    layout_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(layout_manager, CachedLayout { usage_bounds: usage });
    results
}

pub(super) extern "C" fn layout_manager_content_manager(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ContentManager").unwrap_or(0) as Id
}

pub(super) extern "C" fn layout_manager_usage_bounds(this: Id, _: Sel) -> Rect {
    layout_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(Rect::default(), |cached| cached.usage_bounds)
}

extern "C" fn layout_manager_document_range(this: Id, _: Sel) -> Id {
    let content = layout_manager_content_manager(this, 0);
    if content != 0 {
        runtime::send(content, "documentRange", &[])
    } else {
        make_text_range(0, 0)
    }
}

extern "C" fn layout_manager_location_offset(this: Id, _: Sel, location: Id, delta: isize) -> Id {
    let content = layout_manager_content_manager(this, 0);
    if content != 0 {
        runtime::send(content, "locationFromLocation:withOffset:", &[location, delta as usize])
    } else {
        0
    }
}

extern "C" fn layout_manager_offset_between(this: Id, _: Sel, from: Id, to: Id) -> isize {
    let content = layout_manager_content_manager(this, 0);
    if content != 0 {
        runtime::send(content, "offsetFromLocation:toLocation:", &[from, to]) as isize
    } else {
        0
    }
}

extern "C" fn layout_manager_writing_direction(_this: Id, _: Sel, _location: Id) -> isize {
    0
}

extern "C" fn layout_manager_orientation(_this: Id, _: Sel, _location: Id) -> isize {
    0
}

extern "C" fn layout_manager_orientation_self(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn layout_manager_link_attributes(_class: Class, _: Sel) -> Id {
    collections::dictionary_from(&[])
}

extern "C" fn layout_manager_init(this: Id, _: Sel) -> Id {
    property_set(this, "tk2UsesLeading", 1);
    property_set(this, "tk2LimitsSuspicious", 0);
    this
}

extern "C" fn layout_manager_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "tk2LMDelegate").unwrap_or(0) as Id
}

extern "C" fn layout_manager_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "tk2LMDelegate", delegate as u64);
}

extern "C" fn layout_manager_replace_content(this: Id, _: Sel, content_manager: Id) {
    property_set(this, "tk2ContentManager", content_manager as u64);
    if content_manager != 0 {
        runtime::send(content_manager, "addTextLayoutManager:", &[this]);
    }
}

pub(super) extern "C" fn layout_manager_text_container(this: Id, _: Sel) -> Id {
    property_get(this, "tk2TextContainer").unwrap_or(0) as Id
}

extern "C" fn layout_manager_set_text_container(this: Id, _: Sel, container: Id) {
    property_set_object(this, "tk2TextContainer", container);
    if container != 0 {
        property_set(container, "tk2ContainerLM", this as u64);
    }
}

extern "C" fn layout_manager_uses_leading(this: Id, _: Sel) -> bool {
    property_get(this, "tk2UsesLeading").unwrap_or(1) != 0
}

extern "C" fn layout_manager_set_uses_leading(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2UsesLeading", u64::from(value));
}

extern "C" fn layout_manager_limits_suspicious(this: Id, _: Sel) -> bool {
    property_get(this, "tk2LimitsSuspicious").unwrap_or(0) != 0
}

extern "C" fn layout_manager_set_limits_suspicious(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2LimitsSuspicious", u64::from(value));
}

extern "C" fn layout_manager_uses_hyphenation(this: Id, _: Sel) -> bool {
    property_get(this, "tk2UsesHyphenation").unwrap_or(0) != 0
}

extern "C" fn layout_manager_set_uses_hyphenation(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2UsesHyphenation", u64::from(value));
}

extern "C" fn layout_manager_resolves_alignment(this: Id, _: Sel) -> bool {
    property_get(this, "tk2ResolvesAlign").unwrap_or(1) != 0
}

extern "C" fn layout_manager_set_resolves_alignment(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2ResolvesAlign", u64::from(value));
}

extern "C" fn layout_manager_layout_queue(this: Id, _: Sel) -> Id {
    property_get(this, "tk2LMLayoutQueue").unwrap_or(0) as Id
}

extern "C" fn layout_manager_set_layout_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, "tk2LMLayoutQueue", queue);
}

extern "C" fn layout_manager_viewport(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2ViewportController").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let controller = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSTextViewportLayoutController")),
        "initWithTextLayoutManager:",
        &[this],
    );
    property_set_object(this, "tk2ViewportController", controller);
    counted::release(controller);
    property_get(this, "tk2ViewportController").unwrap_or(0) as Id
}

extern "C" fn layout_manager_text_selections(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2Selections").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn layout_manager_set_text_selections(this: Id, _: Sel, selections: Id) {
    property_set_object(this, "tk2Selections", selections);
}

extern "C" fn layout_manager_selection_navigation(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2SelectionNav").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let navigation = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSTextSelectionNavigation")),
        "initWithDataSource:",
        &[this],
    );
    property_set_object(this, "tk2SelectionNav", navigation);
    counted::release(navigation);
    property_get(this, "tk2SelectionNav").unwrap_or(0) as Id
}

extern "C" fn layout_manager_set_selection_navigation(this: Id, _: Sel, navigation: Id) {
    property_set_object(this, "tk2SelectionNav", navigation);
}

extern "C" fn layout_manager_ensure_range(this: Id, _: Sel, _range: Id) {
    let _ = ensure_fragments(this);
}

extern "C" fn layout_manager_ensure_bounds(this: Id, _: Sel, _bounds: Rect) {
    let _ = ensure_fragments(this);
}

extern "C" fn layout_manager_invalidate_range(this: Id, _: Sel, _range: Id) {
    layout_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&this);
}

extern "C" fn layout_manager_fragment_at_point(this: Id, _: Sel, point: Point) -> Id {
    let fragments = ensure_fragments(this);
    if fragments.is_empty() {
        return 0;
    }
    let table = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if point.y < 0.0 {
        return fragments[0];
    }
    for &fragment in &fragments {
        if let Some(record) = table.get(&fragment) {
            if point.y >= record.frame.origin.y && point.y < record.frame.origin.y + record.frame.size.height {
                return fragment;
            }
        }
    }
    0
}

extern "C" fn layout_manager_fragment_at_location(this: Id, _: Sel, location: Id) -> Id {
    let offset = location_offset(location);
    let fragments = ensure_fragments(this);
    let table = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for &fragment in &fragments {
        if let Some(record) = table.get(&fragment) {
            let (start, end) = text_range_offsets(record.range_in_element);
            if offset >= start && (offset < end || offset == start) {
                return fragment;
            }
        }
    }
    fragments.last().copied().unwrap_or(0)
}

extern "C" fn layout_manager_enumerate_fragments(this: Id, _: Sel, location: Id, options: usize, block: usize) -> Id {
    if block == 0 {
        return 0;
    }
    let reverse = options & 1 != 0;
    let start_offset = location_offset(location);
    let fragments = ensure_fragments(this);
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut last_location = location;
    let ordered: Vec<Id> = if reverse {
        fragments.into_iter().rev().collect()
    } else {
        fragments
    };
    for fragment in ordered {
        let range = fragment_range(fragment, 0);
        let (start, end) = text_range_offsets(range);
        if location != 0 && !reverse && end < start_offset {
            continue;
        }
        if location != 0 && reverse && start > start_offset {
            continue;
        }
        last_location = make_location(if reverse { start } else { end });
        if !invoke(block, fragment) {
            break;
        }
    }
    last_location
}
