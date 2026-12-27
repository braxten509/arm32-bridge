//! Paths, clips, plain colors, patterns and shadings.
//!
//! Used by `render`. Uses `colors`, `shadings` and the canvas.
//!
//! Main parts, in order: building the path, painting it, applying the soft mask, patterns
//! (shading and tiling) and the `sh` operator.

use super::values::{Book, Dictionary};
use super::{shadings, Painter, MOST_NESTING};
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::shapes::Outline;
use crate::apple::graphics::geometry::{self, Transform};

/// A tiling pattern painted more often than this over one area is left at that.
const MOST_TILES: i64 = 10_000;

impl<'a> Painter<'a, '_> {
    fn device(&self, (x, y): (f64, f64)) -> (f64, f64) {
        geometry::apply(self.canvas.state.ctm, x, y)
    }

    pub(super) fn move_to(&mut self, to: (f64, f64)) {
        let device = self.device(to);
        self.path.move_to(device);
        (self.point, self.start) = (to, to);
    }

    pub(super) fn line_to(&mut self, to: (f64, f64)) {
        let device = self.device(to);
        self.path.line_to(device);
        self.point = to;
    }

    pub(super) fn curve_to(&mut self, first: (f64, f64), second: (f64, f64), to: (f64, f64)) {
        let ctm = self.canvas.state.ctm;
        let map = move |(x, y): (f64, f64)| geometry::apply(ctm, x, y);
        self.path.append_cubic_curve(first, second, to, &map, Some(self.point));
        self.point = to;
    }

    pub(super) fn close_path(&mut self) {
        self.path.close();
        self.point = self.start;
    }

    /// Fills (with the even-odd rule when `Some(true)`) and strokes the path, then drops it.
    pub(super) fn end_path(&mut self, fill: Option<bool>, stroke: bool, resources: &'a Dictionary) {
        let path = std::mem::take(&mut self.path);
        if !path.is_empty() {
            if let Some(even_odd) = fill {
                self.fill_area(&path, even_odd, resources);
            }
            if stroke {
                self.stroke_area(&path, resources);
            }
        }
        if let Some(even_odd) = self.clip.take() {
            self.canvas.clip_to(&path, even_odd);
        }
    }

    /// Runs `draw` with the soft mask added to the clip.
    pub(super) fn masked(&mut self, draw: impl FnOnce(&mut Self)) {
        let clip = self.canvas.state.clip.clone();
        if let Some(mask) = self.state.soft_mask.clone() {
            // A mask made for another layer says nothing here.
            if mask.canvas == (self.canvas.width, self.canvas.height) {
                self.canvas.clip_to_mask(&mask.within, &mask.shares);
            }
        }
        let (across, up) = self.canvas.limits();
        if !across.is_empty() && !up.is_empty() {
            draw(self);
        }
        self.canvas.state.clip = clip;
    }

    /// Sets the canvas's color and alpha for filling or stroking.
    pub(super) fn ink(&mut self, stroke: bool) {
        let ink = if stroke { &self.state.stroke } else { &self.state.fill };
        let [red, green, blue] = ink.space.rgb(&ink.numbers);
        let color = [red, green, blue, 1.0];
        self.canvas.state.alpha = self.alpha * ink.alpha;
        match stroke {
            true => self.canvas.state.stroke = color,
            false => self.canvas.state.fill = color,
        }
    }

    pub(super) fn fill_area(&mut self, path: &Outline, even_odd: bool, resources: &'a Dictionary) {
        self.ink(false);
        let pattern = self.state.fill.pattern;
        self.masked(|painter| match pattern {
            None => painter.canvas.fill_outline(path, even_odd),
            Some(pattern) => {
                let clip = painter.canvas.state.clip.clone();
                painter.canvas.clip_to(path, even_odd);
                painter.pattern(pattern, false, resources);
                painter.canvas.state.clip = clip;
            }
        });
    }

    pub(super) fn stroke_area(&mut self, path: &Outline, resources: &'a Dictionary) {
        self.ink(true);
        let pattern = self.state.stroke.pattern;
        self.masked(|painter| match pattern {
            None => painter.canvas.stroke_outline(path),
            Some(pattern) => {
                // The stroke's coverage, painted solid, is the area the pattern shows in.
                let (width, height) = (painter.canvas.width, painter.canvas.height);
                let Some(mask) = painter.stroke_mask(path, width, height) else {
                    return;
                };
                let clip = painter.canvas.replace_clip_with_full_mask(mask);
                painter.pattern(pattern, true, resources);
                painter.canvas.state.clip = clip;
            }
        });
    }

    /// How much of each canvas pixel a stroke of `path` covers, within the clip.
    fn stroke_mask(&mut self, path: &Outline, width: usize, height: usize) -> Option<Vec<f32>> {
        let mut surface = self.blank()?;
        surface.state.stroke = [1.0; 4];
        (surface.state.alpha, surface.state.blend_mode) = (1.0, 0);
        surface.state.shadow = None;
        surface.stroke_outline(path);
        Some(alphas(surface.owned.as_deref()?, width, height))
    }

    /// Paints a pattern over whatever the clip leaves.
    fn pattern(&mut self, value: &'a PdfValue, stroke: bool, resources: &'a Dictionary) {
        let book: Book<'a> = self.book;
        let entries = book.dictionary(value);
        let [a, b, c, d, tx, ty] = book.exactly(book.get(entries, "Matrix"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let to_device = geometry::concat(Transform { a, b, c, d, tx, ty }, self.base);
        if book.number(book.get(entries, "PatternType")) == Some(2.0) {
            let shading = book.get(entries, "Shading");
            shadings::paint(self.canvas, book, shading, resources, to_device, true);
            return;
        }
        let Some((_, content)) = book.stream(value) else { return };
        if self.depth >= MOST_NESTING {
            return;
        }
        let limits = book.exactly(book.get(entries, "BBox"), [0.0, 0.0, 1.0, 1.0]);
        let step = |key: &str, size: f64| {
            let step = book.number(book.get(entries, key)).unwrap_or(size).abs();
            if step > 0.0 {
                step
            } else {
                size.abs().max(1.0)
            }
        };
        let across = step("XStep", limits[2] - limits[0]);
        let up = step("YStep", limits[3] - limits[1]);
        let Some(inverse) = geometry::invert(to_device) else {
            return;
        };
        let (width, height) = (self.canvas.width as f64, self.canvas.height as f64);
        let corners = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)];
        let corners = corners.map(|(x, y)| geometry::apply(inverse, x, y));
        let low = |values: [f64; 4]| values.into_iter().fold(f64::INFINITY, f64::min);
        let high = |values: [f64; 4]| values.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let (xs, ys) = (corners.map(|corner| corner.0), corners.map(|corner| corner.1));
        let columns = ((low(xs) - limits[2]) / across).ceil() as i64..=((high(xs) - limits[0]) / across).floor() as i64;
        let rows = ((low(ys) - limits[3]) / up).ceil() as i64..=((high(ys) - limits[1]) / up).floor() as i64;
        let resources = match book.get(entries, "Resources") {
            PdfValue::Null => resources,
            own => book.dictionary(own),
        };
        let uncolored = book.number(book.get(entries, "PaintType")) == Some(2.0);
        let ink = if stroke { &self.state.stroke } else { &self.state.fill };
        let tint = ink.clone();
        let colorless = std::mem::replace(&mut self.colorless, uncolored);
        let (path, matrices) = (std::mem::take(&mut self.path), self.matrices);
        let pending = self.clip.take();
        self.depth += 1;
        let mut tiles = 0;
        'cells: for row in rows {
            for column in columns.clone() {
                tiles += 1;
                if tiles > MOST_TILES {
                    break 'cells;
                }
                self.save();
                let shift = Transform {
                    tx: column as f64 * across,
                    ty: row as f64 * up,
                    ..geometry::IDENTITY
                };
                self.canvas.state.ctm = geometry::concat(shift, to_device);
                // Inside a cell the colors start over, or are all the one the pattern is given.
                let plain = super::Ink::new();
                self.state.fill = if uncolored { tint.clone() } else { plain.clone() };
                self.state.stroke = if uncolored { tint.clone() } else { plain };
                (self.state.fill.pattern, self.state.stroke.pattern) = (None, None);
                self.state.soft_mask = None;
                self.clip_box(limits);
                self.run(&content.bytes, resources);
                self.restore();
            }
        }
        self.depth -= 1;
        (self.path, self.matrices, self.clip, self.colorless) = (path, matrices, pending, colorless);
    }

    /// Cuts drawing to a box given by two corners in user space.
    pub(super) fn clip_box(&mut self, [x0, y0, x1, y1]: [f64; 4]) {
        let mut outline = Outline::default();
        outline.move_to(self.device((x0, y0)));
        outline.line_to(self.device((x1, y0)));
        outline.line_to(self.device((x1, y1)));
        outline.line_to(self.device((x0, y1)));
        outline.close();
        self.canvas.clip_to(&outline, false);
    }

    /// The `sh` operator.
    pub(super) fn shade(&mut self, value: &'a PdfValue, resources: &'a Dictionary) {
        self.canvas.state.alpha = self.alpha * self.state.fill.alpha;
        let (book, to_device) = (self.book, self.canvas.state.ctm);
        self.masked(|painter| shadings::paint(painter.canvas, book, value, resources, to_device, false));
    }
}

/// The alpha of each pixel of a canvas's own memory, bottom row first as clips are kept.
pub(super) fn alphas(pixels: &[u8], width: usize, height: usize) -> Vec<f32> {
    let rows = pixels.chunks_exact(width.max(1) * 4).take(height).rev();
    rows.flat_map(|row| row.chunks_exact(4).map(|pixel| f32::from(pixel[3]) / 255.0))
        .collect()
}
