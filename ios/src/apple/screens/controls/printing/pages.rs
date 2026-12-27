//! What a program gives to be printed, made into the pages of one PDF.
//!
//! Used by `super::interaction`. Uses `graphics::drawing` for PDFs, `core_data`, `super::super::helpers` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: a sheet of paper, things that can be printed, and writing the pages.

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{draw_document_page, merge_pdf_documents, pages_as_pdf, read_document};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::screens::views::image_points;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The paper and the part of it a printer reaches, in points.
#[derive(Clone, Copy)]
pub(super) struct Sheet {
    pub(super) paper: Rect,
    pub(super) printable: Rect,
}

/// One thing to print, ready to be drawn.
enum Item {
    /// The document, how many pages it has, and its bytes.
    Document(Id, usize, Vec<u8>),
    Picture(Id),
}

/// A finished PDF and how many pages it has.
pub(super) struct Pages {
    pub(super) bytes: Vec<u8>,
    pub(super) count: usize,
}

// ----- Things that can be printed -----

fn item_from_bytes(bytes: &[u8]) -> Option<Item> {
    if let Some((document, count)) = read_document(bytes) {
        counted::autorelease(document);
        return (count > 0).then(|| Item::Document(document, count, bytes.to_vec()));
    }
    let object = counted::autorelease(data::make(bytes));
    let picture = runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[object]);
    (picture != 0).then_some(Item::Picture(picture))
}

fn item_at(url: Id) -> Option<Item> {
    let path = runtime::send(url, "path", &[]);
    let is_file = runtime::send(url, "isFileURL", &[]) & 0xFF != 0;
    let bytes = (is_file && path != 0).then(|| std::fs::read(string::get(path)).ok())??;
    item_from_bytes(&bytes)
}

fn item_of(given: Id) -> Option<Item> {
    let is_kind = |name: &str| runtime::send(given, "isKindOfClass:", &[runtime::class_named(name)]) & 0xFF != 0;
    if is_kind("UIImage") {
        Some(Item::Picture(given))
    } else if is_kind("NSURL") {
        item_at(given)
    } else if is_kind("NSData") {
        item_from_bytes(&data::bytes(given))
    } else {
        None
    }
}

pub(super) fn can_print(given: Id) -> bool {
    given != 0 && item_of(given).is_some()
}

/// The program's own page renderer, or one made for its formatter.
fn renderer_of(controller: Id) -> Id {
    let own = get_id(controller, "printPageRenderer");
    let formatter = get_id(controller, "printFormatter");
    if own != 0 || formatter == 0 {
        return own;
    }
    let made = counted::autorelease(new_object("UIPrintPageRenderer"));
    runtime::send(made, "addPrintFormatter:startingAtPageAtIndex:", &[formatter, 0]);
    made
}

fn items_of(controller: Id) -> Vec<Item> {
    let several = get_id(controller, "printingItems");
    let given = match several {
        0 => vec![get_id(controller, "printingItem")],
        several => collections::array_items(several),
    };
    given
        .into_iter()
        .filter(|item| *item != 0)
        .filter_map(item_of)
        .collect()
}

pub(super) fn has_something(controller: Id) -> bool {
    renderer_of(controller) != 0 || !items_of(controller).is_empty()
}

// ----- Writing the pages -----

/// The pages of what the controller was given on this paper; nothing if there is nothing to print.
pub(super) fn written(controller: Id, sheet: Sheet) -> Option<Pages> {
    let renderer = renderer_of(controller);
    if renderer != 0 {
        return rendered(renderer, sheet);
    }
    let items = items_of(controller);
    // A single document is printed as it is, whatever is in it.
    if let [Item::Document(_, count, bytes)] = items.as_slice() {
        return Some(Pages {
            bytes: bytes.clone(),
            count: *count,
        });
    }
    let has_document = items.iter().any(|item| matches!(item, Item::Document(..)));
    if has_document {
        let mut parts: Vec<Vec<u8>> = Vec::with_capacity(items.len());
        for item in &items {
            match item {
                Item::Document(_, _, bytes) => parts.push(bytes.clone()),
                Item::Picture(picture) => {
                    parts.push(pages_as_pdf(sheet.paper, |next_page| {
                        next_page();
                        draw_picture(*picture, sheet.printable);
                    }));
                }
            }
        }
        let slices: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        if let Some((bytes, count)) = merge_pdf_documents(&slices) {
            return Some(Pages { bytes, count });
        }
    }
    let mut count = 0;
    let bytes = pages_as_pdf(sheet.paper, |next_page| {
        for item in &items {
            match item {
                Item::Document(document, pages, _) => {
                    for number in 1..=*pages {
                        next_page();
                        draw_document_page(*document, number, sheet.printable);
                    }
                    count += pages;
                }
                Item::Picture(picture) => {
                    next_page();
                    draw_picture(*picture, sheet.printable);
                    count += 1;
                }
            }
        }
    });
    (count > 0).then_some(Pages { bytes, count })
}

fn rendered(renderer: Id, sheet: Sheet) -> Option<Pages> {
    // The two places are read-only in public, but a renderer's own class keeps them under these names.
    send_struct(renderer, "setPaperRect:", sheet.paper);
    send_struct(renderer, "setPrintableRect:", sheet.printable);
    let count = usize::try_from(runtime::send(renderer, "numberOfPages", &[]) as isize).unwrap_or(0);
    if count == 0 {
        return None;
    }
    runtime::send(renderer, "prepareForDrawingPages:", &[0, count]);
    let selector = runtime::sel("drawPageAtIndex:inRect:");
    let draw = runtime::imp_for(renderer, selector)?;
    // SAFETY: the method takes a page's number and its rectangle, for our class and for a program's own.
    let draw: extern "C" fn(Id, runtime::Sel, isize, Rect) = unsafe { std::mem::transmute(draw) };
    let bytes = pages_as_pdf(sheet.paper, |next_page| {
        for page in 0..count {
            next_page();
            draw(renderer, selector, page as isize, sheet.paper);
        }
    });
    Some(Pages { bytes, count })
}

/// A picture as large as the printable part lets it be, in the middle.
fn draw_picture(picture: Id, room: Rect) {
    let size = image_points(picture);
    if size.width <= 0.0 || size.height <= 0.0 {
        return;
    }
    let scale = (room.size.width / size.width).min(room.size.height / size.height);
    let size = Size {
        width: size.width * scale,
        height: size.height * scale,
    };
    let origin = Point {
        x: room.origin.x + (room.size.width - size.width) / 2.0,
        y: room.origin.y + (room.size.height - size.height) / 2.0,
    };
    send_struct(picture, "drawInRect:", Rect { origin, size });
}
