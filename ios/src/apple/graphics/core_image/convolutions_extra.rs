//! Additional Core Image convolutions, rectangular morphology, guided filters, and bokeh blur.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`,
//! `core_data::{exception, string}`, `graphics::geometry`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `build_convolution_extra`, general and RGB-only convolutions,
//! rectangular morphology, guided filtering, edge-preserving upsampling, and bokeh blur.

use std::sync::Arc;

use super::effect::{held, luma_of, painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, grown, is_empty, is_endless, Recipe};
use crate::apple::core_data::{exception, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime;

const MAX_MORPHOLOGY_SIDE: usize = 101;
const MAX_BOKEH_RADIUS: f64 = 100.0;
const MAX_GUIDED_RADIUS: i64 = 32;
const GUIDED_TILE_SIDE: i64 = 256;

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

fn raise_weights_error(name: &str, expected: usize) {
    let raised = runtime::send(
        runtime::class_named("NSException"),
        "exceptionWithName:reason:userInfo:",
        &[
            string::hand_out("NSInvalidArgumentException"),
            string::hand_out(&format!("{name} requires {expected} weights")),
            0,
        ],
    );
    exception::raise(raised);
}

/// Builds 7x7/9/RGB convolutions, rectangular morphology, guided, upsample, and bokeh filters.
pub(super) fn build_convolution_extra(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    match name {
        "CIConvolution7X7"
        | "CIConvolution9Horizontal"
        | "CIConvolution9Vertical"
        | "CIConvolutionRGB3X3"
        | "CIConvolutionRGB5X5"
        | "CIConvolutionRGB7X7"
        | "CIConvolutionRGB9Horizontal"
        | "CIConvolutionRGB9Vertical" => {
            let weights: Vec<f32> = inputs
                .vector("inputWeights")
                .iter()
                .map(|&weight| weight as f32)
                .collect();
            let (width, height) = if name.ends_with("3X3") {
                (3, 3)
            } else if name.ends_with("5X5") {
                (5, 5)
            } else if name.ends_with("7X7") {
                (7, 7)
            } else if name.ends_with("Horizontal") {
                (9, 1)
            } else {
                (1, 9)
            };
            let expected = width * height;
            if weights.len() != expected {
                raise_weights_error(name, expected);
                return None;
            }
            let bias = clamped(inputs.number("inputBias"), -100.0, 100.0, 0.0) as f32;
            made(Convolution {
                input,
                weights,
                width,
                height,
                bias,
                rgb_only: name.contains("RGB"),
            })
        }
        "CIMorphologyRectangleMaximum" | "CIMorphologyRectangleMinimum" => {
            let width = clamped(inputs.number("inputWidth"), 1.0, MAX_MORPHOLOGY_SIDE as f64, 5.0).round() as i64;
            let height = clamped(inputs.number("inputHeight"), 1.0, MAX_MORPHOLOGY_SIDE as f64, 5.0).round() as i64;
            made(RectangleMorphology {
                input,
                half_x: (width - 1).max(0) / 2,
                half_y: (height - 1).max(0) / 2,
                want_max: name.ends_with("Maximum"),
            })
        }
        "CIGuidedFilter" => made(GuidedFilter {
            input,
            guide: inputs.image("inputGuideImage")?,
            radius: clamped(inputs.number("inputRadius"), 1.0, MAX_GUIDED_RADIUS as f64, 1.0).round() as i64,
            epsilon: clamped(inputs.number("inputEpsilon"), 1.0e-6, 1.0, 1.0e-4) as f32,
        }),
        "CIEdgePreserveUpsampleFilter" => made(EdgeUpsample {
            guide: input,
            small: inputs.image("inputSmallImage")?,
            spatial_sigma: clamped(inputs.number("inputSpatialSigma"), 0.1, 20.0, 3.0) as f32,
            luma_sigma: clamped(inputs.number("inputLumaSigma"), 0.01, 2.0, 0.15) as f32,
        }),
        "CIBokehBlur" => made(BokehBlur {
            input,
            radius: clamped(inputs.number("inputRadius"), 0.0, MAX_BOKEH_RADIUS, 20.0),
            ring_amount: clamped(inputs.number("inputRingAmount"), 0.0, 1.0, 0.0) as f32,
            ring_size: clamped(inputs.number("inputRingSize"), 0.0, 0.5, 0.1) as f32,
            softness: clamped(inputs.number("inputSoftness"), 0.0, 10.0, 1.0) as f32,
        }),
        _ => None,
    }
}

struct Convolution {
    input: Arc<Recipe>,
    weights: Vec<f32>,
    width: usize,
    height: usize,
    bias: f32,
    rgb_only: bool,
}

impl Effect for Convolution {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let half_x = (self.width / 2) as i64;
        let half_y = (self.height / 2) as i64;
        let padded = Area::from_edges(
            inside.x - half_x,
            inside.y - half_y,
            inside.right() + half_x,
            inside.top() + half_y,
        );
        let source = self.input.render(padded, linear)?;
        painted(area, extent, |x, y| {
            let center = source.get(x, y);
            let mut sum = [self.bias; 4];
            for row in 0..self.height {
                let offset_y = half_y - row as i64;
                for column in 0..self.width {
                    let weight = self.weights[row * self.width + column];
                    if weight == 0.0 {
                        continue;
                    }
                    let near = source.get(x + column as i64 - half_x, y + offset_y);
                    for channel in 0..4 {
                        sum[channel] += near[channel] * weight;
                    }
                }
            }
            if self.rgb_only {
                sum[3] = center[3];
            }
            held(sum)
        })
    }
}

struct RectangleMorphology {
    input: Arc<Recipe>,
    half_x: i64,
    half_y: i64,
    want_max: bool,
}

impl Effect for RectangleMorphology {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) || is_endless(whole) {
            return whole;
        }
        if self.want_max {
            Rect::new(
                whole.origin.x - self.half_x as f64,
                whole.origin.y - self.half_y as f64,
                whole.size.width + (self.half_x * 2) as f64,
                whole.size.height + (self.half_y * 2) as f64,
            )
        } else {
            let width = whole.size.width - (self.half_x * 2) as f64;
            let height = whole.size.height - (self.half_y * 2) as f64;
            if width <= 0.0 || height <= 0.0 {
                Rect::default()
            } else {
                Rect::new(
                    whole.origin.x + self.half_x as f64,
                    whole.origin.y + self.half_y as f64,
                    width,
                    height,
                )
            }
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let padded = Area::from_edges(
            inside.x - self.half_x,
            inside.y - self.half_y,
            inside.right() + self.half_x,
            inside.top() + self.half_y,
        );
        let source = self.input.render(padded, linear)?;
        let pick: fn(f32, f32) -> f32 = if self.want_max { f32::max } else { f32::min };
        let tall = Area::from_edges(
            inside.x,
            inside.y - self.half_y,
            inside.right(),
            inside.top() + self.half_y,
        );
        let mut horizontal = Raster::new(tall)?;
        for y in tall.y..tall.top() {
            for x in tall.x..tall.right() {
                let mut best = source.get(x - self.half_x, y);
                for offset in (-self.half_x + 1)..=self.half_x {
                    let near = source.get(x + offset, y);
                    for channel in 0..4 {
                        best[channel] = pick(best[channel], near[channel]);
                    }
                }
                horizontal.pixels[(y - tall.y) as usize * tall.width + (x - tall.x) as usize] = best;
            }
        }
        painted(area, extent, |x, y| {
            let mut best = horizontal.get(x, y - self.half_y);
            for offset in (-self.half_y + 1)..=self.half_y {
                let near = horizontal.get(x, y + offset);
                for channel in 0..4 {
                    best[channel] = pick(best[channel], near[channel]);
                }
            }
            best
        })
    }
}

struct GuidedFilter {
    input: Arc<Recipe>,
    guide: Arc<Recipe>,
    radius: i64,
    epsilon: f32,
}

/// Solves a symmetric positive-definite 3x3 linear system `matrix * out = right` via Cramer's rule.
fn solve_symmetric_three(matrix: [f32; 6], right: [f32; 3]) -> [f32; 3] {
    let [red_red, red_green, red_blue, green_green, green_blue, blue_blue] = matrix;
    let cofactor_rr = green_green * blue_blue - green_blue * green_blue;
    let cofactor_rg = red_blue * green_blue - red_green * blue_blue;
    let cofactor_rb = red_green * green_blue - red_blue * green_green;
    let cofactor_gg = red_red * blue_blue - red_blue * red_blue;
    let cofactor_gb = red_green * red_blue - red_red * green_blue;
    let cofactor_bb = red_red * green_green - red_green * red_green;
    let determinant = red_red * cofactor_rr + red_green * cofactor_rg + red_blue * cofactor_rb;
    if determinant.abs() < 1.0e-12 {
        return [0.0; 3];
    }
    let inverse = 1.0 / determinant;
    [
        (cofactor_rr * right[0] + cofactor_rg * right[1] + cofactor_rb * right[2]) * inverse,
        (cofactor_rg * right[0] + cofactor_gg * right[1] + cofactor_gb * right[2]) * inverse,
        (cofactor_rb * right[0] + cofactor_gb * right[1] + cofactor_bb * right[2]) * inverse,
    ]
}

impl Effect for GuidedFilter {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let mut out = Raster::new(area)?;
        if inside.width == 0 || inside.height == 0 {
            return Some(out);
        }
        let clamped_input = Recipe::Clamped(self.input.clone());
        let clamped_guide = Recipe::Clamped(self.guide.clone());
        let pad = self.radius * 2;
        let mut tile_y = inside.y;
        while tile_y < inside.top() {
            let next_y = (tile_y + GUIDED_TILE_SIDE).min(inside.top());
            let mut tile_x = inside.x;
            while tile_x < inside.right() {
                let next_x = (tile_x + GUIDED_TILE_SIDE).min(inside.right());
                let tile = Area::from_edges(tile_x, tile_y, next_x, next_y);
                let padded = tile.grown(pad);
                let source = clamped_input.render(padded, linear)?;
                let guide = clamped_guide.render(padded, linear)?;
                let count = padded.width * padded.height;
                let mut mean_guide = guide.clone();
                let mut mean_input = source.clone();
                let mut guide_squares = Raster::new(padded)?;
                let mut guide_pairs = Raster::new(padded)?;
                let mut cross_red = Raster::new(padded)?;
                let mut cross_green = Raster::new(padded)?;
                let mut cross_blue = Raster::new(padded)?;
                for index in 0..count {
                    let one = guide.pixels[index];
                    let two = source.pixels[index];
                    guide_squares.pixels[index] = [one[0] * one[0], one[1] * one[1], one[2] * one[2], one[0] * one[1]];
                    guide_pairs.pixels[index] = [one[0] * one[2], one[1] * one[2], 0.0, 0.0];
                    cross_red.pixels[index] = [one[0] * two[0], one[1] * two[0], one[2] * two[0], 0.0];
                    cross_green.pixels[index] = [one[0] * two[1], one[1] * two[1], one[2] * two[1], 0.0];
                    cross_blue.pixels[index] = [one[0] * two[2], one[1] * two[2], one[2] * two[2], 0.0];
                }
                mean_guide.box_blur(self.radius);
                mean_input.box_blur(self.radius);
                guide_squares.box_blur(self.radius);
                guide_pairs.box_blur(self.radius);
                cross_red.box_blur(self.radius);
                cross_green.box_blur(self.radius);
                cross_blue.box_blur(self.radius);
                for index in 0..count {
                    let average_guide = mean_guide.pixels[index];
                    let average_input = mean_input.pixels[index];
                    let squares = guide_squares.pixels[index];
                    let pairs = guide_pairs.pixels[index];
                    let sigma = [
                        (squares[0] - average_guide[0] * average_guide[0]) + self.epsilon,
                        squares[3] - average_guide[0] * average_guide[1],
                        pairs[0] - average_guide[0] * average_guide[2],
                        (squares[1] - average_guide[1] * average_guide[1]) + self.epsilon,
                        pairs[1] - average_guide[1] * average_guide[2],
                        (squares[2] - average_guide[2] * average_guide[2]) + self.epsilon,
                    ];
                    let solve_channel = |cross: [f32; 4], mean_value: f32| {
                        let right = [
                            cross[0] - average_guide[0] * mean_value,
                            cross[1] - average_guide[1] * mean_value,
                            cross[2] - average_guide[2] * mean_value,
                        ];
                        let slope = solve_symmetric_three(sigma, right);
                        let bias = mean_value
                            - (slope[0] * average_guide[0] + slope[1] * average_guide[1] + slope[2] * average_guide[2]);
                        [slope[0], slope[1], slope[2], bias]
                    };
                    cross_red.pixels[index] = solve_channel(cross_red.pixels[index], average_input[0]);
                    cross_green.pixels[index] = solve_channel(cross_green.pixels[index], average_input[1]);
                    cross_blue.pixels[index] = solve_channel(cross_blue.pixels[index], average_input[2]);
                }
                cross_red.box_blur(self.radius);
                cross_green.box_blur(self.radius);
                cross_blue.box_blur(self.radius);
                for y in tile.y..tile.top() {
                    for x in tile.x..tile.right() {
                        let one = guide.get(x, y);
                        let red_weights = cross_red.get(x, y);
                        let green_weights = cross_green.get(x, y);
                        let blue_weights = cross_blue.get(x, y);
                        let base = source.get(x, y);
                        let slot = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[slot] = [
                            (red_weights[0] * one[0]
                                + red_weights[1] * one[1]
                                + red_weights[2] * one[2]
                                + red_weights[3])
                                .clamp(0.0, 1.0),
                            (green_weights[0] * one[0]
                                + green_weights[1] * one[1]
                                + green_weights[2] * one[2]
                                + green_weights[3])
                                .clamp(0.0, 1.0),
                            (blue_weights[0] * one[0]
                                + blue_weights[1] * one[1]
                                + blue_weights[2] * one[2]
                                + blue_weights[3])
                                .clamp(0.0, 1.0),
                            base[3],
                        ];
                    }
                }
                tile_x = next_x;
            }
            tile_y = next_y;
        }
        Some(out)
    }
}

struct EdgeUpsample {
    guide: Arc<Recipe>,
    small: Arc<Recipe>,
    spatial_sigma: f32,
    luma_sigma: f32,
}

impl Effect for EdgeUpsample {
    fn extent(&self) -> Rect {
        self.guide.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let guide_extent = self.guide.extent();
        let small_extent = self.small.extent();
        if is_empty(guide_extent) || is_empty(small_extent) || is_endless(guide_extent) || is_endless(small_extent) {
            return Raster::new(area);
        }
        let inside = area_within(area, guide_extent);
        let guide = self.guide.render(inside, linear)?;
        let small_area = covering(small_extent);
        let small = self.small.render(small_area, linear)?;
        let scale_x = small_extent.size.width / guide_extent.size.width.max(1.0);
        let scale_y = small_extent.size.height / guide_extent.size.height.max(1.0);
        let inverse_spatial = 1.0 / (2.0 * self.spatial_sigma * self.spatial_sigma);
        let inverse_luma = 1.0 / (2.0 * self.luma_sigma * self.luma_sigma);
        let guide_full = self.guide.render(covering(guide_extent), linear)?;
        painted(area, guide_extent, |x, y| {
            let center_luma = luma_of(guide.get(x, y));
            let small_x = small_extent.origin.x + (x as f64 + 0.5 - guide_extent.origin.x) * scale_x;
            let small_y = small_extent.origin.y + (y as f64 + 0.5 - guide_extent.origin.y) * scale_y;
            let base_x = small_x.floor() as i64;
            let base_y = small_y.floor() as i64;
            let mut sum = [0.0f32; 4];
            let mut weight_sum = 0.0f32;
            for step_y in -2..=2 {
                for step_x in -2..=2 {
                    let sample_x = (base_x + step_x).clamp(small_area.x, small_area.right() - 1);
                    let sample_y = (base_y + step_y).clamp(small_area.y, small_area.top() - 1);
                    let distance_squared =
                        ((sample_x as f64 + 0.5 - small_x).powi(2) + (sample_y as f64 + 0.5 - small_y).powi(2)) as f32;
                    let mapped_x = (guide_extent.origin.x + (sample_x as f64 + 0.5 - small_extent.origin.x) / scale_x)
                        .floor() as i64;
                    let mapped_y = (guide_extent.origin.y + (sample_y as f64 + 0.5 - small_extent.origin.y) / scale_y)
                        .floor() as i64;
                    let luma_difference = luma_of(guide_full.get_clamped(mapped_x, mapped_y)) - center_luma;
                    let weight =
                        (-distance_squared * inverse_spatial - luma_difference * luma_difference * inverse_luma).exp();
                    let sample = small.get(sample_x, sample_y);
                    for channel in 0..4 {
                        sum[channel] += sample[channel] * weight;
                    }
                    weight_sum += weight;
                }
            }
            let inverse = 1.0 / weight_sum.max(1.0e-6);
            sum.map(|channel| channel * inverse)
        })
    }
}

struct BokehBlur {
    input: Arc<Recipe>,
    radius: f64,
    ring_amount: f32,
    ring_size: f32,
    softness: f32,
}

impl Effect for BokehBlur {
    fn extent(&self) -> Rect {
        if self.radius <= 0.0 {
            return self.input.extent();
        }
        grown(self.input.extent(), self.radius.ceil() + 2.0)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        if self.radius <= 0.0 {
            return self.input.render(area, linear);
        }
        let reach = self.radius.ceil() as i64 + 2;
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let source = self.input.render(inside.grown(reach), linear)?;
        let radius_float = self.radius as f32;
        let soft = self.softness.max(0.5);
        let ring_inner = (1.0 - self.ring_size).clamp(0.0, 1.0) * radius_float;
        let ring_gain = 1.0 + self.ring_amount * 2.0;

        struct BokehRow {
            offset_y: i64,
            spans: Vec<(i64, i64, f64)>,
            fringe: Vec<(i64, f64)>,
        }

        let mut rows: Vec<BokehRow> = Vec::new();
        let mut total = 0.0f64;
        for step_y in -reach..=reach {
            let mut spans: Vec<(i64, i64, f64)> = Vec::new();
            let mut fringe: Vec<(i64, f64)> = Vec::new();
            let mut run_start: Option<(i64, f64)> = None;
            let mut previous_x = -reach;
            for step_x in -reach..=reach {
                let distance = ((step_x * step_x + step_y * step_y) as f32).sqrt();
                let edge = ((radius_float + soft * 0.5 - distance) / soft).clamp(0.0, 1.0);
                let constant = if edge >= 1.0 {
                    Some(if distance >= ring_inner {
                        f64::from(ring_gain)
                    } else {
                        1.0
                    })
                } else {
                    None
                };
                match (run_start, constant) {
                    (Some((_, weight)), Some(next_weight)) if (weight - next_weight).abs() < 1.0e-6 => {
                        previous_x = step_x;
                    }
                    (Some((start, weight)), next_constant) => {
                        spans.push((start, previous_x, weight));
                        total += (previous_x - start + 1) as f64 * weight;
                        run_start = next_constant.map(|next_weight| (step_x, next_weight));
                        previous_x = step_x;
                    }
                    (None, Some(next_weight)) => {
                        run_start = Some((step_x, next_weight));
                        previous_x = step_x;
                    }
                    (None, None) => {}
                }
                if edge > 0.0 && edge < 1.0 {
                    let ring = if distance >= ring_inner { ring_gain } else { 1.0 };
                    let weight = f64::from(edge * ring);
                    fringe.push((step_x, weight));
                    total += weight;
                }
            }
            if let Some((start, weight)) = run_start {
                spans.push((start, previous_x, weight));
                total += (previous_x - start + 1) as f64 * weight;
            }
            if !spans.is_empty() || !fringe.is_empty() {
                rows.push(BokehRow {
                    offset_y: step_y,
                    spans,
                    fringe,
                });
            }
        }
        let inverse_total = 1.0 / total.max(1.0e-6);

        let stride = source.area.width + 1;
        let mut prefix = vec![[0.0f64; 4]; source.area.height * stride];
        for row in 0..source.area.height {
            let mut sum = [0.0f64; 4];
            let source_row = &source.pixels[row * source.area.width..(row + 1) * source.area.width];
            let prefix_row = &mut prefix[row * stride..(row + 1) * stride];
            for (column, pixel) in source_row.iter().enumerate() {
                for channel in 0..4 {
                    sum[channel] += f64::from(pixel[channel]);
                }
                prefix_row[column + 1] = sum;
            }
        }
        let source_area = source.area;
        painted(area, extent, |x, y| {
            let mut sum = [0.0f64; 4];
            for row in &rows {
                let sample_y = y + row.offset_y;
                if sample_y < source_area.y || sample_y >= source_area.top() {
                    continue;
                }
                let row_index = (sample_y - source_area.y) as usize;
                let prefix_row = &prefix[row_index * stride..(row_index + 1) * stride];
                for &(start_x, end_x, weight) in &row.spans {
                    let left = (x + start_x - source_area.x).clamp(0, source_area.width as i64) as usize;
                    let right = (x + end_x + 1 - source_area.x).clamp(0, source_area.width as i64) as usize;
                    if right > left {
                        for channel in 0..4 {
                            sum[channel] += (prefix_row[right][channel] - prefix_row[left][channel]) * weight;
                        }
                    }
                }
                for &(step_x, weight) in &row.fringe {
                    let sample = source.get(x + step_x, sample_y);
                    for channel in 0..4 {
                        sum[channel] += f64::from(sample[channel]) * weight;
                    }
                }
            }
            sum.map(|channel| (channel * inverse_total).max(0.0) as f32)
        })
    }
}
