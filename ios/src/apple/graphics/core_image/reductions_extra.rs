//! Area reduction and histogram filters for Core Image.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_reduction_extra`, min/max/bounds/alpha area reductions,
//! linear/log/alpha-weighted histograms, and histogram display.

use std::sync::Arc;

use super::effect::{painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{covering, intersection, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

const MAX_HISTOGRAM_BINS: usize = 4096;
const MAX_DISPLAY_HEIGHT: usize = 2048;
const DISPLAY_BACKGROUND: [f32; 4] = [0.05, 0.1, 0.3, 1.0];

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn extent_of(inputs: &dyn Inputs) -> Rect {
    let values = inputs.vector("inputExtent");
    let read = |index: usize| values.get(index).copied().unwrap_or(0.0);
    Rect::new(read(0), read(1), read(2), read(3))
}

fn clamped_number(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

/// Builds area-statistics, histogram, and histogram-display filters.
pub(super) fn build_reduction_extra(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    match name {
        "CIAreaMinMax" => made(AreaStat {
            input,
            part: extent_of(inputs),
            kind: StatKind::MinMax,
        }),
        "CIAreaMinMaxRed" => made(AreaStat {
            input,
            part: extent_of(inputs),
            kind: StatKind::MinMaxRed,
        }),
        "CIAreaBoundsRed" => made(AreaStat {
            input,
            part: extent_of(inputs),
            kind: StatKind::BoundsRed,
        }),
        "CIAreaMaximumAlpha" => made(AreaStat {
            input,
            part: extent_of(inputs),
            kind: StatKind::ExtremeAlpha { want_max: true },
        }),
        "CIAreaMinimumAlpha" => made(AreaStat {
            input,
            part: extent_of(inputs),
            kind: StatKind::ExtremeAlpha { want_max: false },
        }),
        "CIAreaHistogram" => made(AreaHistogram {
            input,
            part: extent_of(inputs),
            scale: clamped_number(inputs.number("inputScale"), 0.0, 1.0e6, 1.0) as f32,
            bins: clamped_number(inputs.number("inputCount"), 1.0, MAX_HISTOGRAM_BINS as f64, 64.0).round() as usize,
            mode: HistogramMode::Linear,
        }),
        "CIAreaAlphaWeightedHistogram" => made(AreaHistogram {
            input,
            part: extent_of(inputs),
            scale: clamped_number(inputs.number("inputScale"), 0.0, 1.0e6, 1.0) as f32,
            bins: clamped_number(inputs.number("inputCount"), 1.0, MAX_HISTOGRAM_BINS as f64, 64.0).round() as usize,
            mode: HistogramMode::AlphaWeighted,
        }),
        "CIAreaLogarithmicHistogram" => made(AreaHistogram {
            input,
            part: extent_of(inputs),
            scale: clamped_number(inputs.number("inputScale"), 0.0, 1.0e6, 1.0) as f32,
            bins: clamped_number(inputs.number("inputCount"), 1.0, MAX_HISTOGRAM_BINS as f64, 64.0).round() as usize,
            mode: HistogramMode::Logarithmic {
                min_stop: clamped_number(inputs.number("inputMinimumStop"), -20.0, 20.0, -10.0) as f32,
                max_stop: clamped_number(inputs.number("inputMaximumStop"), -20.0, 20.0, 2.0) as f32,
            },
        }),
        "CIHistogramDisplayFilter" => made(HistogramDisplay {
            input,
            height: clamped_number(inputs.number("inputHeight"), 1.0, MAX_DISPLAY_HEIGHT as f64, 100.0).round()
                as usize,
            high_limit: clamped_number(inputs.number("inputHighLimit"), 0.0, 1.0, 1.0) as f32,
            low_limit: clamped_number(inputs.number("inputLowLimit"), 0.0, 1.0, 0.0) as f32,
        }),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum StatKind {
    MinMax,
    MinMaxRed,
    BoundsRed,
    ExtremeAlpha { want_max: bool },
}

struct AreaStat {
    input: Arc<Recipe>,
    part: Rect,
    kind: StatKind,
}

impl AreaStat {
    fn sample_area(&self) -> Area {
        covering(intersection(self.part, self.input.extent()))
    }
}

impl Effect for AreaStat {
    fn extent(&self) -> Rect {
        match self.kind {
            StatKind::MinMax => Rect::new(0.0, 0.0, 2.0, 1.0),
            StatKind::MinMaxRed | StatKind::BoundsRed | StatKind::ExtremeAlpha { .. } => Rect::new(0.0, 0.0, 1.0, 1.0),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let region = self.sample_area();
        if region.width == 0 || region.height == 0 {
            return Raster::new(area);
        }
        let source = self.input.render(region, linear)?;
        match self.kind {
            StatKind::MinMax => {
                let mut low = [f32::INFINITY; 4];
                let mut high = [f32::NEG_INFINITY; 4];
                for pixel in &source.pixels {
                    for channel in 0..4 {
                        low[channel] = low[channel].min(pixel[channel]);
                        high[channel] = high[channel].max(pixel[channel]);
                    }
                }
                let mut out = Raster::new(area)?;
                for y in area.y..area.top() {
                    for x in area.x..area.right() {
                        let slot = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[slot] = if x <= 0 { low } else { high };
                    }
                }
                Some(out)
            }
            StatKind::MinMaxRed => {
                let mut low = f32::INFINITY;
                let mut high = f32::NEG_INFINITY;
                for pixel in &source.pixels {
                    low = low.min(pixel[0]);
                    high = high.max(pixel[0]);
                }
                let value = [low, high, 0.0, 1.0];
                let mut out = Raster::new(area)?;
                for y in area.y..area.top() {
                    for x in area.x..area.right() {
                        let slot = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[slot] = if x == 0 && y == 0 { value } else { [0.0, 0.0, 0.0, 1.0] };
                    }
                }
                Some(out)
            }
            StatKind::BoundsRed => {
                let mut min_x = i64::MAX;
                let mut min_y = i64::MAX;
                let mut max_x = i64::MIN;
                let mut max_y = i64::MIN;
                for row in 0..region.height {
                    for column in 0..region.width {
                        let pixel = source.pixels[row * region.width + column];
                        if pixel[0] > 0.0 {
                            let px = region.x + column as i64;
                            let py = region.y + row as i64;
                            min_x = min_x.min(px);
                            min_y = min_y.min(py);
                            max_x = max_x.max(px);
                            max_y = max_y.max(py);
                        }
                    }
                }
                let result = if min_x <= max_x {
                    [
                        min_x as f32,
                        min_y as f32,
                        (max_x - min_x + 1) as f32,
                        (max_y - min_y + 1) as f32,
                    ]
                } else {
                    [0.0; 4]
                };
                painted(area, self.extent(), |_, _| result)
            }
            StatKind::ExtremeAlpha { want_max } => {
                let mut best = source.pixels[0];
                for &pixel in &source.pixels[1..] {
                    let better = if want_max {
                        pixel[3] > best[3]
                    } else {
                        pixel[3] < best[3]
                    };
                    if better {
                        best = pixel;
                    }
                }
                painted(area, self.extent(), |_, _| best)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum HistogramMode {
    Linear,
    AlphaWeighted,
    Logarithmic { min_stop: f32, max_stop: f32 },
}

struct AreaHistogram {
    input: Arc<Recipe>,
    part: Rect,
    scale: f32,
    bins: usize,
    mode: HistogramMode,
}

impl AreaHistogram {
    fn bin_index(&self, value: f32) -> usize {
        let normalized = match self.mode {
            HistogramMode::Linear | HistogramMode::AlphaWeighted => value.clamp(0.0, 1.0),
            HistogramMode::Logarithmic { min_stop, max_stop } => {
                let span = (max_stop - min_stop).max(1.0e-4);
                let stop = value.max(1.0e-12).log2();
                ((stop - min_stop) / span).clamp(0.0, 1.0)
            }
        };
        ((normalized * (self.bins - 1) as f32 + 0.5).floor() as usize).min(self.bins - 1)
    }
}

impl Effect for AreaHistogram {
    fn extent(&self) -> Rect {
        Rect::new(0.0, 0.0, self.bins as f64, 1.0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let region = covering(intersection(self.part, self.input.extent()));
        if region.width == 0 || region.height == 0 {
            return Raster::new(area);
        }
        let source = self.input.render(region, linear)?;
        let mut counts = vec![[0.0f64; 4]; self.bins];
        let total = source.pixels.len().max(1) as f64;
        for &pixel in &source.pixels {
            match self.mode {
                HistogramMode::AlphaWeighted => {
                    let weight = f64::from(pixel[3].clamp(0.0, 1.0));
                    let straight = if pixel[3] > 0.0 {
                        [pixel[0] / pixel[3], pixel[1] / pixel[3], pixel[2] / pixel[3]]
                    } else {
                        [0.0; 3]
                    };
                    for channel in 0..3 {
                        counts[self.bin_index(straight[channel])][channel] += weight;
                    }
                    counts[self.bin_index(pixel[3])][3] += 1.0;
                }
                HistogramMode::Linear | HistogramMode::Logarithmic { .. } => {
                    for channel in 0..4 {
                        counts[self.bin_index(pixel[channel])][channel] += 1.0;
                    }
                }
            }
        }
        let factor = f64::from(self.scale) / total;
        let bins: Vec<[f32; 4]> = counts
            .into_iter()
            .map(|entry| {
                let alpha = if matches!(self.mode, HistogramMode::AlphaWeighted) {
                    1.0
                } else {
                    (entry[3] * factor).clamp(0.0, 1.0) as f32
                };
                [
                    (entry[0] * factor).clamp(0.0, 1.0) as f32,
                    (entry[1] * factor).clamp(0.0, 1.0) as f32,
                    (entry[2] * factor).clamp(0.0, 1.0) as f32,
                    alpha,
                ]
            })
            .collect();
        if matches!(self.mode, HistogramMode::AlphaWeighted) {
            let mut out = Raster::new(area)?;
            for y in area.y..area.top() {
                for x in area.x..area.right() {
                    let slot = (y - area.y) as usize * area.width + (x - area.x) as usize;
                    let clamped_x = x.clamp(0, (self.bins - 1) as i64) as usize;
                    out.pixels[slot] = bins[clamped_x];
                }
            }
            return Some(out);
        }
        painted(area, self.extent(), |x, _| {
            bins.get(x as usize).copied().unwrap_or([0.0; 4])
        })
    }
}

struct HistogramDisplay {
    input: Arc<Recipe>,
    height: usize,
    high_limit: f32,
    low_limit: f32,
}

impl Effect for HistogramDisplay {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return Rect::default();
        }
        Rect::new(0.0, 0.0, whole.size.width, self.height as f64)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        if is_empty(extent) {
            return Raster::new(area);
        }
        let whole = covering(self.input.extent());
        let row_area = Area::from_edges(whole.x, whole.y, whole.right(), whole.y + 1);
        let histogram = self.input.render(row_area, linear)?;
        let span = (self.high_limit - self.low_limit).max(1.0e-4);
        let height_f32 = self.height as f32;
        painted(area, extent, |x, y| {
            let sample = histogram.get_clamped(whole.x + x, whole.y);
            let level = (y as f32 + 0.5) / height_f32;
            let bar = |channel: f32| -> f32 {
                let normalized = ((channel - self.low_limit) / span).clamp(0.0, 1.0);
                if level <= normalized {
                    1.0
                } else {
                    0.0
                }
            };
            let hit_red = bar(sample[0]);
            let hit_green = bar(sample[1]);
            let hit_blue = bar(sample[2]);
            if hit_red > 0.0 || hit_green > 0.0 || hit_blue > 0.0 {
                [
                    (DISPLAY_BACKGROUND[0] + hit_red * 0.6).min(1.0),
                    (DISPLAY_BACKGROUND[1] + hit_green * 0.6).min(1.0),
                    (DISPLAY_BACKGROUND[2] + hit_blue * 0.6).min(1.0),
                    1.0,
                ]
            } else {
                DISPLAY_BACKGROUND
            }
        })
    }
}
