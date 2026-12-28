//! Rectangle fills, clears, pixel blending, and linear gradients on `Canvas`.
//!
//! Used by `super` (`apple::graphics::drawing`), `canvas_bitmap`, `context_calls`, `compose`,
//! `shapes`, `text`, and `render` to composite pixels, fill or clear rectangles (with fast
//! paths for unclipped axis-aligned draws), and shade linear gradients.
//!
//! Uses `super::canvas_state`, `super::color_space`, `super::pixel_format`, `super::shapes`,
//! and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: test instrumentation counters and `impl Canvas` methods for blending,
//! general shaded painting, solid fills, whole-pixel helpers, clears, and linear gradients.

use std::ops::Range;

use super::canvas_state::{standard, Blend, Canvas};
use super::color_space::Gradient;
use super::pixel_format::{over, premultiply, scaled};
use super::shapes;
use crate::apple::graphics::geometry::{self, Point, Rect};

#[cfg(feature = "own_tests")]
thread_local! {
    /// Blend evaluations performed by the last fast solid fill (tests verify it stays bounded).
    pub(super) static FILL_BLENDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Edge pixels handled individually by the last fast solid fill.
    pub(super) static FILL_PIXEL_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Canvas {
    /// Composites premultiplied `source` onto device pixel `(x, y)` (y up) weighted by `cover`.
    ///
    /// Applies the active clip mask and updates coverage tracking when active. `Blend::Over`
    /// delegates to the current `CGBlendMode`, mixing the result by `cover` so Porter-Duff
    /// modes leave uncovered portions of edge pixels untouched.
    pub(super) fn blend(&mut self, x: usize, y: usize, source: [f32; 4], cover: f32, blend: &Blend) {
        let weight = match &self.state.clip {
            Some(clip) => cover * clip.share(x, y),
            None => cover,
        };
        // With a pattern, the color given says only how strong the paint is.
        let source = match &self.tile {
            Some(tile) => scaled(tile.at(x, y), source[3]),
            None => source,
        };
        let width = self.width;
        if let Some(covered) = self.cover.as_mut().and_then(|buffer| buffer.get_mut(y * width + x)) {
            *covered += weight - *covered * weight;
        }
        let mode = match blend {
            Blend::Over => self.state.blend_mode,
            Blend::Clear => shapes::BLEND_CLEAR,
            Blend::Copy => shapes::BLEND_COPY,
        };
        let (layout, at) = (
            self.layout,
            (self.height - 1 - y) * self.bytes_per_row + x * self.layout.bytes,
        );
        let pixel = &mut self.memory()[at..at + layout.bytes];
        let out = match mode {
            shapes::BLEND_NORMAL => {
                let source = scaled(source, weight);
                // An opaque source replaces destination completely (dst * 0 = 0).
                if source[3] == 1.0 {
                    return layout.write(pixel, source);
                }
                over(source, layout.read(pixel))
            }
            // Source alpha determines how much of the existing pixel is cleared.
            shapes::BLEND_CLEAR => scaled(layout.read(pixel), 1.0 - source[3] * weight),
            mode => {
                let destination = layout.read(pixel);
                let made = shapes::composite(mode, source, destination);
                [0, 1, 2, 3].map(|i| destination[i] + (made[i] - destination[i]) * weight)
            }
        };
        layout.write(pixel, out);
    }

    /// Shades a user-space rectangle using `shade(user_x, user_y)` with anti-aliased edges.
    pub(super) fn paint(&mut self, rect: Rect, blend: Blend, shade: &dyn Fn(f64, f64) -> [f32; 4]) {
        let rect = standard(rect);
        let ctm = self.state.ctm;
        let Some(inverse) = geometry::invert(ctm) else { return };
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(frac_x, frac_y)| {
            geometry::apply(
                ctm,
                rect.origin.x + frac_x * rect.size.width,
                rect.origin.y + frac_y * rect.size.height,
            )
        });
        let (across, up) = self.limits();
        let x0 = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f64::INFINITY, f64::min)
            .max(across.start as f64);
        let x1 = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f64::NEG_INFINITY, f64::max)
            .min(across.end as f64);
        let y0 = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f64::INFINITY, f64::min)
            .max(up.start as f64);
        let y1 = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f64::NEG_INFINITY, f64::max)
            .min(up.end as f64);
        if !(x0 < x1 && y0 < y1) {
            return;
        }
        let straight = (ctm.b == 0.0 && ctm.c == 0.0) || (ctm.a == 0.0 && ctm.d == 0.0);
        let (min_x, max_x) = (rect.origin.x, rect.origin.x + rect.size.width);
        let (min_y, max_y) = (rect.origin.y, rect.origin.y + rect.size.height);
        let alpha = self.state.alpha as f32;
        if straight {
            // Axis-aligned or quarter-turned: compute column and row coverage once per axis.
            let (x_start, x_end) = (x0.floor() as usize, x1.ceil() as usize);
            let (y_start, y_end) = (y0.floor() as usize, y1.ceil() as usize);
            let swapped = ctm.a == 0.0 && ctm.d == 0.0;
            let columns: Vec<(f64, (f64, f64))> = (x_start..x_end)
                .map(|x| {
                    let float_x = x as f64;
                    let coverage = ((float_x + 1.0).min(x1) - float_x.max(x0)).max(0.0);
                    (coverage, geometry::apply(inverse, float_x + 0.5, 0.0))
                })
                .collect();
            let rows: Vec<(f64, (f64, f64))> = (y_start..y_end)
                .map(|y| {
                    let float_y = y as f64;
                    let coverage = ((float_y + 1.0).min(y1) - float_y.max(y0)).max(0.0);
                    (coverage, geometry::apply(inverse, 0.0, float_y + 0.5))
                })
                .collect();
            for (y, &(coverage_y, row)) in rows.iter().enumerate() {
                let painted = |x: usize| {
                    let (coverage_x, column) = columns[x - x_start];
                    let coverage = coverage_x * coverage_y;
                    if coverage <= 0.0 {
                        return None;
                    }
                    let (user_x, user_y) = if swapped { (row.0, column.1) } else { (column.0, row.1) };
                    let color = shade(user_x.clamp(min_x, max_x), user_y.clamp(min_y, max_y));
                    Some((scaled(color, alpha), coverage as f32))
                };
                if matches!(blend, Blend::Over) {
                    self.blend_row(y + y_start, x_start..x_end, painted);
                    continue;
                }
                for x in x_start..x_end {
                    if let Some((color, coverage)) = painted(x) {
                        self.blend(x, y + y_start, color, coverage, &blend);
                    }
                }
            }
            return;
        }
        let inside = |device_x: f64, device_y: f64| {
            let (user_x, user_y) = geometry::apply(inverse, device_x, device_y);
            user_x >= min_x && user_x <= max_x && user_y >= min_y && user_y <= max_y
        };
        for y in y0.floor() as usize..y1.ceil() as usize {
            for x in x0.floor() as usize..x1.ceil() as usize {
                let (float_x, float_y) = (x as f64, y as f64);
                let mut hits = 0;
                for sub_y in 0..4 {
                    for sub_x in 0..4 {
                        hits += inside(
                            float_x + (sub_x as f64 + 0.5) / 4.0,
                            float_y + (sub_y as f64 + 0.5) / 4.0,
                        ) as u32;
                    }
                }
                let coverage = hits as f64 / 16.0;
                if coverage <= 0.0 {
                    continue;
                }
                let (user_x, user_y) = geometry::apply(inverse, float_x + 0.5, float_y + 0.5);
                let color = shade(user_x.clamp(min_x, max_x), user_y.clamp(min_y, max_y));
                self.blend(x, y, scaled(color, alpha), coverage as f32, &blend);
            }
        }
    }

    pub(super) fn fill_rect(&mut self, rect: Rect) {
        let color = premultiply(self.state.fill);
        self.tile = self.state.tile_for(self.state.fill);
        if self.tile.is_some() || !self.fill_rect_quickly(rect, color) {
            self.paint(rect, Blend::Over, &|_, _| color);
        }
        self.tile = None;
    }

    /// Fast solid-color rectangle fill for unclipped, unrotated, normal-blend 4-byte canvases.
    ///
    /// Computes opaque fills once, premultiplied/no-alpha translucent fills via a 256-entry
    /// byte lookup table, and interior runs in chunks while delegating partial edges to `blend`.
    ///
    /// Returns `false` when any precondition fails so the caller falls back to `paint`.
    pub(super) fn fill_rect_quickly(&mut self, rect: Rect, color: [f32; 4]) -> bool {
        #[cfg(feature = "own_tests")]
        FILL_BLENDS.with(|count_cell| count_cell.set(0));
        #[cfg(feature = "own_tests")]
        FILL_PIXEL_STEPS.with(|steps_cell| steps_cell.set(0));
        let ctm = self.state.ctm;
        if !self.is_clipped_to_box()
            || self.cover.is_some()
            || self.state.blend_mode != shapes::BLEND_NORMAL
            || ctm.b != 0.0
            || ctm.c != 0.0
            || self.layout.fast.is_none()
            || geometry::invert(ctm).is_none()
        {
            return false;
        }
        let rect = standard(rect);
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(frac_x, frac_y)| {
            geometry::apply(
                ctm,
                rect.origin.x + frac_x * rect.size.width,
                rect.origin.y + frac_y * rect.size.height,
            )
        });
        let (across, up) = self.limits();
        let x0 = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f64::INFINITY, f64::min)
            .max(across.start as f64);
        let x1 = corners
            .iter()
            .map(|corner| corner.0)
            .fold(f64::NEG_INFINITY, f64::max)
            .min(across.end as f64);
        let y0 = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f64::INFINITY, f64::min)
            .max(up.start as f64);
        let y1 = corners
            .iter()
            .map(|corner| corner.1)
            .fold(f64::NEG_INFINITY, f64::max)
            .min(up.end as f64);
        if !(x0 < x1 && y0 < y1) {
            return true;
        }
        let source = scaled(color, self.state.alpha as f32);
        let layout = self.layout;
        let (height, bytes_per_row) = (self.height, self.bytes_per_row);
        let part = |coord: usize, low: f64, high: f64| {
            let float_coord = coord as f64;
            ((float_coord + 1.0).min(high) - float_coord.max(low)).max(0.0)
        };
        // When each byte depends only on itself (premultiplied or no alpha), build a lookup table.
        let table = (source[3] != 1.0 && (layout.premultiplied || !layout.has_alpha())).then(|| {
            let mut table = [[0u8; 256]; 4];
            for byte_value in 0u8..=255 {
                let mut sample = [byte_value; 4];
                #[cfg(feature = "own_tests")]
                FILL_BLENDS.with(|count_cell| count_cell.set(count_cell.get() + 1));
                let blended = over(source, layout.read(&sample));
                layout.write(&mut sample, blended);
                for (place, byte) in sample.iter().enumerate() {
                    table[place][byte_value as usize] = *byte;
                }
            }
            table
        });
        // Opaque fills ignore existing pixel bytes, so compute the target pixel once.
        let solid = (source[3] == 1.0).then(|| {
            let mut sample = [0u8; 4];
            #[cfg(feature = "own_tests")]
            FILL_BLENDS.with(|count_cell| count_cell.set(count_cell.get() + 1));
            layout.write(&mut sample, source);
            sample
        });
        let mut last: Option<([u8; 4], [u8; 4])> = None;
        let mut whole = |pixel: &mut [u8]| {
            if let Some(solid) = &solid {
                pixel.copy_from_slice(solid);
                return;
            }
            if let Some(table) = &table {
                for (place, byte) in pixel.iter_mut().enumerate() {
                    *byte = table[place][*byte as usize];
                }
                return;
            }
            let was: [u8; 4] = (*pixel).try_into().unwrap();
            match last {
                Some((before, after)) if before == was => pixel.copy_from_slice(&after),
                _ => {
                    #[cfg(feature = "own_tests")]
                    FILL_BLENDS.with(|count_cell| count_cell.set(count_cell.get() + 1));
                    layout.write(pixel, over(source, layout.read(pixel)));
                    last = Some((was, (*pixel).try_into().unwrap()));
                }
            }
        };
        for y in y0.floor() as usize..y1.ceil() as usize {
            let coverage_y = part(y, y0, y1);
            let row = (height - 1 - y) * bytes_per_row;
            let (col_start, col_end) = (x0.floor() as usize, x1.ceil() as usize);
            // Process full-coverage interior columns in one tight run and partial edges individually.
            let (first, end) = (x0.ceil() as usize, x1.floor() as usize);
            let run = if coverage_y == 1.0 && first < end {
                first..end
            } else {
                col_end..col_end
            };
            for x in (col_start..run.start).chain(run.end.max(run.start)..col_end) {
                #[cfg(feature = "own_tests")]
                FILL_PIXEL_STEPS.with(|steps_cell| steps_cell.set(steps_cell.get() + 1));
                let coverage = part(x, x0, x1) * coverage_y;
                if coverage <= 0.0 {
                    continue;
                }
                if coverage != 1.0 {
                    self.blend(x, y, source, coverage as f32, &Blend::Over);
                    continue;
                }
                whole(&mut self.memory()[row + x * 4..row + x * 4 + 4]);
            }
            for pixel in self.memory()[row + run.start * 4..row + run.end * 4].chunks_exact_mut(4) {
                whole(pixel);
            }
        }
        true
    }

    /// Replaces destination pixels with the fill color (`UIRectFill`, `kCGBlendModeCopy`).
    pub(super) fn copy_rect(&mut self, rect: Rect) {
        let color = premultiply(self.state.fill);
        self.paint(rect, Blend::Copy, &|_, _| color);
    }

    /// Returns `(x0, x1, y0, y1)` when `rect` maps cleanly to whole device pixel edges.
    pub(super) fn whole_pixels(&self, rect: Rect) -> Option<(i64, i64, i64, i64)> {
        let ctm = self.state.ctm;
        if ctm.b != 0.0 || ctm.c != 0.0 {
            return None;
        }
        let rect = standard(rect);
        let is_whole = |value: f64| (value - value.round()).abs() < 1e-9 && value.abs() < 1e9;
        let xs = [
            ctm.a * rect.origin.x + ctm.tx,
            ctm.a * (rect.origin.x + rect.size.width) + ctm.tx,
        ];
        let ys = [
            ctm.d * rect.origin.y + ctm.ty,
            ctm.d * (rect.origin.y + rect.size.height) + ctm.ty,
        ];
        if !xs.iter().chain(&ys).all(|&coord| is_whole(coord)) {
            return None;
        }
        let (x0, x1) = (xs[0].min(xs[1]).round() as i64, xs[0].max(xs[1]).round() as i64);
        let (y0, y1) = (ys[0].min(ys[1]).round() as i64, ys[0].max(ys[1]).round() as i64);
        Some((x0, x1, y0, y1))
    }

    /// Clamps a whole-pixel device box to what may be drawn on, as `(x_range, y_range)`.
    pub(super) fn cut(&self, (x0, x1, y0, y1): (i64, i64, i64, i64)) -> (Range<usize>, Range<usize>) {
        let within = |low: i64, high: i64, limit: Range<usize>| {
            let (least, most) = (limit.start as i64, limit.end as i64);
            low.clamp(least, most) as usize..high.clamp(least, most) as usize
        };
        let (across, up) = self.limits();
        (within(x0, x1, across), within(y0, y1, up))
    }

    /// Fast row-wise clear for unclipped rectangles aligned to whole device pixels.
    pub(super) fn clear_whole_pixels(&mut self, rect: Rect) -> bool {
        if !self.is_clipped_to_box() || self.cover.is_some() {
            return false;
        }
        let Some(area) = self.whole_pixels(rect) else {
            return false;
        };
        let (xs, ys) = self.cut(area);
        let (layout, height, bytes_per_row) = (self.layout, self.height, self.bytes_per_row);
        let mut cleared = [0u8; 16];
        layout.write(&mut cleared[..layout.bytes], [0.0; 4]);
        let memory = self.memory();
        for y in ys {
            let row = (height - 1 - y) * bytes_per_row;
            for pixel in
                memory[row + xs.start * layout.bytes..row + xs.end * layout.bytes].chunks_exact_mut(layout.bytes)
            {
                pixel.copy_from_slice(&cleared[..layout.bytes]);
            }
        }
        true
    }

    pub(super) fn clear_rect(&mut self, rect: Rect) {
        if self.clear_whole_pixels(rect) {
            return;
        }
        let alpha = self.state.alpha;
        self.state.alpha = 1.0;
        self.paint(rect, Blend::Clear, &|_, _| [0.0, 0.0, 0.0, 1.0]);
        self.state.alpha = alpha;
    }

    pub(super) fn draw_linear_gradient(&mut self, gradient: &Gradient, start: Point, end: Point, options: u32) {
        let Some(inverse) = geometry::invert(self.state.ctm) else {
            return;
        };
        let (delta_x, delta_y) = (end.x - start.x, end.y - start.y);
        let length = delta_x * delta_x + delta_y * delta_y;
        if length == 0.0 {
            return;
        }
        let alpha = self.state.alpha as f32;
        let (across, up) = self.limits();
        let color_at = |fraction: f64| scaled(premultiply(gradient.at(fraction)), alpha);
        // Straight up or down, a whole row has one color.
        let level = inverse.a * delta_x + inverse.b * delta_y == 0.0;
        for y in up {
            let mut last: Option<Option<[f32; 4]>> = None;
            self.blend_row(y, across.clone(), |x| {
                if let Some(color) = last {
                    return color.map(|color| (color, 1.0));
                }
                let (user_x, user_y) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
                let fraction = ((user_x - start.x) * delta_x + (user_y - start.y) * delta_y) / length;
                let outside = (fraction < 0.0 && options & 1 == 0) || (fraction > 1.0 && options & 2 == 0);
                let color = (!outside).then(|| color_at(fraction.clamp(0.0, 1.0)));
                if level {
                    last = Some(color);
                }
                color.map(|color| (color, 1.0))
            });
        }
    }
}
