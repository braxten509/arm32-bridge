//! PDFKit text search (synchronous and asynchronous cancellable) and PDF serialization.
//!
//! Used by `super::document`. Maps case-insensitive UTF-8 matches back to original UTF-16 code
//! unit ranges without panicking on Unicode case-folding length changes, runs `beginFindString:`
//! asynchronously on a worker thread with main-thread notifications and cancellation, and renders
//! modified `PDFDocument` pages into fresh PDF bytes.
//!
//! Uses `super::{document, page, selection}`, `super::super::context`,
//! `crate::apple::core_data::{collections, data, run_loop, string}`,
//! `crate::apple::graphics::drawing::context_calls`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: UTF-16 range finder, synchronous `find_matches`, asynchronous
//! `begin_async_find`, notification dispatch, and `serialize_document_pages`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::document::{
    document_data, document_delegate_of, finish_find_token, snapshot_document_pages, start_find_token,
};
use super::page::{page_bounds_for_box, page_draw_to_context, page_rotation_angle, page_text};
use super::selection::make_selection;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::context_calls::{
    context_restore_gstate, context_rotate_ctm, context_save_gstate, context_translate_ctm,
};
use crate::apple::graphics::drawing::pdf::{context, document as cg_document, objects, parser};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Decodes a PDF string byte slice (UTF-16BE with BOM or PDFDocEncoding) into UTF-8 text.
fn decode_pdf_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

/// Extracts plain text from the decoded content streams of a `CGPDFPage`.
pub(super) fn extract_cg_page_text(cg_page: Id) -> String {
    let Some(state) = cg_document::pdf_page_state(cg_page) else {
        return String::new();
    };
    let mut raw = Vec::new();
    for &stream in &state.content_streams {
        raw.extend_from_slice(&objects::pdf_stream_decoded_bytes(stream));
        raw.push(b'\n');
    }
    let mut output = String::new();
    let mut operands: Vec<parser::PdfValue> = Vec::new();
    let mut cursor = 0usize;
    while cursor < raw.len() {
        parser::skip_pdf_whitespace(&raw, &mut cursor);
        if cursor >= raw.len() {
            break;
        }
        let saved = cursor;
        if let Some(value) = parser::parse_pdf_value(&raw, &mut cursor) {
            operands.push(value);
            continue;
        }
        cursor = saved;
        let Some(token) = parser::read_token(&raw, &mut cursor) else {
            break;
        };
        match token.as_str() {
            "Tj" | "'" | "\"" => {
                if let Some(parser::PdfValue::String(bytes)) = operands.last() {
                    if matches!(token.as_str(), "'" | "\"") && !output.is_empty() {
                        output.push('\n');
                    }
                    output.push_str(&decode_pdf_bytes(bytes));
                }
            }
            "TJ" => {
                if let Some(parser::PdfValue::Array(items)) = operands.last() {
                    for item in items {
                        match item {
                            parser::PdfValue::String(bytes) => output.push_str(&decode_pdf_bytes(bytes)),
                            parser::PdfValue::Integer(kerning) if *kerning < -180 => output.push(' '),
                            parser::PdfValue::Real(kerning) if *kerning < -180.0 => output.push(' '),
                            _ => {}
                        }
                    }
                }
            }
            "T*" | "TD" | "Td" => {
                if !output.is_empty() && !output.ends_with('\n') && !output.ends_with(' ') {
                    output.push('\n');
                }
            }
            _ => {}
        }
        operands.clear();
    }
    output
}

/// Finds non-overlapping matches of `needle` inside `text`, returning `(utf16_start, utf16_length)`.
///
/// When `case_insensitive` is set, builds a lowercase haystack alongside per-byte UTF-16 start and
/// end tables for `text` so Unicode case expansions (such as `'İ'` -> `"i\u{307}"`) map safely
/// back to original UTF-16 code units without indexing `text` with lowercase byte offsets.
pub(super) fn find_utf16_ranges(text: &str, needle: &str, case_insensitive: bool) -> Vec<(usize, usize)> {
    if needle.is_empty() || text.is_empty() {
        return Vec::new();
    }
    if !case_insensitive {
        let mut ranges = Vec::new();
        let needle_utf16 = needle.encode_utf16().count();
        let mut search_from = 0usize;
        while let Some(offset) = text[search_from..].find(needle) {
            let start = search_from + offset;
            let utf16_start = text[..start].encode_utf16().count();
            ranges.push((utf16_start, needle_utf16));
            search_from = start + needle.len();
        }
        return ranges;
    }

    let query = needle.to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut haystack = String::with_capacity(text.len());
    let mut byte_to_start = Vec::with_capacity(text.len() + 1);
    let mut byte_to_end = Vec::with_capacity(text.len() + 1);
    let mut utf16_position = 0usize;
    for character in text.chars() {
        let next_utf16 = utf16_position + character.len_utf16();
        for lower in character.to_lowercase() {
            let mut encoded_bytes = [0u8; 4];
            let encoded = lower.encode_utf8(&mut encoded_bytes);
            for _ in encoded.as_bytes() {
                byte_to_start.push(utf16_position);
                byte_to_end.push(next_utf16);
            }
            haystack.push_str(encoded);
        }
        utf16_position = next_utf16;
    }
    byte_to_start.push(utf16_position);
    byte_to_end.push(utf16_position);

    let mut ranges = Vec::new();
    let mut search_from = 0usize;
    while let Some(offset) = haystack[search_from..].find(&query) {
        let start = search_from + offset;
        let end = start + query.len();
        let utf16_start = byte_to_start[start];
        let utf16_end = byte_to_end[end.saturating_sub(1)];
        ranges.push((utf16_start, utf16_end.saturating_sub(utf16_start)));
        search_from = end;
    }
    ranges
}

/// Synchronously searches all pages of `document_id` for `needle`.
pub(super) fn find_matches(document_id: Id, needle: &str, options: usize) -> Vec<Id> {
    if needle.is_empty() {
        return Vec::new();
    }
    let case_insensitive = options & 1 != 0;
    let pages = snapshot_document_pages(document_id);
    let mut found = Vec::new();
    for page_object in pages {
        let text = page_text(page_object);
        for (start, length) in find_utf16_ranges(&text, needle, case_insensitive) {
            found.push(make_selection(document_id, vec![(page_object, start, length)]));
        }
    }
    found
}

/// Starts an asynchronous, cancellable search over `document_id` for all `queries`.
pub(super) fn begin_async_find(document_id: Id, queries: Vec<String>, options: usize) {
    let cancel = Arc::new(AtomicBool::new(false));
    let pages = start_find_token(document_id, Arc::clone(&cancel));
    let case_insensitive = options & 1 != 0;

    // Retain the document and snapshotted pages until the background search finishes on main.
    counted::keep(document_id);
    let page_texts: Vec<(usize, Id, String)> = pages
        .iter()
        .enumerate()
        .map(|(index, &page_object)| {
            counted::keep(page_object);
            (index, page_object, page_text(page_object))
        })
        .collect();

    post_find_notification(
        document_id,
        "PDFDidBeginDocumentFind",
        "documentDidBeginDocumentFind:",
        0,
    );

    let retained_pages: Vec<Id> = pages;
    std::thread::spawn(move || {
        for (page_index, page_object, text) in page_texts {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            let mut page_matches = Vec::new();
            for query in &queries {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                page_matches.extend(find_utf16_ranges(&text, query, case_insensitive));
            }
            if cancel.load(Ordering::Acquire) {
                break;
            }
            let cancel_for_page = Arc::clone(&cancel);
            run_loop::post(Work::Native(Box::new(move || {
                if cancel_for_page.load(Ordering::Acquire) {
                    return;
                }
                let page_info = collections::dictionary_from(&[(
                    string::make("PDFDocumentPageIndex"),
                    collections::number_int(page_index as i64),
                )]);
                post_find_notification(
                    document_id,
                    "PDFDidBeginPageFind",
                    "documentDidBeginPageFind:",
                    page_info,
                );
                for (start, length) in page_matches {
                    if cancel_for_page.load(Ordering::Acquire) {
                        break;
                    }
                    let selection = make_selection(document_id, vec![(page_object, start, length)]);
                    let match_info =
                        collections::dictionary_from(&[(string::make("PDFDocumentFoundSelection"), selection)]);
                    post_find_notification(document_id, "PDFDidFindMatch", "documentDidFindMatch:", match_info);
                    let delegate = document_delegate_of(document_id);
                    if delegate != 0 && runtime::responds(delegate, "didMatchString:") {
                        runtime::send(delegate, "didMatchString:", &[selection]);
                    }
                }
                if !cancel_for_page.load(Ordering::Acquire) {
                    post_find_notification(document_id, "PDFDidEndPageFind", "documentDidEndPageFind:", page_info);
                }
            })));
        }

        run_loop::post(Work::Native(Box::new(move || {
            finish_find_token(document_id, &cancel);
            post_find_notification(document_id, "PDFDidEndDocumentFind", "documentDidEndDocumentFind:", 0);
            for page_object in retained_pages {
                counted::release(page_object);
            }
            counted::release(document_id);
        })));
    });
}

fn post_find_notification(document_id: Id, notification_name: &str, delegate_selector: &str, user_info: Id) {
    let name = string::hand_out(notification_name);
    let note = runtime::send(
        runtime::class_named("NSNotification"),
        "notificationWithName:object:userInfo:",
        &[name, document_id, user_info],
    );
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(center, "postNotification:", &[note]);
    let delegate = document_delegate_of(document_id);
    if delegate != 0 && runtime::responds(delegate, delegate_selector) {
        runtime::send(delegate, delegate_selector, &[note]);
    }
}

/// Renders all `pages` with their current boxes, rotations, and annotations into fresh PDF bytes.
pub(super) fn serialize_document_pages(pages: &[Id], attributes: Id) -> Vec<u8> {
    if pages.is_empty() {
        return Vec::new();
    }
    let Some((create_consumer, _)) = crate::loader::symbols::lookup("_CGDataConsumerCreateWithCFData") else {
        return Vec::new();
    };
    let make_consumer: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(create_consumer) };
    let output_data = data::make_mutable(0);
    let consumer = make_consumer(output_data);
    if consumer == 0 {
        counted::release(output_data);
        return Vec::new();
    }
    let first_bounds = normalized_page_box(pages[0]);
    let pdf_context = context::make_pdf_context(consumer, None, &first_bounds as *const Rect, attributes);
    counted::release(consumer);
    if pdf_context == 0 {
        counted::release(output_data);
        return Vec::new();
    }
    for &page_object in pages {
        let bounds = normalized_page_box(page_object);
        let rotation = page_rotation_angle(page_object).rem_euclid(360);
        let page_box = if rotation == 90 || rotation == 270 {
            Rect::new(bounds.origin.x, bounds.origin.y, bounds.size.height, bounds.size.width)
        } else {
            bounds
        };
        context::begin_page_with_rect(pdf_context, &page_box as *const Rect);
        context_save_gstate(pdf_context);
        apply_page_rotation(pdf_context, bounds, rotation);
        page_draw_to_context(page_object, 0, 0, pdf_context);
        context_restore_gstate(pdf_context);
        context::end_page(pdf_context);
    }
    context::pdf_context_close(pdf_context);
    counted::release(pdf_context);
    let bytes = data::bytes(output_data);
    counted::release(output_data);
    bytes
}

fn normalized_page_box(page_object: Id) -> Rect {
    let bounds = page_bounds_for_box(page_object, 0, 0);
    if bounds.size.width > 0.0 && bounds.size.height > 0.0 {
        bounds
    } else {
        Rect::new(0.0, 0.0, 612.0, 792.0)
    }
}

fn apply_page_rotation(pdf_context: Id, bounds: Rect, rotation: i32) {
    match rotation {
        90 => {
            context_translate_ctm(pdf_context, bounds.size.height, 0.0);
            context_rotate_ctm(pdf_context, std::f64::consts::FRAC_PI_2);
        }
        180 => {
            context_translate_ctm(pdf_context, bounds.size.width, bounds.size.height);
            context_rotate_ctm(pdf_context, std::f64::consts::PI);
        }
        270 => {
            context_translate_ctm(pdf_context, 0.0, bounds.size.width);
            context_rotate_ctm(pdf_context, -std::f64::consts::FRAC_PI_2);
        }
        _ => {}
    }
}

pub(super) extern "C" fn document_write_file(this: Id, _: Sel, path: Id) -> bool {
    let raw = document_data(this, 0);
    if raw == 0 || path == 0 {
        return false;
    }
    std::fs::write(string::get(path), data::bytes(raw)).is_ok()
}

pub(super) extern "C" fn document_write_file_options(this: Id, _: Sel, path: Id, _options: Id) -> bool {
    document_write_file(this, 0, path)
}

pub(super) extern "C" fn document_write_url(this: Id, _: Sel, url: Id) -> bool {
    if url == 0 {
        return false;
    }
    let path = runtime::send(url, "path", &[]);
    document_write_file(this, 0, path)
}

pub(super) extern "C" fn document_write_url_options(this: Id, _: Sel, url: Id, _options: Id) -> bool {
    document_write_url(this, 0, url)
}

/// Builds a `PDFSelection` covering every character of every page in `this`.
pub(super) extern "C" fn document_selection_entire(this: Id, _: Sel) -> Id {
    let ranges: Vec<(Id, usize, usize)> = snapshot_document_pages(this)
        .into_iter()
        .map(|page_object| {
            let length = page_text(page_object).encode_utf16().count();
            (page_object, 0, length)
        })
        .collect();
    make_selection(this, ranges)
}

/// Builds a `PDFSelection` from `(start_page, start_index)` through `(end_page, end_index)`.
pub(super) extern "C" fn document_selection_chars(
    this: Id,
    _: Sel,
    start_page: Id,
    start_index: usize,
    end_page: Id,
    end_index: usize,
) -> Id {
    if start_page == 0 || end_page == 0 {
        return make_selection(this, Vec::new());
    }
    if start_page == end_page {
        let len = end_index.saturating_sub(start_index);
        return make_selection(this, vec![(start_page, start_index, len)]);
    }
    let first_len = page_text(start_page).encode_utf16().count().saturating_sub(start_index);
    make_selection(
        this,
        vec![(start_page, start_index, first_len), (end_page, 0, end_index)],
    )
}

/// Builds a `PDFSelection` between two page points.
pub(super) extern "C" fn document_selection_points(
    this: Id,
    _: Sel,
    start_page: Id,
    _start_point: Point,
    end_page: Id,
    _end_point: Point,
) -> Id {
    let end_len = if end_page == 0 {
        0
    } else {
        page_text(end_page).encode_utf16().count()
    };
    document_selection_chars(this, 0, start_page, 0, end_page, end_len)
}

/// Builds a `PDFSelection` between two page points with granularity.
pub(super) extern "C" fn document_selection_points_granularity(
    this: Id,
    _: Sel,
    start_page: Id,
    start_point: Point,
    end_page: Id,
    end_point: Point,
    _granularity: usize,
) -> Id {
    document_selection_points(this, 0, start_page, start_point, end_page, end_point)
}
