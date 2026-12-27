//! PDF shadings: colors from a function, along a line or between circles, and triangle meshes.
//!
//! Used by `painter` for `sh` and shading patterns. Uses `values`, `colors`, `functions` and
//! `meshes`.
//!
//! Main parts, in order: `Samples` (the pixels of one shading), `paint`, and the three shadings
//! worked out pixel by pixel.

use super::colors::ColorSpace;
use super::functions::Function;
use super::meshes::paint_mesh;
use super::values::{Book, Dictionary};
use crate::apple::graphics::drawing::canvas_state::{Blend, Canvas};
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::pixel_format::{premultiply, scaled};
use crate::apple::graphics::geometry::{self, Transform, IDENTITY};

/// The color of each canvas pixel a shading reaches; a later one replaces an earlier one.
pub(super) struct Samples {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) colors: Vec<Option<[f64; 3]>>,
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
    let mut samples = Samples {
        width: canvas.width,
        height: canvas.height,
        colors: vec![None; canvas.width * canvas.height],
    };
    let kind = book.number(book.get(entries, "ShadingType")).unwrap_or(0.0) as i64;
    match (kind, &function) {
        (1, Some(function)) => by_position(&mut samples, book, entries, function, &space, inverse),
        (2 | 3, Some(function)) => along(&mut samples, book, entries, function, &space, inverse, kind == 3),
        (4..=7, _) => paint_mesh(&mut samples, book, value, function.as_ref(), &space, to_device),
        _ => return,
    }
    let background = book.numbers(book.get(entries, "Background"));
    let behind = (backdrop && !background.is_empty()).then(|| space.rgb(&background));
    let limits = book.numbers(book.get(entries, "BBox"));
    let alpha = canvas.state.alpha as f32;
    for y in 0..samples.height {
        for x in 0..samples.width {
            if let [x0, y0, x1, y1] = limits[..] {
                let (across, up) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
                if across < x0.min(x1) || across > x0.max(x1) || up < y0.min(y1) || up > y0.max(y1) {
                    continue;
                }
            }
            if let Some([red, green, blue]) = samples.colors[y * samples.width + x].or(behind) {
                let color = scaled(premultiply([red, green, blue, 1.0]), alpha);
                canvas.blend(x, y, color, 1.0, &Blend::Over);
            }
        }
    }
}

/// Type 1: the color is a function of where the point is.
fn by_position<'a>(
    samples: &mut Samples,
    book: Book<'a>,
    entries: &'a Dictionary,
    function: &Function,
    space: &ColorSpace,
    inverse: Transform,
) {
    let [x0, x1, y0, y1] = book.exactly(book.get(entries, "Domain"), [0.0, 1.0, 0.0, 1.0]);
    let [a, b, c, d, tx, ty] = book.exactly(book.get(entries, "Matrix"), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let matrix = Transform { a, b, c, d, tx, ty };
    let back = geometry::concat(inverse, geometry::invert(matrix).unwrap_or(IDENTITY));
    for y in 0..samples.height {
        for x in 0..samples.width {
            let (across, up) = geometry::apply(back, x as f64 + 0.5, y as f64 + 0.5);
            if across >= x0 && across <= x1 && up >= y0 && up <= y1 {
                samples.colors[y * samples.width + x] = Some(space.rgb(&function.apply(&[across, up])));
            }
        }
    }
}

/// Types 2 and 3: the color changes along a line, or from one circle to another.
fn along<'a>(
    samples: &mut Samples,
    book: Book<'a>,
    entries: &'a Dictionary,
    function: &Function,
    space: &ColorSpace,
    inverse: Transform,
    round: bool,
) {
    let coordinates = book.numbers(book.get(entries, "Coords"));
    let [start, end] = book.exactly(book.get(entries, "Domain"), [0.0, 1.0]);
    let extend = book.array(book.get(entries, "Extend"));
    let extends = |place: usize| matches!(extend.get(place), Some(PdfValue::Boolean(true)));
    let (before, after) = (extends(0), extends(1));
    // Colors at evenly spaced places, so the function is not run for every pixel.
    let steps: Vec<[f64; 3]> = (0..=1024)
        .map(|step| space.rgb(&function.apply(&[start + (end - start) * f64::from(step) / 1024.0])))
        .collect();
    let allowed = |part: f64| (part >= 0.0 || before) && (part <= 1.0 || after);
    let place = |x: f64, y: f64| -> Option<f64> {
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
    for y in 0..samples.height {
        for x in 0..samples.width {
            let (across, up) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
            if let Some(part) = place(across, up) {
                let step = (part.clamp(0.0, 1.0) * 1024.0).round() as usize;
                samples.colors[y * samples.width + x] = Some(steps[step]);
            }
        }
    }
}
