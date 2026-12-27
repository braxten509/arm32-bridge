//! PDFKit `PDFPage`: wraps a `CGPDFPage` with text extraction, boxes, annotations, and drawing.
//!
//! Used by `super::register` and `super::document`. Extracts text directly from decoded PDF
//! content streams (`Tj`, `TJ`, `'`, `"`), renders pages and thumbnails using Core Graphics PDF
//! drawing, and stores page-local `PDFAnnotation` lists.
//!
//! Uses `super::selection`, `super::super::{context, document, objects, parser}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: page state table, `register`, public helpers (`make_page`, `page_text`),
//! content-stream text extraction, and `PDFPage` Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::search::extract_cg_page_text;
use super::selection::make_selection;
use crate::apple::core_data::string::{self, Range};
use crate::apple::core_data::{collections, data};
use crate::apple::graphics::drawing::context_calls::{
    bitmap_context_create, bitmap_context_create_image, context_concat_ctm, context_restore_gstate,
    context_save_gstate, current_ui_context,
};
use crate::apple::graphics::drawing::pdf::{context, document as cg_document};
use crate::apple::graphics::drawing::{space_create_rgb, uikit_image_from_cg, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const DEFAULT_WIDTH: f64 = 612.0;
const DEFAULT_HEIGHT: f64 = 792.0;

struct PageRecord {
    document: Id,
    cg_page: Id,
    label: String,
    rotation: i32,
    boxes: HashMap<i32, Rect>,
    displays_annotations: bool,
    annotations: Vec<Id>,
    extracted_text: Option<String>,
}

impl Drop for PageRecord {
    fn drop(&mut self) {
        if self.cg_page != 0 {
            counted::release(self.cg_page);
        }
        for &annotation in &self.annotations {
            counted::release(annotation);
        }
    }
}

fn pages() -> &'static Mutex<HashMap<Id, PageRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PageRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PDFPage` and its methods.
pub(super) fn register() {
    let class = define_class("PDFPage", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", page_init as usize),
            ("initWithImage:", page_init_image as usize),
            ("document", page_document as usize),
            ("pageRef", page_ref as usize),
            ("label", page_label as usize),
            ("boundsForBox:", page_bounds_for_box as usize),
            ("setBounds:forBox:", page_set_bounds_for_box as usize),
            ("rotation", page_rotation as usize),
            ("setRotation:", page_set_rotation as usize),
            ("annotations", page_annotations as usize),
            ("displaysAnnotations", page_displays_annotations as usize),
            ("setDisplaysAnnotations:", page_set_displays_annotations as usize),
            ("addAnnotation:", page_add_annotation as usize),
            ("removeAnnotation:", page_remove_annotation as usize),
            ("annotationAtPoint:", page_annotation_at_point as usize),
            ("transformForBox:", page_transform_for_box as usize),
            ("transformContext:forBox:", page_transform_context as usize),
            ("transformContextForBox:", page_transform_context_current as usize),
            ("drawWithBox:", page_draw_current as usize),
            ("drawWithBox:toContext:", page_draw_to_context as usize),
            ("thumbnailOfSize:forBox:", page_thumbnail as usize),
            ("numberOfCharacters", page_char_count as usize),
            ("string", page_string as usize),
            ("attributedString", page_attributed_string as usize),
            ("characterBoundsAtIndex:", page_char_bounds as usize),
            ("characterIndexAtPoint:", page_char_index_at_point as usize),
            ("selectionForRect:", page_selection_for_rect as usize),
            ("selectionForWordAtPoint:", page_selection_for_word as usize),
            ("selectionForLineAtPoint:", page_selection_for_line as usize),
            ("selectionFromPoint:toPoint:", page_selection_points as usize),
            ("selectionForRange:", page_selection_for_range as usize),
            ("dataRepresentation", page_data_representation as usize),
        ],
    );
}

fn clean_up_page(object: Id) {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    runtime::object_finished(object);
}

/// Allocates a `PDFPage` wrapping `cg_page` for `document_id`.
pub(super) fn make_page(document_id: Id, cg_page: Id, zero_index: usize) -> Id {
    let page_object = runtime::alloc_instance(runtime::class_named("PDFPage"));
    if cg_page != 0 {
        counted::retain(cg_page);
    }
    let rotation = if cg_page != 0 {
        cg_document::page_get_rotation_angle(cg_page)
    } else {
        0
    };
    counted::track(page_object, clean_up_page);
    pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        page_object,
        PageRecord {
            document: document_id,
            cg_page,
            label: (zero_index + 1).to_string(),
            rotation,
            boxes: HashMap::new(),
            displays_annotations: true,
            annotations: Vec::new(),
            extracted_text: None,
        },
    );
    page_object
}

/// Updates or zeroes the weak owning `PDFDocument` pointer stored on `page_object`.
pub(super) fn set_page_document(page_object: Id, document_id: Id) {
    if let Some(record) = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&page_object)
    {
        record.document = document_id;
    }
}

/// Returns the current rotation angle in degrees of `page_object`.
pub(super) fn page_rotation_angle(page_object: Id) -> i32 {
    page_rotation(page_object, 0)
}

/// Returns the extracted plain text of `page_object`.
pub(super) fn page_text(page_object: Id) -> String {
    let mut table = pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&page_object) else {
        return String::new();
    };
    if let Some(cached) = &record.extracted_text {
        return cached.clone();
    }
    let extracted = extract_cg_page_text(record.cg_page);
    record.extracted_text = Some(extracted.clone());
    extracted
}

// ----- PDFPage methods -----

extern "C" fn page_init(this: Id, _: Sel) -> Id {
    counted::track(this, clean_up_page);
    pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        this,
        PageRecord {
            document: 0,
            cg_page: 0,
            label: String::from("1"),
            rotation: 0,
            boxes: HashMap::new(),
            displays_annotations: true,
            annotations: Vec::new(),
            extracted_text: Some(String::new()),
        },
    );
    this
}

extern "C" fn page_init_image(this: Id, _: Sel, _image: Id) -> Id {
    page_init(this, 0)
}

extern "C" fn page_document(this: Id, _: Sel) -> Id {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.document)
}

extern "C" fn page_ref(this: Id, _: Sel) -> Id {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.cg_page)
}

extern "C" fn page_label(this: Id, _: Sel) -> Id {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| string::hand_out(&record.label))
}

pub(super) extern "C" fn page_bounds_for_box(this: Id, _: Sel, box_kind: i32) -> Rect {
    let table = pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get(&this) else {
        return Rect::new(0.0, 0.0, DEFAULT_WIDTH, DEFAULT_HEIGHT);
    };
    if let Some(&custom) = record.boxes.get(&box_kind) {
        return custom;
    }
    if record.cg_page != 0 {
        let rect = cg_document::page_get_box_rect(record.cg_page, box_kind);
        if rect.size.width > 0.0 && rect.size.height > 0.0 {
            return rect;
        }
    }
    Rect::new(0.0, 0.0, DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

extern "C" fn page_set_bounds_for_box(this: Id, _: Sel, bounds: Rect, box_kind: i32) {
    let doc = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map(|record| {
            record.boxes.insert(box_kind, bounds);
            record.document
        })
        .unwrap_or(0);
    super::document::mark_document_dirty(doc);
}

extern "C" fn page_rotation(this: Id, _: Sel) -> i32 {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.rotation)
}

extern "C" fn page_set_rotation(this: Id, _: Sel, angle: i32) {
    let normalized = angle.rem_euclid(360);
    let doc = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .map(|record| {
            record.rotation = normalized;
            record.document
        })
        .unwrap_or(0);
    super::document::mark_document_dirty(doc);
}

extern "C" fn page_annotations(this: Id, _: Sel) -> Id {
    let items = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.annotations.clone())
        .unwrap_or_default();
    collections::array_from(&items)
}

extern "C" fn page_displays_annotations(this: Id, _: Sel) -> bool {
    pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_none_or(|record| record.displays_annotations)
}

extern "C" fn page_set_displays_annotations(this: Id, _: Sel, displays: bool) {
    if let Some(record) = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.displays_annotations = displays;
    }
}

extern "C" fn page_add_annotation(this: Id, _: Sel, annotation: Id) {
    if annotation == 0 {
        return;
    }
    let subtype = string::get(runtime::send(annotation, "type", &[]));
    let needs_popup = subtype == "Text" && runtime::send(annotation, "popup", &[]) == 0;
    let popup = if needs_popup {
        let popup_class = runtime::class_named("PDFAnnotation");
        let popup_object = runtime::alloc_instance(popup_class);
        let init_sel = runtime::sel("initWithBounds:forType:withProperties:");
        let initialized = match runtime::imp_for(popup_object, init_sel) {
            Some(implementation) => {
                let init: extern "C" fn(Id, Sel, Rect, Id, Id) -> Id = unsafe { std::mem::transmute(implementation) };
                init(popup_object, init_sel, Rect::default(), string::hand_out("Popup"), 0)
            }
            None => 0,
        };
        if initialized != 0 {
            runtime::send(annotation, "setPopup:", &[initialized]);
        }
        initialized
    } else {
        0
    };
    let added_doc = {
        let mut table = pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&this).and_then(|record| {
            if record.annotations.contains(&annotation) {
                None
            } else {
                counted::keep(annotation);
                record.annotations.push(annotation);
                if popup != 0 {
                    counted::keep(popup);
                    record.annotations.push(popup);
                }
                Some(record.document)
            }
        })
    };
    if popup != 0 {
        counted::release(popup);
    }
    if let Some(doc) = added_doc {
        runtime::send(annotation, "setPage:", &[this]);
        if popup != 0 {
            runtime::send(popup, "setPage:", &[this]);
        }
        super::document::mark_document_dirty(doc);
    }
}

extern "C" fn page_remove_annotation(this: Id, _: Sel, annotation: Id) {
    let companion_popup = if annotation != 0 {
        runtime::send(annotation, "popup", &[])
    } else {
        0
    };
    let removed = {
        let mut table = pages().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&this).and_then(|record| {
            record
                .annotations
                .iter()
                .position(|&item| item == annotation)
                .map(|position| {
                    let main_item = record.annotations.remove(position);
                    let popup_item = if companion_popup != 0 {
                        record
                            .annotations
                            .iter()
                            .position(|&item| item == companion_popup)
                            .map(|popup_index| record.annotations.remove(popup_index))
                    } else {
                        None
                    };
                    (main_item, popup_item, record.document)
                })
        })
    };
    if let Some((removed_annotation, removed_popup, doc)) = removed {
        runtime::send(removed_annotation, "setPage:", &[0]);
        counted::release(removed_annotation);
        if let Some(popup_item) = removed_popup {
            runtime::send(popup_item, "setPage:", &[0]);
            counted::release(popup_item);
        }
        super::document::mark_document_dirty(doc);
    }
}

extern "C" fn page_annotation_at_point(this: Id, _: Sel, point: Point) -> Id {
    let items = pages()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.annotations.clone())
        .unwrap_or_default();
    for annotation in items.into_iter().rev() {
        let selector = runtime::sel("bounds");
        let rect = match runtime::imp_for(annotation, selector) {
            Some(implementation) => {
                let method: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
                method(annotation, selector)
            }
            None => Rect::default(),
        };
        if point.x >= rect.origin.x
            && point.x <= rect.origin.x + rect.size.width
            && point.y >= rect.origin.y
            && point.y <= rect.origin.y + rect.size.height
        {
            return annotation;
        }
    }
    0
}

extern "C" fn page_transform_for_box(this: Id, _: Sel, box_kind: i32) -> Transform {
    let cg_page = page_ref(this, 0);
    let bounds = page_bounds_for_box(this, 0, box_kind);
    if cg_page == 0 {
        return IDENTITY;
    }
    let target = Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height);
    cg_document::page_get_drawing_transform(cg_page, box_kind, target, 0, true)
}

extern "C" fn page_transform_context(this: Id, _: Sel, context_id: Id, box_kind: i32) {
    if context_id != 0 {
        let transform = page_transform_for_box(this, 0, box_kind);
        context_concat_ctm(context_id, transform);
    }
}

extern "C" fn page_transform_context_current(this: Id, _: Sel, box_kind: i32) {
    let context_id = current_ui_context();
    page_transform_context(this, 0, context_id, box_kind);
}

extern "C" fn page_draw_current(this: Id, _: Sel, box_kind: i32) {
    let context_id = current_ui_context();
    page_draw_to_context(this, 0, box_kind, context_id);
}

pub(super) extern "C" fn page_draw_to_context(this: Id, _: Sel, box_kind: i32, context_id: Id) {
    if context_id == 0 {
        return;
    }
    let cg_page = page_ref(this, 0);
    context_save_gstate(context_id);
    if cg_page != 0 {
        context::draw_pdf_page_on_context(context_id, cg_page);
    }
    if page_displays_annotations(this, 0) {
        let items = pages()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&this)
            .map(|record| record.annotations.clone())
            .unwrap_or_default();
        for annotation in items {
            runtime::send(annotation, "drawWithBox:inContext:", &[box_kind as usize, context_id]);
        }
    }
    context_restore_gstate(context_id);
}

extern "C" fn page_thumbnail(this: Id, _: Sel, size: Size, box_kind: i32) -> Id {
    let width = size.width.round().max(1.0) as usize;
    let height = size.height.round().max(1.0) as usize;
    let space = space_create_rgb();
    let context_id = bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        8,
        width * 4,
        space,
        PREMULTIPLIED_LAST,
    );
    if context_id == 0 {
        return 0;
    }
    let cg_page = page_ref(this, 0);
    if cg_page != 0 {
        let destination = Rect::new(0.0, 0.0, width as f64, height as f64);
        let transform = cg_document::page_get_drawing_transform(cg_page, box_kind, destination, 0, true);
        context_concat_ctm(context_id, transform);
        context::draw_pdf_page_on_context(context_id, cg_page);
    }
    let cg_image = bitmap_context_create_image(context_id);
    counted::release(context_id);
    if cg_image == 0 {
        return 0;
    }
    let ui_image = uikit_image_from_cg(cg_image, 1.0, 0);
    counted::release(cg_image);
    counted::autorelease(ui_image)
}

extern "C" fn page_char_count(this: Id, _: Sel) -> usize {
    page_text(this).encode_utf16().count()
}

extern "C" fn page_string(this: Id, _: Sel) -> Id {
    string::hand_out(&page_text(this))
}

extern "C" fn page_attributed_string(this: Id, _: Sel) -> Id {
    let text = page_string(this, 0);
    let instance = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    counted::autorelease(runtime::send(instance, "initWithString:", &[text]))
}

extern "C" fn page_char_bounds(this: Id, _: Sel, index: usize) -> Rect {
    let bounds = page_bounds_for_box(this, 0, 0);
    let total = page_char_count(this, 0).max(1);
    let clamped = index.min(total - 1);
    let cell_width = (bounds.size.width / 80.0).max(6.0);
    let line_height = 14.0;
    let column = (clamped % 80) as f64;
    let row = (clamped / 80) as f64;
    Rect::new(
        bounds.origin.x + column * cell_width,
        (bounds.origin.y + bounds.size.height - (row + 1.0) * line_height).max(0.0),
        cell_width,
        line_height,
    )
}

extern "C" fn page_char_index_at_point(this: Id, _: Sel, point: Point) -> isize {
    let total = page_char_count(this, 0);
    if total == 0 {
        return -1;
    }
    let bounds = page_bounds_for_box(this, 0, 0);
    let cell_width = (bounds.size.width / 80.0).max(6.0);
    let column = ((point.x - bounds.origin.x) / cell_width).floor().max(0.0) as usize;
    let row = ((bounds.origin.y + bounds.size.height - point.y) / 14.0)
        .floor()
        .max(0.0) as usize;
    let index = row * 80 + column;
    if index < total {
        index as isize
    } else {
        (total - 1) as isize
    }
}

extern "C" fn page_selection_for_rect(this: Id, _: Sel, _rect: Rect) -> Id {
    let length = page_char_count(this, 0);
    make_selection(page_document(this, 0), vec![(this, 0, length)])
}

extern "C" fn page_selection_for_word(this: Id, _: Sel, point: Point) -> Id {
    let text = page_text(this);
    let index = page_char_index_at_point(this, 0, point).max(0) as usize;
    let units: Vec<u16> = text.encode_utf16().collect();
    if index >= units.len() {
        return 0;
    }
    let mut start = index;
    while start > 0 && !char::from_u32(units[start - 1] as u32).is_some_and(char::is_whitespace) {
        start -= 1;
    }
    let mut end = index;
    while end < units.len() && !char::from_u32(units[end] as u32).is_some_and(char::is_whitespace) {
        end += 1;
    }
    make_selection(page_document(this, 0), vec![(this, start, end.saturating_sub(start))])
}

extern "C" fn page_selection_for_line(this: Id, _: Sel, point: Point) -> Id {
    let text = page_text(this);
    let index = page_char_index_at_point(this, 0, point).max(0) as usize;
    let units: Vec<u16> = text.encode_utf16().collect();
    if index >= units.len() {
        return 0;
    }
    let mut start = index;
    while start > 0 && units[start - 1] != b'\n' as u16 {
        start -= 1;
    }
    let mut end = index;
    while end < units.len() && units[end] != b'\n' as u16 {
        end += 1;
    }
    make_selection(page_document(this, 0), vec![(this, start, end.saturating_sub(start))])
}

extern "C" fn page_selection_points(this: Id, _: Sel, start_point: Point, end_point: Point) -> Id {
    let first = page_char_index_at_point(this, 0, start_point).max(0) as usize;
    let second = page_char_index_at_point(this, 0, end_point).max(0) as usize;
    let (low, high) = if first <= second {
        (first, second)
    } else {
        (second, first)
    };
    make_selection(page_document(this, 0), vec![(this, low, high.saturating_sub(low) + 1)])
}

extern "C" fn page_selection_for_range(this: Id, _: Sel, range: Range) -> Id {
    make_selection(page_document(this, 0), vec![(this, range.location, range.length)])
}

extern "C" fn page_data_representation(this: Id, _: Sel) -> Id {
    let bytes = super::super::pages::pages_as_pdf(page_bounds_for_box(this, 0, 0), |begin| {
        begin();
        page_draw_current(this, 0, 0);
    });
    counted::autorelease(data::make(&bytes))
}
