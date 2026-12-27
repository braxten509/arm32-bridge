//! Whole PDF pages for printing: writing new ones, and drawing those of a document someone gave.
//!
//! Used by `screens::controls::printing`. Uses `super::{context, document, uikit}`, the graphics stack and
//! `core_data::data`.
//!
//! Main parts, in order: writing pages, reading a document, and drawing one of its pages.

use super::context::draw_pdf_page_on_context;
use super::document::{
    document_get_number_of_pages, document_get_page, page_get_box_rect, page_get_drawing_transform, parse_pdf_document,
    pdf_page_state,
};
use super::merging::merge_pdf_bytes;
use super::render::draw_page;
use super::uikit::{begin_page, begin_to_data, current, end};
use crate::apple::core_data::data;
use crate::apple::graphics::drawing::canvas_state::Canvas;
use crate::apple::graphics::drawing::context_calls::{
    context_concat_ctm, context_restore_gstate, context_save_gstate, context_scale_ctm, context_translate_ctm,
};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// `kCGPDFCropBox`.
const CROP_BOX: i32 = 1;

/// A new PDF of pages this large. `draw` calls what it is given before each page, then draws as in a view.
pub(crate) fn pages_as_pdf(paper: Rect, draw: impl FnOnce(&dyn Fn())) -> Vec<u8> {
    let into = data::make_mutable(0);
    begin_to_data(into, paper, 0);
    draw(&|| begin_page());
    end();
    let bytes = data::bytes(into);
    counted::release(into);
    bytes
}

/// Losslessly merges multiple PDF documents into one PDF, returning `(bytes, page_count)`.
pub(crate) fn merge_pdf_documents(sources: &[&[u8]]) -> Option<(Vec<u8>, usize)> {
    merge_pdf_bytes(sources)
}

/// The document in these bytes, which the caller releases, and how many pages it has.
pub(crate) fn read_document(bytes: &[u8]) -> Option<(Id, usize)> {
    let document = parse_pdf_document(bytes)?;
    Some((document, document_get_number_of_pages(document)))
}

/// Draws a page, counted from 1, inside `place` of the PDF page that is being written.
pub(crate) fn draw_document_page(document: Id, number: usize, place: Rect) {
    let page = document_get_page(document, number);
    let Some((context, true)) = current() else {
        return;
    };
    if page == 0 {
        return;
    }
    context_save_gstate(context);
    // A PDF's own places begin at the bottom left.
    context_translate_ctm(context, place.origin.x, place.origin.y + place.size.height);
    context_scale_ctm(context, 1.0, -1.0);
    let room = Rect::new(0.0, 0.0, place.size.width, place.size.height);
    context_concat_ctm(context, page_get_drawing_transform(page, CROP_BOX, room, 0, true));
    draw_pdf_page_on_context(context, page);
    context_restore_gstate(context);
}

/// Renders page 1 of PDF `bytes` into an opaque white-backed top-down RGBA bitmap.
///
/// Preserves page aspect ratio inside `max_width` by `max_height` pixels and returns `None` when
/// `bytes` is not a valid PDF or contains no pages.
pub(crate) fn render_first_page(bytes: &[u8], max_width: usize, max_height: usize) -> Option<Bitmap> {
    if max_width == 0 || max_height == 0 {
        return None;
    }
    let document = parse_pdf_document(bytes)?;
    let page = document_get_page(document, 1);
    if page == 0 {
        counted::release(document);
        return None;
    }
    let rendered = (|| {
        let state = pdf_page_state(page)?;
        let page_box = page_get_box_rect(page, CROP_BOX);
        let box_width = page_box.size.width.abs().max(1.0);
        let box_height = page_box.size.height.abs().max(1.0);
        let quarter_turns = state.rotation.rem_euclid(360) / 90;
        let (effective_width, effective_height) = if quarter_turns % 2 != 0 {
            (box_height, box_width)
        } else {
            (box_width, box_height)
        };
        let ratio = (max_width as f64 / effective_width)
            .min(max_height as f64 / effective_height)
            .min(2.0);
        let out_width = ((effective_width * ratio).round() as usize).clamp(1, max_width);
        let out_height = ((effective_height * ratio).round() as usize).clamp(1, max_height);
        let mut canvas = Canvas::new(
            std::ptr::null_mut(),
            out_width,
            out_height,
            8,
            0,
            Space::Rgb,
            PREMULTIPLIED_LAST,
        )
        .ok()?;
        let room = Rect::new(0.0, 0.0, out_width as f64, out_height as f64);
        canvas.state.fill = [1.0, 1.0, 1.0, 1.0];
        canvas.fill_rect(room);
        canvas.state.ctm = page_get_drawing_transform(page, CROP_BOX, room, 0, true);
        draw_page(&mut canvas, state);
        Some(canvas.snapshot())
    })();
    counted::release(document);
    rendered
}
