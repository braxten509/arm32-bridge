//! UIKit's PDF contexts (`UIGraphicsBeginPDF…`) and `UIGraphicsPDFRenderer` with its format and context.
//!
//! Used by `super::register`. Uses `super::context` for the document, `super::super::context_calls` for the
//! graphics stack, `core_data`, `shared`, `loader::symbols` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, beginning and ending a document, pages, links and destinations, and the
//! renderer.

use std::cell::RefCell;

use super::context::{self, page_box};
use super::{begin_page_with_info, end_page};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::drawing::context_calls::{
    context_get_ctm, context_restore_gstate, context_save_gstate, context_scale_ctm, context_translate_ctm,
    graphics_pop_context, graphics_push_context,
};
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// A UIKit PDF context that is open, and whether a page is being drawn in it.
struct Open {
    context: Id,
    in_page: bool,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

const FORMAT: &[Described] = &[Described {
    name: "UIGraphicsPDFRendererFormat",
    parent: "UIGraphicsRendererFormat",
    properties: &[("documentInfo", Copied)],
    ..BARE
}];

pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("UIGraphicsBeginPDFContextToFile", begin_to_file as usize),
        ("UIGraphicsBeginPDFContextToData", begin_to_data as usize),
        ("UIGraphicsEndPDFContext", end as usize),
        ("UIGraphicsBeginPDFPage", begin_page as usize),
        ("UIGraphicsBeginPDFPageWithInfo", begin_page_with_details as usize),
        ("UIGraphicsGetPDFContextBounds", bounds as usize),
        ("UIGraphicsSetPDFContextURLForRect", set_url as usize),
        ("UIGraphicsAddPDFContextDestinationAtPoint", add_destination as usize),
        ("UIGraphicsSetPDFContextDestinationForRect", set_destination as usize),
    ] {
        registry.function(name, function);
    }
}

/// The renderer classes, registered once `UIGraphicsRenderer` is.
pub(in crate::apple::graphics::drawing) fn register_renderer() {
    describe(FORMAT);
    let renderer = define_class("UIGraphicsPDFRenderer", "UIGraphicsRenderer", 8);
    methods(
        renderer,
        &[
            ("initWithBounds:format:", init_with_format as usize),
            ("format", renderer_format as usize),
            ("allowsImageOutput", no as usize),
            ("PDFDataWithActions:", data_with_actions as usize),
            ("writePDFToURL:withActions:error:", write_to_url as usize),
            ("runDrawingActions:completionActions:error:", run_actions as usize),
        ],
    );
    let drawing = define_class("UIGraphicsPDFRendererContext", "UIGraphicsRendererContext", 8);
    methods(
        drawing,
        &[
            ("beginPage", renderer_page as usize),
            ("beginPageWithBounds:pageInfo:", renderer_page_with as usize),
            ("pdfContextBounds", renderer_bounds as usize),
            ("setURL:forRect:", renderer_url as usize),
            ("addDestinationWithName:atPoint:", renderer_add_destination as usize),
            ("setDestinationWithName:forRect:", renderer_set_destination as usize),
        ],
    );
}

// ----- Beginning and ending -----

/// Makes the context current, ready for its first page; `media_box` empty means US Letter.
fn open(consumer: Id, path: Option<String>, media_box: Rect, info: Id) -> bool {
    let empty = media_box.size.width <= 0.0 || media_box.size.height <= 0.0;
    let given = if empty {
        std::ptr::null()
    } else {
        &media_box as *const Rect
    };
    let made = context::make_pdf_context(consumer, path, given, info);
    if made == 0 {
        return false;
    }
    graphics_push_context(made);
    OPEN.with(|open| {
        open.borrow_mut().push(Open {
            context: made,
            in_page: false,
        })
    });
    true
}

extern "C" fn begin_to_file(path: Id, media_box: Rect, info: Id) -> bool {
    path != 0 && open(0, Some(string::get(path)), media_box, info)
}

pub(super) extern "C" fn begin_to_data(into: Id, media_box: Rect, info: Id) {
    if into == 0 {
        return;
    }
    let Some((found, _)) = crate::loader::symbols::lookup("_CGDataConsumerCreateWithCFData") else {
        return;
    };
    // `CGDataConsumerCreateWithCFData` takes a data object and answers a consumer the caller releases.
    let make: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(found) };
    let consumer = make(into);
    open(consumer, None, media_box, info);
    counted::release(consumer);
}

/// Ends the page being drawn, if any.
fn finish_page(context: Id, in_page: bool) {
    if in_page {
        context_restore_gstate(context);
        end_page(context);
    }
}

pub(super) extern "C" fn end() {
    let Some(last) = OPEN.with(|open| open.borrow_mut().pop()) else {
        crate::log!("UIGraphicsEndPDFContext: no PDF context is open");
        return;
    };
    finish_page(last.context, last.in_page);
    context::pdf_context_close(last.context);
    graphics_pop_context();
    counted::release(last.context);
}

// ----- Pages -----

pub(super) fn current() -> Option<(Id, bool)> {
    OPEN.with(|open| open.borrow().last().map(|last| (last.context, last.in_page)))
}

/// Begins a page of this box, with UIKit's places: the origin at the top left, `y` going down.
fn new_page(media_box: Option<Rect>, page_info: Id) {
    let Some((context, in_page)) = current() else {
        crate::log!("UIGraphicsBeginPDFPage: no PDF context is open");
        return;
    };
    finish_page(context, in_page);
    let media_box = media_box.filter(|media_box| media_box.size.width > 0.0 && media_box.size.height > 0.0);
    let pointer = media_box
        .as_ref()
        .map_or(std::ptr::null(), |found| found as *const Rect);
    begin_page_with_info(context, pointer, page_info);
    OPEN.with(|open| {
        if let Some(last) = open.borrow_mut().last_mut() {
            last.in_page = true;
        }
    });
    let Some(page) = page_box(context) else {
        return;
    };
    context_save_gstate(context);
    // `start_canvas` already scales points into backing pixels with origin at bottom-left; flip y for UIKit.
    context_translate_ctm(context, 0.0, page.size.height + 2.0 * page.origin.y);
    context_scale_ctm(context, 1.0, -1.0);
}

/// Pixels per point, across and down, of the bitmap a page of this box is drawn into.
fn resolution(context: Id, page: Rect) -> (f64, f64) {
    let pixels = |name: &str| {
        crate::loader::symbols::lookup(name).map_or(0, |(found, _)| {
            // Both functions take a bitmap context and answer a size in pixels.
            let ask: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(found) };
            ask(context)
        })
    };
    let across = pixels("_CGBitmapContextGetWidth") as f64 / page.size.width;
    let down = pixels("_CGBitmapContextGetHeight") as f64 / page.size.height;
    (across, down)
}

pub(super) extern "C" fn begin_page() {
    new_page(None, 0);
}

extern "C" fn begin_page_with_details(media_box: Rect, info: Id) {
    new_page(Some(media_box), info);
}

extern "C" fn bounds() -> Rect {
    current().and_then(|(context, _)| page_box(context)).unwrap_or_default()
}

// ----- Links and destinations -----

/// From the places being drawn in to the page's own points, or nothing outside a PDF context.
///
/// A page is drawn on a finer canvas, which programs are not to notice.
pub(in crate::apple::graphics::drawing) fn to_paper(context: Id, transform: Transform) -> Option<Transform> {
    let page = page_box(context)?;
    let (across, up) = resolution(context, page);
    let from_canvas = Transform {
        a: 1.0 / across,
        b: 0.0,
        c: 0.0,
        d: 1.0 / up,
        tx: page.origin.x,
        ty: page.origin.y,
    };
    Some(geometry::concat(transform, from_canvas))
}

/// A point of UIKit's places, through the current transform, in the page's own.
fn on_paper(context: Id, point: Point) -> Point {
    let transform = to_paper(context, context_get_ctm(context)).unwrap_or(IDENTITY);
    let (x, y) = geometry::apply(transform, point.x, point.y);
    Point { x, y }
}

fn box_on_paper(context: Id, rect: Rect) -> Rect {
    let (left, top) = (rect.origin.x, rect.origin.y);
    let (right, bottom) = (left + rect.size.width, top + rect.size.height);
    let corners =
        [(left, top), (right, top), (left, bottom), (right, bottom)].map(|(x, y)| on_paper(context, Point { x, y }));
    let min_x = corners.iter().map(|corner| corner.x).fold(f64::INFINITY, f64::min);
    let max_x = corners.iter().map(|corner| corner.x).fold(f64::NEG_INFINITY, f64::max);
    let min_y = corners.iter().map(|corner| corner.y).fold(f64::INFINITY, f64::min);
    let max_y = corners.iter().map(|corner| corner.y).fold(f64::NEG_INFINITY, f64::max);
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn set_url(url: Id, rect: Rect) {
    if let Some((context, _)) = current() {
        context::set_url_for_rect(context, url, box_on_paper(context, rect));
    }
}

extern "C" fn add_destination(name: Id, point: Point) {
    if let Some((context, _)) = current() {
        context::add_destination_at_point(context, name, on_paper(context, point));
    }
}

extern "C" fn set_destination(name: Id, rect: Rect) {
    if let Some((context, _)) = current() {
        context::set_destination_for_rect(context, name, box_on_paper(context, rect));
    }
}

// ----- The renderer -----

extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn init_with_format(this: Id, _: Sel, area: Rect, format: Id) -> Id {
    for (key, value) in [
        ("boundsX", area.origin.x),
        ("boundsY", area.origin.y),
        ("boundsWidth", area.size.width),
        ("boundsHeight", area.size.height),
    ] {
        property_set(this, key, value.to_bits());
    }
    property_set_object(this, "rendererFormat", format);
    this
}

extern "C" fn renderer_format(this: Id, _: Sel) -> Id {
    if let Some(format) = property_get(this, "rendererFormat").filter(|&format| format != 0) {
        return format as Id;
    }
    let class = runtime::class_named("UIGraphicsPDFRendererFormat");
    let format = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(this, "rendererFormat", format);
    counted::release(format);
    format
}

fn renderer_area(this: Id) -> Rect {
    let side = |key: &'static str| property_get(this, key).map_or(0.0, f64::from_bits);
    Rect::new(
        side("boundsX"),
        side("boundsY"),
        side("boundsWidth"),
        side("boundsHeight"),
    )
}

fn call(block: usize, drawing: Id) {
    if block != 0 {
        let header = block as *const BlockHeader;
        // A `void (^)(UIGraphicsPDFRendererContext *)` block.
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, drawing);
    }
}

/// Runs the program's blocks with a document open into `consumer` or the file at `path`.
fn render(this: Id, consumer: Id, path: Option<String>, actions: usize, completion: usize) -> bool {
    let format = renderer_format(this, runtime::sel("format"));
    let info = runtime::send(format, "documentInfo", &[]);
    if !open(consumer, path, renderer_area(this), info) {
        return false;
    }
    let drawing = runtime::send(runtime::class_named("UIGraphicsPDFRendererContext"), "new", &[]);
    let context = current().map_or(0, |(context, _)| context);
    property_set(drawing, "cgContext", context as u64);
    property_set(drawing, "contextFormat", format as u64);
    property_set_object(drawing, "renderer", this);
    call(actions, drawing);
    call(completion, drawing);
    end();
    counted::release(drawing);
    true
}

fn data_from(this: Id, actions: usize, completion: usize) -> Id {
    let into = counted::autorelease(data::make_mutable(0));
    let Some((found, _)) = crate::loader::symbols::lookup("_CGDataConsumerCreateWithCFData") else {
        return into;
    };
    // `CGDataConsumerCreateWithCFData` takes a data object and answers a consumer the caller releases.
    let make: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(found) };
    let consumer = make(into);
    render(this, consumer, None, actions, completion);
    counted::release(consumer);
    into
}

extern "C" fn data_with_actions(this: Id, _: Sel, actions: usize) -> Id {
    data_from(this, actions, 0)
}

extern "C" fn run_actions(this: Id, _: Sel, actions: usize, completion: usize, _error: *mut Id) -> bool {
    data_from(this, actions, completion);
    true
}

extern "C" fn write_to_url(this: Id, selector: Sel, url: Id, actions: usize, error: *mut Id) -> bool {
    let bytes = data::bytes(data_with_actions(this, selector, actions));
    let path = match url {
        0 => None,
        url => Some(runtime::send(url, "path", &[])).filter(|&path| path != 0),
    };
    let written = path.is_some_and(|path| std::fs::write(string::get(path), bytes).is_ok());
    if !written && !error.is_null() {
        let class = runtime::class_named("NSError");
        // `NSFileWriteUnknownError` of the Cocoa domain.
        let parts = [string::hand_out("NSCocoaErrorDomain"), 512, 0];
        // SAFETY: the program gave a place for the error.
        unsafe { *error = runtime::send(class, "errorWithDomain:code:userInfo:", &parts) };
    }
    written
}

// ----- The renderer's context -----

extern "C" fn renderer_page(this: Id, _: Sel) {
    let renderer = property_get(this, "renderer").unwrap_or(0) as Id;
    new_page(Some(renderer_area(renderer)), 0);
}

extern "C" fn renderer_page_with(_: Id, _: Sel, area: Rect, info: Id) {
    new_page(Some(area), info);
}

extern "C" fn renderer_bounds(_: Id, _: Sel) -> Rect {
    bounds()
}

// The renderer takes places on the page itself, in PDF's points from its lower left corner.

extern "C" fn renderer_url(this: Id, _: Sel, url: Id, rect: Rect) {
    context::set_url_for_rect(drawn_in(this), url, rect);
}

extern "C" fn renderer_add_destination(this: Id, _: Sel, name: Id, point: Point) {
    context::add_destination_at_point(drawn_in(this), name, point);
}

extern "C" fn renderer_set_destination(this: Id, _: Sel, name: Id, rect: Rect) {
    context::set_destination_for_rect(drawn_in(this), name, rect);
}

/// The PDF context a renderer's context draws in.
fn drawn_in(this: Id) -> Id {
    property_get(this, "cgContext").unwrap_or(0) as Id
}
