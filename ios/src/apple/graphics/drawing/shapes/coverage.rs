//! How much of each pixel a shape covers: 4x4 samples per pixel, or the exact share for upright rectangles.
//!
//! Used by `super::{outline, canvas_drawing}`. Uses nothing else.
//!
//! Only the pixels around the shape are looked at, for many small shapes are drawn into large pictures.
//!
//! Main parts, in order: `Cover`, shapes by their edges, and rectangles.

use std::ops::Range;

/// Rows and columns of samples in a pixel.
const SUBPIXEL_STEPS: usize = 4;
const SUBPIXEL_GRID: f64 = SUBPIXEL_STEPS as f64;
const SUBPIXEL_WEIGHT: f32 = 1.0 / (SUBPIXEL_STEPS * SUBPIXEL_STEPS) as f32;

/// A straight line of a shape, in device space.
pub(super) type Edge = ((f64, f64), (f64, f64));

/// The covered shares (0..1, or slightly more) of a box of device pixels, rows from the bottom.
#[derive(Default)]
pub(in crate::apple::graphics::drawing) struct Cover {
    pub(in crate::apple::graphics::drawing) left: usize,
    pub(in crate::apple::graphics::drawing) bottom: usize,
    pub(in crate::apple::graphics::drawing) width: usize,
    pub(in crate::apple::graphics::drawing) shares: Vec<f32>,
}

impl Cover {
    pub(in crate::apple::graphics::drawing) fn height(&self) -> usize {
        self.shares.len() / self.width.max(1)
    }

    /// Its rows from the bottom, each with its place.
    pub(super) fn rows(&self) -> impl Iterator<Item = (usize, &[f32])> {
        let rows = self.shares.chunks_exact(self.width.max(1));
        rows.enumerate().map(|(row, shares)| (self.bottom + row, shares))
    }

    /// The same for a whole picture of `width` by `height` pixels.
    pub(super) fn whole(&self, width: usize, height: usize) -> Vec<f32> {
        let mut all = vec![0f32; width * height];
        for (row, shares) in self.rows() {
            let start = row * width + self.left;
            all[start..start + self.width].copy_from_slice(shares);
        }
        all
    }
}

/// The pixels of `seen` that lie from `low` to `high`.
fn pixels(low: f64, high: f64, seen: &Range<usize>) -> Option<(usize, usize)> {
    let (low, high) = (low.max(seen.start as f64), high.min(seen.end as f64));
    (low < high).then(|| (low.floor() as usize, (high.ceil() as usize).min(seen.end)))
}

/// What the shape with these edges covers of a picture of `width` by `height` pixels.
pub(super) fn coverage(edges: &[Edge], even_odd: bool, width: usize, height: usize) -> Cover {
    coverage_within(edges, even_odd, &(0..width, 0..height))
}

/// The same, looking only at the columns and rows of `seen`.
pub(super) fn coverage_within(edges: &[Edge], even_odd: bool, seen: &(Range<usize>, Range<usize>)) -> Cover {
    if edges.is_empty() || seen.0.is_empty() || seen.1.is_empty() {
        return Cover::default();
    }
    if let Some(bounds) = axis_aligned_rect(edges) {
        return rect_coverage(bounds, seen);
    }
    let points = || edges.iter().flat_map(|&(from, to)| [from, to]);
    let least = |pick: fn((f64, f64)) -> f64| points().map(pick).fold(f64::INFINITY, f64::min);
    let most = |pick: fn((f64, f64)) -> f64| points().map(pick).fold(f64::NEG_INFINITY, f64::max);
    let across = pixels(least(|point| point.0), most(|point| point.0), &seen.0);
    let (lowest, highest) = (
        least(|point| point.1).max(seen.1.start as f64),
        most(|point| point.1).min(seen.1.end as f64),
    );
    let (Some((left, right)), Some((bottom, top))) = (across, pixels(lowest, highest, &seen.1)) else {
        return Cover::default();
    };
    let mut cover = Cover {
        left,
        bottom,
        width: right - left,
        shares: vec![0f32; (right - left) * (top - bottom)],
    };
    // Edges in the order in which rows of samples come to them; level ones are never crossed.
    let low_end = |edge: &Edge| edge.0 .1.min(edge.1 .1);
    let high_end = |edge: &Edge| edge.0 .1.max(edge.1 .1);
    let mut coming: Vec<Edge> = edges
        .iter()
        .copied()
        .filter(|edge| low_end(edge) < high_end(edge))
        .collect();
    coming.sort_by(|one, other| low_end(one).total_cmp(&low_end(other)));
    let mut coming = coming.into_iter().peekable();
    let mut near: Vec<Edge> = Vec::new();
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    let first_row = (lowest * SUBPIXEL_GRID).floor() as usize;
    let last_row = ((highest * SUBPIXEL_GRID).ceil() as usize).min(top * SUBPIXEL_STEPS);
    for row in first_row..last_row {
        let y = (row as f64 + 0.5) / SUBPIXEL_GRID;
        while let Some(edge) = coming.next_if(|edge| low_end(edge) <= y) {
            near.push(edge);
        }
        near.retain(|edge| y < high_end(edge));
        crossings.clear();
        crossings.extend(
            near.iter()
                .map(|&((x0, y0), (x1, y1))| (x0 + (y - y0) * (x1 - x0) / (y1 - y0), if y1 > y0 { 1 } else { -1 })),
        );
        crossings.sort_by(|one, other| one.0.total_cmp(&other.0));
        let start = (row / SUBPIXEL_STEPS - bottom) * cover.width;
        let line = &mut cover.shares[start..start + (right - left)];
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            let is_inside = if even_odd { winding % 2 != 0 } else { winding != 0 };
            if !is_inside {
                continue;
            }
            // Samples at (sample + 0.5) / 4 between the two crossings.
            let sample_after = |x: f64| ((x * SUBPIXEL_GRID - 0.5).ceil().max(0.0)) as usize;
            let first = sample_after(pair[0].0).max(left * SUBPIXEL_STEPS);
            let end = sample_after(pair[1].0).min(right * SUBPIXEL_STEPS);
            // Pixels with all four samples inside take them at once.
            let whole = first.next_multiple_of(SUBPIXEL_STEPS)..end / SUBPIXEL_STEPS * SUBPIXEL_STEPS;
            let mut one_by_one = |samples: std::ops::Range<usize>| {
                for sample in samples {
                    line[sample / SUBPIXEL_STEPS - left] += SUBPIXEL_WEIGHT;
                }
            };
            if whole.start >= whole.end {
                one_by_one(first..end);
                continue;
            }
            one_by_one(first..whole.start);
            one_by_one(whole.end..end);
            for share in &mut line[whole.start / SUBPIXEL_STEPS - left..whole.end / SUBPIXEL_STEPS - left] {
                *share += SUBPIXEL_WEIGHT * SUBPIXEL_STEPS as f32;
            }
        }
    }
    cover
}

/// How much of a pixel lies from `low` to `high` along one axis.
fn share(pixel: usize, low: f64, high: f64) -> f32 {
    let pixel = pixel as f64;
    ((pixel + 1.0).min(high) - pixel.max(low)).clamp(0.0, 1.0) as f32
}

/// The pixels of `seen` in an upright rectangle that cuts through none of them; `None` for any other shape.
pub(super) fn whole_box(edges: &[Edge], seen: &(Range<usize>, Range<usize>)) -> Option<(Range<usize>, Range<usize>)> {
    let (x0, y0, x1, y1) = axis_aligned_rect(edges)?;
    let (left, right) = pixels(x0, x1, &seen.0)?;
    let (bottom, top) = pixels(y0, y1, &seen.1)?;
    let is_whole = |first: usize, end: usize, low: f64, high: f64| {
        first < end && share(first, low, high) == 1.0 && share(end - 1, low, high) == 1.0
    };
    (is_whole(left, right, x0, x1) && is_whole(bottom, top, y0, y1)).then_some((left..right, bottom..top))
}

/// The edges of a plain axis-aligned rectangle (two vertical, two horizontal
/// lines), as its bounds in device space; None for any other shape.
fn axis_aligned_rect(edges: &[((f64, f64), (f64, f64))]) -> Option<(f64, f64, f64, f64)> {
    if edges.len() != 4 {
        return None;
    }
    let (mut x_values, mut y_values) = ([f64::NAN; 2], [f64::NAN; 2]);
    let (mut x_count, mut y_count) = (0usize, 0usize);
    for &((x0, y0), (x1, y1)) in edges {
        if x0 == x1 && y0 != y1 {
            if x_count == 2 {
                return None;
            }
            x_values[x_count] = x0;
            x_count += 1;
        } else if y0 == y1 && x0 != x1 {
            if y_count == 2 {
                return None;
            }
            y_values[y_count] = y0;
            y_count += 1;
        } else {
            return None;
        }
    }
    if x_count != 2 || y_count != 2 || x_values[0] == x_values[1] || y_values[0] == y_values[1] {
        return None;
    }
    Some((
        x_values[0].min(x_values[1]),
        y_values[0].min(y_values[1]),
        x_values[0].max(x_values[1]),
        y_values[0].max(y_values[1]),
    ))
}

/// Coverage of an axis-aligned rectangle: whole pixels inside are 1, and an edge pixel the fraction of it the
/// rectangle covers. This is the exact area (not the 4x4 sample count), so the two may differ by fractions at an
/// edge; that is fine, only the interior and outside must be exact.
fn rect_coverage((x0, y0, x1, y1): (f64, f64, f64, f64), seen: &(Range<usize>, Range<usize>)) -> Cover {
    let (Some((left, right)), Some((bottom, top))) = (pixels(x0, x1, &seen.0), pixels(y0, y1, &seen.1)) else {
        return Cover::default();
    };
    // A column's share of the rectangle, worked out once.
    let columns: Vec<f32> = (left..right).map(|column| share(column, x0, x1)).collect();
    let rows = (bottom..top).flat_map(|row| {
        let of_row = share(row, y0, y1);
        columns.iter().map(move |of_column| of_column * of_row)
    });
    Cover {
        left,
        bottom,
        width: right - left,
        shares: rows.collect(),
    }
}
