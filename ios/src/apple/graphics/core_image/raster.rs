//! A block of floating-point pixels for Core Image, with sampling, blurs and color transfer.
//!
//! Used by `super::{recipe, kernels, context}`. Uses the standard library only. Coordinates are
//! Core Image's: whole pixels, `y` growing upwards, the first row held being the lowest.
//! Pixels are premultiplied red, green, blue, alpha.
//!
//! Main parts, in order: size limits, `Area`, `Raster` with sampling, the Gaussian and box
//! blurs, and the sRGB transfer functions.

use std::sync::OnceLock;

/// The most pixels one rendering step holds (8192 x 8192).
const MOST_PIXELS: usize = 1 << 26;
/// Below this sigma a Gaussian is computed directly; above it, by three box passes.
const DIRECT_GAUSSIAN_SIGMA: f64 = 4.0;
/// Steps of the transfer lookup tables.
const TABLE_STEPS: usize = 4096;

/// A rectangle of whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) width: usize,
    pub(super) height: usize,
}

impl Area {
    pub(super) const EMPTY: Area = Area {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    pub(super) fn from_edges(x0: i64, y0: i64, x1: i64, y1: i64) -> Area {
        if x1 <= x0 || y1 <= y0 {
            return Area::EMPTY;
        }
        let Some(width) = x1.checked_sub(x0).and_then(|span| usize::try_from(span).ok()) else {
            return Area::EMPTY;
        };
        let Some(height) = y1.checked_sub(y0).and_then(|span| usize::try_from(span).ok()) else {
            return Area::EMPTY;
        };
        Area {
            x: x0,
            y: y0,
            width,
            height,
        }
    }

    pub(super) fn right(&self) -> i64 {
        self.x.saturating_add(i64::try_from(self.width).unwrap_or(i64::MAX))
    }

    pub(super) fn top(&self) -> i64 {
        self.y.saturating_add(i64::try_from(self.height).unwrap_or(i64::MAX))
    }

    pub(super) fn grown(&self, by: i64) -> Area {
        let pad = by.max(0);
        Area::from_edges(
            self.x.saturating_sub(pad),
            self.y.saturating_sub(pad),
            self.right().saturating_add(pad),
            self.top().saturating_add(pad),
        )
    }
}

#[derive(Clone)]
pub(super) struct Raster {
    pub(super) area: Area,
    pub(super) pixels: Vec<[f32; 4]>,
}

impl Raster {
    /// A transparent block, or `None` when it would be too large to hold.
    pub(super) fn new(area: Area) -> Option<Raster> {
        let count = area.width.checked_mul(area.height)?;
        if count > MOST_PIXELS {
            crate::log!(
                "CoreImage: {} x {} pixels is too large to render",
                area.width,
                area.height
            );
            return None;
        }
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, [0.0; 4]);
        Some(Raster { area, pixels })
    }

    /// The pixel at (x, y); transparent outside the block.
    pub(super) fn get(&self, x: i64, y: i64) -> [f32; 4] {
        let (column, row) = (x - self.area.x, y - self.area.y);
        if column < 0 || row < 0 || column >= self.area.width as i64 || row >= self.area.height as i64 {
            return [0.0; 4];
        }
        self.pixels[row as usize * self.area.width + column as usize]
    }

    /// The pixel nearest (x, y) inside the block.
    pub(super) fn get_clamped(&self, x: i64, y: i64) -> [f32; 4] {
        if self.pixels.is_empty() {
            return [0.0; 4];
        }
        self.get(
            x.clamp(self.area.x, self.area.right() - 1),
            y.clamp(self.area.y, self.area.top() - 1),
        )
    }

    /// Bilinear sample at a point, pixel centres lying at halves.
    pub(super) fn sample(&self, x: f64, y: f64) -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, bottom) = (x.floor(), y.floor());
        let (across, up) = ((x - left) as f32, (y - bottom) as f32);
        let (left, bottom) = (left as i64, bottom as i64);
        let mut color = [0.0; 4];
        for (dx, dy, weight) in [
            (0, 0, (1.0 - across) * (1.0 - up)),
            (1, 0, across * (1.0 - up)),
            (0, 1, (1.0 - across) * up),
            (1, 1, across * up),
        ] {
            if weight > 0.0 {
                let pixel = self.get(left.saturating_add(dx), bottom.saturating_add(dy));
                for (sum, value) in color.iter_mut().zip(pixel) {
                    *sum += value * weight;
                }
            }
        }
        color
    }

    /// Gaussian blur of standard deviation `sigma`, everything outside counting as transparent.
    pub(super) fn gaussian_blur(&mut self, sigma: f64) {
        if sigma <= 0.0 {
            return;
        }
        if sigma <= DIRECT_GAUSSIAN_SIGMA {
            let radius = (sigma * 3.0).ceil() as i64;
            let mut weights: Vec<f32> = (-radius..=radius)
                .map(|offset| (-((offset * offset) as f64) / (2.0 * sigma * sigma)).exp() as f32)
                .collect();
            let total: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|weight| *weight /= total);
            self.each_line(|line, out| {
                for (index, value) in out.iter_mut().enumerate() {
                    let mut sum = [0.0f32; 4];
                    for (offset, weight) in (-radius..=radius).zip(&weights) {
                        let at = index as i64 + offset;
                        if at >= 0 && (at as usize) < line.len() {
                            for (channel, part) in sum.iter_mut().zip(line[at as usize]) {
                                *channel += part * weight;
                            }
                        }
                    }
                    *value = sum;
                }
            });
            return;
        }
        // Three boxes whose variances add up to the Gaussian's.
        let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
        let mut low = ideal.floor() as i64;
        if low % 2 == 0 {
            low -= 1;
        }
        let low_count = ((12.0 * sigma * sigma - (3 * low * low + 12 * low + 9) as f64) / (-4 * low - 4) as f64)
            .round()
            .clamp(0.0, 3.0) as usize;
        for pass in 0..3 {
            let side = if pass < low_count { low } else { low + 2 };
            self.box_blur((side - 1) / 2);
        }
    }

    /// Box blur of `2 * radius + 1` pixels each way, outside counting as transparent.
    pub(super) fn box_blur(&mut self, radius: i64) {
        if radius <= 0 {
            return;
        }
        let scale = 1.0 / (2 * radius + 1) as f64;
        self.each_line(|line, out| {
            let length = line.len() as i64;
            let at = |index: i64| {
                if index >= 0 && index < length {
                    line[index as usize].map(f64::from)
                } else {
                    [0.0; 4]
                }
            };
            let mut sum = [0.0f64; 4];
            for index in 0..=radius.min(length - 1) {
                for (channel, part) in sum.iter_mut().zip(at(index)) {
                    *channel += part;
                }
            }
            for (index, value) in out.iter_mut().enumerate() {
                *value = sum.map(|channel| (channel * scale).max(0.0) as f32);
                let (entering, leaving) = (at(index as i64 + radius + 1), at(index as i64 - radius));
                for channel in 0..4 {
                    sum[channel] += entering[channel] - leaving[channel];
                }
            }
        });
    }

    /// Filters every row, then every column, with `filter(input, output)`.
    fn each_line(&mut self, filter: impl Fn(&[[f32; 4]], &mut [[f32; 4]])) {
        let (width, height) = (self.area.width, self.area.height);
        if width == 0 || height == 0 {
            return;
        }
        let mut line = vec![[0.0; 4]; width.max(height)];
        let mut out = line.clone();
        for row in self.pixels.chunks_exact_mut(width) {
            line[..width].copy_from_slice(row);
            filter(&line[..width], row);
        }
        for column in 0..width {
            for (row, slot) in line.iter_mut().take(height).enumerate() {
                *slot = self.pixels[row * width + column];
            }
            filter(&line[..height], &mut out[..height]);
            for (row, &pixel) in out.iter().take(height).enumerate() {
                self.pixels[row * width + column] = pixel;
            }
        }
    }
}

/// An sRGB-encoded value as linear light.
pub(crate) fn to_linear(value: f32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| transfer_table(exact_linear));
    looked_up(table, value).unwrap_or_else(|| exact_linear(value))
}

/// A linear-light value in sRGB encoding.
pub(crate) fn to_encoded(value: f32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    // The dark end is a straight line, computed directly so it stays exact.
    if value <= 0.003_130_8 {
        return value * 12.92;
    }
    let table = TABLE.get_or_init(|| transfer_table(exact_encoded));
    looked_up(table, value).unwrap_or_else(|| exact_encoded(value))
}

fn exact_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn exact_encoded(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn transfer_table(curve: fn(f32) -> f32) -> Vec<f32> {
    (0..=TABLE_STEPS)
        .map(|step| curve(step as f32 / TABLE_STEPS as f32))
        .collect()
}

/// The table's value for `value` in `0..1`, between its two nearest steps.
fn looked_up(table: &[f32], value: f32) -> Option<f32> {
    if !(0.0..1.0).contains(&value) {
        return None;
    }
    let position = value * TABLE_STEPS as f32;
    let step = position as usize;
    Some(table[step] + (table[step + 1] - table[step]) * (position - step as f32))
}
