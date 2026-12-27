//! Measuring and drawing text by its attributes: `sizeWithAttributes:`, `drawInRect:` and their kin.
//!
//! Used by `super::string_drawing::register`. Uses `super::{layout, painting, styles}`, `core_data::string`,
//! `shared::{asking, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the options, `register`, `Text`, which measures and draws, shrinking to fit, and the methods.

use super::super::{canvas, current_context};
use super::layout::{lay_out, Heights, Laid, Room, TAIL_TRUNCATION};
use super::string_drawing::ANY;
use super::styles::{rich_string, Rich, Style};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

// NSStringDrawingOptions
/// More than one line, from the top left corner.
const USES_LINES: usize = 1 << 0;
const USES_LEADING: usize = 1 << 1;
const CUTS_LAST_LINE: usize = 1 << 5;

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
/// Steps in which text is made smaller to fit, from its full size down to the least allowed.
const SHRINK_STEPS: usize = 40;

/// Adds the methods to `NSString`, `NSAttributedString` and `NSStringDrawingContext`.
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
    let context = runtime::class_named("NSStringDrawingContext");
    if context != 0 {
        methods(context, &[("totalBounds", total_bounds as usize)]);
    }
}

/// Text in its lines, with what is told about it.
struct Text {
    laid: Laid,
    several: bool,
}

/// Letters without a color of their own are black, whatever the context fills with.
fn usual() -> Style {
    Style {
        color: Some(BLACK),
        ..Style::default()
    }
}

impl Text {
    /// `context`, an `NSStringDrawingContext` or 0, may allow smaller letters, and is told what became of the text.
    fn new(rich: Rich, size: Size, options: usize, context: Id) -> Text {
        // No room given on a side means as much as is needed there.
        let open = |side: f64| if side <= 0.0 { f64::INFINITY } else { side };
        let several = options & USES_LINES != 0;
        let room = Room {
            height: open(size.height),
            single: !several,
            cuts_last: (options & CUTS_LAST_LINE != 0).then_some(TAIL_TRUNCATION),
            heights: match options & USES_LEADING {
                0 => Heights::Asked,
                _ => Heights::AskedWithGap,
            },
            ..Room::wide(open(size.width))
        };
        let least: f64 = ask(context, "minimumScaleFactor");
        let (laid, scale) = if least > 0.0 && least < 1.0 {
            shrunk(rich, &room, least)
        } else {
            (lay_out(&rich, &room), 1.0)
        };
        let text = Text { laid, several };
        if context != 0 {
            property_set(context, "actualScaleFactor", scale.to_bits());
            let kept = Box::into_raw(Box::new(text.bounds()));
            if let Some(old) = property_get(context, "totalBounds").filter(|old| *old != 0) {
                drop(unsafe { Box::from_raw(old as *mut Rect) });
            }
            property_set(context, "totalBounds", kept as u64);
        }
        text
    }

    /// The room taken: from the top left corner for several lines, else from where the letters of the only line stand.
    fn bounds(&self) -> Rect {
        let Some(first) = self.laid.lines.first() else {
            return Rect::default();
        };
        if self.several {
            return Rect::new(0.0, 0.0, self.laid.box_width(), self.laid.height());
        }
        // An empty first line of a text that goes on takes nothing.
        if !first.units.is_empty() && self.laid.width() == 0.0 {
            return Rect::default();
        }
        Rect::new(0.0, -first.descent, self.laid.box_width(), first.height)
    }

    fn draw(&self, rect: Rect) {
        let Some(mut surface) = canvas(
            "-[NSString drawWithRect:options:attributes:context:]",
            current_context(),
        ) else {
            return;
        };
        let above = match self.laid.lines.first() {
            Some(first) if !self.several => first.baseline,
            _ => 0.0,
        };
        let height = rect.size.height.max(self.laid.height());
        let top = rect.origin.y - above;
        let clip = Rect::new(rect.origin.x, top, rect.size.width, height);
        surface.draw_laid(&self.laid, (rect.origin.x, top), Some(clip));
    }
}

/// The text in the biggest letters that fit, at least `least` of their size, and how big that is.
fn shrunk(rich: Rich, room: &Room, least: f64) -> (Laid, f64) {
    let endless = Room {
        height: f64::INFINITY,
        width: if room.single { f64::INFINITY } else { room.width },
        ..*room
    };
    let scales = (0..=SHRINK_STEPS).map(|step| 1.0 - (1.0 - least) * step as f64 / SHRINK_STEPS as f64);
    let fits = |scale: &f64| {
        let laid = lay_out(&rich.scaled(*scale), &endless);
        laid.height() <= room.height && laid.width() <= room.width
    };
    let scale = scales.into_iter().find(fits).unwrap_or(least);
    (lay_out(&rich.scaled(scale), room), scale)
}

fn of_string(text: Id, attributes: Id) -> Rich {
    rich_string(text, Style::of_attributes(attributes, &usual()))
}

fn of_attributed(text: Id) -> Rich {
    Rich::of_attributed(text, usual())
}

extern "C" fn total_bounds(this: Id, _: Sel) -> Rect {
    match property_get(this, "totalBounds") {
        Some(rect) if rect != 0 => unsafe { *(rect as *const Rect) },
        _ => Rect::default(),
    }
}

// ----- Measuring -----

extern "C" fn size_with_attributes(this: Id, _: Sel, attributes: Id) -> Size {
    Text::new(of_string(this, attributes), ANY, USES_LINES, 0).bounds().size
}

extern "C" fn bounding_rect_with_attributes(
    this: Id,
    _: Sel,
    room: Size,
    options: usize,
    attributes: Id,
    context: Id,
) -> Rect {
    Text::new(of_string(this, attributes), room, options, context).bounds()
}

extern "C" fn attributed_size(this: Id, _: Sel) -> Size {
    Text::new(of_attributed(this), ANY, USES_LINES, 0).bounds().size
}

extern "C" fn attributed_bounding_rect(this: Id, _: Sel, room: Size, options: usize, context: Id) -> Rect {
    Text::new(of_attributed(this), room, options, context).bounds()
}

// ----- Drawing -----

extern "C" fn draw_at_point(this: Id, _: Sel, origin: Point, attributes: Id) {
    Text::new(of_string(this, attributes), ANY, USES_LINES, 0).draw(Rect { origin, size: ANY });
}

extern "C" fn draw_in_rect(this: Id, _: Sel, rect: Rect, attributes: Id) {
    Text::new(of_string(this, attributes), rect.size, USES_LINES, 0).draw(rect);
}

extern "C" fn draw_with_rect(this: Id, _: Sel, rect: Rect, options: usize, attributes: Id, context: Id) {
    Text::new(of_string(this, attributes), rect.size, options, context).draw(rect);
}

extern "C" fn attributed_draw_at_point(this: Id, _: Sel, origin: Point) {
    Text::new(of_attributed(this), ANY, USES_LINES, 0).draw(Rect { origin, size: ANY });
}

extern "C" fn attributed_draw_in_rect(this: Id, _: Sel, rect: Rect) {
    Text::new(of_attributed(this), rect.size, USES_LINES, 0).draw(rect);
}

extern "C" fn attributed_draw_with_rect(this: Id, _: Sel, rect: Rect, options: usize, context: Id) {
    Text::new(of_attributed(this), rect.size, options, context).draw(rect);
}
