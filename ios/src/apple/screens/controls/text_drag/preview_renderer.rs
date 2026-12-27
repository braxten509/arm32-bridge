//! `UITextDragPreviewRenderer`: the picture of dragged words, and the preview a text view lifts them with.
//!
//! Used by `super::{register, drag}` and programs. Uses `super::super::helpers`, the layout manager's methods,
//! `loader::symbols` for the image context, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the boxes of each line, the picture, and a text view's own preview.

use std::ops::Range;

use super::new_value;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, new_view_named};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const BOXES: [&str; 3] = ["firstLineRect", "bodyRect", "lastLineRect"];
/// Space around the words in a lifted preview.
const PADDING: f64 = 4.0;

pub(super) fn register() {
    let class = define_class("UITextDragPreviewRenderer", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithLayoutManager:range:", init as usize),
            ("initWithLayoutManager:range:unifyRects:", init_unified as usize),
            ("layoutManager", layout_manager as usize),
            ("firstLineRect", first_line as usize),
            ("bodyRect", body as usize),
            ("lastLineRect", last_line as usize),
            ("image", image as usize),
            ("adjustFirstLineRect:bodyRect:lastLineRect:textOrigin:", adjust as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, manager: Id, location: usize, length: usize) -> Id {
    measure(this, manager, location..location + length, false);
    this
}

extern "C" fn init_unified(this: Id, _: Sel, manager: Id, location: usize, length: usize, unify: u8) -> Id {
    measure(this, manager, location..location + length, unify != 0);
    this
}

extern "C" fn layout_manager(this: Id, _: Sel) -> Id {
    get_id(this, "layoutManager")
}

fn keep_box(this: Id, which: usize, rect: Rect) {
    const KEYS: [[&str; 4]; 3] = [
        ["first.x", "first.y", "first.width", "first.height"],
        ["body.x", "body.y", "body.width", "body.height"],
        ["last.x", "last.y", "last.width", "last.height"],
    ];
    let sides = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (key, side) in KEYS[which].into_iter().zip(sides) {
        property_set(this, key, side.to_bits());
    }
}

fn kept_box(this: Id, which: usize) -> Rect {
    let name = BOXES[which].trim_end_matches("LineRect").trim_end_matches("Rect");
    let side = |part: &str| property_get(this, leaked(name, part)).map_or(0.0, f64::from_bits);
    Rect::new(side("x"), side("y"), side("width"), side("height"))
}

/// The property names of `keep_box`, which must last as long as the program.
fn leaked(name: &str, part: &str) -> &'static str {
    match (name, part) {
        ("first", "x") => "first.x",
        ("first", "y") => "first.y",
        ("first", "width") => "first.width",
        ("first", "height") => "first.height",
        ("body", "x") => "body.x",
        ("body", "y") => "body.y",
        ("body", "width") => "body.width",
        ("body", "height") => "body.height",
        ("last", "x") => "last.x",
        ("last", "y") => "last.y",
        ("last", "width") => "last.width",
        _ => "last.height",
    }
}

extern "C" fn first_line(this: Id, _: Sel) -> Rect {
    kept_box(this, 0)
}

extern "C" fn body(this: Id, _: Sel) -> Rect {
    kept_box(this, 1)
}

extern "C" fn last_line(this: Id, _: Sel) -> Rect {
    kept_box(this, 2)
}

/// Subclasses move the boxes here; the renderer's own leave them where the words are.
extern "C" fn adjust(_: Id, _: Sel, _first: *mut Rect, _body: *mut Rect, _last: *mut Rect, _origin: *mut Point) {}

fn union(one: Rect, other: Rect) -> Rect {
    if one.size.width <= 0.0 && one.size.height <= 0.0 {
        return other;
    }
    if other.size.width <= 0.0 && other.size.height <= 0.0 {
        return one;
    }
    let left = one.origin.x.min(other.origin.x);
    let top = one.origin.y.min(other.origin.y);
    let right = (one.origin.x + one.size.width).max(other.origin.x + other.size.width);
    let bottom = (one.origin.y + one.size.height).max(other.origin.y + other.size.height);
    Rect::new(left, top, right - left, bottom - top)
}

/// The box of each line that the letters of `range` are on.
fn line_boxes(manager: Id, range: Range<usize>) -> Vec<Rect> {
    let containers = collections::array_items(runtime::send(manager, "textContainers", &[]));
    let selector = runtime::sel("boundingRectForGlyphRange:inTextContainer:");
    let Some((found, &container)) = runtime::imp_for(manager, selector).zip(containers.first()) else {
        return Vec::new();
    };
    // `-boundingRectForGlyphRange:inTextContainer:` takes a range and a container and answers a box.
    let bounding: extern "C" fn(Id, Sel, usize, usize, Id) -> Rect = unsafe { std::mem::transmute(found) };
    let mut lines: Vec<Rect> = Vec::new();
    for glyph in range {
        let one = bounding(manager, selector, glyph, 1, container);
        match lines.last_mut() {
            Some(line) if (line.origin.y - one.origin.y).abs() < 1.0 => *line = union(*line, one),
            _ => lines.push(one),
        }
    }
    lines
}

fn measure(this: Id, manager: Id, range: Range<usize>, unify: bool) {
    property_set_object(this, "layoutManager", manager);
    property_set(this, "location", range.start as u64);
    property_set(this, "length", range.len() as u64);
    let lines = line_boxes(manager, range);
    let count = lines.len();
    let mut boxes = [Rect::default(); 3];
    if unify {
        boxes[0] = lines.into_iter().fold(Rect::default(), union);
    } else {
        for (number, line) in lines.into_iter().enumerate() {
            let which = match number {
                0 => 0,
                number if number == count - 1 => 2,
                _ => 1,
            };
            boxes[which] = union(boxes[which], line);
        }
    }
    let mut origin = Point::default();
    let [mut first, mut body, mut last] = boxes;
    let selector = runtime::sel("adjustFirstLineRect:bodyRect:lastLineRect:textOrigin:");
    if let Some(found) = runtime::imp_for(this, selector) {
        // The method takes four places it may change.
        type Adjust = extern "C" fn(Id, Sel, *mut Rect, *mut Rect, *mut Rect, *mut Point);
        let adjust: Adjust = unsafe { std::mem::transmute(found) };
        adjust(this, selector, &mut first, &mut body, &mut last, &mut origin);
    }
    for (which, rect) in [first, body, last].into_iter().enumerate() {
        keep_box(this, which, rect);
    }
    property_set(this, "origin.x", origin.x.to_bits());
    property_set(this, "origin.y", origin.y.to_bits());
}

// ----- The picture -----

/// The letters drawn into an image just large enough for the boxes.
extern "C" fn image(this: Id, _: Sel) -> Id {
    let whole = (0..3).fold(Rect::default(), |all, which| union(all, kept_box(this, which)));
    let manager = get_id(this, "layoutManager");
    if manager == 0 || whole.size.width <= 0.0 {
        return 0;
    }
    let calls = [
        "_UIGraphicsBeginImageContextWithOptions",
        "_UIGraphicsGetImageFromCurrentImageContext",
        "_UIGraphicsEndImageContext",
    ]
    .map(|name| crate::loader::symbols::lookup(name).map(|(address, _)| address));
    let [Some(begin), Some(read), Some(end)] = calls else {
        return 0;
    };
    // These are UIKit's image context functions, with its argument types.
    let (begin, read, end) = unsafe {
        (
            std::mem::transmute::<_, extern "C" fn(Size, u8, f64)>(begin),
            std::mem::transmute::<_, extern "C" fn() -> Id>(read),
            std::mem::transmute::<_, extern "C" fn()>(end),
        )
    };
    begin(whole.size, 0, 0.0);
    let side = |key: &'static str| property_get(this, key).map_or(0.0, f64::from_bits);
    let at = Point {
        x: side("origin.x") - whole.origin.x,
        y: side("origin.y") - whole.origin.y,
    };
    let selector = runtime::sel("drawGlyphsForGlyphRange:atPoint:");
    if let Some(found) = runtime::imp_for(manager, selector) {
        let location = property_get(this, "location").unwrap_or(0) as usize;
        let length = property_get(this, "length").unwrap_or(0) as usize;
        // `-drawGlyphsForGlyphRange:atPoint:` takes a range and a point.
        let draw: extern "C" fn(Id, Sel, usize, usize, Point) = unsafe { std::mem::transmute(found) };
        draw(manager, selector, location, length, at);
    }
    let made = read();
    end();
    made
}

// ----- A text view's own preview -----

/// A targeted preview of the words of `units`, lifted from where they are in the view.
pub(super) fn lifted(view: Id, units: Range<usize>) -> Id {
    let text = string::units(runtime::send(view, "text", &[]));
    let words = String::from_utf16_lossy(&text[units.start.min(text.len())..units.end.min(text.len())]);
    let range = runtime::send(view, "selectedTextRange", &[]);
    let rects = runtime::send(view, "selectionRectsForRange:", &[range]);
    let place = collections::array_items(rects)
        .into_iter()
        .map(|one| ask::<Rect>(one, "rect"))
        .fold(Rect::default(), union);
    let frame = Rect::new(
        0.0,
        0.0,
        place.size.width + 2.0 * PADDING,
        place.size.height + 2.0 * PADDING,
    );
    let label = new_view_named("UILabel", frame);
    runtime::send(label, "setText:", &[string::hand_out(&words)]);
    runtime::send(label, "setFont:", &[runtime::send(view, "font", &[])]);
    runtime::send(label, "setTextAlignment:", &[1]);
    runtime::send(label, "setNumberOfLines:", &[0]);
    let ground = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(label, "setBackgroundColor:", &[ground]);

    let target = new_value("UIDragPreviewTarget");
    let center = Point {
        x: place.origin.x + place.size.width / 2.0,
        y: place.origin.y + place.size.height / 2.0,
    };
    let selector = runtime::sel("initWithContainer:center:");
    if let Some(found) = runtime::imp_for(target, selector) {
        // `-initWithContainer:center:` takes a view and a point.
        let init: extern "C" fn(Id, Sel, Id, Point) -> Id = unsafe { std::mem::transmute(found) };
        init(target, selector, view, center);
    }
    let parameters = counted::autorelease(runtime::send(
        runtime::class_named("UIDragPreviewParameters"),
        "new",
        &[],
    ));
    let preview = runtime::send(runtime::class_named("UITargetedDragPreview"), "alloc", &[]);
    let parts = [label, parameters, target];
    let preview = runtime::send(preview, "initWithView:parameters:target:", &parts);
    counted::release(label);
    counted::autorelease(preview)
}
