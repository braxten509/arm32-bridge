//! Memory-bounded variable-radius blur (`CIMaskedVariableBlur`) for Core Image.
//!
//! Used by `super::more_filters` (`build_more`). Uses `super::{effect, extra_warps, raster, recipe}`
//! and `crate::apple::graphics::geometry`.
//!
//! Fine blur levels (`sigma <= 4`) render in bounded output tiles; coarse blur levels (`sigma > 4`)
//! downsample into a capped pyramid so large radii and images never hold multiple full-size copies.
//!
//! Main parts, in order: size constants, downsampling and padded blur helpers, and `VariableBlur`.

use std::sync::Arc;

use super::effect::Effect;
use super::extra_warps::finite_clamped;
use super::raster::{Area, Raster};
use super::recipe::{area_within, grown, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

/// Output tile side used by `VariableBlur` so fine blur levels stay under a few MiB.
const BLUR_TILE_SIDE: usize = 256;
/// Hard pixel budget across all coarse blur pyramid buffers (~64 MiB).
const MAX_BLUR_PYRAMID_PIXELS: usize = 4 * 1024 * 1024;
/// Grid step used by Apple's 6-level pyramid for `CIMaskedVariableBlur` extent alignment.
const VARIABLE_BLUR_GRID: f64 = 64.0;
const MAX_BLUR_RADIUS: f64 = 500.0;

/// Variable-radius blur controlled by the green channel of `mask` (`CIMaskedVariableBlur`).
pub(super) struct VariableBlur {
    pub(super) input: Arc<Recipe>,
    pub(super) mask: Arc<Recipe>,
    pub(super) radius: f64,
}

/// Downsamples `recipe` over `source_area` by integer `scale` in `BLUR_TILE_SIDE` tiles so full-size
/// copies are never held in memory for large blur radii.
fn render_downsampled(recipe: &Recipe, source_area: Area, scale: i64, linear: bool) -> Option<Raster> {
    let min_x = source_area.x.div_euclid(scale);
    let min_y = source_area.y.div_euclid(scale);
    let max_x = source_area
        .right()
        .saturating_sub(1)
        .div_euclid(scale)
        .saturating_add(1);
    let max_y = source_area.top().saturating_sub(1).div_euclid(scale).saturating_add(1);
    let coarse_area = Area::from_edges(min_x, min_y, max_x, max_y);
    let count = coarse_area.width.checked_mul(coarse_area.height)?;
    if count > MAX_BLUR_PYRAMID_PIXELS / 4 {
        return None;
    }
    let mut coarse = Raster::new(coarse_area)?;
    let mut weights = vec![0u32; count];
    let tile_step = BLUR_TILE_SIDE as i64;
    let mut tile_y = source_area.y;
    while tile_y < source_area.top() {
        let next_y = tile_y.saturating_add(tile_step).min(source_area.top());
        let mut tile_x = source_area.x;
        while tile_x < source_area.right() {
            let next_x = tile_x.saturating_add(tile_step).min(source_area.right());
            let chunk = Area::from_edges(tile_x, tile_y, next_x, next_y);
            let tile = recipe.render(chunk, linear)?;
            for y in chunk.y..chunk.top() {
                let row = (y.div_euclid(scale) - coarse_area.y) as usize;
                for x in chunk.x..chunk.right() {
                    let col = (x.div_euclid(scale) - coarse_area.x) as usize;
                    let slot = row * coarse_area.width + col;
                    let pixel = tile.get(x, y);
                    for (sum, value) in coarse.pixels[slot].iter_mut().zip(pixel) {
                        *sum += value;
                    }
                    weights[slot] += 1;
                }
            }
            tile_x = next_x;
        }
        tile_y = next_y;
    }
    for (pixel, &count_here) in coarse.pixels.iter_mut().zip(&weights) {
        if count_here > 0 {
            let inv = 1.0 / count_here as f32;
            for channel in pixel.iter_mut() {
                *channel *= inv;
            }
        }
    }
    Some(coarse)
}

fn pad_and_blur(source: &Raster, sigma: f64) -> Option<Raster> {
    let halo = (sigma * 3.0).ceil() as i64 + 1;
    let padded_area = source.area.grown(halo);
    let mut padded = Raster::new(padded_area)?;
    for y in source.area.y..source.area.top() {
        let target_row = (y - padded_area.y) as usize * padded_area.width;
        let source_row = (y - source.area.y) as usize * source.area.width;
        let x_offset = (source.area.x - padded_area.x) as usize;
        padded.pixels[target_row + x_offset..target_row + x_offset + source.area.width]
            .copy_from_slice(&source.pixels[source_row..source_row + source.area.width]);
    }
    padded.gaussian_blur(sigma);
    Some(padded)
}

impl Effect for VariableBlur {
    fn extent(&self) -> Rect {
        let input = self.input.extent();
        let radius = finite_clamped(self.radius, 0.0, MAX_BLUR_RADIUS, 0.0);
        if radius <= 0.0 || is_empty(input) || is_endless(input) {
            return input;
        }
        // Apple's 6-level pyramid aligns finite extents to 64 px and grows by at least 3 coarse cells (192 px).
        let x0 = (input.origin.x / VARIABLE_BLUR_GRID).floor() * VARIABLE_BLUR_GRID;
        let y0 = (input.origin.y / VARIABLE_BLUR_GRID).floor() * VARIABLE_BLUR_GRID;
        let x1 = ((input.origin.x + input.size.width) / VARIABLE_BLUR_GRID).ceil() * VARIABLE_BLUR_GRID;
        let y1 = ((input.origin.y + input.size.height) / VARIABLE_BLUR_GRID).ceil() * VARIABLE_BLUR_GRID;
        let margin = ((radius * 3.0) / VARIABLE_BLUR_GRID).ceil().max(3.0) * VARIABLE_BLUR_GRID;
        grown(Rect::new(x0, y0, x1 - x0, y1 - y0), margin)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let radius = finite_clamped(self.radius, 0.0, MAX_BLUR_RADIUS, 0.0);
        if radius <= 0.0 {
            return self.input.render(area, linear);
        }
        let extent = self.extent();
        let inside = area_within(area, extent);
        let mut out = Raster::new(area)?;
        if inside.width == 0 || inside.height == 0 {
            return Some(out);
        }
        let levels = 5usize;
        let sigmas: Vec<f64> = (0..levels)
            .map(|level| radius * (level as f64) / ((levels - 1) as f64))
            .collect();

        // Precompute coarse blurred layers (sigma > 4) on downsampled copies within a hard pixel budget.
        let input_extent = self.input.extent();
        let mut coarse_layers: Vec<Option<(f64, Raster)>> = vec![None; levels];
        let mut budget_used = 0usize;
        for (level, &sigma) in sigmas.iter().enumerate() {
            if sigma <= 4.0 {
                continue;
            }
            let mut scale = (sigma / 3.0).ceil().max(2.0) as i64;
            let reach = (sigma * 3.0).ceil() as i64 + 1;
            let needed = if is_endless(input_extent) {
                inside.grown(reach)
            } else {
                area_within(inside.grown(reach), input_extent)
            };
            if needed.width == 0 || needed.height == 0 {
                continue;
            }
            // Raise downsampling factor if needed so all coarse layers fit inside `MAX_BLUR_PYRAMID_PIXELS`.
            let per_level_cap = (MAX_BLUR_PYRAMID_PIXELS.saturating_sub(budget_used) / 2).max(1);
            loop {
                let coarse_w = needed.width.div_ceil(scale as usize) + 28;
                let coarse_h = needed.height.div_ceil(scale as usize) + 28;
                if coarse_w.saturating_mul(coarse_h) <= per_level_cap || scale >= 256 {
                    break;
                }
                scale = scale.saturating_mul(2);
            }
            let down = render_downsampled(&self.input, needed, scale, linear)?;
            let blurred = pad_and_blur(&down, sigma / scale as f64)?;
            budget_used = budget_used.saturating_add(blurred.pixels.len());
            if budget_used > MAX_BLUR_PYRAMID_PIXELS {
                return None;
            }
            coarse_layers[level] = Some((scale as f64, blurred));
        }

        // Process output in bounded `BLUR_TILE_SIDE` tiles; fine levels (sigma <= 4) blur only one tile at a time.
        let max_fine_reach = sigmas
            .iter()
            .copied()
            .filter(|&sigma| sigma <= 4.0)
            .map(|sigma| (sigma * 3.0).ceil() as i64 + 1)
            .max()
            .unwrap_or(0);
        let tile_step = BLUR_TILE_SIDE as i64;
        let mut tile_y = inside.y;
        while tile_y < inside.top() {
            let next_y = tile_y.saturating_add(tile_step).min(inside.top());
            let mut tile_x = inside.x;
            while tile_x < inside.right() {
                let next_x = tile_x.saturating_add(tile_step).min(inside.right());
                let tile = Area::from_edges(tile_x, tile_y, next_x, next_y);
                let mask = self.mask.render(tile, linear)?;
                let tile_source = self.input.render(tile.grown(max_fine_reach), linear)?;
                for (level, &sigma) in sigmas.iter().enumerate() {
                    let fine_layer = if sigma <= 4.0 && sigma > 0.0 {
                        let mut copy = tile_source.clone();
                        copy.gaussian_blur(sigma);
                        Some(copy)
                    } else {
                        None
                    };
                    for y in tile.y..tile.top() {
                        let out_row = (y - area.y) as usize * area.width;
                        for x in tile.x..tile.right() {
                            let factor = mask.get(x, y)[1].clamp(0.0, 1.0);
                            let scaled = factor * ((levels - 1) as f32);
                            let low = (scaled.floor() as usize).min(levels - 1);
                            let high = (low + 1).min(levels - 1);
                            let frac = scaled - low as f32;
                            let weight = if low == high {
                                if level == low {
                                    1.0
                                } else {
                                    0.0
                                }
                            } else if level == low {
                                1.0 - frac
                            } else if level == high {
                                frac
                            } else {
                                0.0
                            };
                            if weight <= 0.0 {
                                continue;
                            }
                            let sample = if sigma == 0.0 {
                                tile_source.get(x, y)
                            } else if let Some(fine) = &fine_layer {
                                fine.get(x, y)
                            } else if let Some((scale, coarse)) = &coarse_layers[level] {
                                coarse.sample((x as f64 + 0.5) / scale, (y as f64 + 0.5) / scale)
                            } else {
                                [0.0; 4]
                            };
                            let slot = out_row + (x - area.x) as usize;
                            for (sum, value) in out.pixels[slot].iter_mut().zip(sample) {
                                *sum += value * weight;
                            }
                        }
                    }
                }
                tile_x = next_x;
            }
            tile_y = next_y;
        }
        Some(out)
    }
}
