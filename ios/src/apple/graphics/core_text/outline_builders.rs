//! A glyph's outline as a `CGPath`, or as the lines a context fills.
//!
//! Used by `super::{font_metrics, letter_outlines}`. Uses `ttf_parser`, `graphics::{drawing, geometry}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `PathOutlineBuilder` and `CanvasOutlineBuilder`.

use ttf_parser::OutlineBuilder;

use crate::apple::graphics::drawing::{path_close, path_curve, path_line, path_move, path_quad, LetterShape, Outline};
use crate::apple::graphics::geometry::{self, Point, Transform};
use crate::apple_objects::runtime::Id;

const CURVE_PIXELS_PER_STEP: f64 = 2.0;
const MAX_CURVE_STEPS: f64 = 16.0;

/// Writes a glyph's outline into a `CGPath`.
pub(super) struct PathOutlineBuilder {
    pub(super) path: Id,
    pub(super) scale: f64,
    pub(super) transform: Transform,
    /// How the letters are reshaped, for a face that stands in for another font.
    pub(super) shape: LetterShape,
}

impl PathOutlineBuilder {
    fn map(&self, x: f32, y: f32) -> Point {
        let x = f64::from(x) * self.shape.stretch + f64::from(y) * self.shape.lean;
        let (mapped_x, mapped_y) = geometry::apply(self.transform, x * self.scale, f64::from(y) * self.scale);
        Point {
            x: mapped_x,
            y: mapped_y,
        }
    }
}

impl OutlineBuilder for PathOutlineBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        path_move(self.path, self.map(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        path_line(self.path, self.map(x, y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        path_quad(self.path, self.map(x1, y1), self.map(x, y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        path_curve(self.path, self.map(x1, y1), self.map(x2, y2), self.map(x, y));
    }

    fn close(&mut self) {
        path_close(self.path);
    }
}

/// The same for drawing into a context: a glyph at `origin`, its curves as short lines.
pub(super) struct CanvasOutlineBuilder<'a> {
    pub(super) outline: &'a mut Outline,
    pub(super) transform: Transform,
    pub(super) origin: Point,
    pub(super) scale: f64,
    pub(super) shape: LetterShape,
    pub(super) last: (f64, f64),
}

impl CanvasOutlineBuilder<'_> {
    fn map(&self, x: f32, y: f32) -> (f64, f64) {
        geometry::apply(
            self.transform,
            self.origin.x + (f64::from(x) * self.shape.stretch + f64::from(y) * self.shape.lean) * self.scale,
            self.origin.y + f64::from(y) * self.scale,
        )
    }

    fn flatten_curve(&mut self, points: &[(f64, f64)], sample: impl Fn(f64) -> (f64, f64)) {
        let mut total_length = 0.0;
        let mut previous = self.last;
        for &point in points {
            total_length += ((point.0 - previous.0).powi(2) + (point.1 - previous.1).powi(2)).sqrt();
            previous = point;
        }
        let steps = (total_length / CURVE_PIXELS_PER_STEP)
            .ceil()
            .clamp(1.0, MAX_CURVE_STEPS) as usize;
        for i in 1..=steps {
            self.outline.line_to(sample(i as f64 / steps as f64));
        }
        if let Some(&end) = points.last() {
            self.last = end;
        }
    }
}

impl OutlineBuilder for CanvasOutlineBuilder<'_> {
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
        self.flatten_curve(&[point1, point2], |progress| {
            let inverse = 1.0 - progress;
            (
                inverse * inverse * point0.0 + 2.0 * inverse * progress * point1.0 + progress * progress * point2.0,
                inverse * inverse * point0.1 + 2.0 * inverse * progress * point1.1 + progress * progress * point2.1,
            )
        });
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (point0, point1, point2, point3) = (self.last, self.map(x1, y1), self.map(x2, y2), self.map(x, y));
        self.flatten_curve(&[point1, point2, point3], |progress| {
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
