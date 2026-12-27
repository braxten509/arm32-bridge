//! The `CGPDFContext` functions, and `CGContextDrawPDFPage`.
//!
//! Used by `pdf::register`, `context_calls::free_context` and `context_extras`. A PDF context is a
//! bitmap context whose drawing is taken off as a layer at each page or tag boundary.
//!
//! Uses `writer` to make the file, `document` and `render` to draw pages, `tags` and `outline`.
//!
//! Main parts, in order: the registered names, `Recording` contexts and their layers, pages, and
//! the C entry points.

use std::collections::HashMap;
use std::sync::Mutex;

use super::document::pdf_page_state;
use super::outline::bookmark_of;
use super::render::draw_page;
use super::structure_tree;
use super::tags::{kind_name, tag_name, texts_of};
use super::writer::{write, Document, Element, Page, PageContent, Protection, Raster, Target};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::color_space::space_create_rgb;
use crate::apple::graphics::drawing::constants::{
    KEY_PDF_ART_BOX, KEY_PDF_AUTHOR, KEY_PDF_BLEED_BOX, KEY_PDF_CREATOR, KEY_PDF_CROP_BOX, KEY_PDF_KEYWORDS,
    KEY_PDF_MEDIA_BOX, KEY_PDF_SUBJECT, KEY_PDF_TITLE, KEY_PDF_TRIM_BOX,
};
use crate::apple::graphics::drawing::context_calls::{bitmap_context_create, locked};
use crate::apple::graphics::drawing::image_extras::file_path_from_url;
use crate::apple::graphics::drawing::pixel_format::PREMULTIPLIED_LAST;
use crate::apple::graphics::drawing::shapes::write_consumer;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const LETTER: Rect = Rect {
    origin: Point { x: 0.0, y: 0.0 },
    size: Size {
        width: 612.0,
        height: 792.0,
    },
};
/// Pixels drawn for each point of a page.
const SHARPNESS: f64 = 2.0;
const LARGEST_SIDE: f64 = 4096.0;
const RECT_DATA_BYTES: usize = 32;
/// `P` with every permission.
const ALL_ALLOWED: i32 = -4;
const PRINTING: i32 = 4 | 2048;
const COPYING: i32 = 16;

/// What a PDF context has been told so far.
struct Recording {
    consumer: Id,
    output_path: Option<String>,
    default_media_box: Rect,
    base_ctm: Transform,
    /// Whether a page has been begun and not ended.
    open: bool,
    /// The structure elements not yet ended, outermost first.
    tags: Vec<usize>,
    document: Document,
    closed: bool,
}

static PDF_CONTEXTS: Mutex<Option<HashMap<Id, Recording>>> = Mutex::new(None);

fn with_recording<T>(context: Id, action: impl FnOnce(&mut Recording) -> T) -> Option<T> {
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let recording = table.as_mut()?.get_mut(&context)?;
    (!recording.closed).then(|| action(recording))
}

/// Registers the `CGPDFContext*` C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGPDFContextCreate", pdf_context_create as usize),
        ("CGPDFContextCreateWithURL", pdf_context_create_with_url as usize),
        ("CGPDFContextClose", pdf_context_close as usize),
        ("CGPDFContextBeginPage", pdf_context_begin_page as usize),
        ("CGPDFContextEndPage", end_page as extern "C" fn(Id) as usize),
        ("CGPDFContextSetURLForRect", set_url_for_rect as usize),
        ("CGPDFContextAddDestinationAtPoint", add_destination_at_point as usize),
        ("CGPDFContextSetDestinationForRect", set_destination_for_rect as usize),
        ("CGPDFContextAddDocumentMetadata", add_document_metadata as usize),
        ("CGPDFContextSetOutline", set_outline as usize),
        ("CGPDFContextBeginTag", begin_tag as usize),
        ("CGPDFContextEndTag", end_tag as usize),
        ("CGPDFTagTypeGetName", tag_name as usize),
    ] {
        registry.function(name, function);
    }
}

/// Takes what has been drawn since the last time off the canvas, as a layer of the open page.
pub(super) fn take_layer(context: Id) {
    let raster = {
        let Some(surface) = locked(context) else { return };
        if surface.data.is_null() {
            return;
        }
        let length = surface.bytes_per_row * surface.height;
        let pixels = unsafe { std::slice::from_raw_parts_mut(surface.data, length) };
        let raster = Raster::new(pixels, surface.width, surface.height, surface.bytes_per_row);
        pixels.fill(0);
        raster
    };
    let Some(raster) = raster else { return };
    let marked = structure_tree::active_marked_item(context);
    with_recording(context, |recording| {
        let tag = recording.tags.last().copied();
        if !recording.open {
            return;
        }
        if let Some(page) = recording.document.pages.last_mut() {
            page.contents.push((tag, PageContent::Raster(raster)));
            page.note_marked(marked);
        }
    });
}

/// Reports whether `context` is an active PDF context with an open page.
pub(crate) fn is_pdf_context(context: Id) -> bool {
    with_recording(context, |recording| recording.open).unwrap_or(false)
}

pub(super) fn page_transform(ctm: Transform, base_ctm: Transform) -> Transform {
    geometry::invert(base_ctm).map_or(ctm, |inverse| geometry::concat(ctm, inverse))
}

/// Puts vector drawing on the open page, after taking off what was painted as pixels before it.
/// `operators` is given the transform from page points to canvas pixels.
pub(super) fn add_vector(
    context: Id,
    see_through: Option<(u16, u16)>,
    uses_font: bool,
    operators: impl FnOnce(Transform) -> String,
) -> bool {
    take_layer(context);
    let marked = structure_tree::active_marked_item(context);
    with_recording(context, |recording| {
        if !recording.open {
            return false;
        }
        let text = operators(recording.base_ctm);
        let tag = recording.tags.last().copied();
        let Some(page) = recording.document.pages.last_mut() else {
            return false;
        };
        page.uses_font |= uses_font;
        page.alphas.extend(see_through);
        page.contents.push((tag, PageContent::Vector(text)));
        page.note_marked(marked);
        true
    })
    .unwrap_or(false)
}

/// Gives the context a fresh canvas and graphics state for a page showing `area`.
fn start_canvas(context: Id, area: Rect) {
    let side = |length: f64| (length.abs() * SHARPNESS).ceil().clamp(1.0, LARGEST_SIDE) as usize;
    let (width, height) = (side(area.size.width), side(area.size.height));
    if let Some(mut surface) = locked(context) {
        if surface.resize(width, height) {
            let across = width as f64 / area.size.width.abs().max(1.0);
            let up = height as f64 / area.size.height.abs().max(1.0);
            let base_ctm = Transform {
                a: across,
                b: 0.0,
                c: 0.0,
                d: up,
                tx: -area.origin.x * across,
                ty: -area.origin.y * up,
            };
            surface.state.ctm = base_ctm;
            drop(surface);
            with_recording(context, |recording| recording.base_ctm = base_ctm);
        }
    }
}

fn begin_page(context: Id, media_box: Option<Rect>, boxes: Vec<(&'static str, Rect)>) {
    take_layer(context);
    let area = with_recording(context, |recording| {
        let media_box = media_box.unwrap_or(recording.default_media_box);
        recording.document.pages.push(Page {
            media_box,
            boxes,
            ..Page::default()
        });
        recording.open = true;
        media_box
    });
    if let Some(area) = area {
        start_canvas(context, area);
    }
}

/// `CGContextBeginPage` on a PDF context.
pub(in crate::apple::graphics::drawing) fn begin_page_with_rect(context: Id, media_box: *const Rect) {
    begin_page_with_info(context, media_box, 0);
}

/// Begins a page on `context`, honoring both an optional `media_box` and `page_info` boxes.
pub(in crate::apple::graphics::drawing) fn begin_page_with_info(context: Id, media_box: *const Rect, page_info: Id) {
    let boxes = [
        ("CropBox", KEY_PDF_CROP_BOX),
        ("BleedBox", KEY_PDF_BLEED_BOX),
        ("TrimBox", KEY_PDF_TRIM_BOX),
        ("ArtBox", KEY_PDF_ART_BOX),
    ];
    let boxes = boxes
        .into_iter()
        .filter_map(|(name, key)| Some((name, box_entry(page_info, key)?)))
        .collect();
    let media_box = box_entry(page_info, KEY_PDF_MEDIA_BOX).or_else(|| {
        if media_box.is_null() {
            None
        } else {
            Some(unsafe { *media_box })
        }
    });
    begin_page(context, media_box, boxes);
}

/// Media box of the active page on `context`, or its default media box if no page is open.
pub(super) fn page_box(context: Id) -> Option<Rect> {
    with_recording(context, |recording| {
        if recording.open {
            recording
                .document
                .pages
                .last()
                .map_or(recording.default_media_box, |page| page.media_box)
        } else {
            recording.default_media_box
        }
    })
}

/// Ends the open page of `context`, if it is a PDF context.
pub(in crate::apple::graphics::drawing) extern "C" fn end_page(context: Id) {
    take_layer(context);
    with_recording(context, |recording| recording.open = false);
}

/// Writes the file out, once.
fn close(context: Id) {
    take_layer(context);
    let Some((bytes, consumer, path)) = with_recording(context, |recording| {
        recording.closed = true;
        structure_tree::apply_to_document(context, &mut recording.document);
        let bytes = write(&recording.document);
        (bytes, recording.consumer, recording.output_path.take())
    }) else {
        return;
    };
    structure_tree::forget_context(context);
    if consumer != 0 {
        let _ = write_consumer(consumer, &bytes);
    } else if let Some(path) = path {
        let _ = std::fs::write(path, &bytes);
    }
}

/// Writes and forgets a PDF context that is being freed.
pub(in crate::apple::graphics::drawing) fn finalize_pdf_context_on_drop(context: Id) {
    close(context);
    let removed = PDF_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&context));
    if let Some(recording) = removed.filter(|recording| recording.consumer != 0) {
        counted::release(recording.consumer);
    }
}

/// Draws a parsed `CGPDFPageRef` on `context`, in the page's own coordinates.
pub(in crate::apple::graphics::drawing) fn draw_pdf_page_on_context(context: Id, page: Id) {
    let Some(page_state) = pdf_page_state(page) else {
        return;
    };
    if let Some(mut surface) = locked(context) {
        draw_page(&mut surface, page_state);
    }
}

fn entry(dictionary: Id, key: &str) -> Id {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return 0;
    }
    collections::dictionary_named(dictionary, key)
}

fn text_entry(dictionary: Id, key: &str) -> Option<String> {
    let value = entry(dictionary, key);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

/// Whether a `CFBoolean` entry is present and false.
fn refused(dictionary: Id, key: &str) -> bool {
    let value = entry(dictionary, key);
    value != 0 && runtime::send(value, "boolValue", &[]) & 0xFF == 0
}

/// A box, given as the `CFData` of a `CGRect`.
fn box_entry(dictionary: Id, key: &str) -> Option<Rect> {
    let value = entry(dictionary, key);
    if value == 0 || !data::is_data(value) {
        return None;
    }
    let bytes = data::bytes(value);
    let read = |place: usize| {
        let eight = bytes.get(place * 8..place * 8 + 8)?;
        Some(f64::from_ne_bytes(eight.try_into().ok()?))
    };
    (bytes.len() >= RECT_DATA_BYTES).then_some(())?;
    Some(Rect::new(read(0)?, read(1)?, read(2)?, read(3)?))
}

fn information(auxiliary: Id) -> Vec<(&'static str, String)> {
    [
        ("Title", KEY_PDF_TITLE),
        ("Author", KEY_PDF_AUTHOR),
        ("Subject", KEY_PDF_SUBJECT),
        ("Keywords", KEY_PDF_KEYWORDS),
        ("Creator", KEY_PDF_CREATOR),
    ]
    .into_iter()
    .filter_map(|(name, key)| Some((name, text_entry(auxiliary, key)?)))
    .collect()
}

fn protection(auxiliary: Id) -> Option<Protection> {
    let owner = text_entry(auxiliary, "kCGPDFContextOwnerPassword");
    let user = text_entry(auxiliary, "kCGPDFContextUserPassword");
    if owner.is_none() && user.is_none() {
        return None;
    }
    let mut permissions = ALL_ALLOWED;
    if refused(auxiliary, "kCGPDFContextAllowsPrinting") {
        permissions &= !PRINTING;
    }
    if refused(auxiliary, "kCGPDFContextAllowsCopying") {
        permissions &= !COPYING;
    }
    Some(Protection {
        owner: owner.unwrap_or_default().into_bytes(),
        user: user.unwrap_or_default().into_bytes(),
        permissions,
    })
}

pub(super) fn make_pdf_context(consumer: Id, output_path: Option<String>, media_box: *const Rect, auxiliary: Id) -> Id {
    let default_box = if media_box.is_null() {
        LETTER
    } else {
        unsafe { *media_box }
    };
    let context = bitmap_context_create(std::ptr::null_mut(), 1, 1, 8, 4, space_create_rgb(), PREMULTIPLIED_LAST);
    if context == 0 {
        return 0;
    }
    if consumer != 0 {
        counted::retain(consumer);
    }
    let recording = Recording {
        consumer,
        output_path,
        default_media_box: default_box,
        base_ctm: IDENTITY,
        open: false,
        tags: Vec::new(),
        document: Document {
            information: information(auxiliary),
            protection: protection(auxiliary),
            ..Document::default()
        },
        closed: false,
    };
    PDF_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(context, recording);
    start_canvas(context, default_box);
    context
}

extern "C" fn pdf_context_create(consumer: Id, media_box: *const Rect, auxiliary: Id) -> Id {
    if consumer == 0 {
        return 0;
    }
    make_pdf_context(consumer, None, media_box, auxiliary)
}

extern "C" fn pdf_context_create_with_url(url: Id, media_box: *const Rect, auxiliary: Id) -> Id {
    let Some(path) = file_path_from_url(url) else {
        return 0;
    };
    make_pdf_context(0, Some(path), media_box, auxiliary)
}

pub(super) extern "C" fn pdf_context_close(context: Id) {
    close(context);
}

extern "C" fn pdf_context_begin_page(context: Id, page_info: Id) {
    begin_page_with_info(context, std::ptr::null(), page_info);
}

/// Runs `action` on the open page.
fn on_page(context: Id, action: impl FnOnce(&mut Page)) {
    with_recording(context, |recording| {
        if let Some(page) = recording.document.pages.last_mut().filter(|_| recording.open) {
            action(page);
        }
    });
}

pub(super) extern "C" fn set_url_for_rect(context: Id, url: Id, rect: Rect) {
    let mut text = url;
    if url != 0 && !string::is_string(url) && runtime::responds(url, "absoluteString") {
        text = runtime::send(url, "absoluteString", &[]);
    }
    if text != 0 && string::is_string(text) {
        let url = string::get(text);
        let object_owner = structure_tree::active_object_reference(context);
        on_page(context, |page| {
            page.links.push((rect, Target::Url(url)));
            page.link_elements.push(object_owner);
        });
    }
}

pub(super) extern "C" fn add_destination_at_point(context: Id, name: Id, point: Point) {
    if name != 0 && string::is_string(name) {
        let name = string::get(name);
        on_page(context, |page| page.destinations.push((name, point)));
    }
}

pub(super) extern "C" fn set_destination_for_rect(context: Id, name: Id, rect: Rect) {
    if name != 0 && string::is_string(name) {
        let name = string::get(name);
        let object_owner = structure_tree::active_object_reference(context);
        on_page(context, |page| {
            page.links.push((rect, Target::Named(name)));
            page.link_elements.push(object_owner);
        });
    }
}

extern "C" fn add_document_metadata(context: Id, metadata: Id) {
    if metadata != 0 && data::is_data(metadata) {
        let bytes = data::bytes(metadata).to_vec();
        with_recording(context, |recording| recording.document.metadata = bytes);
    }
}

extern "C" fn set_outline(context: Id, outline: Id) {
    let outline = (outline != 0).then(|| bookmark_of(outline, 0));
    with_recording(context, |recording| recording.document.outline = outline);
}

/// `CGPDFContextBeginTag`: what is drawn until the matching end belongs to a new element.
extern "C" fn begin_tag(context: Id, tag_type: i32, properties: Id) {
    take_layer(context);
    let element = Element {
        kind: kind_name(tag_type).to_string(),
        parent: None,
        texts: texts_of(properties),
    };
    with_recording(context, |recording| {
        let parent = recording.tags.last().copied();
        recording.document.elements.push(Element { parent, ..element });
        recording.tags.push(recording.document.elements.len() - 1);
    });
}

extern "C" fn end_tag(context: Id) {
    take_layer(context);
    with_recording(context, |recording| recording.tags.pop());
}
