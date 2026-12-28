//! Additional Core Image clamp, sample-nearest, difference, mix, multi-cube, curve, and Otsu filters.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, kernels, raster,
//! recipe}` and `graphics::{drawing, geometry}`.
//!
//! Main parts, in order: `build_color_addition`, sample-nearest and mix/difference effects,
//! multi-cube and curve LUT effects, and Otsu thresholding.

use std::sync::Arc;

use super::effect::Effect;
use super::filter_list::{cube, Inputs};
use super::kernels::{space_to_working, working_to_space, Kernel};
use super::raster::{Area, Raster};
use super::recipe::{covering, is_empty, is_endless, union, Recipe};
use crate::apple::graphics::drawing::Space;
use crate::apple::graphics::geometry::Rect;

const DOMAIN_EPSILON: f32 = 1.0e-6;
const OTSU_BINS: usize = 256;
const MAX_CURVE_BYTES: usize = 1 << 20;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

/// Builds clamp, sample-nearest, difference, mix, mixed-cube, curves, and Otsu filters.
pub(super) fn build_color_addition(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    match name {
        "CIClamp" => Some(Arc::new(Recipe::Clamped(inputs.image("inputImage")?))),
        "CISampleNearest" => made(SampleNearest {
            input: inputs.image("inputImage")?,
        }),
        "CIColorAbsoluteDifference" => made(AbsoluteDifference {
            first: inputs.image("inputImage")?,
            second: inputs.image("inputImage2")?,
        }),
        "CIMix" => {
            let amount = inputs.number("inputAmount");
            let amount = if amount.is_finite() { amount as f32 } else { 0.0 };
            made(MixImages {
                first: inputs.image("inputImage")?,
                background: inputs.image("inputBackgroundImage")?,
                amount,
            })
        }
        "CIColorCubesMixedWithMask" => {
            let input = inputs.image("inputImage")?;
            let mask = inputs.image("inputMaskImage")?;
            let space = inputs.color_space("inputColorSpace");
            let first_cube = cube(inputs, "inputCube0Data", space)?;
            let second_cube = cube(inputs, "inputCube1Data", space)?;
            made(MixedCubes {
                input,
                mask,
                first_cube,
                second_cube,
            })
        }
        "CIColorCurves" => {
            let input = inputs.image("inputImage")?;
            let bytes = inputs.optional_data_bounded("inputCurvesData", MAX_CURVE_BYTES)?;
            if bytes.len() < 24 || bytes.len() % 12 != 0 {
                return None;
            }
            let domain = inputs.vector("inputCurvesDomain");
            let low = domain.first().copied().unwrap_or(0.0);
            let high = domain.get(1).copied().unwrap_or(1.0);
            let low = if low.is_finite() { low as f32 } else { 0.0 };
            let high = if high.is_finite() && (high as f32 - low).abs() > DOMAIN_EPSILON {
                high as f32
            } else {
                low + 1.0
            };
            let count = bytes.len() / 12;
            let mut red = Vec::with_capacity(count);
            let mut green = Vec::with_capacity(count);
            let mut blue = Vec::with_capacity(count);
            for chunk in bytes.chunks_exact(12) {
                red.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                green.push(f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
                blue.push(f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]));
            }
            made(ColorCurves {
                input,
                red,
                green,
                blue,
                low,
                high,
                space: inputs.color_space("inputColorSpace"),
            })
        }
        "CIColorThresholdOtsu" => made(OtsuThreshold {
            input: inputs.image("inputImage")?,
        }),
        _ => None,
    }
}

struct SampleNearest {
    input: Arc<Recipe>,
}

impl Effect for SampleNearest {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        self.input.render(area, linear)
    }
}

struct AbsoluteDifference {
    first: Arc<Recipe>,
    second: Arc<Recipe>,
}

impl Effect for AbsoluteDifference {
    fn extent(&self) -> Rect {
        union(self.first.extent(), self.second.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let first = self.first.render(area, linear)?;
        let second = self.second.render(area, linear)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let left = first.pixels[index];
            let right = second.pixels[index];
            *pixel = [
                (left[0] - right[0]).abs(),
                (left[1] - right[1]).abs(),
                (left[2] - right[2]).abs(),
                left[3].max(right[3]),
            ];
        }
        Some(out)
    }
}

struct MixImages {
    first: Arc<Recipe>,
    background: Arc<Recipe>,
    amount: f32,
}

impl Effect for MixImages {
    fn extent(&self) -> Rect {
        union(self.first.extent(), self.background.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let first = self.first.render(area, linear)?;
        let background = self.background.render(area, linear)?;
        let weight = self.amount;
        let keep = 1.0 - weight;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let left = background.pixels[index];
            let right = first.pixels[index];
            *pixel = std::array::from_fn(|channel| left[channel] * keep + right[channel] * weight);
        }
        Some(out)
    }
}

struct MixedCubes {
    input: Arc<Recipe>,
    mask: Arc<Recipe>,
    first_cube: Kernel,
    second_cube: Kernel,
}

impl Effect for MixedCubes {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let mask = self.mask.render(area, false)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let base = source.pixels[index];
            let zero = self.first_cube.apply(base, linear);
            let one = self.second_cube.apply(base, linear);
            let cover = mask.pixels[index][1].clamp(0.0, 1.0);
            *pixel = std::array::from_fn(|channel| zero[channel] + (one[channel] - zero[channel]) * cover);
        }
        Some(out)
    }
}

struct ColorCurves {
    input: Arc<Recipe>,
    red: Vec<f32>,
    green: Vec<f32>,
    blue: Vec<f32>,
    low: f32,
    high: f32,
    space: Option<Space>,
}

fn sample_curve(table: &[f32], value: f32, low: f32, high: f32) -> f32 {
    let normalized = ((value - low) / (high - low)).clamp(0.0, 1.0);
    let scaled = normalized * (table.len() - 1) as f32;
    let index = (scaled.floor() as usize).min(table.len() - 2);
    let fraction = scaled - index as f32;
    table[index] + (table[index + 1] - table[index]) * fraction
}

impl Effect for ColorCurves {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let base = source.pixels[index];
            let alpha = base[3];
            if alpha <= 0.0 {
                continue;
            }
            let straight = [base[0] / alpha, base[1] / alpha, base[2] / alpha];
            let lookup = match self.space {
                Some(target_space) => working_to_space(straight, linear, target_space),
                None => straight,
            };
            let mut mapped = [
                sample_curve(&self.red, lookup[0], self.low, self.high),
                sample_curve(&self.green, lookup[1], self.low, self.high),
                sample_curve(&self.blue, lookup[2], self.low, self.high),
            ];
            if let Some(target_space) = self.space {
                mapped = space_to_working(mapped, linear, target_space);
            }
            *pixel = [
                mapped[0].clamp(0.0, 1.0) * alpha,
                mapped[1].clamp(0.0, 1.0) * alpha,
                mapped[2].clamp(0.0, 1.0) * alpha,
                alpha,
            ];
        }
        Some(out)
    }
}

struct OtsuThreshold {
    input: Arc<Recipe>,
}

fn otsu_level(histogram: &[u64; OTSU_BINS], total: u64) -> f32 {
    if total == 0 {
        return 0.5;
    }
    let total_f64 = total as f64;
    let mut sum_all = 0.0;
    for (bin, &count) in histogram.iter().enumerate() {
        sum_all += bin as f64 * count as f64;
    }
    let mut background_weight = 0.0;
    let mut background_sum = 0.0;
    let mut best_variance = -1.0;
    let mut best_bin = 127usize;
    for (bin, &count) in histogram.iter().enumerate() {
        background_weight += count as f64;
        if background_weight == 0.0 {
            continue;
        }
        let foreground_weight = total_f64 - background_weight;
        if foreground_weight == 0.0 {
            break;
        }
        background_sum += bin as f64 * count as f64;
        let mean_back = background_sum / background_weight;
        let mean_front = (sum_all - background_sum) / foreground_weight;
        let difference = mean_back - mean_front;
        let variance = background_weight * foreground_weight * difference * difference;
        if variance > best_variance {
            best_variance = variance;
            best_bin = bin;
        }
    }
    (best_bin as f32 + 0.5) / 255.0
}

impl Effect for OtsuThreshold {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        let source = self.input.render(area, linear)?;
        let sample_area = if is_endless(whole) || is_empty(whole) {
            area
        } else {
            covering(whole)
        };
        let stats_raster = if sample_area == area {
            source.clone()
        } else {
            self.input.render(sample_area, linear)?
        };
        let mut histograms = [[0u64; OTSU_BINS]; 3];
        let mut total = 0u64;
        for pixel in &stats_raster.pixels {
            let alpha = pixel[3];
            if alpha <= 0.0 {
                continue;
            }
            for channel in 0..3 {
                let value = (pixel[channel] / alpha).clamp(0.0, 1.0);
                let bin = (value * 255.0 + 0.5).clamp(0.0, 255.0) as usize;
                histograms[channel][bin] += 1;
            }
            total += 1;
        }
        let thresholds = [
            otsu_level(&histograms[0], total),
            otsu_level(&histograms[1], total),
            otsu_level(&histograms[2], total),
        ];
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let base = source.pixels[index];
            let alpha = base[3];
            if alpha <= 0.0 {
                continue;
            }
            *pixel = [
                if base[0] / alpha > thresholds[0] { alpha } else { 0.0 },
                if base[1] / alpha > thresholds[1] { alpha } else { 0.0 },
                if base[2] / alpha > thresholds[2] { alpha } else { 0.0 },
                alpha,
            ];
        }
        Some(out)
    }
}
