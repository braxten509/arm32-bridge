//! TextKit 2 line fragments, viewport layout controller, and `UITextView` / `NSLayoutManager` hooks.
//!
//! Used by `super::register` and `super::text_kit_two_layout`. Implements `NSTextLineFragment`
//! using `Line::letters` and `letter_at` for exact glyph metrics and drawing, drives
//! `NSTextViewportLayoutController`, and registers `NSLayoutManager` and `UITextView` hooks.
//!
//! Uses `super::{text_kit_two_content, text_kit_two_layout}`, `crate::apple::core_data`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: line fragment table and caret helpers, `register`, `NSTextLineFragment`,
//! `NSTextViewportLayoutController`, and `NSLayoutManager` / `UITextView` hooks.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::text_kit_two_content::make_text_range;
use super::text_kit_two_layout::{
    ensure_fragments, layout_manager_content_manager, layout_manager_usage_bounds, DEFAULT_LINE_HEIGHT,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::Range;
use crate::apple::graphics::drawing::{draw_lines_in, lay_out, letter_at, Letter, Line, Rich, Room, Style};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Stored layout state for one `NSTextLineFragment`.
#[derive(Clone)]
pub(super) struct LineFragmentRecord {
    pub(super) attributed: Id,
    pub(super) character_range: Range,
    pub(super) typographic_bounds: Rect,
    pub(super) glyph_origin: Point,
    pub(super) fragment_left: f64,
    pub(super) laid_line: Option<Line>,
    pub(super) units: Vec<u16>,
}

fn line_fragments() -> &'static Mutex<HashMap<Id, LineFragmentRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, LineFragmentRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_line_fragment(object: Id) {
    let removed = line_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(record) = removed {
        counted::release(record.attributed);
    }
}

/// Allocates an autoreleased `NSTextLineFragment` for a laid-out line.
pub(super) fn build_line_fragment(record: LineFragmentRecord) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("NSTextLineFragment"));
    counted::keep(record.attributed);
    let old = line_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(instance, record);
    if let Some(previous) = old {
        counted::release(previous.attributed);
    }
    counted::autorelease(instance)
}

/// Reads the stored record of an `NSTextLineFragment`.
pub(super) fn line_record(line: Id) -> Option<LineFragmentRecord> {
    line_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&line)
        .cloned()
}

/// Computes the visual letters of a line fragment in line-local coordinates.
pub(super) fn line_letters(record: &LineFragmentRecord) -> Vec<Letter> {
    let Some(line) = &record.laid_line else {
        return Vec::new();
    };
    let mut letters = line.letters(&record.units);
    let shift = record.fragment_left + record.typographic_bounds.origin.x;
    for letter in &mut letters {
        letter.left -= shift;
        letter.right -= shift;
    }
    letters
}

/// Returns whether a line fragment's primary direction is right-to-left.
pub(super) fn line_is_rtl(record: &LineFragmentRecord) -> bool {
    line_letters(record).first().is_some_and(|letter| letter.backward)
}

/// Registers `NSTextLineFragment`, `NSTextViewportLayoutController`, and text-view hooks.
pub(super) fn register() {
    runtime::on_object_finished(forget_line_fragment);
    let line = define_class("NSTextLineFragment", "NSObject", INSTANCE_SIZE);
    methods(
        line,
        &[
            ("initWithAttributedString:range:", line_init_attributed as usize),
            ("initWithString:attributes:range:", line_init_string as usize),
            ("attributedString", line_attributed as usize),
            ("characterRange", line_character_range as usize),
            ("typographicBounds", line_typographic_bounds as usize),
            ("glyphOrigin", line_glyph_origin as usize),
            ("drawAtPoint:inContext:", line_draw_at_point as usize),
            ("locationForCharacterAtIndex:", line_location_for_character as usize),
            ("characterIndexForPoint:", line_character_index_for_point as usize),
            (
                "fractionOfDistanceThroughGlyphForPoint:",
                line_fraction_for_point as usize,
            ),
        ],
    );

    let controller = define_class("NSTextViewportLayoutController", "NSObject", INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("initWithTextLayoutManager:", viewport_init as usize),
            ("delegate", viewport_delegate as usize),
            ("setDelegate:", viewport_set_delegate as usize),
            ("textLayoutManager", viewport_layout_manager as usize),
            ("viewportBounds", viewport_bounds as usize),
            ("viewportRange", viewport_range as usize),
            ("layoutViewport", viewport_layout as usize),
            ("relocateViewportToTextLocation:", viewport_relocate as usize),
            ("adjustViewportByVerticalOffset:", viewport_adjust as usize),
        ],
    );

    register_legacy_and_text_view();
}

fn register_legacy_and_text_view() {
    let legacy = runtime::class_named("NSLayoutManager");
    if legacy != 0 {
        methods(
            legacy,
            &[
                ("setAttachmentSize:forGlyphRange:", ignore_legacy as usize),
                ("setDrawsOutsideLineFragment:forGlyphAtIndex:", ignore_legacy as usize),
                ("setNotShownAttribute:forGlyphAtIndex:", ignore_legacy as usize),
                ("setTextContainer:forGlyphRange:", ignore_legacy as usize),
                (
                    "setGlyphs:properties:characterIndexes:font:forGlyphRange:",
                    ignore_legacy as usize,
                ),
                (
                    "showCGGlyphs:positions:count:font:matrix:attributes:inContext:",
                    ignore_legacy as usize,
                ),
                (
                    "showCGGlyphs:positions:count:font:textMatrix:attributes:inContext:",
                    ignore_legacy as usize,
                ),
                (
                    "underlineGlyphRange:underlineType:lineFragmentRect:lineFragmentGlyphRange:containerOrigin:",
                    ignore_legacy as usize,
                ),
                (
                    "drawUnderlineForGlyphRange:underlineType:baselineOffset:lineFragmentRect:lineFragmentGlyphRange:containerOrigin:",
                    ignore_legacy as usize,
                ),
                (
                    "strikethroughGlyphRange:strikethroughType:lineFragmentRect:lineFragmentGlyphRange:containerOrigin:",
                    ignore_legacy as usize,
                ),
                (
                    "drawStrikethroughForGlyphRange:strikethroughType:baselineOffset:lineFragmentRect:lineFragmentGlyphRange:containerOrigin:",
                    ignore_legacy as usize,
                ),
            ],
        );
    }

    let text_view = runtime::class_named("UITextView");
    if text_view != 0 {
        class_methods(
            text_view,
            &[(
                "textViewUsingTextLayoutManager:",
                text_view_using_layout_manager as usize,
            )],
        );
        methods(
            text_view,
            &[
                ("textLayoutManager", text_view_layout_manager as usize),
                ("textHighlightAttributes", text_view_highlight_attributes as usize),
                (
                    "setTextHighlightAttributes:",
                    text_view_set_highlight_attributes as usize,
                ),
                ("selectedRanges", text_view_selected_ranges as usize),
                ("setSelectedRanges:", text_view_set_selected_ranges as usize),
                ("writingToolsCoordinator", return_nil as usize),
                ("subclassForWritingToolsCoordinator", return_nil as usize),
                (
                    "drawTextHighlightBackgroundForTextRange:origin:",
                    ignore_legacy as usize,
                ),
                (
                    "registerTextAttachmentViewProviderReusePolicy:forTextAttachmentViewProviderType:",
                    ignore_legacy as usize,
                ),
                (
                    "viewportBoundsForTextViewportLayoutController:",
                    text_view_viewport_bounds as usize,
                ),
                ("textViewportLayoutControllerWillLayout:", ignore_legacy as usize),
                ("textViewportLayoutControllerDidLayout:", ignore_legacy as usize),
                (
                    "textViewportLayoutController:configureRenderingSurfaceForTextLayoutFragment:",
                    ignore_legacy as usize,
                ),
                (
                    "textViewportLayoutControllerReceivedSetNeedsLayout:",
                    ignore_legacy as usize,
                ),
            ],
        );
    }
}

extern "C" fn ignore_legacy(_this: Id, _: Sel) {}

extern "C" fn return_nil(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn line_init_attributed(this: Id, _: Sel, attributed: Id, range: Range) -> Id {
    let rich = if attributed != 0 {
        Rich::of_attributed(attributed, Style::default())
    } else {
        Rich::plain("", Style::default())
    };
    let units = rich.units.clone();
    let room = Room::wide(f64::INFINITY);
    let laid = lay_out(&rich, &room);
    let first_line = laid.lines.into_iter().next();
    let (bounds, origin) = match &first_line {
        Some(line) => (
            Rect::new(0.0, 0.0, line.width.max(0.0), line.height.max(DEFAULT_LINE_HEIGHT)),
            Point {
                x: 0.0,
                y: (line.baseline - line.top).max(0.0),
            },
        ),
        None => (Rect::new(0.0, 0.0, 0.0, DEFAULT_LINE_HEIGHT), Point { x: 0.0, y: 13.0 }),
    };
    counted::keep(attributed);
    let previous = line_fragments()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            this,
            LineFragmentRecord {
                attributed,
                character_range: range,
                typographic_bounds: bounds,
                glyph_origin: origin,
                fragment_left: 0.0,
                laid_line: first_line,
                units,
            },
        );
    if let Some(old) = previous {
        counted::release(old.attributed);
    }
    this
}

extern "C" fn line_init_string(this: Id, _: Sel, text: Id, attributes: Id, range: Range) -> Id {
    let attributed = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSAttributedString")),
        "initWithString:attributes:",
        &[text, attributes],
    );
    let initialized = line_init_attributed(this, 0, attributed, range);
    counted::release(attributed);
    initialized
}

extern "C" fn line_attributed(this: Id, _: Sel) -> Id {
    line_record(this).map_or(0, |record| record.attributed)
}

pub(super) extern "C" fn line_character_range(this: Id, _: Sel) -> Range {
    line_record(this).map_or(Range { location: 0, length: 0 }, |record| record.character_range)
}

pub(super) extern "C" fn line_typographic_bounds(this: Id, _: Sel) -> Rect {
    line_record(this).map_or(Rect::default(), |record| record.typographic_bounds)
}

extern "C" fn line_glyph_origin(this: Id, _: Sel) -> Point {
    line_record(this).map_or(Point::default(), |record| record.glyph_origin)
}

pub(super) extern "C" fn line_draw_at_point(this: Id, _: Sel, point: Point, context_id: Id) {
    if context_id == 0 {
        return;
    }
    if let Some(record) = line_record(this) {
        if let Some(line) = record.laid_line {
            draw_lines_in(context_id, &[line], (point.x - record.fragment_left, point.y));
        }
    }
}

pub(super) extern "C" fn line_location_for_character(this: Id, _: Sel, index: usize) -> Point {
    let Some(record) = line_record(this) else {
        return Point::default();
    };
    let letters = line_letters(&record);
    if letters.is_empty() {
        return Point {
            x: 0.0,
            y: record.glyph_origin.y,
        };
    }
    for letter in &letters {
        if index >= letter.units.start && index < letter.units.end {
            return Point {
                x: letter.start().max(0.0),
                y: record.glyph_origin.y,
            };
        }
    }
    let last = &letters[letters.len() - 1];
    let x = if index >= last.units.end {
        last.end()
    } else {
        letters[0].start()
    };
    Point {
        x: x.max(0.0),
        y: record.glyph_origin.y,
    }
}

pub(super) extern "C" fn line_character_index_for_point(this: Id, _: Sel, point: Point) -> usize {
    let Some(record) = line_record(this) else {
        return 0;
    };
    let letters = line_letters(&record);
    let Some((letter_index, _)) = letter_at(&letters, point.x) else {
        return record.character_range.location;
    };
    letters[letter_index].units.start
}

extern "C" fn line_fraction_for_point(this: Id, _: Sel, point: Point) -> f64 {
    let Some(record) = line_record(this) else {
        return 0.0;
    };
    let letters = line_letters(&record);
    let Some((_, fraction)) = letter_at(&letters, point.x) else {
        return 0.0;
    };
    fraction
}

// ----- NSTextViewportLayoutController & UITextView -----

extern "C" fn viewport_init(this: Id, _: Sel, layout_manager: Id) -> Id {
    property_set(this, "tk2ViewportLM", layout_manager as u64);
    this
}

extern "C" fn viewport_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ViewportDelegate").unwrap_or(0) as Id
}

extern "C" fn viewport_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "tk2ViewportDelegate", delegate as u64);
}

extern "C" fn viewport_layout_manager(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ViewportLM").unwrap_or(0) as Id
}

extern "C" fn viewport_bounds(this: Id, _: Sel) -> Rect {
    let delegate = viewport_delegate(this, 0);
    if delegate != 0 && runtime::responds(delegate, "viewportBoundsForTextViewportLayoutController:") {
        let selector = runtime::sel("viewportBoundsForTextViewportLayoutController:");
        if let Some(implementation) = runtime::imp_for(delegate, selector) {
            let method: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(implementation) };
            return method(delegate, selector, this);
        }
    }
    let manager = viewport_layout_manager(this, 0);
    if manager != 0 {
        layout_manager_usage_bounds(manager, 0)
    } else {
        Rect::default()
    }
}

extern "C" fn viewport_range(this: Id, _: Sel) -> Id {
    let manager = viewport_layout_manager(this, 0);
    let content = if manager != 0 {
        layout_manager_content_manager(manager, 0)
    } else {
        0
    };
    if content != 0 {
        runtime::send(content, "documentRange", &[])
    } else {
        make_text_range(0, 0)
    }
}

extern "C" fn viewport_layout(this: Id, _: Sel) {
    let delegate = viewport_delegate(this, 0);
    if delegate != 0 && runtime::responds(delegate, "textViewportLayoutControllerWillLayout:") {
        runtime::send(delegate, "textViewportLayoutControllerWillLayout:", &[this]);
    }
    let manager = viewport_layout_manager(this, 0);
    if manager != 0 {
        let fragments = ensure_fragments(manager);
        if delegate != 0
            && runtime::responds(
                delegate,
                "textViewportLayoutController:configureRenderingSurfaceForTextLayoutFragment:",
            )
        {
            for fragment in fragments {
                runtime::send(
                    delegate,
                    "textViewportLayoutController:configureRenderingSurfaceForTextLayoutFragment:",
                    &[this, fragment],
                );
            }
        }
    }
    if delegate != 0 && runtime::responds(delegate, "textViewportLayoutControllerDidLayout:") {
        runtime::send(delegate, "textViewportLayoutControllerDidLayout:", &[this]);
    }
}

extern "C" fn viewport_relocate(this: Id, _: Sel, _location: Id) -> f64 {
    viewport_layout(this, 0);
    0.0
}

extern "C" fn viewport_adjust(this: Id, _: Sel, _offset: f64) {
    viewport_layout(this, 0);
}

extern "C" fn text_view_using_layout_manager(class: Class, _: Sel, using_layout_manager: bool) -> Id {
    let view = runtime::send(runtime::alloc_instance(class), "init", &[]);
    if !using_layout_manager {
        property_set(view, "tk2Disabled", 1);
    }
    counted::autorelease(view)
}

extern "C" fn text_view_layout_manager(this: Id, _: Sel) -> Id {
    if property_get(this, "tk2Disabled").unwrap_or(0) != 0 {
        return 0;
    }
    let stored = property_get(this, "tk2TextViewLM").unwrap_or(0) as Id;
    if stored != 0 {
        let range = runtime::send(stored, "documentRange", &[]);
        runtime::send(stored, "ensureLayoutForRange:", &[range]);
        return stored;
    }
    let manager = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSTextLayoutManager")),
        "init",
        &[],
    );
    let content = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSTextContentStorage")),
        "init",
        &[],
    );
    let text_store = runtime::send(this, "textStorage", &[]);
    if text_store != 0 {
        runtime::send(content, "setTextStorage:", &[text_store]);
    }
    let container = runtime::send(this, "textContainer", &[]);
    if container != 0 {
        runtime::send(manager, "setTextContainer:", &[container]);
    }
    runtime::send(content, "addTextLayoutManager:", &[manager]);
    property_set_object(this, "tk2TextViewLM", manager);
    property_set_object(this, "tk2TextViewCM", content);
    counted::release(manager);
    counted::release(content);
    let active = property_get(this, "tk2TextViewLM").unwrap_or(0) as Id;
    let range = runtime::send(active, "documentRange", &[]);
    runtime::send(active, "ensureLayoutForRange:", &[range]);
    active
}

extern "C" fn text_view_highlight_attributes(this: Id, _: Sel) -> Id {
    property_get(this, "tk2TVHighlightAttrs").unwrap_or(0) as Id
}

extern "C" fn text_view_set_highlight_attributes(this: Id, _: Sel, attributes: Id) {
    property_set_object(this, "tk2TVHighlightAttrs", attributes);
}

extern "C" fn text_view_selected_ranges(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2TVSelectedRanges").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn text_view_set_selected_ranges(this: Id, _: Sel, ranges: Id) {
    property_set_object(this, "tk2TVSelectedRanges", ranges);
}

extern "C" fn text_view_viewport_bounds(this: Id, _: Sel, _controller: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            method(this, selector)
        }
        None => Rect::default(),
    }
}
