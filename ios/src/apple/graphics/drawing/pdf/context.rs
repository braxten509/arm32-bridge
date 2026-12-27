//! Core Graphics `CGPDFContext` writer and `CGContextDrawPDFPage` rendering hook.
//!
//! Used by `pdf::register`, `pdf::uikit`, `context_calls::free_context` and `context_extras` to create
//! writable PDF contexts backed by a `CGDataConsumer` or file `CFURL`, record pages, boxes, links and
//! metadata, have `super::writer` make the document on close or release, and draw parsed PDF pages.
//!
//! Uses `super::writer`, `super::document::pdf_page_state`, `super::super::{canvas_state, color_space,
//! constants, context_calls, image_extras, pixel_format, shapes}`, `core_data::{collections, data, string}`,
//! `graphics::geometry`, `shared::counted`, `apple_objects::runtime` and `loader::symbols`.
//!
//! Main parts, in order: default Letter page constants, `PdfContextState` and page/link structs,
//! `register()`, context lifecycle hooks (`begin_page_with_rect`, `end_page`,
//! `finalize_pdf_context_on_drop`, `draw_pdf_page_on_context`), and the `CGPDFContext*` C entry points.

use std::collections::HashMap;
use std::sync::Mutex;

use super::document::pdf_page_state;
use super::objects::{
    pdf_dictionary_find_handle, pdf_dictionary_state, pdf_object_state, pdf_stream_decoded_bytes, PDF_TYPE_DICTIONARY,
    PDF_TYPE_INTEGER, PDF_TYPE_NAME, PDF_TYPE_STREAM,
};
use super::writer::build_pdf_bytes;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::color_space::space_create_rgb;
use crate::apple::graphics::drawing::constants::{
    KEY_PDF_ART_BOX, KEY_PDF_AUTHOR, KEY_PDF_BLEED_BOX, KEY_PDF_CREATOR, KEY_PDF_CROP_BOX, KEY_PDF_KEYWORDS,
    KEY_PDF_MEDIA_BOX, KEY_PDF_SUBJECT, KEY_PDF_TITLE, KEY_PDF_TRIM_BOX,
};
use crate::apple::graphics::drawing::context_calls::{
    bitmap_context_create, context_draw_image, context_fill_rect, locked,
};
use crate::apple::graphics::drawing::image_extras::file_path_from_url;
use crate::apple::graphics::drawing::image_objects::make_image;
use crate::apple::graphics::drawing::pixel_format::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::drawing::shapes::write_consumer;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const DEFAULT_LETTER_WIDTH: f64 = 612.0;
const DEFAULT_LETTER_HEIGHT: f64 = 792.0;
const BACKING_BITS_PER_COMPONENT: usize = 8;
const BACKING_BYTES_PER_PIXEL: usize = 4;
const RGB_BYTES_PER_PIXEL: usize = 3;
const RGBA_BITS_PER_PIXEL: usize = 32;
const MAX_BACKING_DIMENSION: usize = 2048;
const RECT_DATA_BYTES: usize = 32;
const PDF_DEFLATE_LEVEL: u8 = 6;
const FULL_BYTE_U8: u8 = 255;

/// Where a link leads.
#[derive(Clone)]
pub(super) enum Target {
    Address(String),
    /// A destination by name, somewhere in the document.
    Destination(String),
}

#[derive(Clone)]
pub(super) struct PdfLink {
    pub(super) rect: Rect,
    pub(super) target: Target,
}

#[derive(Clone)]
pub(super) struct PageRaster {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) compressed_rgb: Vec<u8>,
}

#[derive(Clone)]
pub(super) struct RecordedPage {
    pub(super) media_box: Rect,
    pub(super) crop_box: Option<Rect>,
    pub(super) bleed_box: Option<Rect>,
    pub(super) trim_box: Option<Rect>,
    pub(super) art_box: Option<Rect>,
    pub(super) links: Vec<PdfLink>,
    /// The named places on this page that links can lead to.
    pub(super) destinations: Vec<(String, Point)>,
    pub(super) raster: Option<PageRaster>,
}

pub(super) struct PdfContextState {
    consumer: Id,
    output_path: Option<String>,
    default_media_box: Rect,
    pub(super) title: Option<String>,
    pub(super) author: Option<String>,
    pub(super) subject: Option<String>,
    pub(super) keywords: Option<String>,
    pub(super) creator: Option<String>,
    metadata: Vec<u8>,
    pub(super) pages: Vec<RecordedPage>,
    active_page: Option<RecordedPage>,
    closed: bool,
}

static PDF_CONTEXTS: Mutex<Option<HashMap<Id, PdfContextState>>> = Mutex::new(None);

/// Registers all 9 `CGPDFContext*` C functions in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGPDFContextCreate", pdf_context_create as usize),
        ("CGPDFContextCreateWithURL", pdf_context_create_with_url as usize),
        ("CGPDFContextClose", pdf_context_close as usize),
        ("CGPDFContextBeginPage", pdf_context_begin_page as usize),
        ("CGPDFContextEndPage", pdf_context_end_page as usize),
        ("CGPDFContextSetURLForRect", pdf_context_set_url_for_rect as usize),
        (
            "CGPDFContextAddDestinationAtPoint",
            pdf_context_add_destination_at_point as usize,
        ),
        (
            "CGPDFContextSetDestinationForRect",
            pdf_context_set_destination_for_rect as usize,
        ),
        (
            "CGPDFContextAddDocumentMetadata",
            pdf_context_add_document_metadata as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Begins a page on `context` if it is a `CGPDFContext`, optionally overriding `media_box`.
pub(in crate::apple::graphics::drawing) fn begin_page_with_rect(context: Id, media_box: *const Rect) {
    begin_page_with_info(context, media_box, 0);
}

/// Begins a page on `context`, honoring both `media_box` and optional `page_info` page boxes.
pub(in crate::apple::graphics::drawing) fn begin_page_with_info(context: Id, media_box: *const Rect, page_info: Id) {
    let override_rect = page_info_box(page_info, KEY_PDF_MEDIA_BOX).or_else(|| {
        if media_box.is_null() {
            None
        } else {
            Some(unsafe { *media_box })
        }
    });
    let crop_box = page_info_box(page_info, KEY_PDF_CROP_BOX);
    let bleed_box = page_info_box(page_info, KEY_PDF_BLEED_BOX);
    let trim_box = page_info_box(page_info, KEY_PDF_TRIM_BOX);
    let art_box = page_info_box(page_info, KEY_PDF_ART_BOX);
    let previous_raster = capture_and_clear_backing(context);
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.as_mut().and_then(|map| map.get_mut(&context)) else {
        return;
    };
    if let Some(mut previous) = state.active_page.take() {
        previous.raster = previous_raster;
        state.pages.push(previous);
    }
    state.active_page = Some(RecordedPage {
        media_box: override_rect.unwrap_or(state.default_media_box),
        crop_box,
        bleed_box,
        trim_box,
        art_box,
        links: Vec::new(),
        destinations: Vec::new(),
        raster: None,
    });
}

/// Ends the active page on `context` if it is a `CGPDFContext`.
pub(in crate::apple::graphics::drawing) fn end_page(context: Id) {
    let raster = capture_and_clear_backing(context);
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.as_mut().and_then(|map| map.get_mut(&context)) else {
        return;
    };
    if let Some(mut page) = state.active_page.take() {
        page.raster = raster;
        state.pages.push(page);
    }
}

/// Flushes and removes any `CGPDFContext` state when `context` is released.
pub(in crate::apple::graphics::drawing) fn finalize_pdf_context_on_drop(context: Id) {
    let raster = capture_and_clear_backing(context);
    let removed = PDF_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&context));
    let Some(mut state) = removed else {
        return;
    };
    if let Some(mut active) = state.active_page.take() {
        active.raster = raster;
        state.pages.push(active);
    }
    if !state.closed {
        flush_pdf_state(&mut state);
    }
    if state.consumer != 0 {
        counted::release(state.consumer);
    }
}

/// Renders a parsed `CGPDFPageRef` onto `context`, drawing its background and any embedded image XObject.
pub(in crate::apple::graphics::drawing) fn draw_pdf_page_on_context(context: Id, page: Id) {
    let Some(page_state) = pdf_page_state(page) else {
        return;
    };
    if let Some(mut surface) = locked(context) {
        let saved_fill = surface.state.fill;
        surface.state.fill = [1.0, 1.0, 1.0, 1.0];
        drop(surface);
        context_fill_rect(context, page_state.media_box);
        if let Some(mut surface_restore) = locked(context) {
            surface_restore.state.fill = saved_fill;
        }
    }
    if let Some(image_handle) = decode_page_xobject_image(page_state.dictionary) {
        context_draw_image(context, page_state.media_box, image_handle);
        counted::release(image_handle);
    }
}

fn capture_and_clear_backing(context: Id) -> Option<PageRaster> {
    let surface = locked(context)?;
    let width = surface.width;
    let height = surface.height;
    let stride = surface.bytes_per_row;
    if width == 0 || height == 0 || surface.data.is_null() {
        return None;
    }
    let pixel_slice = unsafe { std::slice::from_raw_parts_mut(surface.data, stride * height) };
    let has_ink = pixel_slice.iter().any(|&byte| byte != 0);
    let raster = if has_ink {
        let mut rgb = Vec::with_capacity(width * height * RGB_BYTES_PER_PIXEL);
        // Canvas pixels are top-down RGBA premultiplied over transparent; composite onto white for PDF RGB.
        for row in 0..height {
            let row_start = row * stride;
            for column in 0..width {
                let offset = row_start + column * BACKING_BYTES_PER_PIXEL;
                let red = pixel_slice[offset];
                let green = pixel_slice[offset + 1];
                let blue = pixel_slice[offset + 2];
                let alpha = pixel_slice[offset + 3];
                let background = FULL_BYTE_U8.saturating_sub(alpha);
                rgb.push(red.saturating_add(background));
                rgb.push(green.saturating_add(background));
                rgb.push(blue.saturating_add(background));
            }
        }
        Some(PageRaster {
            width,
            height,
            compressed_rgb: miniz_oxide::deflate::compress_to_vec_zlib(&rgb, PDF_DEFLATE_LEVEL),
        })
    } else {
        None
    };
    pixel_slice.fill(0);
    raster
}

fn decode_page_xobject_image(page_dictionary: Id) -> Option<Id> {
    let resources_handle = pdf_dictionary_find_handle(page_dictionary, "Resources")?;
    let resources_object = pdf_object_state(resources_handle)?;
    if resources_object.kind != PDF_TYPE_DICTIONARY || resources_object.child_handle == 0 {
        return None;
    }
    let xobject_handle = pdf_dictionary_find_handle(resources_object.child_handle, "XObject")?;
    let xobject_object = pdf_object_state(xobject_handle)?;
    if xobject_object.kind != PDF_TYPE_DICTIONARY || xobject_object.child_handle == 0 {
        return None;
    }
    let xobjects = pdf_dictionary_state(xobject_object.child_handle)?;
    for (_, entry_handle) in &xobjects.entries {
        let Some(entry_object) = pdf_object_state(*entry_handle) else {
            continue;
        };
        if entry_object.kind != PDF_TYPE_STREAM || entry_object.child_handle == 0 {
            continue;
        }
        let stream_handle = entry_object.child_handle;
        let stream_dict = super::objects::pdf_stream_dictionary(stream_handle);
        let subtype_is_image = pdf_dictionary_find_handle(stream_dict, "Subtype")
            .and_then(pdf_object_state)
            .is_some_and(|pdf_object| {
                pdf_object.kind == PDF_TYPE_NAME
                    && pdf_object.name_cstring.as_ref().and_then(|name| name.to_str().ok()) == Some("Image")
            });
        if !subtype_is_image {
            continue;
        }
        let width = pdf_dictionary_find_handle(stream_dict, "Width")
            .and_then(pdf_object_state)
            .filter(|pdf_object| pdf_object.kind == PDF_TYPE_INTEGER && pdf_object.int_value > 0)
            .map(|pdf_object| pdf_object.int_value as usize)?;
        let height = pdf_dictionary_find_handle(stream_dict, "Height")
            .and_then(pdf_object_state)
            .filter(|pdf_object| pdf_object.kind == PDF_TYPE_INTEGER && pdf_object.int_value > 0)
            .map(|pdf_object| pdf_object.int_value as usize)?;
        let decoded = pdf_stream_decoded_bytes(stream_handle);
        if decoded.len() < width * height * RGB_BYTES_PER_PIXEL {
            continue;
        }
        let mut rgba = Vec::with_capacity(width * height * BACKING_BYTES_PER_PIXEL);
        for pixel in decoded[..width * height * RGB_BYTES_PER_PIXEL].chunks_exact(RGB_BYTES_PER_PIXEL) {
            rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], FULL_BYTE_U8]);
        }
        return Some(make_image(Bitmap {
            width,
            height,
            bits_per_pixel: RGBA_BITS_PER_PIXEL,
            bytes_per_row: width * BACKING_BYTES_PER_PIXEL,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data: rgba,
        }));
    }
    None
}

/// The bitmap that pages are drawn into, `resolution` pixels to the point.
fn create_backing_context(media_box: Rect, resolution: f64) -> Id {
    let pixels = |points: f64| ((points * resolution).ceil() as usize).clamp(1, MAX_BACKING_DIMENSION);
    let width = pixels(media_box.size.width);
    let height = pixels(media_box.size.height);
    let space = space_create_rgb();
    bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        BACKING_BITS_PER_COMPONENT,
        width * BACKING_BYTES_PER_PIXEL,
        space,
        PREMULTIPLIED_LAST,
    )
}

fn aux_string(dictionary: Id, key: &str) -> Option<String> {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return None;
    }
    let value = collections::dictionary_named(dictionary, key);
    if value != 0 && string::is_string(value) {
        Some(string::get(value))
    } else {
        None
    }
}

fn page_info_box(dictionary: Id, key: &str) -> Option<Rect> {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return None;
    }
    let value = collections::dictionary_named(dictionary, key);
    if value != 0 && data::is_data(value) {
        let bytes = data::bytes(value);
        if bytes.len() >= RECT_DATA_BYTES {
            let read_f64 =
                |offset: usize| -> f64 { f64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap_or([0; 8])) };
            return Some(Rect::new(read_f64(0), read_f64(8), read_f64(16), read_f64(24)));
        }
    }
    None
}

fn flush_pdf_state(state: &mut PdfContextState) {
    if state.closed {
        return;
    }
    if let Some(active) = state.active_page.take() {
        state.pages.push(active);
    }
    state.closed = true;
    let bytes = build_pdf_bytes(state);
    if state.consumer != 0 {
        let _ = write_consumer(state.consumer, &bytes);
    } else if let Some(path) = &state.output_path {
        let _ = std::fs::write(path, &bytes);
    }
}

pub(super) fn make_pdf_context(
    consumer: Id,
    output_path: Option<String>,
    media_box: *const Rect,
    auxiliary_info: Id,
    resolution: f64,
) -> Id {
    let default_box = if media_box.is_null() {
        Rect::new(0.0, 0.0, DEFAULT_LETTER_WIDTH, DEFAULT_LETTER_HEIGHT)
    } else {
        unsafe { *media_box }
    };
    let context = create_backing_context(default_box, resolution);
    if context == 0 {
        return 0;
    }
    if consumer != 0 {
        counted::retain(consumer);
    }
    let state = PdfContextState {
        consumer,
        output_path,
        default_media_box: default_box,
        title: aux_string(auxiliary_info, KEY_PDF_TITLE),
        author: aux_string(auxiliary_info, KEY_PDF_AUTHOR),
        subject: aux_string(auxiliary_info, KEY_PDF_SUBJECT),
        keywords: aux_string(auxiliary_info, KEY_PDF_KEYWORDS),
        creator: aux_string(auxiliary_info, KEY_PDF_CREATOR),
        metadata: Vec::new(),
        pages: Vec::new(),
        active_page: None,
        closed: false,
    };
    PDF_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(context, state);
    context
}

extern "C" fn pdf_context_create(consumer: Id, media_box: *const Rect, auxiliary_info: Id) -> Id {
    if consumer == 0 {
        return 0;
    }
    make_pdf_context(consumer, None, media_box, auxiliary_info, 1.0)
}

extern "C" fn pdf_context_create_with_url(url: Id, media_box: *const Rect, auxiliary_info: Id) -> Id {
    let Some(path) = file_path_from_url(url) else {
        return 0;
    };
    make_pdf_context(0, Some(path), media_box, auxiliary_info, 1.0)
}

pub(super) extern "C" fn pdf_context_close(context: Id) {
    let raster = capture_and_clear_backing(context);
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.as_mut().and_then(|map| map.get_mut(&context)) else {
        return;
    };
    if state.closed {
        return;
    }
    if let Some(mut active) = state.active_page.take() {
        active.raster = raster;
        state.pages.push(active);
    }
    state.closed = true;
    let bytes = build_pdf_bytes(state);
    let consumer = state.consumer;
    let output_path = state.output_path.clone();
    drop(table);
    if consumer != 0 {
        let _ = write_consumer(consumer, &bytes);
    } else if let Some(path) = output_path {
        let _ = std::fs::write(path, &bytes);
    }
}

extern "C" fn pdf_context_begin_page(context: Id, page_info: Id) {
    begin_page_with_info(context, std::ptr::null(), page_info);
}

extern "C" fn pdf_context_end_page(context: Id) {
    end_page(context);
}

/// Changes the page being drawn, if there is one.
fn on_page(context: Id, change: impl FnOnce(&mut RecordedPage)) {
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(active) = table
        .as_mut()
        .and_then(|map| map.get_mut(&context))
        .and_then(|state| state.active_page.as_mut())
    {
        change(active);
    }
}

/// The box of the page being drawn, or the one pages have unless they say otherwise; and the backing's size.
pub(super) fn page_box(context: Id) -> Option<Rect> {
    let table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.as_ref()?.get(&context)?;
    Some(
        state
            .active_page
            .as_ref()
            .map_or(state.default_media_box, |page| page.media_box),
    )
}

pub(super) extern "C" fn pdf_context_set_url_for_rect(context: Id, url: Id, rect: Rect) {
    let address = if url != 0 && string::is_string(url) {
        url
    } else if url != 0 && runtime::responds(url, "absoluteString") {
        runtime::send(url, "absoluteString", &[])
    } else {
        0
    };
    if address == 0 || !string::is_string(address) {
        return;
    }
    let target = Target::Address(string::get(address));
    on_page(context, |page| page.links.push(PdfLink { rect, target }));
}

pub(super) extern "C" fn pdf_context_add_destination_at_point(context: Id, name: Id, point: Point) {
    if name != 0 && string::is_string(name) {
        let name = string::get(name);
        on_page(context, |page| page.destinations.push((name, point)));
    }
}

pub(super) extern "C" fn pdf_context_set_destination_for_rect(context: Id, name: Id, rect: Rect) {
    if name != 0 && string::is_string(name) {
        let target = Target::Destination(string::get(name));
        on_page(context, |page| page.links.push(PdfLink { rect, target }));
    }
}

extern "C" fn pdf_context_add_document_metadata(context: Id, metadata: Id) {
    if metadata == 0 || !data::is_data(metadata) {
        return;
    }
    let bytes = data::bytes(metadata);
    let mut table = PDF_CONTEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.as_mut().and_then(|map| map.get_mut(&context)) {
        state.metadata = bytes;
    }
}
