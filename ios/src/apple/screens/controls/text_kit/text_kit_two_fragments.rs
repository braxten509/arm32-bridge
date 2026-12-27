//! TextKit 2 `NSTextLayoutFragment` storage, metrics, line lookup, and drawing.
//!
//! Used by `super::register` and `super::text_kit_two_layout`. Holds laid-out fragment records
//! created by `NSTextLayoutManager`, resolves line fragments by vertical offset or location, and
//! draws each line into a `CGContext`.
//!
//! Uses `super::{text_kit_two_content, text_kit_two_lines}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `LayoutFragmentRecord` table, `register`, and `NSTextLayoutFragment`
//! methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::text_kit_two_blocks::make_attachment_provider;
use super::text_kit_two_content::{location_offset, make_location};
use super::text_kit_two_layout::{ensure_fragments, DEFAULT_CONTAINER_WIDTH, DEFAULT_LINE_HEIGHT};
use super::text_kit_two_lines::{
    line_character_range, line_draw_at_point, line_location_for_character, line_typographic_bounds,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{set_frame, Insets};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Stored layout state for an `NSTextLayoutFragment`.
pub(super) struct LayoutFragmentRecord {
    pub(super) layout_manager: Id,
    pub(super) text_element: Id,
    pub(super) range_in_element: Id,
    pub(super) frame: Rect,
    pub(super) lines: Vec<Id>,
    pub(super) attachments: Vec<(usize, Id, Rect)>,
}

/// Shared table mapping `NSTextLayoutFragment` instances to their laid-out records.
pub(super) fn layout_fragments() -> &'static Mutex<HashMap<Id, LayoutFragmentRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, LayoutFragmentRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mounted_attachment_views() -> &'static Mutex<HashMap<Id, Vec<Id>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<Id>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NSTextLayoutFragment`.
pub(super) fn register() {
    let fragment = define_class("NSTextLayoutFragment", "NSObject", INSTANCE_SIZE);
    methods(
        fragment,
        &[
            ("initWithTextElement:range:", fragment_init as usize),
            ("textLayoutManager", fragment_layout_manager as usize),
            ("textElement", fragment_element as usize),
            ("rangeInElement", fragment_range as usize),
            ("textLineFragments", fragment_line_fragments as usize),
            (
                "textLineFragmentForVerticalOffset:requiresExactMatch:",
                fragment_line_for_vertical_offset as usize,
            ),
            (
                "textLineFragmentForTextLocation:isUpstreamAffinity:",
                fragment_line_for_location as usize,
            ),
            ("layoutQueue", fragment_layout_queue as usize),
            ("setLayoutQueue:", fragment_set_layout_queue as usize),
            ("state", fragment_state as usize),
            ("layoutFragmentFrame", fragment_frame as usize),
            ("renderingSurfaceBounds", fragment_surface_bounds as usize),
            ("leadingPadding", fragment_zero_metric as usize),
            ("trailingPadding", fragment_zero_metric as usize),
            ("topMargin", fragment_zero_metric as usize),
            ("bottomMargin", fragment_zero_metric as usize),
            ("drawAtPoint:inContext:", fragment_draw as usize),
            ("textAttachmentViewProviders", fragment_attachment_providers as usize),
            ("frameForTextAttachmentAtLocation:", fragment_attachment_frame as usize),
        ],
    );
}

extern "C" fn fragment_init(this: Id, _: Sel, element: Id, range: Id) -> Id {
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            this,
            LayoutFragmentRecord {
                layout_manager: 0,
                text_element: element,
                range_in_element: range,
                frame: Rect::new(0.0, 0.0, DEFAULT_CONTAINER_WIDTH, DEFAULT_LINE_HEIGHT),
                lines: Vec::new(),
                attachments: Vec::new(),
            },
        );
    this
}

extern "C" fn fragment_layout_manager(this: Id, _: Sel) -> Id {
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.layout_manager)
}

extern "C" fn fragment_element(this: Id, _: Sel) -> Id {
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.text_element)
}

pub(super) extern "C" fn fragment_range(this: Id, _: Sel) -> Id {
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.range_in_element)
}

extern "C" fn fragment_line_fragments(this: Id, _: Sel) -> Id {
    let lines = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.lines.clone())
        .unwrap_or_default();
    collections::array_from(&lines)
}

extern "C" fn fragment_line_for_vertical_offset(this: Id, _: Sel, offset: f64, _exact: bool) -> Id {
    let lines = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.lines.clone())
        .unwrap_or_default();
    for &line in &lines {
        let bounds = line_typographic_bounds(line, 0);
        if offset >= bounds.origin.y && offset <= bounds.origin.y + bounds.size.height {
            return line;
        }
    }
    lines.last().copied().unwrap_or(0)
}

extern "C" fn fragment_line_for_location(this: Id, _: Sel, location: Id, _upstream: bool) -> Id {
    let offset = location_offset(location);
    let lines = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.lines.clone())
        .unwrap_or_default();
    for &line in &lines {
        let range = line_character_range(line, 0);
        if offset >= range.location && offset <= range.location + range.length {
            return line;
        }
    }
    lines.first().copied().unwrap_or(0)
}

extern "C" fn fragment_layout_queue(this: Id, _: Sel) -> Id {
    property_get(this, "tk2FragQueue").unwrap_or(0) as Id
}

extern "C" fn fragment_set_layout_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, "tk2FragQueue", queue);
}

extern "C" fn fragment_state(_this: Id, _: Sel) -> usize {
    3
}

pub(super) extern "C" fn fragment_frame(this: Id, _: Sel) -> Rect {
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(Rect::default(), |record| record.frame)
}

extern "C" fn fragment_surface_bounds(this: Id, _: Sel) -> Rect {
    let frame = fragment_frame(this, 0);
    Rect::new(0.0, 0.0, frame.size.width, frame.size.height)
}

extern "C" fn fragment_zero_metric(_this: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn fragment_attachment_frame(this: Id, _: Sel, location: Id) -> Rect {
    let target = location_offset(location);
    layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| {
            record
                .attachments
                .iter()
                .find(|(offset, _, _)| *offset == target)
                .map(|(_, _, frame)| *frame)
        })
        .unwrap_or_default()
}

extern "C" fn fragment_attachment_providers(this: Id, _: Sel) -> Id {
    let providers: Vec<Id> = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.attachments.iter().map(|(_, provider, _)| *provider).collect())
        .unwrap_or_default();
    collections::array_from(&providers)
}

/// Scans `attributed` for `NSAttachment` runs and builds providers positioned inside `lines`.
pub(super) fn collect_fragment_attachments(
    layout_manager: Id,
    attributed: Id,
    element_start: usize,
    lines: &[Id],
) -> Vec<(usize, Id, Rect)> {
    if attributed == 0 {
        return Vec::new();
    }
    let total = runtime::send(attributed, "length", &[]);
    if total == 0 {
        return Vec::new();
    }
    let parent_view = property_get(layout_manager, "tk2OwnerTextView").unwrap_or(0) as Id;
    let key = counted::autorelease(string::make("NSAttachment"));
    let mut found = Vec::new();
    let mut cursor = 0usize;
    while cursor < total {
        let mut effective = Range { location: 0, length: 0 };
        let attachment = runtime::send(
            attributed,
            "attribute:atIndex:effectiveRange:",
            &[key, cursor, (&mut effective as *mut Range) as usize],
        );
        let run_end = (effective.location + effective.length).clamp(cursor + 1, total);
        if attachment != 0 {
            for local in cursor..run_end {
                let doc_offset = element_start + local;
                let location = make_location(doc_offset);
                let provider = make_attachment_provider(attachment, parent_view, layout_manager, location);
                if provider == 0 {
                    continue;
                }
                let mut rect = Rect::new(0.0, 0.0, 20.0, 20.0);
                for &line in lines {
                    let line_range = line_character_range(line, 0);
                    if local >= line_range.location && local <= line_range.location + line_range.length {
                        let origin = line_location_for_character(line, 0, local);
                        let bounds = line_typographic_bounds(line, 0);
                        rect.origin = Point {
                            x: bounds.origin.x + origin.x,
                            y: bounds.origin.y,
                        };
                        break;
                    }
                }
                let att_bounds: Rect = if runtime::responds(attachment, "bounds") {
                    ask(attachment, "bounds")
                } else {
                    Rect::default()
                };
                if att_bounds.size.width > 0.0 && att_bounds.size.height > 0.0 {
                    rect.size = att_bounds.size;
                } else if runtime::responds(provider, "view") {
                    let view = runtime::send(provider, "view", &[]);
                    if view != 0 && runtime::responds(view, "bounds") {
                        let view_bounds: Rect = ask(view, "bounds");
                        if view_bounds.size.width > 0.0 && view_bounds.size.height > 0.0 {
                            rect.size = view_bounds.size;
                        }
                    }
                }
                found.push((doc_offset, provider, rect));
            }
        }
        cursor = run_end;
    }
    found
}

/// Mounts, repositions, and cleans up `NSTextAttachmentViewProvider` subviews inside `text_view`.
pub(super) fn sync_attachment_views(text_view: Id) {
    if text_view == 0 {
        return;
    }
    let disabled = property_get(text_view, "tk2Disabled").unwrap_or(0) != 0;
    let layout_manager = if disabled {
        0
    } else {
        runtime::send(text_view, "textLayoutManager", &[])
    };
    let mut desired_views: Vec<Id> = Vec::new();
    if layout_manager != 0 {
        property_set_object(layout_manager, "tk2OwnerTextView", 0);
        crate::apple::shared::properties::property_set(layout_manager, "tk2OwnerTextView", text_view as u64);
        let insets: Insets = if runtime::responds(text_view, "textContainerInset") {
            ask(text_view, "textContainerInset")
        } else {
            Insets::default()
        };
        let fragments = ensure_fragments(layout_manager);
        for fragment in fragments {
            let (frag_frame, attachments) = layout_fragments()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&fragment)
                .map(|record| (record.frame, record.attachments.clone()))
                .unwrap_or((Rect::default(), Vec::new()));
            for (_, provider, attach_rect) in attachments {
                let view = runtime::send(provider, "view", &[]);
                if view == 0 {
                    continue;
                }
                let placed = Rect::new(
                    insets.left + frag_frame.origin.x + attach_rect.origin.x,
                    insets.top + frag_frame.origin.y + attach_rect.origin.y,
                    attach_rect.size.width,
                    attach_rect.size.height,
                );
                set_frame(view, placed);
                if runtime::send(view, "superview", &[]) != text_view {
                    runtime::send(text_view, "addSubview:", &[view]);
                }
                desired_views.push(view);
            }
        }
    }
    let removed: Vec<Id> = {
        let mut table = mounted_attachment_views()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = table.remove(&text_view).unwrap_or_default();
        if !desired_views.is_empty() {
            table.insert(text_view, desired_views.clone());
        }
        previous
            .into_iter()
            .filter(|view| !desired_views.contains(view))
            .collect()
    };
    for old_view in removed {
        if runtime::send(old_view, "superview", &[]) == text_view {
            runtime::send(old_view, "removeFromSuperview", &[]);
        }
    }
}

/// Removes all mounted attachment subviews when a `UITextView` is deallocated.
pub(super) fn forget_attachment_views(text_view: Id) {
    let removed = mounted_attachment_views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&text_view)
        .unwrap_or_default();
    for old_view in removed {
        if runtime::send(old_view, "superview", &[]) == text_view {
            runtime::send(old_view, "removeFromSuperview", &[]);
        }
    }
}

extern "C" fn fragment_draw(this: Id, _: Sel, point: Point, context_id: Id) {
    let lines = layout_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.lines.clone())
        .unwrap_or_default();
    for line in lines {
        let bounds = line_typographic_bounds(line, 0);
        line_draw_at_point(
            line,
            0,
            Point {
                x: point.x + bounds.origin.x,
                y: point.y + bounds.origin.y,
            },
            context_id,
        );
    }
}
