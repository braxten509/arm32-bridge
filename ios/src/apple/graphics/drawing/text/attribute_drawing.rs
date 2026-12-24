//! Measuring and drawing text whose font, color and layout come from attributes.
//!
//! `NSString` gets one set of attributes; `NSAttributedString` has its own, of which the first
//! font, color and paragraph style count for the whole text, as in our labels.
//!
//! Used by `super::string_drawing::register`. Uses `super::string_drawing` (`draw`, `measure`),
//! `super::super::context_calls`, `crate::apple::core_data::{attributed, collections, string}`,
//! `crate::apple::screens::controls` fonts and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Style`, `register`, measuring methods, and drawing methods.

use super::super::context_calls::{restore_state, save_state};
use super::super::current_context;
use super::string_drawing::{draw, measure, ANY};
use crate::apple::core_data::{attributed, collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// What Apple uses when the attributes name no font.
const DEFAULT_FONT: (&str, f64) = ("Helvetica", 12.0);
/// `NSStringDrawingUsesLineFragmentOrigin`: more than one line, from the top left corner.
const USES_LINES: usize = 1;
/// `NSLineBreakByWordWrapping`.
const WORD_WRAPPING: isize = 0;

/// What of the attributes our text drawing can follow.
struct Style {
    font: Id,
    color: Id,
    align: isize,
    line_break: isize,
}

impl Style {
    /// `find` looks one attribute up by the text behind its constant (`NSFont`, `NSColor`, ...).
    fn from(find: impl Fn(&str) -> Id) -> Style {
        let paragraph = find("NSParagraphStyle");
        let setting = |name: &str, otherwise: isize| match paragraph {
            0 => otherwise,
            _ => runtime::send(paragraph, name, &[]) as isize,
        };
        Style {
            font: match find("NSFont") {
                0 => controls::font(DEFAULT_FONT.0, DEFAULT_FONT.1),
                font => font,
            },
            color: find("NSColor"),
            align: setting("alignment", 0),
            line_break: setting("lineBreakMode", WORD_WRAPPING),
        }
    }

    fn of_attributes(attributes: Id) -> Style {
        Style::from(|name| match attributes {
            0 => 0,
            _ => collections::dictionary_get(attributes, string::make(name)),
        })
    }

    fn of_text(text: Id) -> Style {
        Style::from(|name| attributed::attribute(text, name))
    }

    fn size(&self, text: Id, room: Size, single_line: bool) -> Size {
        measure(text, self.font, room, self.line_break, single_line)
    }

    /// Draws in the text's own color, or black, and leaves the context's colors as they were.
    fn draw(&self, text: Id, rect: Rect, single_line: bool) {
        let context = current_context();
        if context == 0 {
            return;
        }
        save_state(context);
        let color = match self.color {
            0 => runtime::send(runtime::class_named("UIColor"), "blackColor", &[]),
            color => color,
        };
        runtime::send(color, "set", &[]);
        draw(text, rect, self.font, self.line_break, self.align, single_line);
        restore_state(context);
    }
}

/// Adds the methods to `NSString` and `NSAttributedString`.
pub(super) fn register() {
    methods(
        runtime::class_named("NSString"),
        &[
            ("sizeWithAttributes:", size_with_attributes as usize),
            (
                "boundingRectWithSize:options:attributes:context:",
                bounding_rect_with_attributes as usize,
            ),
            ("drawAtPoint:withAttributes:", draw_at_point as usize),
            ("drawInRect:withAttributes:", draw_in_rect as usize),
            ("drawWithRect:options:attributes:context:", draw_with_rect as usize),
        ],
    );
    let attributed = runtime::class_named("NSAttributedString");
    if attributed != 0 {
        methods(
            attributed,
            &[
                ("size", attributed_size as usize),
                (
                    "boundingRectWithSize:options:context:",
                    attributed_bounding_rect as usize,
                ),
                ("drawAtPoint:", attributed_draw_at_point as usize),
                ("drawInRect:", attributed_draw_in_rect as usize),
                ("drawWithRect:options:context:", attributed_draw_with_rect as usize),
            ],
        );
    }
}

fn plain(text: Id) -> Id {
    string::make(&attributed::text(text))
}

fn from_origin(size: Size) -> Rect {
    Rect::new(0.0, 0.0, size.width, size.height)
}

/// No room given on a side means as much as is needed there.
fn open_ended(room: Size) -> Size {
    let open = |side: f64| if side <= 0.0 { f64::INFINITY } else { side };
    Size {
        width: open(room.width),
        height: open(room.height),
    }
}

// ----- Measuring -----

extern "C" fn size_with_attributes(this: Id, _: Sel, attributes: Id) -> Size {
    Style::of_attributes(attributes).size(this, ANY, false)
}

extern "C" fn bounding_rect_with_attributes(
    this: Id,
    _: Sel,
    room: Size,
    options: usize,
    attributes: Id,
    _context: Id,
) -> Rect {
    let style = Style::of_attributes(attributes);
    from_origin(style.size(this, open_ended(room), options & USES_LINES == 0))
}

extern "C" fn attributed_size(this: Id, _: Sel) -> Size {
    Style::of_text(this).size(plain(this), ANY, false)
}

extern "C" fn attributed_bounding_rect(this: Id, _: Sel, room: Size, options: usize, _context: Id) -> Rect {
    let style = Style::of_text(this);
    from_origin(style.size(plain(this), open_ended(room), options & USES_LINES == 0))
}

// ----- Drawing -----

extern "C" fn draw_at_point(this: Id, _: Sel, origin: Point, attributes: Id) {
    Style::of_attributes(attributes).draw(this, Rect { origin, size: ANY }, false);
}

extern "C" fn draw_in_rect(this: Id, _: Sel, rect: Rect, attributes: Id) {
    Style::of_attributes(attributes).draw(this, rect, false);
}

extern "C" fn draw_with_rect(this: Id, _: Sel, rect: Rect, options: usize, attributes: Id, _context: Id) {
    Style::of_attributes(attributes).draw(this, rect, options & USES_LINES == 0);
}

extern "C" fn attributed_draw_at_point(this: Id, _: Sel, origin: Point) {
    Style::of_text(this).draw(plain(this), Rect { origin, size: ANY }, false);
}

extern "C" fn attributed_draw_in_rect(this: Id, _: Sel, rect: Rect) {
    Style::of_text(this).draw(plain(this), rect, false);
}

extern "C" fn attributed_draw_with_rect(this: Id, _: Sel, rect: Rect, options: usize, _context: Id) {
    Style::of_text(this).draw(plain(this), rect, options & USES_LINES == 0);
}
