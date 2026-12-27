//! Whole PDF pages for printing: writing new ones, and drawing those of a document someone gave.
//!
//! Used by `screens::controls::printing`. Uses `super::{context, document, uikit}`, the graphics stack and
//! `core_data::data`.
//!
//! Main parts, in order: writing pages, reading a document, and drawing one of its pages.

use super::context::draw_pdf_page_on_context;
use super::document::{
    document_get_number_of_pages, document_get_page, page_get_drawing_transform, parse_pdf_document,
};
use super::merging::merge_pdf_bytes;
use super::uikit::{begin_page, begin_to_data, current, end};
use crate::apple::core_data::data;
use crate::apple::graphics::drawing::context_calls::{
    context_concat_ctm, context_restore_gstate, context_save_gstate, context_scale_ctm, context_translate_ctm,
};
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
