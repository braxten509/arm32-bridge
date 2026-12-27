//! `UIPrintFormatter` and its kinds: laying text, markup or a view out over pages, and drawing one page.
//!
//! Used by `super::{register, renderer}`. Uses the text layout classes, `super::super::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, where a page's content goes, settings, text layout, drawing, and views.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, new_object, Insets};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// US Letter with half an inch of margin, where a formatter with no renderer lays out.
const PRINTABLE: Rect = Rect {
    origin: Point { x: 36.0, y: 36.0 },
    size: Size {
        width: 540.0,
        height: 720.0,
    },
};
/// Text longer than this many pages is cut off.
const MOST_PAGES: usize = 2000;

pub(super) fn register() {
    let base = define_class("UIPrintFormatter", "NSObject", 8);
    methods(
        base,
        &[
            ("maximumContentHeight", maximum_height as usize),
            ("setMaximumContentHeight:", set_maximum_height as usize),
            ("maximumContentWidth", maximum_width as usize),
            ("setMaximumContentWidth:", set_maximum_width as usize),
            ("contentInsets", content_insets as usize),
            ("setContentInsets:", set_content_insets as usize),
            ("perPageContentInsets", page_insets as usize),
            ("setPerPageContentInsets:", set_page_insets as usize),
            ("startPage", start_page as usize),
            ("setStartPage:", set_start_page as usize),
            ("pageCount", page_count as usize),
            ("printPageRenderer", page_renderer as usize),
            ("removeFromPrintPageRenderer", remove as usize),
            ("rectForPageAtIndex:", rect_for_page as usize),
            ("drawInRect:forPageAtIndex:", draw as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    let simple = define_class("UISimpleTextPrintFormatter", "UIPrintFormatter", 8);
    methods(
        simple,
        &[
            ("initWithText:", init_with_text as usize),
            ("initWithAttributedText:", init_with_attributed as usize),
            ("text", text as usize),
            ("setText:", set_text as usize),
            ("attributedText", attributed_text as usize),
            ("setAttributedText:", set_attributed as usize),
            ("font", font as usize),
            ("setFont:", set_font as usize),
            ("color", color as usize),
            ("setColor:", set_color as usize),
            ("textAlignment", alignment as usize),
            ("setTextAlignment:", set_alignment as usize),
        ],
    );
    let markup = define_class("UIMarkupTextPrintFormatter", "UIPrintFormatter", 8);
    methods(
        markup,
        &[
            ("initWithMarkupText:", init_with_markup as usize),
            ("markupText", markup_text as usize),
            ("setMarkupText:", set_markup as usize),
        ],
    );
    let view = define_class("UIViewPrintFormatter", "UIPrintFormatter", 8);
    methods(view, &[("view", view_of as usize)]);
    methods(
        runtime::class_named("UIView"),
        &[
            ("viewPrintFormatter", view_formatter as usize),
            ("drawRect:forViewPrintFormatter:", draw_view as usize),
        ],
    );
}

// ----- Where a page's content goes -----

fn real(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

fn insets(this: Id, keys: [&'static str; 4]) -> Insets {
    let [top, left, bottom, right] = keys.map(|key| real(this, key));
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

const CONTENT: [&str; 4] = ["content.top", "content.left", "content.bottom", "content.right"];
const PER_PAGE: [&str; 4] = ["page.top", "page.left", "page.bottom", "page.right"];

/// The room a renderer leaves on each page between its header and footer.
fn page_area(this: Id) -> Rect {
    let renderer = get_id(this, "renderer");
    if renderer == 0 {
        return PRINTABLE;
    }
    let printable: Rect = ask(renderer, "printableRect");
    let header: f64 = ask(renderer, "headerHeight");
    let footer: f64 = ask(renderer, "footerHeight");
    Rect::new(
        printable.origin.x,
        printable.origin.y + header,
        printable.size.width,
        (printable.size.height - header - footer).max(0.0),
    )
}

/// The content box of a page counted from the formatter's first.
fn content_rect(this: Id, number: usize) -> Rect {
    let area = page_area(this);
    let every = insets(this, PER_PAGE);
    let whole = insets(this, CONTENT);
    // The first page also starts below the top inset of the whole content.
    let top = every.top + if number == 0 { whole.top } else { 0.0 };
    let left = every.left + whole.left;
    let mut width = area.size.width - left - every.right - whole.right;
    let mut height = area.size.height - top - every.bottom - whole.bottom;
    for (most, side) in [("maximumWidth", &mut width), ("maximumHeight", &mut height)] {
        let most = real(this, most);
        if most > 0.0 {
            *side = side.min(most);
        }
    }
    Rect::new(
        area.origin.x + left,
        area.origin.y + top,
        width.max(1.0),
        height.max(1.0),
    )
}

// ----- Settings -----

/// Forgets the pages laid out, after anything they depend on changed.
pub(super) fn forget_layout(this: Id) {
    property_set_object(this, "manager", 0);
    property_set_object(this, "storage", 0);
}

fn keep_real(this: Id, key: &'static str, value: f64) {
    property_set(this, key, value.to_bits());
    forget_layout(this);
}

extern "C" fn maximum_height(this: Id, _: Sel) -> f64 {
    real(this, "maximumHeight")
}

extern "C" fn set_maximum_height(this: Id, _: Sel, height: f64) {
    keep_real(this, "maximumHeight", height);
}

extern "C" fn maximum_width(this: Id, _: Sel) -> f64 {
    real(this, "maximumWidth")
}

extern "C" fn set_maximum_width(this: Id, _: Sel, width: f64) {
    keep_real(this, "maximumWidth", width);
}

extern "C" fn content_insets(this: Id, _: Sel) -> Insets {
    insets(this, CONTENT)
}

extern "C" fn set_content_insets(this: Id, _: Sel, value: Insets) {
    for (key, side) in CONTENT
        .into_iter()
        .zip([value.top, value.left, value.bottom, value.right])
    {
        keep_real(this, key, side);
    }
}

extern "C" fn page_insets(this: Id, _: Sel) -> Insets {
    insets(this, PER_PAGE)
}

extern "C" fn set_page_insets(this: Id, _: Sel, value: Insets) {
    for (key, side) in PER_PAGE
        .into_iter()
        .zip([value.top, value.left, value.bottom, value.right])
    {
        keep_real(this, key, side);
    }
}

extern "C" fn start_page(this: Id, _: Sel) -> isize {
    property_get(this, "startPage").unwrap_or(0) as isize
}

extern "C" fn set_start_page(this: Id, _: Sel, page: isize) {
    property_set(this, "startPage", page.max(0) as u64);
}

extern "C" fn page_renderer(this: Id, _: Sel) -> Id {
    get_id(this, "renderer")
}

extern "C" fn remove(this: Id, _: Sel) {
    let renderer = get_id(this, "renderer");
    if renderer == 0 {
        return;
    }
    counted::retain(this);
    super::renderer::drop_formatter(renderer, this);
    property_set(this, "renderer", 0);
    forget_layout(this);
    counted::release(this);
}

/// A formatter with the same content and settings, on no renderer.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    let objects = ["text", "attributedText", "font", "color", "markupText", "view"];
    for key in objects {
        property_set_object(made, key, get_id(this, key));
    }
    let numbers = ["maximumWidth", "maximumHeight", "startPage", "textAlignment"];
    for key in numbers.into_iter().chain(CONTENT).chain(PER_PAGE) {
        if let Some(value) = property_get(this, key) {
            property_set(made, key, value);
        }
    }
    made
}

// ----- Text layout -----

fn attributed_from(words: Id, attributes: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithString:attributes:", &[words, attributes]))
}

/// What a formatter of text prints, or 0 for a view's.
fn printed_text(this: Id) -> Id {
    if runtime::is_kind_of(this, runtime::class_named("UISimpleTextPrintFormatter")) {
        let given = get_id(this, "attributedText");
        if given != 0 {
            return given;
        }
        let words = get_id(this, "text");
        if words == 0 {
            return 0;
        }
        let style = counted::autorelease(new_object("NSMutableParagraphStyle"));
        runtime::send(
            style,
            "setAlignment:",
            &[alignment(this, runtime::sel("textAlignment")) as usize],
        );
        let mut pairs = vec![(string::hand_out("NSParagraphStyle"), style)];
        for (key, value) in [("NSFont", get_id(this, "font")), ("NSColor", get_id(this, "color"))] {
            if value != 0 {
                pairs.push((string::hand_out(key), value));
            }
        }
        let attributes = counted::autorelease(collections::dictionary_from(&pairs));
        return attributed_from(words, attributes);
    }
    if runtime::is_kind_of(this, runtime::class_named("UIMarkupTextPrintFormatter")) {
        return from_markup(get_id(this, "markupText"));
    }
    let view = get_id(this, "view");
    if view != 0 && runtime::is_kind_of(view, runtime::class_named("UITextView")) {
        return runtime::send(view, "attributedText", &[]);
    }
    0
}

fn from_markup(markup: Id) -> Id {
    if markup == 0 {
        return 0;
    }
    let data = runtime::send(markup, "dataUsingEncoding:", &[4]);
    let options = counted::autorelease(collections::dictionary_from(&[(
        string::hand_out("DocumentType"),
        string::hand_out("NSHTML"),
    )]));
    let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    let parts = [data, options, 0, 0];
    let made = runtime::send(made, "initWithData:options:documentAttributes:error:", &parts);
    counted::autorelease(made)
}

/// An `NSRange`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Range {
    location: usize,
    length: usize,
}

fn glyphs_in(manager: Id, container: Id) -> Range {
    let selector = runtime::sel("glyphRangeForTextContainer:");
    runtime::imp_for(manager, selector).map_or(Range::default(), |found| {
        // `-glyphRangeForTextContainer:` takes a container and answers a range.
        let ask: extern "C" fn(Id, Sel, Id) -> Range = unsafe { std::mem::transmute(found) };
        ask(manager, selector, container)
    })
}

/// The layout manager with one container for each page of a formatter's text, made when first wanted.
fn layout(this: Id, words: Id) -> Id {
    let known = get_id(this, "manager");
    if known != 0 {
        return known;
    }
    let storage = runtime::send(runtime::class_named("NSTextStorage"), "alloc", &[]);
    let storage = runtime::send(storage, "initWithAttributedString:", &[words]);
    let manager = new_object("NSLayoutManager");
    runtime::send(storage, "addLayoutManager:", &[manager]);
    let glyphs = runtime::send(manager, "numberOfGlyphs", &[]);
    for number in 0..MOST_PAGES {
        let size: Size = content_rect(this, number).size;
        let container = runtime::send(runtime::class_named("NSTextContainer"), "alloc", &[]);
        let selector = runtime::sel("initWithSize:");
        let Some(found) = runtime::imp_for(container, selector) else {
            break;
        };
        // `-initWithSize:` takes a size.
        let init: extern "C" fn(Id, Sel, Size) -> Id = unsafe { std::mem::transmute(found) };
        let container = init(container, selector, size);
        crate::apple::graphics::layers::send_struct(container, "setLineFragmentPadding:", 0.0_f64);
        runtime::send(manager, "addTextContainer:", &[container]);
        counted::release(container);
        let shown = glyphs_in(manager, container);
        if shown.length == 0 || shown.location + shown.length >= glyphs {
            break;
        }
    }
    property_set_object(this, "storage", storage);
    property_set_object(this, "manager", manager);
    counted::release(storage);
    counted::release(manager);
    manager
}

/// How wide-fitting and tall a view prints: its scale, and the points of it on each page.
fn view_pages(this: Id) -> Option<(f64, f64, usize)> {
    let view = get_id(this, "view");
    if view == 0 {
        return None;
    }
    let bounds: Rect = ask(view, "bounds");
    let whole: Size = match runtime::responds(view, "contentSize") {
        true => ask(view, "contentSize"),
        false => bounds.size,
    };
    let room = content_rect(this, 1).size;
    let width = bounds.size.width.max(whole.width);
    if width <= 0.0 || room.height <= 0.0 {
        return None;
    }
    let scale = (room.width / width).min(1.0);
    let each = room.height / scale;
    let height = whole.height.max(bounds.size.height);
    let count = ((height / each).ceil() as usize).clamp(1, MOST_PAGES);
    Some((scale, each, count))
}

pub(super) extern "C" fn page_count(this: Id, _: Sel) -> isize {
    let words = printed_text(this);
    if words != 0 {
        let containers = runtime::send(layout(this, words), "textContainers", &[]);
        return collections::array_items(containers).len() as isize;
    }
    view_pages(this).map_or(0, |(_, _, count)| count as isize)
}

// ----- Drawing -----

/// The page's number counted from the formatter's first, if the formatter is on it.
fn own_number(this: Id, page: isize) -> Option<usize> {
    let number = usize::try_from(page - start_page(this, runtime::sel("startPage"))).ok()?;
    (number < page_count(this, runtime::sel("pageCount")) as usize).then_some(number)
}

extern "C" fn rect_for_page(this: Id, _: Sel, page: isize) -> Rect {
    own_number(this, page).map_or(Rect::default(), |number| content_rect(this, number))
}

extern "C" fn draw(this: Id, _: Sel, rect: Rect, page: isize) {
    let Some(number) = own_number(this, page) else {
        return;
    };
    let words = printed_text(this);
    if words == 0 {
        draw_view_page(this, rect, number);
        return;
    }
    let manager = layout(this, words);
    let containers = collections::array_items(runtime::send(manager, "textContainers", &[]));
    let Some(&container) = containers.get(number) else {
        return;
    };
    let shown = glyphs_in(manager, container);
    for name in [
        "drawBackgroundForGlyphRange:atPoint:",
        "drawGlyphsForGlyphRange:atPoint:",
    ] {
        let selector = runtime::sel(name);
        if let Some(found) = runtime::imp_for(manager, selector) {
            // Both take a range and a point.
            let paint: extern "C" fn(Id, Sel, usize, usize, Point) = unsafe { std::mem::transmute(found) };
            paint(manager, selector, shown.location, shown.length, rect.origin);
        }
    }
}

// ----- Views -----

/// The current UIKit context.
fn current_context() -> Id {
    crate::loader::symbols::lookup("_UIGraphicsGetCurrentContext").map_or(0, |(found, _)| {
        // `UIGraphicsGetCurrentContext` takes nothing and answers the context.
        let ask: extern "C" fn() -> Id = unsafe { std::mem::transmute(found) };
        ask()
    })
}

fn call_context(name: &str, context: Id) {
    if let Some((found, _)) = crate::loader::symbols::lookup(name) {
        // These take a context only.
        let call: extern "C" fn(Id) = unsafe { std::mem::transmute(found) };
        call(context);
    }
}

fn move_context(name: &str, context: Id, x: f64, y: f64) {
    if let Some((found, _)) = crate::loader::symbols::lookup(name) {
        // `CGContextTranslateCTM` and `CGContextScaleCTM` take a context and two numbers.
        let call: extern "C" fn(Id, f64, f64) = unsafe { std::mem::transmute(found) };
        call(context, x, y);
    }
}

fn draw_view_page(this: Id, rect: Rect, number: usize) {
    let context = current_context();
    let (view, Some((scale, each, _))) = (get_id(this, "view"), view_pages(this)) else {
        return;
    };
    if context == 0 {
        return;
    }
    call_context("_CGContextSaveGState", context);
    if let Some((found, _)) = crate::loader::symbols::lookup("_CGContextClipToRect") {
        // `CGContextClipToRect` takes a context and a box.
        let clip: extern "C" fn(Id, Rect) = unsafe { std::mem::transmute(found) };
        clip(context, rect);
    }
    move_context("_CGContextTranslateCTM", context, rect.origin.x, rect.origin.y);
    move_context("_CGContextScaleCTM", context, scale, scale);
    move_context("_CGContextTranslateCTM", context, 0.0, -(number as f64) * each);
    let bounds: Rect = ask(view, "bounds");
    let selector = runtime::sel("drawRect:forViewPrintFormatter:");
    if let Some(found) = runtime::imp_for(view, selector) {
        // The method takes a box and the formatter.
        let paint: extern "C" fn(Id, Sel, Rect, Id) = unsafe { std::mem::transmute(found) };
        paint(view, selector, bounds, this);
    }
    call_context("_CGContextRestoreGState", context);
}

/// What a view draws for printing unless it says otherwise: its layer and everything in it.
extern "C" fn draw_view(this: Id, _: Sel, _rect: Rect, _formatter: Id) {
    let layer = runtime::send(this, "layer", &[]);
    runtime::send(layer, "renderInContext:", &[current_context()]);
}

extern "C" fn view_formatter(this: Id, _: Sel) -> Id {
    let made = new_object("UIViewPrintFormatter");
    property_set_object(made, "view", this);
    counted::autorelease(made)
}

extern "C" fn view_of(this: Id, _: Sel) -> Id {
    get_id(this, "view")
}

// ----- Text and markup -----

fn keep(this: Id, key: &'static str, value: Id) {
    property_set_object(this, key, value);
    forget_layout(this);
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let copy = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    keep(this, key, copy);
    counted::release(copy);
}

extern "C" fn init_with_text(this: Id, _: Sel, words: Id) -> Id {
    keep_copy(this, "text", words);
    this
}

extern "C" fn init_with_attributed(this: Id, _: Sel, words: Id) -> Id {
    keep_copy(this, "attributedText", words);
    this
}

extern "C" fn text(this: Id, _: Sel) -> Id {
    match get_id(this, "text") {
        0 => match get_id(this, "attributedText") {
            0 => 0,
            attributed => runtime::send(attributed, "string", &[]),
        },
        words => words,
    }
}

extern "C" fn set_text(this: Id, _: Sel, words: Id) {
    keep(this, "attributedText", 0);
    keep_copy(this, "text", words);
}

extern "C" fn attributed_text(this: Id, _: Sel) -> Id {
    printed_text(this)
}

extern "C" fn set_attributed(this: Id, _: Sel, words: Id) {
    keep(this, "text", 0);
    keep_copy(this, "attributedText", words);
}

extern "C" fn font(this: Id, _: Sel) -> Id {
    get_id(this, "font")
}

extern "C" fn set_font(this: Id, _: Sel, font: Id) {
    keep(this, "font", font);
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    get_id(this, "color")
}

extern "C" fn set_color(this: Id, _: Sel, color: Id) {
    keep(this, "color", color);
}

/// `NSTextAlignment`, natural unless set.
extern "C" fn alignment(this: Id, _: Sel) -> isize {
    property_get(this, "textAlignment").map_or(4, |alignment| alignment as isize)
}

extern "C" fn set_alignment(this: Id, _: Sel, alignment: isize) {
    property_set(this, "textAlignment", alignment as u64);
    forget_layout(this);
}

extern "C" fn init_with_markup(this: Id, _: Sel, markup: Id) -> Id {
    keep_copy(this, "markupText", markup);
    this
}

extern "C" fn markup_text(this: Id, _: Sel) -> Id {
    get_id(this, "markupText")
}

extern "C" fn set_markup(this: Id, _: Sel, markup: Id) {
    keep_copy(this, "markupText", markup);
}
