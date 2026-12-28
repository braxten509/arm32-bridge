//! Edge, gradient, line-overlay, height-field, shaded-material, and distance-gradient filters.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_edge_or_height`, Sobel and Gabor gradients, Canny edge
//! detection, line overlay, height field from mask, shaded material, and red-mask distance.

use std::sync::Arc;

use super::effect::{luma_of, painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, endless, grown, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

const MAX_DISTANCE_RANGE: f64 = 4096.0;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn clamped(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

/// Builds Sobel, Gabor, Canny, line-overlay, height-field, shaded-material, and distance filters.
pub(super) fn build_edge_or_height(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    match name {
        "CISobelGradients" => made(GradientDetector { input, gabor: false }),
        "CIGaborGradients" => made(GradientDetector { input, gabor: true }),
        "CICannyEdgeDetector" => made(CannyEdges {
            input,
            sigma: clamped(inputs.number("inputGaussianSigma"), 0.0, 20.0, 1.6),
            low_threshold: clamped(inputs.number("inputThresholdLow"), 0.0, 1.0, 0.02) as f32,
            high_threshold: clamped(inputs.number("inputThresholdHigh"), 0.0, 1.0, 0.05) as f32,
            passes: clamped(inputs.number("inputHysteresisPasses"), 0.0, 16.0, 1.0).round() as usize,
        }),
        "CILineOverlay" => made(LineOverlay {
            input,
            threshold: clamped(inputs.number("inputThreshold"), 0.0, 1.0, 0.1) as f32,
            contrast: clamped(inputs.number("inputContrast"), 0.0, 200.0, 50.0) as f32,
            edge_intensity: clamped(inputs.number("inputEdgeIntensity"), 0.0, 200.0, 1.0) as f32,
        }),
        "CIHeightFieldFromMask" => made(HeightField {
            input,
            radius: clamped(inputs.number("inputRadius"), 0.0, 100.0, 10.0),
        }),
        "CIShadedMaterial" => made(ShadedMaterial {
            input,
            shading: inputs.image("inputShadingImage")?,
            scale: clamped(inputs.number("inputScale"), -1000.0, 1000.0, 10.0) as f32,
        }),
        "CIDistanceGradientFromRedMask" => made(DistanceFromRed {
            input,
            max_distance: clamped(inputs.number("inputMaximumDistance"), 1.0, MAX_DISTANCE_RANGE, 10.0),
        }),
        _ => None,
    }
}

struct GradientDetector {
    input: Arc<Recipe>,
    gabor: bool,
}

impl Effect for GradientDetector {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let pad = if self.gabor { 2 } else { 1 };
        let source = Recipe::Clamped(self.input.clone()).render(inside.grown(pad), linear)?;
        painted(area, extent, |x, y| {
            let sample_luma = |offset_x: i64, offset_y: i64| luma_of(source.get(x + offset_x, y + offset_y));
            if !self.gabor {
                let slope_x = (sample_luma(1, 1) + 2.0 * sample_luma(1, 0) + sample_luma(1, -1))
                    - (sample_luma(-1, 1) + 2.0 * sample_luma(-1, 0) + sample_luma(-1, -1));
                let slope_y = (sample_luma(-1, 1) + 2.0 * sample_luma(0, 1) + sample_luma(1, 1))
                    - (sample_luma(-1, -1) + 2.0 * sample_luma(0, -1) + sample_luma(1, -1));
                [slope_x, slope_y, 0.0, 1.0]
            } else {
                const GABOR_ROW: [f32; 5] = [-0.25, -0.75, 0.0, 0.75, 0.25];
                const GAUSS_ROW: [f32; 5] = [0.1, 0.25, 0.3, 0.25, 0.1];
                let mut sum_x = 0.0f32;
                let mut sum_y = 0.0f32;
                for offset_y in -2..=2 {
                    for offset_x in -2..=2 {
                        let sample = sample_luma(offset_x, offset_y);
                        sum_x += sample * GABOR_ROW[(offset_x + 2) as usize] * GAUSS_ROW[(offset_y + 2) as usize];
                        sum_y += sample * GAUSS_ROW[(offset_x + 2) as usize] * GABOR_ROW[(offset_y + 2) as usize];
                    }
                }
                [sum_x * 4.0, sum_y * 4.0, 0.0, 1.0]
            }
        })
    }
}

struct CannyEdges {
    input: Arc<Recipe>,
    sigma: f64,
    low_threshold: f32,
    high_threshold: f32,
    passes: usize,
}

impl Effect for CannyEdges {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let reach = (self.sigma * 3.0).ceil() as i64 + 2;
        let mut blurred = Recipe::Clamped(self.input.clone()).render(inside.grown(reach), linear)?;
        blurred.gaussian_blur(self.sigma);
        let work = inside.grown(1);
        let mut magnitude = vec![0.0f32; work.width * work.height];
        let mut angle = vec![0u8; work.width * work.height];
        for row in 0..work.height {
            let pixel_y = work.y + row as i64;
            for column in 0..work.width {
                let pixel_x = work.x + column as i64;
                let sample_luma =
                    |offset_x: i64, offset_y: i64| luma_of(blurred.get(pixel_x + offset_x, pixel_y + offset_y));
                let slope_x = (sample_luma(1, 1) + 2.0 * sample_luma(1, 0) + sample_luma(1, -1))
                    - (sample_luma(-1, 1) + 2.0 * sample_luma(-1, 0) + sample_luma(-1, -1));
                let slope_y = (sample_luma(-1, 1) + 2.0 * sample_luma(0, 1) + sample_luma(1, 1))
                    - (sample_luma(-1, -1) + 2.0 * sample_luma(0, -1) + sample_luma(1, -1));
                let slot = row * work.width + column;
                magnitude[slot] = (slope_x * slope_x + slope_y * slope_y).sqrt();
                let degrees = slope_y.atan2(slope_x).to_degrees().rem_euclid(180.0);
                angle[slot] = if !(22.5..157.5).contains(&degrees) {
                    0
                } else if degrees < 67.5 {
                    1
                } else if degrees < 112.5 {
                    2
                } else {
                    3
                };
            }
        }
        let mut state = vec![0u8; work.width * work.height];
        for row in 1..work.height.saturating_sub(1) {
            for column in 1..work.width.saturating_sub(1) {
                let slot = row * work.width + column;
                let center = magnitude[slot];
                let (before, after) = match angle[slot] {
                    0 => (magnitude[slot - 1], magnitude[slot + 1]),
                    1 => (magnitude[slot + work.width + 1], magnitude[slot - work.width - 1]),
                    2 => (magnitude[slot - work.width], magnitude[slot + work.width]),
                    _ => (magnitude[slot + work.width - 1], magnitude[slot - work.width + 1]),
                };
                if center > before && center >= after {
                    if center >= self.high_threshold {
                        state[slot] = 2;
                    } else if center >= self.low_threshold {
                        state[slot] = 1;
                    }
                }
            }
        }
        for _ in 0..self.passes {
            let snapshot = state.clone();
            for row in 1..work.height.saturating_sub(1) {
                for column in 1..work.width.saturating_sub(1) {
                    let slot = row * work.width + column;
                    if snapshot[slot] != 1 {
                        continue;
                    }
                    let mut linked = false;
                    for offset_y in -1isize..=1 {
                        for offset_x in -1isize..=1 {
                            let near =
                                (row as isize + offset_y) as usize * work.width + (column as isize + offset_x) as usize;
                            if snapshot[near] == 2 {
                                linked = true;
                            }
                        }
                    }
                    if linked {
                        state[slot] = 2;
                    }
                }
            }
        }
        painted(area, extent, |x, y| {
            let slot = (y - work.y) as usize * work.width + (x - work.x) as usize;
            let value = if state.get(slot).copied().unwrap_or(0) == 2 {
                1.0
            } else {
                0.0
            };
            [value, value, value, 1.0]
        })
    }
}

struct LineOverlay {
    input: Arc<Recipe>,
    threshold: f32,
    contrast: f32,
    edge_intensity: f32,
}

impl Effect for LineOverlay {
    fn extent(&self) -> Rect {
        grown(self.input.extent(), 1.0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let source = self.input.render(inside.grown(1), linear)?;
        painted(area, extent, |x, y| {
            let sample_luma = |offset_x: i64, offset_y: i64| luma_of(source.get(x + offset_x, y + offset_y));
            let slope_x = (sample_luma(1, 1) + 2.0 * sample_luma(1, 0) + sample_luma(1, -1))
                - (sample_luma(-1, 1) + 2.0 * sample_luma(-1, 0) + sample_luma(-1, -1));
            let slope_y = (sample_luma(-1, 1) + 2.0 * sample_luma(0, 1) + sample_luma(1, 1))
                - (sample_luma(-1, -1) + 2.0 * sample_luma(0, -1) + sample_luma(1, -1));
            let edge = (slope_x * slope_x + slope_y * slope_y).sqrt() * self.edge_intensity * 0.25;
            let ink = ((edge - self.threshold) * self.contrast).clamp(0.0, 1.0);
            [0.0, 0.0, 0.0, ink.max(source.get(x, y)[3])]
        })
    }
}

struct HeightField {
    input: Arc<Recipe>,
    radius: f64,
}

impl Effect for HeightField {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let reach = (self.radius * 3.0).ceil() as i64 + 1;
        let base = self.input.render(inside.grown(reach), linear)?;
        let mut current = base.clone();
        let mut sigma = self.radius;
        for _ in 0..4 {
            if sigma > 0.05 {
                current.gaussian_blur(sigma);
            }
            for (pixel, mask) in current.pixels.iter_mut().zip(&base.pixels) {
                pixel[0] = (pixel[0] * mask[0]).clamp(0.0, 1.0);
                pixel[1] = (pixel[1] * mask[1]).clamp(0.0, 1.0);
                pixel[2] = (pixel[2] * mask[2]).clamp(0.0, 1.0);
                pixel[3] = 1.0;
            }
            sigma *= 0.5;
        }
        painted(area, extent, |x, y| {
            let pixel = current.get(x, y);
            [pixel[0], pixel[1], pixel[2], 1.0]
        })
    }
}

struct ShadedMaterial {
    input: Arc<Recipe>,
    shading: Arc<Recipe>,
    scale: f32,
}

impl Effect for ShadedMaterial {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let source = Recipe::Clamped(self.input.clone()).render(inside.grown(1), linear)?;
        let shade_extent = self.shading.extent();
        if is_empty(shade_extent) || is_endless(shade_extent) {
            return Raster::new(area);
        }
        let shade_area = covering(shade_extent);
        let environment = self.shading.render(shade_area, linear)?;
        painted(area, extent, |x, y| {
            let height = |offset_x: i64, offset_y: i64| source.get(x + offset_x, y + offset_y)[0];
            let slope_x = (height(1, 0) - height(-1, 0)) * self.scale;
            let slope_y = (height(0, 1) - height(0, -1)) * self.scale;
            let length = (slope_x * slope_x + slope_y * slope_y + 1.0).sqrt();
            let normal_x = (-slope_x / length) * 0.5 + 0.5;
            let normal_y = (-slope_y / length) * 0.5 + 0.5;
            let sample_x = shade_extent.origin.x + f64::from(normal_x) * shade_extent.size.width;
            let sample_y = shade_extent.origin.y + f64::from(normal_y) * shade_extent.size.height;
            let mut color = environment.sample(sample_x, sample_y);
            color[3] = source.get(x, y)[3];
            color
        })
    }
}

struct DistanceFromRed {
    input: Arc<Recipe>,
    max_distance: f64,
}

impl Effect for DistanceFromRed {
    fn extent(&self) -> Rect {
        endless()
    }

    fn render(&self, area: Area, _linear: bool) -> Option<Raster> {
        let reach = self.max_distance.ceil() as i64 + 1;
        let padded = area.grown(reach);
        let source = self.input.render(padded, false)?;
        let width = padded.width;
        let height = padded.height;
        let large = (self.max_distance + 2.0) as f32;
        let mut distance = vec![large; width * height];
        for (away, pixel) in distance.iter_mut().zip(&source.pixels) {
            if pixel[0] >= 0.5 {
                *away = 0.0;
            }
        }
        let diagonal = std::f32::consts::SQRT_2;
        for row in 0..height {
            for column in 0..width {
                let slot = row * width + column;
                let mut best = distance[slot];
                if column > 0 {
                    best = best.min(distance[slot - 1] + 1.0);
                }
                if row > 0 {
                    best = best.min(distance[slot - width] + 1.0);
                    if column > 0 {
                        best = best.min(distance[slot - width - 1] + diagonal);
                    }
                    if column + 1 < width {
                        best = best.min(distance[slot - width + 1] + diagonal);
                    }
                }
                distance[slot] = best;
            }
        }
        for row in (0..height).rev() {
            for column in (0..width).rev() {
                let slot = row * width + column;
                let mut best = distance[slot];
                if column + 1 < width {
                    best = best.min(distance[slot + 1] + 1.0);
                }
                if row + 1 < height {
                    best = best.min(distance[slot + width] + 1.0);
                    if column > 0 {
                        best = best.min(distance[slot + width - 1] + diagonal);
                    }
                    if column + 1 < width {
                        best = best.min(distance[slot + width + 1] + diagonal);
                    }
                }
                distance[slot] = best;
            }
        }
        let inverse_max = 1.0 / self.max_distance.max(1.0) as f32;
        painted(area, endless(), |x, y| {
            let slot = (y - padded.y) as usize * width + (x - padded.x) as usize;
            let value = (distance[slot] * inverse_max).clamp(0.0, 1.0);
            [value, 0.0, 0.0, 1.0]
        })
    }
}
