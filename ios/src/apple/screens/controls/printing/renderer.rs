//! `UIPrintPageRenderer`: the pages of a print job, made of headers, footers and print formatters.
//!
//! Used by `super::{register, formatters}`. Uses `super::formatters`, `super::super::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, sizes, formatters, pages, and drawing.

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, new_object, object_dealloc};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// US Letter in points, the paper when no PDF page says otherwise.
const LETTER: Size = Size {
    width: 612.0,
    height: 792.0,
};

pub(super) fn register() {
    let class = define_class("UIPrintPageRenderer", "NSObject", 8);
    methods(
        class,
        &[
            ("headerHeight", header_height as usize),
            ("setHeaderHeight:", set_header_height as usize),
            ("footerHeight", footer_height as usize),
            ("setFooterHeight:", set_footer_height as usize),
            ("paperRect", paper_rect as usize),
            ("setPaperRect:", set_paper_rect as usize),
            ("printableRect", printable_rect as usize),
            ("setPrintableRect:", set_printable_rect as usize),
            ("numberOfPages", number_of_pages as usize),
            ("printFormatters", formatters as usize),
            ("setPrintFormatters:", set_formatters as usize),
            ("printFormattersForPageAtIndex:", formatters_for_page as usize),
            ("addPrintFormatter:startingAtPageAtIndex:", add_formatter as usize),
            ("prepareForDrawingPages:", prepare as usize),
            ("drawPageAtIndex:inRect:", draw_page as usize),
            ("drawPrintFormatter:forPageAtIndex:", draw_formatter as usize),
            ("drawHeaderForPageAtIndex:inRect:", draw_nothing as usize),
            ("drawContentForPageAtIndex:inRect:", draw_nothing as usize),
            ("drawFooterForPageAtIndex:inRect:", draw_nothing as usize),
            ("currentRenderingQualityForRequestedRenderingQuality:", quality as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

// ----- Sizes -----

fn real(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

extern "C" fn header_height(this: Id, _: Sel) -> f64 {
    real(this, "headerHeight")
}

extern "C" fn set_header_height(this: Id, _: Sel, height: f64) {
    property_set(this, "headerHeight", height.to_bits());
    forget_layouts(this);
}

extern "C" fn footer_height(this: Id, _: Sel) -> f64 {
    real(this, "footerHeight")
}

extern "C" fn set_footer_height(this: Id, _: Sel, height: f64) {
    property_set(this, "footerHeight", height.to_bits());
    forget_layouts(this);
}

const PAPER: [&str; 4] = ["paper.x", "paper.y", "paper.width", "paper.height"];
const PRINTABLE: [&str; 4] = ["printable.x", "printable.y", "printable.width", "printable.height"];

fn stored(this: Id, keys: [&'static str; 4]) -> Option<Rect> {
    property_get(this, keys[2])?;
    let [x, y, width, height] = keys.map(|key| real(this, key));
    Some(Rect::new(x, y, width, height))
}

fn store(this: Id, keys: [&'static str; 4], rect: Rect) {
    let values = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (key, value) in keys.into_iter().zip(values) {
        property_set(this, key, value.to_bits());
    }
    forget_layouts(this);
}

/// The page of the PDF being written, if one is.
fn pdf_page() -> Option<Rect> {
    let (found, _) = crate::loader::symbols::lookup("_UIGraphicsGetPDFContextBounds")?;
    // `UIGraphicsGetPDFContextBounds` takes nothing and answers a box.
    let bounds: extern "C" fn() -> Rect = unsafe { std::mem::transmute(found) };
    let page = bounds();
    (page.size.width > 0.0 && page.size.height > 0.0).then_some(page)
}

extern "C" fn paper_rect(this: Id, _: Sel) -> Rect {
    stored(this, PAPER)
        .or_else(pdf_page)
        .unwrap_or_else(|| Rect::new(0.0, 0.0, LETTER.width, LETTER.height))
}

extern "C" fn set_paper_rect(this: Id, _: Sel, rect: Rect) {
    store(this, PAPER, rect);
}

extern "C" fn printable_rect(this: Id, _: Sel) -> Rect {
    stored(this, PRINTABLE).unwrap_or_else(|| ask(this, "paperRect"))
}

extern "C" fn set_printable_rect(this: Id, _: Sel, rect: Rect) {
    store(this, PRINTABLE, rect);
}

extern "C" fn quality(_this: Id, _: Sel, requested: isize) -> isize {
    requested
}

// ----- Formatters -----

fn list(this: Id) -> Id {
    match get_id(this, "formatters") {
        0 => {
            let made = new_object("NSMutableArray");
            property_set_object(this, "formatters", made);
            counted::release(made);
            made
        }
        list => list,
    }
}

fn held(this: Id) -> Vec<Id> {
    match get_id(this, "formatters") {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

/// Has every formatter lay its pages out again, after the room on a page changed.
fn forget_layouts(this: Id) {
    for formatter in held(this) {
        super::formatters::forget_layout(formatter);
    }
}

fn adopt(this: Id, formatter: Id) {
    property_set(formatter, "renderer", this as u64);
    super::formatters::forget_layout(formatter);
}

fn let_go(this: Id) {
    for formatter in held(this) {
        property_set(formatter, "renderer", 0);
        super::formatters::forget_layout(formatter);
    }
}

extern "C" fn formatters(this: Id, _: Sel) -> Id {
    list(this)
}

extern "C" fn set_formatters(this: Id, _: Sel, given: Id) {
    let given = match given {
        0 => Vec::new(),
        given => collections::array_items(given),
    };
    let_go(this);
    let made = new_object("NSMutableArray");
    for formatter in given {
        runtime::send(made, "addObject:", &[formatter]);
    }
    property_set_object(this, "formatters", made);
    counted::release(made);
    for formatter in held(this) {
        adopt(this, formatter);
    }
}

extern "C" fn add_formatter(this: Id, _: Sel, formatter: Id, page: isize) {
    if formatter == 0 {
        return;
    }
    let before = get_id(formatter, "renderer");
    counted::retain(formatter);
    if before != 0 {
        drop_formatter(before, formatter);
    }
    runtime::send(list(this), "addObject:", &[formatter]);
    runtime::send(formatter, "setStartPage:", &[page as usize]);
    adopt(this, formatter);
    counted::release(formatter);
}

/// Takes a formatter off a renderer's list.
pub(super) fn drop_formatter(this: Id, formatter: Id) {
    runtime::send(list(this), "removeObjectIdenticalTo:", &[formatter]);
}

fn start_and_end(formatter: Id) -> (isize, isize) {
    let start = runtime::send(formatter, "startPage", &[]) as isize;
    let count = runtime::send(formatter, "pageCount", &[]) as isize;
    (start, start.saturating_add(count))
}

fn on_page(this: Id, page: isize) -> Vec<Id> {
    held(this)
        .into_iter()
        .filter(|&formatter| {
            let (start, end) = start_and_end(formatter);
            (start..end).contains(&page)
        })
        .collect()
}

extern "C" fn formatters_for_page(this: Id, _: Sel, page: isize) -> Id {
    collections::array_autoreleased(&on_page(this, page))
}

// ----- Pages -----

extern "C" fn number_of_pages(this: Id, _: Sel) -> isize {
    held(this)
        .into_iter()
        .map(|formatter| start_and_end(formatter).1)
        .max()
        .unwrap_or(0)
}

/// What a subclass does before pages are drawn; by itself the renderer has nothing to make ready.
extern "C" fn prepare(_this: Id, _: Sel, _location: usize, _length: usize) {}

// ----- Drawing -----

/// What a subclass draws over; the renderer's own headers, content and footers are empty.
extern "C" fn draw_nothing(_this: Id, _: Sel, _page: isize, _rect: Rect) {}

fn send_part(this: Id, name: &str, page: isize, rect: Rect) {
    let selector = runtime::sel(name);
    if let Some(found) = runtime::imp_for(this, selector) {
        // Each of the three takes a page number and a box.
        let draw: extern "C" fn(Id, Sel, isize, Rect) = unsafe { std::mem::transmute(found) };
        draw(this, selector, page, rect);
    }
}

extern "C" fn draw_page(this: Id, _: Sel, page: isize, _paper: Rect) {
    let printable: Rect = ask(this, "printableRect");
    let header: f64 = ask(this, "headerHeight");
    let footer: f64 = ask(this, "footerHeight");
    let (x, y) = (printable.origin.x, printable.origin.y);
    let (width, height) = (printable.size.width, printable.size.height);
    if header > 0.0 {
        let room = Rect::new(x, y, width, header);
        send_part(this, "drawHeaderForPageAtIndex:inRect:", page, room);
    }
    let room = Rect::new(x, y + header, width, (height - header - footer).max(0.0));
    send_part(this, "drawContentForPageAtIndex:inRect:", page, room);
    for formatter in on_page(this, page) {
        let parts = [formatter, page as usize];
        runtime::send(this, "drawPrintFormatter:forPageAtIndex:", &parts);
    }
    if footer > 0.0 {
        let room = Rect::new(x, y + height - footer, width, footer);
        send_part(this, "drawFooterForPageAtIndex:inRect:", page, room);
    }
}

extern "C" fn draw_formatter(_this: Id, _: Sel, formatter: Id, page: isize) {
    let selector = runtime::sel("rectForPageAtIndex:");
    let Some(found) = runtime::imp_for(formatter, selector) else {
        return;
    };
    // `-rectForPageAtIndex:` takes a page number and answers a box.
    let rect_for: extern "C" fn(Id, Sel, isize) -> Rect = unsafe { std::mem::transmute(found) };
    let rect = rect_for(formatter, selector, page);
    let selector = runtime::sel("drawInRect:forPageAtIndex:");
    if let Some(found) = runtime::imp_for(formatter, selector) {
        // `-drawInRect:forPageAtIndex:` takes a box and a page number.
        let draw: extern "C" fn(Id, Sel, Rect, isize) = unsafe { std::mem::transmute(found) };
        draw(formatter, selector, rect, page);
    }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let_go(this);
    object_dealloc(this, selector);
}
