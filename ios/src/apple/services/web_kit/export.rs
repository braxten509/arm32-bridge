//! A web view's page as a PDF or a web archive, and finding words in it.
//!
//! Used by `super` for registration. Uses the Core Graphics PDF calls, `NSPropertyListSerialization`,
//! `super::loading` for what is shown and the label the page is drawn with.
//!
//! Main parts, in order: `register`, PDF, web archives, finding and marking a match.

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::{later, script_content};
use crate::apple::screens::web_pages;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Single};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols;

use super::loading::shown_text;
use super::{answer_later, refusal_of};

/// `WKPDFConfiguration.rect` when nobody set it: `CGRectNull`.
const NO_RECT: Rect = Rect {
    origin: crate::apple::graphics::geometry::Point {
        x: f64::INFINITY,
        y: f64::INFINITY,
    },
    size: crate::apple::graphics::geometry::Size {
        width: 0.0,
        height: 0.0,
    },
};
const BINARY_PLIST: usize = 200;

const CLASSES: &[Described] = &[
    Described {
        name: "WKFindConfiguration",
        properties: &[
            ("backwards", Flag(false)),
            ("caseSensitive", Flag(false)),
            ("wraps", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "WKFindResult",
        properties: &[("matchFound", Flag(false))],
        ..BARE
    },
    Described {
        name: "WKPDFConfiguration",
        properties: &[("allowTransparentBackground", Flag(false)), ("pageScale", Single(1.0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let pdf = runtime::class_named("WKPDFConfiguration");
    methods(pdf, &[("rect", rect as usize), ("setRect:", set_rect as usize)]);
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("createPDFWithConfiguration:completionHandler:", create_pdf as usize),
            ("createWebArchiveDataWithCompletionHandler:", create_archive as usize),
            ("findString:withConfiguration:completionHandler:", find as usize),
        ],
    );
}

extern "C" fn rect(this: Id, _: Sel) -> Rect {
    match property_get(this, "rectGiven") {
        Some(1) => {
            let number = |key| property_get(this, key).map_or(0.0, f64::from_bits);
            Rect::new(
                number("rectX"),
                number("rectY"),
                number("rectWidth"),
                number("rectHeight"),
            )
        }
        _ => NO_RECT,
    }
}

extern "C" fn set_rect(this: Id, _: Sel, rect: Rect) {
    property_set(this, "rectGiven", u64::from(rect.origin.x.is_finite()));
    for (key, value) in [
        ("rectX", rect.origin.x),
        ("rectY", rect.origin.y),
        ("rectWidth", rect.size.width),
        ("rectHeight", rect.size.height),
    ] {
        property_set(this, key, value.to_bits());
    }
}

// ----- PDF -----

fn function(name: &str) -> usize {
    symbols::lookup(name).map_or(0, |(address, _)| address)
}

/// One page of the view's `area`, as PDF bytes; nothing when the area has no size.
fn pdf_of(view: Id, area: Rect, transparent: bool) -> Option<Id> {
    if !(area.size.width >= 1.0 && area.size.height >= 1.0) {
        return None;
    }
    let names = [
        "CGDataConsumerCreateWithCFData",
        "CGPDFContextCreate",
        "CGPDFContextBeginPage",
        "CGPDFContextEndPage",
        "CGPDFContextClose",
        "CGContextTranslateCTM",
        "CGContextScaleCTM",
        "CGContextSetRGBFillColor",
        "CGContextFillRect",
    ]
    .map(function);
    if names.contains(&0) {
        return None;
    }
    let [consumer, create, begin, end, close, translate, scale, color, fill] = names;
    let output = runtime::send(runtime::class_named("NSMutableData"), "data", &[]);
    let layer = runtime::send(view, "layer", &[]);
    // SAFETY: each address is the registered C function of that name, used with its C signature.
    unsafe {
        let consumer: extern "C" fn(Id) -> Id = std::mem::transmute(consumer);
        let create: extern "C" fn(Id, *const Rect, Id) -> Id = std::mem::transmute(create);
        let begin: extern "C" fn(Id, Id) = std::mem::transmute(begin);
        let end: extern "C" fn(Id) = std::mem::transmute(end);
        let close: extern "C" fn(Id) = std::mem::transmute(close);
        let translate: extern "C" fn(Id, f64, f64) = std::mem::transmute(translate);
        let scale: extern "C" fn(Id, f64, f64) = std::mem::transmute(scale);
        let color: extern "C" fn(Id, f64, f64, f64, f64) = std::mem::transmute(color);
        let fill: extern "C" fn(Id, Rect) = std::mem::transmute(fill);
        let page = Rect::new(0.0, 0.0, area.size.width, area.size.height);
        let destination = consumer(output);
        let context = create(destination, &page, 0);
        begin(context, 0);
        if !transparent {
            color(context, 1.0, 1.0, 1.0, 1.0);
            fill(context, page);
        }
        translate(context, 0.0, area.size.height);
        scale(context, 1.0, -1.0);
        translate(context, -area.origin.x, -area.origin.y);
        runtime::send(layer, "renderInContext:", &[context]);
        end(context);
        close(context);
        counted::release(context);
        counted::release(destination);
    }
    Some(output)
}

extern "C" fn create_pdf(this: Id, _: Sel, configuration: Id, handler: usize) {
    let asked = if configuration == 0 {
        NO_RECT
    } else {
        rect(configuration, 0)
    };
    let area = if asked.origin.x.is_finite() {
        asked
    } else {
        ask(this, "bounds")
    };
    let transparent = configuration != 0 && property_get(configuration, "allowTransparentBackground") == Some(1);
    match pdf_of(this, area, transparent) {
        Some(bytes) => answer_later(handler, [bytes, 0, 0], &[bytes]),
        None => {
            let error = refusal_of(1, "The page area has no size");
            answer_later(handler, [0, error, 0], &[error]);
        }
    }
}

// ----- Web archives -----

extern "C" fn create_archive(this: Id, _: Sel, handler: usize) {
    let bytes = property_get(this, "shownData").unwrap_or(0) as Id;
    let response = property_get(this, "shownResponse").unwrap_or(0) as Id;
    if bytes == 0 || response == 0 {
        let error = refusal_of(1, "No page is shown");
        return answer_later(handler, [0, error, 0], &[error]);
    }
    let entry = |name: &str, value: Id| (string::hand_out(name), value);
    let url = runtime::send(response, "URL", &[]);
    let kind = runtime::send(response, "MIMEType", &[]);
    let main = [
        entry("WebResourceData", bytes),
        entry("WebResourceURL", runtime::send(url, "absoluteString", &[])),
        entry("WebResourceMIMEType", kind),
        entry("WebResourceTextEncodingName", string::hand_out("UTF-8")),
        entry("WebResourceFrameName", string::hand_out("")),
    ];
    let main = collections::dictionary_from(&main);
    let archive = collections::dictionary_from(&[entry("WebMainResource", main)]);
    let written = runtime::send(
        runtime::class_named("NSPropertyListSerialization"),
        "dataWithPropertyList:format:options:error:",
        &[archive, BINARY_PLIST, 0, 0],
    );
    counted::release(archive);
    counted::release(main);
    if written == 0 || !data::is_data(written) {
        let error = refusal_of(1, "The page can’t be archived");
        return answer_later(handler, [0, error, 0], &[error]);
    }
    answer_later(handler, [written, 0, 0], &[written]);
}

// ----- Finding -----

/// The next place of `wanted` in the page from the last one, in UTF-16 units.
fn next_match(page: &[u16], wanted: &[u16], last: Option<usize>, backwards: bool, wraps: bool) -> Option<usize> {
    if wanted.is_empty() || wanted.len() > page.len() {
        return None;
    }
    let places = page.len() - wanted.len() + 1;
    let matches = |place: &usize| page[*place..*place + wanted.len()] == *wanted;
    if backwards {
        let before = last.unwrap_or(places).min(places);
        (0..before)
            .rev()
            .find(matches)
            .or_else(|| wraps.then(|| (before..places).rev().find(matches)).flatten())
    } else {
        let after = last.map_or(0, |last| last + 1).min(places);
        (after..places)
            .find(matches)
            .or_else(|| wraps.then(|| (0..after).find(matches)).flatten())
    }
}

fn folded(text: &str, keep_case: bool) -> Vec<u16> {
    if keep_case {
        text.encode_utf16().collect()
    } else {
        // One letter for one letter, so places stay the same.
        text.chars()
            .map(|letter| {
                let mut lower = letter.to_lowercase();
                match (lower.next(), lower.next()) {
                    (Some(one), None) if one.len_utf16() == letter.len_utf16() => one,
                    _ => letter,
                }
            })
            .collect::<String>()
            .encode_utf16()
            .collect()
    }
}

extern "C" fn find(this: Id, _: Sel, wanted: Id, configuration: Id, handler: usize) {
    let flag = |key, usual| match configuration {
        0 => usual,
        configuration => property_get(configuration, key).map_or(usual, |value| value != 0),
    };
    let keep_case = flag("caseSensitive", false);
    if web_pages::is_open(this) {
        let script = format!(
            "window.find({}, {keep_case}, {}, {})",
            web_pages::quoted(&string::get(wanted)),
            flag("backwards", false),
            flag("wraps", true)
        );
        return find_in_page(this, &script, handler);
    }
    let page = shown_text(this);
    let wanted = string::get(wanted);
    let last = property_get(this, "findPlace")
        .filter(|&place| place != 0)
        .map(|place| place as usize - 1);
    let found = next_match(
        &folded(&page, keep_case),
        &folded(&wanted, keep_case),
        last,
        flag("backwards", false),
        flag("wraps", true),
    );
    property_set(this, "findPlace", found.map_or(0, |place| place as u64 + 1));
    mark(this, &page, found.map(|place| (place, wanted.encode_utf16().count())));
    let result = super::autoreleased("WKFindResult");
    property_set(result, "matchFound", u64::from(found.is_some()));
    answer_later(handler, [result, 0, 0], &[result]);
}

/// Has the phone's viewer find and mark a match in a real page.
fn find_in_page(view: Id, script: &str, handler: usize) {
    let handler = block_copy(handler as *mut BlockHeader) as usize;
    web_pages::run(view, script_content::world_of_pages(), script, move |found| {
        later(move || {
            let result = super::autoreleased("WKFindResult");
            property_set(result, "matchFound", u64::from(found == "true"));
            answer_later(handler, [result, 0, 0], &[result]);
            block_release(handler as *mut BlockHeader);
        });
    });
}

/// Paints the match behind the words of the page, as Safari marks what it found.
fn mark(view: Id, page: &str, found: Option<(usize, usize)>) {
    let Some(label) = property_get(view, "contentLabel").filter(|&label| label != 0) else {
        return;
    };
    let held = string::make(page);
    let text = runtime::send(runtime::class_named("NSMutableAttributedString"), "alloc", &[]);
    let text = runtime::send(text, "initWithString:", &[held]);
    counted::release(held);
    if let Some((place, length)) = found {
        let yellow = runtime::send(runtime::class_named("UIColor"), "yellowColor", &[]);
        let name = string::hand_out("NSBackgroundColor");
        runtime::send(text, "addAttribute:value:range:", &[name, yellow, place, length]);
    }
    runtime::send(label as Id, "setAttributedText:", &[text]);
    property_set_object(view, "findMarked", text);
    counted::release(text);
}
