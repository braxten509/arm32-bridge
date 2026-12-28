//! Core Image filters that need more than one pixel of one picture, each as an `Effect`.
//!
//! Used by `super::more_filters` to build them and by `super::recipe`, which holds any of them
//! as `Recipe::Made`. Uses `super::{raster, recipe}`. The formulas were found by measuring what
//! Apple's filters make of a small picture of our own.
//!
//! Main parts, in order: the `Effect` trait, helpers, sharpening and glowing, blurs along a
//! line and over a disc, and darker corners.

use std::sync::Arc;

use super::raster::{Area, Raster};
use super::recipe::{area_within, centre, grown, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

/// Rec. 709 luminance weights.
const LUMINANCE: [f32; 3] = [0.2125, 0.7154, 0.0721];
/// How far past its sigma a Gaussian blur spreads an image.
const REACH: f64 = 3.0;
/// The most pictures laid over each other for one pixel of a blur along a line.
const MOST_STEPS: usize = 64;

/// Something that makes a picture, asked for any part of it.
pub(super) trait Effect: Send + Sync {
    /// Where the picture has pixels.
    fn extent(&self) -> Rect;
    /// The pixels of `area`, premultiplied, in linear light when `linear`.
    fn render(&self, area: Area, linear: bool) -> Option<Raster>;
}

/// The luminance of a premultiplied pixel's own color.
pub(super) fn luma_of(pixel: [f32; 4]) -> f32 {
    if pixel[3] <= 0.0 {
        return 0.0;
    }
    (pixel[0] * LUMINANCE[0] + pixel[1] * LUMINANCE[1] + pixel[2] * LUMINANCE[2]) / pixel[3]
}

/// Slow at both ends, for a share from 0 to 1.
pub(super) fn eased(share: f64) -> f64 {
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

/// Fills the part of `area` inside `extent` with `color(x, y)`, given whole pixels.
pub(super) fn painted(area: Area, extent: Rect, color: impl Fn(i64, i64) -> [f32; 4] + Sync) -> Option<Raster> {
    let mut out = Raster::new(area)?;
    let inside = area_within(area, extent);
    if inside.width == 0 || inside.height == 0 {
        return Some(out);
    }
    let threads = if inside.width * inside.height >= 65_536 {
        std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
            .min(inside.height)
    } else {
        1
    };
    if threads <= 1 {
        for y in inside.y..inside.top() {
            for x in inside.x..inside.right() {
                out.pixels[(y - area.y) as usize * area.width + (x - area.x) as usize] = color(x, y);
            }
        }
        return Some(out);
    }
    let start_row = (inside.y - area.y) as usize;
    let end_row = (inside.top() - area.y) as usize;
    let start_column = (inside.x - area.x) as usize;
    let rows_per_chunk = inside.height.div_ceil(threads);
    let row_slice = &mut out.pixels[start_row * area.width..end_row * area.width];
    let color_ref = &color;
    std::thread::scope(|scope| {
        for (chunk_index, chunk) in row_slice.chunks_mut(rows_per_chunk * area.width).enumerate() {
            let chunk_start_y = inside.y + (chunk_index * rows_per_chunk) as i64;
            scope.spawn(move || {
                for (row_offset, row) in chunk.chunks_exact_mut(area.width).enumerate() {
                    let y = chunk_start_y + row_offset as i64;
                    for column in 0..inside.width {
                        row[start_column + column] = color_ref(inside.x + column as i64, y);
                    }
                }
            });
        }
    });
    Some(out)
}

pub(super) fn mixed(from: [f32; 4], to: [f32; 4], share: f32) -> [f32; 4] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share)
}

/// Keeps a premultiplied pixel possible: no color above its alpha.
pub(super) fn held(pixel: [f32; 4]) -> [f32; 4] {
    let alpha = pixel[3].clamp(0.0, 1.0);
    [
        pixel[0].clamp(0.0, alpha),
        pixel[1].clamp(0.0, alpha),
        pixel[2].clamp(0.0, alpha),
        alpha,
    ]
}

/// The picture made crisper by taking its blurred self away.
pub(super) struct Sharpened {
    pub(super) input: Arc<Recipe>,
    pub(super) sigma: f64,
    pub(super) amount: f32,
}

impl Effect for Sharpened {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let reach = (self.sigma * REACH).ceil() as i64 + 2;
        // The edges are held, so that they are not taken for a jump to nothing.
        let edges = Recipe::Clamped(self.input.clone());
        let mut soft = edges.render(inside.grown(reach), linear)?;
        let sharp = Raster {
            area: soft.area,
            pixels: soft.pixels.clone(),
        };
        soft.gaussian_blur(self.sigma);
        painted(area, extent, |x, y| {
            let (own, around) = (sharp.get(x, y), soft.get(x, y));
            held(mixed(own, around, -self.amount))
        })
    }
}

/// The picture with the light (or the dark) of its blurred self added.
pub(super) struct Glowing {
    pub(super) input: Arc<Recipe>,
    pub(super) sigma: f64,
    pub(super) intensity: f32,
    pub(super) in_dark: bool,
}

impl Effect for Glowing {
    fn extent(&self) -> Rect {
        grown(self.input.extent(), (self.sigma * REACH).ceil())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let reach = (self.sigma * REACH).ceil() as i64 + 2;
        let mut soft = self.input.render(area.grown(reach), linear)?;
        let own = Raster {
            area: soft.area,
            pixels: soft.pixels.clone(),
        };
        soft.gaussian_blur(self.sigma);
        painted(area, self.extent(), |x, y| {
            let (own, around) = (own.get(x, y), soft.get(x, y));
            std::array::from_fn(|i| {
                let more = around[i] - own[i];
                let more = if self.in_dark { more.min(0.0) } else { more.max(0.0) };
                own[i] + more * self.intensity
            })
        })
    }
}

/// A blur where every pixel looks along a line of its own.
pub(super) struct Smeared {
    pub(super) input: Arc<Recipe>,
    pub(super) along: Along,
}

/// The line a pixel looks along.
pub(super) enum Along {
    /// The same way everywhere, thinning out like a Gaussian: one sigma as a vector and blur radius.
    Way {
        sigma_x: f64,
        sigma_y: f64,
        radius: f64,
        cosine: f64,
        sine: f64,
    },
    /// Towards a point, over this share of the distance.
    Towards { center: (f64, f64), share: f64 },
}

/// How many sigmas a motion blur reaches.
const MOTION_REACH: f64 = 3.34;

impl Effect for Smeared {
    fn extent(&self) -> Rect {
        let from = self.input.extent();
        if is_endless(from) || is_empty(from) {
            return from;
        }
        match self.along {
            Along::Way {
                radius, cosine, sine, ..
            } => {
                let mut pad_x = 0.0;
                let mut pad_y = 0.0;
                if radius > 0.0 {
                    let mut limit = 1.0;
                    while limit < radius && limit < 4096.0 {
                        limit *= 2.0;
                    }
                    let mut step = 1.0;
                    while step <= limit {
                        pad_x += (step * 2.0 * cosine.abs()).floor();
                        pad_y += (step * 2.0 * sine.abs()).floor();
                        step *= 2.0;
                    }
                }
                Rect::new(
                    from.origin.x - pad_x,
                    from.origin.y - pad_y,
                    from.size.width + pad_x * 2.0,
                    from.size.height + pad_y * 2.0,
                )
            }
            Along::Towards { center, share } => {
                let farthest = |low: f64, size: f64, center: f64| {
                    let end = |edge: f64| center + (edge - center) / (1.0 - share);
                    (end(low).min(low).floor(), end(low + size).max(low + size).ceil())
                };
                let (left, right) = farthest(from.origin.x, from.size.width, center.0);
                let (bottom, top) = farthest(from.origin.y, from.size.height, center.1);
                Rect::new(left, bottom, right - left, top - bottom)
            }
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let (needed, longest) = match self.along {
            Along::Way { sigma_x, sigma_y, .. } => {
                let long = sigma_x.hypot(sigma_y) * MOTION_REACH;
                (inside.grown(long.ceil() as i64 + 1), long * 2.0)
            }
            Along::Towards { center, share } => {
                let far = (inside.x as f64 - center.0)
                    .abs()
                    .max((inside.right() as f64 - center.0).abs())
                    .hypot(
                        (inside.y as f64 - center.1)
                            .abs()
                            .max((inside.top() as f64 - center.1).abs()),
                    );
                (inside.grown((far * share).ceil() as i64 + 1), far * share)
            }
        };
        let source = self
            .input
            .render(area_within(needed, grown(self.input.extent(), 1.0)), linear)?;
        let steps = (longest.ceil() as usize).clamp(8, MOST_STEPS);
        // Where on the line each look falls, from 0 to 1 (or the sigmas), and how much it counts.
        let looks: Vec<(f64, f32)> = (0..=steps)
            .map(|step| {
                let place = step as f64 / steps as f64;
                match self.along {
                    Along::Way { .. } => {
                        let sigmas = (place * 2.0 - 1.0) * MOTION_REACH;
                        (sigmas, (-sigmas * sigmas / 2.0).exp() as f32)
                    }
                    Along::Towards { .. } => (place, 1.0),
                }
            })
            .collect();
        let whole: f32 = looks.iter().map(|look| look.1).sum();
        painted(area, extent, |x, y| {
            let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
            let (way_x, way_y) = match self.along {
                Along::Way { sigma_x, sigma_y, .. } => (sigma_x, sigma_y),
                Along::Towards { center, share } => ((center.0 - x) * share, (center.1 - y) * share),
            };
            let mut sum = [0.0; 4];
            for (place, weight) in &looks {
                let seen = source.sample(x + way_x * place, y + way_y * place);
                for (total, part) in sum.iter_mut().zip(seen) {
                    *total += part * weight;
                }
            }
            sum.map(|total| total / whole)
        })
    }
}

/// Every pixel the average of a round spot.
pub(super) struct Disc {
    pub(super) input: Arc<Recipe>,
    pub(super) radius: f64,
}

impl Effect for Disc {
    fn extent(&self) -> Rect {
        grown(self.input.extent(), self.radius.ceil())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let reach = self.radius.ceil() as i64;
        let mut source = self.input.render(area.grown(reach + 1), linear)?;
        let width = source.area.width;
        // Rows of the spot: how far it is full, and the thinner pixels after that.
        let cover = |x: i64, y: i64| (self.radius + 0.5 - (x as f64).hypot(y as f64)).clamp(0.0, 1.0) as f32;
        let rows: Vec<(i64, i64, Vec<(i64, f32)>)> = (-reach..=reach)
            .filter(|&y| cover(0, y) > 0.0)
            .map(|y| {
                let full = (0..=reach).take_while(|&x| cover(x, y) >= 1.0).count() as i64;
                let rest = (full..=reach)
                    .map(|x| (x, cover(x, y)))
                    .filter(|(_, share)| *share > 0.0)
                    .collect();
                (y, full, rest)
            })
            .collect();
        let whole: f32 = rows
            .iter()
            .map(|(_, full, rest)| {
                let thin: f32 = rest
                    .iter()
                    .map(|(x, share)| if *x == 0 { *share } else { share * 2.0 })
                    .sum();
                (full * 2 - 1).max(0) as f32 + thin
            })
            .sum();
        // Running sums along every row make the full middle one subtraction.
        let own = Raster {
            area: source.area,
            pixels: source.pixels.clone(),
        };
        for row in source.pixels.chunks_exact_mut(width.max(1)) {
            let mut sum = [0.0f32; 4];
            for pixel in row {
                for (total, part) in sum.iter_mut().zip(*pixel) {
                    *total += part;
                }
                *pixel = sum;
            }
        }
        painted(area, self.extent(), |x, y| {
            let mut sum = [0.0f32; 4];
            let mut add = |pixel: [f32; 4], share: f32| {
                for (total, part) in sum.iter_mut().zip(pixel) {
                    *total += part * share;
                }
            };
            for (down, full, rest) in &rows {
                if *full > 0 {
                    add(source.get(x + full - 1, y + down), 1.0);
                    add(source.get(x - full, y + down), -1.0);
                }
                for (across, share) in rest {
                    add(own.get(x + across, y + down), *share);
                    if *across != 0 {
                        add(own.get(x - across, y + down), *share);
                    }
                }
            }
            sum.map(|total| (total / whole).max(0.0))
        })
    }
}

/// Every pixel times a share that depends on where it is.
pub(super) struct Shaded {
    pub(super) input: Arc<Recipe>,
    pub(super) by: Vignette,
}

pub(super) enum Vignette {
    /// Darker towards the picture's corners.
    Corners { intensity: f64, radius: f64 },
    /// Dark outside a circle.
    Circle {
        center: (f64, f64),
        radius: f64,
        intensity: f64,
        falloff: f64,
    },
}

impl Effect for Shaded {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = self.input.render(area, linear)?;
        let whole = self.extent();
        if is_endless(whole) && matches!(self.by, Vignette::Corners { .. }) {
            return Some(out);
        }
        let middle = (
            whole.origin.x + whole.size.width / 2.0,
            whole.origin.y + whole.size.height / 2.0,
        );
        let half = whole.size.width.hypot(whole.size.height) / 2.0;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (x, y) = centre(area, index);
            let share = match self.by {
                Vignette::Corners { intensity, radius } => {
                    let radius = radius.clamp(0.0, 2.0);
                    let strength = 0.068 / (1.0 - 0.44 * radius + 0.045 * radius * radius);
                    let far = (x - middle.0).hypot(y - middle.1) / half.max(1.0e-6);
                    let lens = (1.0 + strength * (far / 0.68).powi(2)).powi(-2);
                    1.0 - intensity * (1.0 - lens)
                }
                Vignette::Circle {
                    center,
                    radius,
                    intensity,
                    falloff,
                } => {
                    let soft = (radius * (0.416 + 0.83 * falloff)).max(1.0e-6);
                    let far = (x - center.0).hypot(y - center.1);
                    let dark = eased((far - radius + soft) / (soft * 2.0));
                    (1.0 - intensity * dark).max(0.0).powf(2.2)
                }
            }
            .max(0.0) as f32;
            for part in pixel.iter_mut().take(3) {
                *part = (*part * share).min(1.0);
            }
        }
        Some(out)
    }
}
