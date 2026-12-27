//! PDF shadings: colors from a function, along a line or between circles, and triangle meshes.
//!
//! Used by `painter` for `sh` and shading patterns. Uses `values`, `colors`, `functions` and
//! `meshes`.
//!
//! Main parts, in order: `Samples` (the pixels of one shading), `paint`, and the three shadings
//! worked out pixel by pixel.

use std::ops::Range;

use super::colors::ColorSpace;
use super::functions::Function;
use super::meshes::paint_mesh;
use super::values::{Book, Dictionary};
use crate::apple::graphics::drawing::canvas_state::Canvas;
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::pixel_format::{premultiply, scaled};
use crate::apple::graphics::geometry::{self, Transform, IDENTITY};

/// Gives the color of a canvas pixel, whose middle lies at a point of the shading's own coordinates.
type Colors<'s> = Box<dyn FnMut((usize, usize), (f64, f64)) -> Option<[f64; 3]> + 's>;

/// The color of each canvas pixel a mesh reaches; a later one replaces an earlier one.
///
/// Only the part of the canvas that the clip leaves is kept, as most shadings fill something small.
pub(super) struct Samples {
    pub(super) across: Range<usize>,
    pub(super) up: Range<usize>,
    colors: Vec<Option<[f64; 3]>>,
}

impl Samples {
    fn within(across: Range<usize>, up: Range<usize>) -> Samples {
        let colors = vec![None; across.len() * up.len()];
        Samples { across, up, colors }
    }

    /// Sets the color of a pixel that lies in `across` and `up`.
    pub(super) fn put(&mut self, x: usize, y: usize, color: [f64; 3]) {
        let row = (y - self.up.start) * self.across.len();
        self.colors[row + x - self.across.start] = Some(color);
    }

    fn color(&self, x: usize, y: usize) -> Option<[f64; 3]> {
        self.colors[(y - self.up.start) * self.across.len() + x - self.across.start]
    }
}

/// Paints the shading `value` describes over the whole canvas, inside its clip.
///
/// `to_device` takes the shading's own coordinates to canvas pixels. `backdrop` also fills what
/// the shading does not reach with its `Background`, as patterns do.
pub(super) fn paint<'a>(
    canvas: &mut Canvas,
    book: Book<'a>,
    value: &'a PdfValue,
    resources: &'a Dictionary,
    to_device: Transform,
    backdrop: bool,
) {
    let entries = book.dictionary(value);
    let space = ColorSpace::read(book, book.get(entries, "ColorSpace"), resources);
    let function = match book.get(entries, "Function") {
        PdfValue::Null => None,
        found => Function::read(book, found),
    };
    let Some(inverse) = geometry::invert(to_device) else {
        return;
    };
    let (across, up) = canvas.limits();
    if across.is_empty() || up.is_empty() {
        return;
    }
    let kind = book.number(book.get(entries, "ShadingType")).unwrap_or(0.0) as i64;
    let mut color_at: Colors<'_> = match (kind, &function) {
        (1, Some(function)) => by_position(book, entries, function, &space),
        (2 | 3, Some(function)) => along(book, entries, function, &space, kind == 3),
        (4..=7, _) => {
            let mut samples = Samples::within(across.clone(), up.clone());
            paint_mesh(&mut samples, book, value, function.as_ref(), &space, to_device);
            Box::new(move |(x, y), _| samples.color(x, y))
        }
        _ => return,
    };
    let background = book.numbers(book.get(entries, "Background"));
    let behind = (backdrop && !background.is_empty()).then(|| space.rgb(&background));
    let limits = book.numbers(book.get(entries, "BBox"));
    let alpha = canvas.state.alpha as f32;
    for y in up {
        canvas.blend_row(y, across.clone(), |x| {
            let point = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
            if let [x0, y0, x1, y1] = limits[..] {
                let (across, up) = point;
                if across < x0.min(x1) || across > x0.max(x1) || up < y0.min(y1) || up > y0.max(y1) {
                    return None;
                }
            }
            let [red, green, blue] = color_at((x, y), point).or(behind)?;
            Some((scaled(premultiply([red, green, blue, 1.0]), alpha), 1.0))
        });
    }
}

/// Type 1: the color is a function of where the point is.
fn by_position<'a: 's, 's>(
    book: Book<'a>,
    entries: &'a Dictionary,
    function: &'s Function,
    space: &'s ColorSpace,
) -> Colors<'s> {
    let [x0, x1, y0, y1] = book.exactly(book.get(entries, "Domain"), [0.0, 1.0, 0.0, 1.0]);
    let [a, b, c, d, tx, ty] = book.exactly(book.get(entries, "Matrix"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let matrix = Transform { a, b, c, d, tx, ty };
    let back = geometry::invert(matrix).unwrap_or(IDENTITY);
    Box::new(move |_, (x, y)| {
        let (across, up) = geometry::apply(back, x, y);
        let is_within = across >= x0 && across <= x1 && up >= y0 && up <= y1;
        is_within.then(|| space.rgb(&function.apply(&[across, up])))
    })
}

/// Types 2 and 3: the color changes along a line, or from one circle to another.
fn along<'a: 's, 's>(
    book: Book<'a>,
    entries: &'a Dictionary,
    function: &'s Function,
    space: &'s ColorSpace,
    round: bool,
) -> Colors<'s> {
    let coordinates = book.numbers(book.get(entries, "Coords"));
    let [start, end] = book.exactly(book.get(entries, "Domain"), [0.0, 1.0]);
    let extend = book.array(book.get(entries, "Extend"));
    let extends = |place: usize| matches!(extend.get(place), Some(PdfValue::Boolean(true)));
    let (before, after) = (extends(0), extends(1));
    // Colors at evenly spaced places, so the function is not run for every pixel, nor for places no pixel asks for.
    let mut steps: Vec<Option<[f64; 3]>> = vec![None; 1025];
    let color = move |step: usize| space.rgb(&function.apply(&[start + (end - start) * step as f64 / 1024.0]));
    let allowed = move |part: f64| (part >= 0.0 || before) && (part <= 1.0 || after);
    let place = move |x: f64, y: f64| -> Option<f64> {
        if !round {
            let [x0, y0, x1, y1] = coordinates[..] else { return None };
            let (across, up) = (x1 - x0, y1 - y0);
            let length = across * across + up * up;
            let part = ((x - x0) * across + (y - y0) * up) / length;
            return (length > 0.0 && allowed(part)).then_some(part);
        }
        let [x0, y0, r0, x1, y1, r1] = coordinates[..] else {
            return None;
        };
        let (across, up, grow) = (x1 - x0, y1 - y0, r1 - r0);
        let (from_x, from_y) = (x - x0, y - y0);
        let square = across * across + up * up - grow * grow;
        let half = from_x * across + from_y * up + r0 * grow;
        let rest = from_x * from_x + from_y * from_y - r0 * r0;
        let usable = |part: f64| allowed(part) && r0 + part * grow >= 0.0;
        if square.abs() < 1e-9 {
            let part = rest / (2.0 * half);
            return (half.abs() > 1e-9 && usable(part)).then_some(part);
        }
        let under = half * half - square * rest;
        if under < 0.0 {
            return None;
        }
        let first = (half + under.sqrt()) / square;
        let second = (half - under.sqrt()) / square;
        // The circle painted last lies on top.
        [first.max(second), first.min(second)]
            .into_iter()
            .find(|&part| usable(part))
    };
    Box::new(move |_, (x, y)| {
        let part = place(x, y)?;
        let step = (part.clamp(0.0, 1.0) * 1024.0).round() as usize;
        Some(*steps[step].get_or_insert_with(|| color(step)))
    })
}
