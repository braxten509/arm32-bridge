//! What a web view draws for a page: its text, a picture or the first page of a PDF.
//!
//! Used by `super` when a load is committed and by the view's look settings. Uses the controls'
//! plain page drawing, UIKit's picture classes and the Core Graphics PDF calls.
//!
//! Main parts, in order: `register`, drawing content, pictures, PDF pages and the look settings.

use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::{color_of, show_web_page};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;

const PICTURE: &str = "pagePicture";

pub(super) fn register(web: Class) {
    methods(
        web,
        &[
            ("pageZoom", page_zoom as usize),
            ("setPageZoom:", set_page_zoom as usize),
            ("themeColor", theme_color as usize),
            ("underPageBackgroundColor", under_page_color as usize),
            ("setUnderPageBackgroundColor:", set_under_page_color as usize),
        ],
    );
}

/// Takes away what was drawn here, as the phone's viewer shows the page.
pub(super) fn clear(view: Id, page: &str) {
    remove_picture(view);
    if property_get(view, "contentLabel").is_some_and(|label| label != 0) {
        show_web_page(view, "");
    }
    property_set_object(view, "themeColorShown", page_theme_color(page));
}

/// Draws the content and answers with the page's title.
pub(super) fn content(view: Id, kind: &str, bytes: &[u8]) -> String {
    remove_picture(view);
    let picture = if kind == "application/pdf" {
        pdf_picture(view, bytes)
    } else if kind.starts_with("image/") && kind != "image/svg+xml" {
        let held = data::make(bytes);
        let picture = runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[held]);
        crate::apple::shared::counted::release(held);
        picture
    } else {
        0
    };
    if picture != 0 {
        show_web_page(view, "");
        show_picture(view, picture);
        property_set_object(view, "themeColorShown", 0);
        return String::new();
    }
    let page = String::from_utf8_lossy(bytes);
    show_web_page(view, &page);
    property_set_object(view, "themeColorShown", page_theme_color(&page));
    title_of(&page).to_string()
}

/// What stands between a page's title marks, or nothing.
pub(super) fn title_of(page: &str) -> &str {
    let lower = page.to_ascii_lowercase();
    let start = lower
        .find("<title")
        .and_then(|mark| Some(mark + lower[mark..].find('>')? + 1));
    let end = lower.find("</title>");
    match (start, end) {
        (Some(start), Some(end)) if start <= end => page[start..end].trim(),
        _ => "",
    }
}

fn remove_picture(view: Id) {
    if let Some(shown) = property_get(view, PICTURE).filter(|&shown| shown != 0) {
        runtime::send(shown as Id, "removeFromSuperview", &[]);
        property_set_object(view, PICTURE, 0);
    }
}

fn show_picture(view: Id, picture: Id) {
    let bounds: Rect = ask(view, "bounds");
    let holder = runtime::send(runtime::class_named("UIImageView"), "alloc", &[]);
    let holder = runtime::send(holder, "initWithImage:", &[picture]);
    let size: Size = ask(picture, "size");
    let scale = if size.width > bounds.size.width && size.width > 0.0 {
        bounds.size.width / size.width
    } else {
        1.0
    };
    let selector = runtime::sel("setFrame:");
    if let Some(set_frame) = runtime::imp_for(holder, selector) {
        // SAFETY: `setFrame:` takes a rectangle and answers nothing.
        let set_frame: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(set_frame) };
        let frame = Rect::new(0.0, 0.0, size.width * scale, size.height * scale);
        set_frame(holder, selector, frame);
    }
    runtime::send(view, "addSubview:", &[holder]);
    property_set_object(view, PICTURE, holder);
    crate::apple::shared::counted::release(holder);
}

fn function(name: &str) -> Option<usize> {
    symbols::lookup(name).map(|(address, _)| address)
}

/// The first page of a PDF as a picture as wide as the view.
fn pdf_picture(view: Id, bytes: &[u8]) -> Id {
    let (Some(provider), Some(open), Some(page_of)) = (
        function("CGDataProviderCreateWithCFData"),
        function("CGPDFDocumentCreateWithProvider"),
        function("CGPDFDocumentGetPage"),
    ) else {
        return 0;
    };
    let (Some(box_of), Some(begin), Some(current), Some(draw), Some(take), Some(end)) = (
        function("CGPDFPageGetBoxRect"),
        function("UIGraphicsBeginImageContext"),
        function("UIGraphicsGetCurrentContext"),
        function("CGContextDrawPDFPage"),
        function("UIGraphicsGetImageFromCurrentImageContext"),
        function("UIGraphicsEndImageContext"),
    ) else {
        return 0;
    };
    // SAFETY: each address is the registered C function of that name, used with its C signature.
    unsafe {
        let provider: extern "C" fn(Id) -> Id = std::mem::transmute(provider);
        let open: extern "C" fn(Id) -> Id = std::mem::transmute(open);
        let page_of: extern "C" fn(Id, usize) -> Id = std::mem::transmute(page_of);
        let box_of: extern "C" fn(Id, i32) -> Rect = std::mem::transmute(box_of);
        let begin: extern "C" fn(Size) = std::mem::transmute(begin);
        let current: extern "C" fn() -> Id = std::mem::transmute(current);
        let draw: extern "C" fn(Id, Id) = std::mem::transmute(draw);
        let take: extern "C" fn() -> Id = std::mem::transmute(take);
        let end: extern "C" fn() = std::mem::transmute(end);
        let held = data::make(bytes);
        let source = provider(held);
        let document = open(source);
        let page = if document == 0 { 0 } else { page_of(document, 1) };
        let mut picture = 0;
        if page != 0 {
            let media = box_of(page, 0);
            let bounds: Rect = ask(view, "bounds");
            let width = bounds.size.width.max(1.0);
            let height = width * media.size.height / media.size.width.max(1.0);
            begin(Size { width, height });
            let context = current();
            flip(context, width / media.size.width.max(1.0), height);
            draw(context, page);
            picture = take();
            end();
        }
        crate::apple::shared::counted::release(document);
        crate::apple::shared::counted::release(source);
        crate::apple::shared::counted::release(held);
        picture
    }
}

/// PDF pages draw upwards, pictures downwards.
fn flip(context: Id, scale: f64, height: f64) {
    let (Some(translate), Some(scaled)) = (function("CGContextTranslateCTM"), function("CGContextScaleCTM")) else {
        return;
    };
    // SAFETY: both take a context and two numbers.
    unsafe {
        let translate: extern "C" fn(Id, f64, f64) = std::mem::transmute(translate);
        let scaled: extern "C" fn(Id, f64, f64) = std::mem::transmute(scaled);
        translate(context, 0.0, height);
        scaled(context, scale, -scale);
    }
}

extern "C" fn page_zoom(this: Id, _: Sel) -> f64 {
    property_get(this, "pageZoom").map_or(1.0, f64::from_bits)
}

extern "C" fn set_page_zoom(this: Id, _: Sel, zoom: f64) {
    property_set(this, "pageZoom", zoom.to_bits());
    let Some(label) = property_get(this, "contentLabel").filter(|&label| label != 0) else {
        return;
    };
    let font = runtime::class_named("UIFont");
    let selector = runtime::sel("systemFontOfSize:");
    let class = runtime::lock().class_of(font);
    let found = runtime::lock().lookup(class, selector);
    if let Some(make) = found {
        // SAFETY: `+systemFontOfSize:` takes a number and answers a font.
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(make) };
        runtime::send(label as Id, "setFont:", &[make(font, selector, 17.0 * zoom)]);
    }
}

extern "C" fn theme_color(this: Id, _: Sel) -> Id {
    property_get(this, "themeColorShown").unwrap_or(0) as Id
}

extern "C" fn under_page_color(this: Id, selector: Sel) -> Id {
    match property_get(this, "underPageBackgroundColor") {
        Some(color) if color != 0 => color as Id,
        _ => theme_color(this, selector),
    }
}

extern "C" fn set_under_page_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "underPageBackgroundColor", color);
}

/// The text the view shows, for finding words in it.
pub(in crate::apple::services::web_kit) fn shown_text(view: Id) -> String {
    match property_get(view, "contentLabel") {
        Some(label) if label != 0 => string::get(runtime::send(label as Id, "text", &[])),
        _ => String::new(),
    }
}

/// The lowercased MIME type of an `NSURLResponse`.
pub(super) fn mime_of(response: Id) -> String {
    string::get(runtime::send(response, "MIMEType", &[])).to_ascii_lowercase()
}

/// Kinds a web view shows itself.
pub(super) fn can_show(kind: &str) -> bool {
    kind.is_empty()
        || kind.starts_with("text/")
        || kind.starts_with("image/")
        || [
            "application/xhtml+xml",
            "application/json",
            "application/xml",
            "application/javascript",
            "application/pdf",
        ]
        .contains(&kind)
}

/// The kind of a file by the ending of its name.
pub(in crate::apple::services::web_kit) fn kind_of_name(name: &str) -> &'static str {
    let ending = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ending.as_str() {
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "txt" => "text/plain",
        "css" => "text/css",
        "js" => "application/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A color the page asks its app to use, from `<meta name="theme-color">`.
fn page_theme_color(page: &str) -> Id {
    let lower = page.to_ascii_lowercase();
    let Some(mark) = lower.find("theme-color") else {
        return 0;
    };
    let tag_start = lower[..mark].rfind('<').unwrap_or(mark);
    let tag_end = lower[mark..].find('>').map_or(lower.len(), |end| mark + end);
    let tag = &lower[tag_start..tag_end];
    let Some(at) = tag.find("content=") else {
        return 0;
    };
    let value = tag[at + 8..].trim_start_matches(['"', '\'']);
    let Some(digits) = value.strip_prefix('#') else {
        return 0;
    };
    let digits: String = digits.chars().take_while(char::is_ascii_hexdigit).collect();
    let digits = match digits.len() {
        3 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
        6 => digits,
        _ => return 0,
    };
    let part = |from: usize| u8::from_str_radix(&digits[from..from + 2], 16).map_or(0.0, f64::from) / 255.0;
    color_of([part(0), part(2), part(4), 1.0])
}
