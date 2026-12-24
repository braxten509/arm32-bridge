//! Glyph outline rasterization on Canvas and Objective-C NSString UIStringDrawing methods.
//!
//! Used by `drawing/mod.rs` (via `text::register`), `text::labels` (via `Canvas::draw_text`),
//! and `text_tests`. Uses `ttf_parser::OutlineBuilder`, `text::fonts`, `text::layout`,
//! `shapes::Outline`, `apple::core_data::string`, and `apple::shared::object::methods`.
//!
//! Main parts, in order: curve/clip constants, `Pen` glyph outline builder, `Canvas::draw_text()`,
//! `register()`, `draw()`/`selectors()`, and `NSString` Objective-C method entry points.

use ttf_parser::OutlineBuilder;

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

use super::super::{canvas, current_context, shapes, Canvas};
use super::fonts::Font;
use super::layout::{lay_out, lines_in, size_of, CENTER, CLIP, RIGHT};

/// Unconstrained text layout box for single-line measuring and point drawing.
pub(super) const ANY: Size = Size {
    width: f64::INFINITY,
    height: f64::INFINITY,
};

/// Flattening granularity for glyph quadratic and cubic Bezier curves.
const CURVE_PIXELS_PER_STEP: f64 = 2.0;
const MAX_CURVE_STEPS: f64 = 16.0;

/// Large clip half-extent for unbounded rect sides during glyph clipping.
const OPEN_CLIP_EXTENT: f64 = 1e6;

/// Glyph outlines into a device-space path: font units (y up) placed at a
/// pen position on a baseline in UIKit's flipped user space, then the CTM.
struct Pen<'a> {
    outline: &'a mut shapes::Outline,
    ctm: Transform,
    x: f64,
    baseline: f64,
    scale: f64,
    last: (f64, f64),
}

impl Pen<'_> {
    fn map(&self, x: f32, y: f32) -> (f64, f64) {
        geometry::apply(
            self.ctm,
            self.x + f64::from(x) * self.scale,
            self.baseline - f64::from(y) * self.scale,
        )
    }

    /// Curves as short lines: about one per 2 device pixels of control polygon.
    fn curve(&mut self, points: &[(f64, f64)], at: impl Fn(f64) -> (f64, f64)) {
        let mut length = 0.0;
        let mut previous = self.last;
        for &point in points {
            length += ((point.0 - previous.0).powi(2) + (point.1 - previous.1).powi(2)).sqrt();
            previous = point;
        }
        let steps = (length / CURVE_PIXELS_PER_STEP).ceil().clamp(1.0, MAX_CURVE_STEPS) as usize;
        for i in 1..=steps {
            let point = at(i as f64 / steps as f64);
            self.outline.line_to(point);
        }
        self.last = *points.last().unwrap();
    }
}

impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.map(x, y);
        self.outline.move_to(self.last);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.map(x, y);
        self.outline.line_to(self.last);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (point0, point1, point2) = (self.last, self.map(x1, y1), self.map(x, y));
        self.curve(&[point1, point2], |progress| {
            let inverse = 1.0 - progress;
            (
                inverse * inverse * point0.0 + 2.0 * inverse * progress * point1.0 + progress * progress * point2.0,
                inverse * inverse * point0.1 + 2.0 * inverse * progress * point1.1 + progress * progress * point2.1,
            )
        });
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (point0, point1, point2, point3) = (self.last, self.map(x1, y1), self.map(x2, y2), self.map(x, y));
        self.curve(&[point1, point2, point3], |progress| {
            let inverse = 1.0 - progress;
            let (weight0, weight1, weight2, weight3) = (
                inverse * inverse * inverse,
                3.0 * inverse * inverse * progress,
                3.0 * inverse * progress * progress,
                progress * progress * progress,
            );
            (
                weight0 * point0.0 + weight1 * point1.0 + weight2 * point2.0 + weight3 * point3.0,
                weight0 * point0.1 + weight1 * point1.1 + weight2 * point2.1 + weight3 * point3.1,
            )
        });
    }

    fn close(&mut self) {
        self.outline.close();
    }
}

impl Canvas {
    /// Renders laid-out text lines inside `rect` using the context's text mode and shadow.
    ///
    /// Uses UIKit's top-down coordinates, aligns each line within `rect.size.width`, clips to
    /// `rect`, and applies fill/stroke/clip according to `CGTextDrawingMode`.
    pub(super) fn draw_text(&mut self, font: &Font, lines: &[Vec<char>], rect: Rect, align: isize) {
        // CGTextDrawingMode: fill, stroke, fill+stroke, invisible, then the same four adding to the clip.
        let mode = self.state.text_mode;
        let (fill, stroke) = match mode & 3 {
            0 => (true, false),
            1 => (false, true),
            2 => (true, true),
            _ => (false, false),
        };
        let clip = (4..=7).contains(&mode);
        if !fill && !stroke && !clip {
            return;
        }
        let mut outline = shapes::Outline::default();
        for (i, line) in lines.iter().enumerate() {
            let width = font.width(line);
            let room = if rect.size.width.is_finite() {
                rect.size.width - width
            } else {
                0.0
            };
            let x = rect.origin.x
                + match align {
                    CENTER => room / 2.0,
                    RIGHT => room,
                    _ => 0.0,
                };
            let baseline = rect.origin.y + i as f64 * font.line_height() + font.ascender();
            let scale = font.face.map_or(0.0, |face| font.scale(face));
            let mut pen = Pen {
                outline: &mut outline,
                ctm: self.state.ctm,
                x,
                baseline,
                scale,
                last: (0.0, 0.0),
            };
            for &character in line {
                if let Some((face, id)) = font.glyph(character) {
                    pen.scale = font.scale(face);
                    face.outline_glyph(id, &mut pen);
                }
                pen.x += font.advance(character);
            }
        }
        if fill || stroke {
            // Painted only inside the rect (an unbounded side stays open;
            // the one line always shown may be taller than the rect).
            let open = |start: f64, length: f64| {
                if length.is_finite() {
                    (start, length)
                } else {
                    (start - OPEN_CLIP_EXTENT, 2.0 * OPEN_CLIP_EXTENT)
                }
            };
            let (x, width) = open(rect.origin.x, rect.size.width);
            let (y, height) = open(
                rect.origin.y,
                rect.size.height.max(lines.len() as f64 * font.line_height()),
            );
            let inside = Rect::new(x, y, width, height);
            // The glyphs move with a shadow's surface (`by`); its CTM already has.
            self.shadowed(
                |surface| surface.outline_area(&outline, stroke),
                |surface, by| {
                    let saved = surface.state.clip.clone();
                    let mut bounds = shapes::Outline::default();
                    let ctm = surface.state.ctm;
                    bounds.rect(inside, &|(x, y)| geometry::apply(ctm, x, y));
                    surface.clip_to(&bounds, false);
                    let glyphs = outline.moved(by);
                    if fill {
                        surface.fill_outline(&glyphs, false);
                    }
                    if stroke {
                        surface.stroke_outline(&glyphs);
                    }
                    surface.state.clip = saved;
                },
            );
        }
        if clip {
            self.clip_to(&outline, false);
        }
    }
}

/// Registers UIKit `NSString` measuring and drawing selectors.
pub fn register() {
    methods(runtime::class_named("NSString"), &selectors());
    super::attribute_drawing::register();
}

/// Lays out and draws `text` in `rect` into the current context; the size UIKit answers.
pub(super) fn draw(text: Id, rect: Rect, font: Id, mode: isize, align: isize, single_line: bool) -> Size {
    let font = Font::of(font);
    let text = string::get(text);
    let lines = lay_out(
        &font,
        &text,
        rect.size.width,
        single_line,
        lines_in(&font, rect.size.height),
        mode,
    );
    if font.face.is_some() {
        if let Some(mut surface) = canvas("-[NSString drawInRect:withFont:]", current_context()) {
            surface.draw_text(&font, &lines, rect, align);
        }
    }
    size_of(&font, &text, &lines, rect.size.width)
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

pub(super) fn measure(text: Id, font: Id, size: Size, mode: isize, single_line: bool) -> Size {
    let font = Font::of(font);
    let text = string::get(text);
    let lines = lay_out(
        &font,
        &text,
        size.width,
        single_line,
        lines_in(&font, size.height),
        mode,
    );
    size_of(&font, &text, &lines, size.width)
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
