//! `NSString`'s measuring and drawing methods from before attributes (`sizeWithFont:`, `drawInRect:withFont:`).
//!
//! Used by `drawing/mod.rs` (through `text::register`) and `text_tests`. Uses `super::{layout, painting, styles}`,
//! `apple::core_data::string`, and `apple::shared::object::methods`.
//!
//! Main parts, in order: `register`, `draw` and `measure`, the list of methods, and the methods.

use crate::apple::core_data::system_version::built_for_ios6;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

use super::super::{canvas, current_context};
use super::layout::{lay_out, Laid, Room, CLIP};
use super::styles::{rich_string, Paragraph, Style};

/// Unconstrained text layout box for single-line measuring and point drawing.
pub(super) const ANY: Size = Size {
    width: f64::INFINITY,
    height: f64::INFINITY,
};

/// Registers UIKit `NSString` measuring and drawing selectors.
pub fn register() {
    methods(runtime::class_named("NSString"), &selectors());
    super::attribute_drawing::register();
}

/// The lines of `text` in `room`: a side of 0 or less is as good as an endless one.
fn laid(text: Id, font: Id, size: Size, mode: isize, align: isize, single_line: bool) -> Laid {
    let paragraph = Paragraph {
        alignment: align,
        ..Paragraph::default()
    };
    let style = Style {
        paragraph: paragraph.into(),
        ..Style::of_font(font)
    };
    let open = |side: f64| if side > 0.0 { side } else { f64::INFINITY };
    let room = Room {
        height: open(size.height),
        single: single_line,
        line_break: Some(mode),
        ..Room::wide(open(size.width))
    };
    lay_out(&rich_string(text, style), &room)
}

/// The size these methods answer: nothing for an empty text, and whole points, but from iOS 7 on only for one line.
fn answered(text: Id, laid: &Laid, single_line: bool) -> Size {
    /// Sums of parts may be a hair more than they should be.
    const HAIR: f64 = 1e-6;
    if runtime::send(text, "length", &[]) == 0 {
        return Size::default();
    }
    let whole = |side: f64| match single_line || built_for_ios6() {
        true => (side - HAIR).ceil(),
        false => side,
    };
    Size {
        width: whole(laid.box_width()),
        height: whole(laid.height()),
    }
}

/// Lays out and draws `text` in `rect` into the current context; the size UIKit answers.
pub(super) fn draw(text: Id, rect: Rect, font: Id, mode: isize, align: isize, single_line: bool) -> Size {
    let laid = laid(text, font, rect.size, mode, align, single_line);
    if let Some(mut surface) = canvas("-[NSString drawInRect:withFont:]", current_context()) {
        // The one line always shown may be taller than the rect.
        let height = rect.size.height.max(laid.height());
        let clip = Rect::new(rect.origin.x, rect.origin.y, rect.size.width, height);
        surface.draw_laid(&laid, (rect.origin.x, rect.origin.y), Some(clip));
    }
    answered(text, &laid, single_line)
}

fn measure(text: Id, font: Id, size: Size, mode: isize, single_line: bool) -> Size {
    answered(text, &laid(text, font, size, mode, 0, single_line), single_line)
}

/// The NSString methods this file adds (32-bit games reach them through
/// framework_selectors.tsv, which needs a row for each).
pub(super) fn selectors() -> [(&'static str, usize); 9] {
    [
        ("sizeWithFont:", size_with_font as usize),
        ("sizeWithFont:constrainedToSize:", size_constrained as usize),
        (
            "sizeWithFont:constrainedToSize:lineBreakMode:",
            size_constrained_mode as usize,
        ),
        ("sizeWithFont:forWidth:lineBreakMode:", size_for_width as usize),
        ("drawAtPoint:withFont:", draw_at_point as usize),
        (
            "drawAtPoint:forWidth:withFont:lineBreakMode:",
            draw_at_point_for_width as usize,
        ),
        ("drawInRect:withFont:", draw_in_rect as usize),
        ("drawInRect:withFont:lineBreakMode:", draw_in_rect_mode as usize),
        (
            "drawInRect:withFont:lineBreakMode:alignment:",
            draw_in_rect_mode_alignment as usize,
        ),
    ]
}

extern "C" fn size_with_font(this: Id, _: Sel, font: Id) -> Size {
    measure(this, font, ANY, CLIP, true)
}

extern "C" fn size_constrained(this: Id, _: Sel, font: Id, size: Size) -> Size {
    measure(this, font, size, 0, false)
}

extern "C" fn size_constrained_mode(this: Id, _: Sel, font: Id, size: Size, mode: isize) -> Size {
    measure(this, font, size, mode, false)
}

extern "C" fn size_for_width(this: Id, _: Sel, font: Id, width: f64, mode: isize) -> Size {
    measure(
        this,
        font,
        Size {
            width,
            height: f64::INFINITY,
        },
        mode,
        true,
    )
}

extern "C" fn draw_at_point(this: Id, _: Sel, point: Point, font: Id) -> Size {
    draw(
        this,
        Rect {
            origin: point,
            size: ANY,
        },
        font,
        CLIP,
        0,
        true,
    )
}

extern "C" fn draw_at_point_for_width(this: Id, _: Sel, point: Point, width: f64, font: Id, mode: isize) -> Size {
    draw(
        this,
        Rect {
            origin: point,
            size: Size {
                width,
                height: f64::INFINITY,
            },
        },
        font,
        mode,
        0,
        true,
    )
}

extern "C" fn draw_in_rect(this: Id, _: Sel, rect: Rect, font: Id) -> Size {
    draw(this, rect, font, 0, 0, false)
}

extern "C" fn draw_in_rect_mode(this: Id, _: Sel, rect: Rect, font: Id, mode: isize) -> Size {
    draw(this, rect, font, mode, 0, false)
}

extern "C" fn draw_in_rect_mode_alignment(this: Id, _: Sel, rect: Rect, font: Id, mode: isize, align: isize) -> Size {
    draw(this, rect, font, mode, align, false)
}
