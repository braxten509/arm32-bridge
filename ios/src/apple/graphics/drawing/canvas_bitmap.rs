//! Bitmap blitting, fixed-point bilinear resampling, and multi-core row rendering on `Canvas`.
//!
//! Used by `super` (`apple::graphics::drawing`), `context_calls`, `ui_image`, `compose`,
//! and `render` to draw `Bitmap` images onto a `Canvas` via whole-pixel, fast fixed-point
//! separable, or general bilinear sampling paths.
//!
//! Uses `super::canvas_state`, `super::picture_files::draw_log`, `super::pixel_format`,
//! `super::shapes`, `crate::apple::core_data::workers`, and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: test instrumentation counters, `impl Canvas` bitmap and image drawing
//! methods (fast fixed-point, multi-core, whole-pixel, and fallback), and turn-noise cleanup.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::canvas_state::{standard, Blend, Canvas};
use super::picture_files::draw_log;
use super::pixel_format::{mix_fix, premul_fix, scaled, Bitmap, Layout, DENOM, FIX, HALF};
use super::shapes;
use crate::apple::core_data::workers;
use crate::apple::graphics::geometry::{self, Rect, Transform};

#[cfg(feature = "own_tests")]
thread_local! {
    /// Total source pixels read by `draw_bitmap_fast_on` on this thread.
    pub(super) static PICTURE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Forces four-tap bilinear reads even when a weight is 0 or `FIX` (for test equivalence).
    pub(super) static FOUR_TAPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Canvas {
    /// Draws `bitmap` into `rect`, mapping rectangle `(across, down)` into bitmap `(s, t)`.
    pub(super) fn draw_bitmap(&mut self, rect: Rect, bitmap: &Bitmap, map: &dyn Fn(f64, f64) -> (f64, f64)) {
        if let Some(colours) = bitmap.unindexed() {
            return self.draw_bitmap(rect, &colours, map);
        }
        let Some(source) = bitmap.layout() else {
            crate::log!(
                "CGContextDrawImage: picture format {:#x} ({} bits/pixel) not readable",
                bitmap.info,
                bitmap.bits_per_pixel
            );
            return;
        };
        if bitmap.width == 0 || bitmap.height == 0 {
            return;
        }
        let rect = standard(rect);
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            return;
        }
        if !self.draw_bitmap_fast(rect, bitmap, &source, map) {
            if draw_log() {
                self.note_slow_draw(rect, bitmap, &source, map);
            }
            self.draw_bitmap_paint(rect, bitmap, &source, map);
        }
    }

    /// Logs why a bitmap draw fell back to the slow general path when `IOS_DRAW_LOG=1`.
    fn note_slow_draw(&self, rect: Rect, bitmap: &Bitmap, source: &Layout, map: &dyn Fn(f64, f64) -> (f64, f64)) {
        static LOGGED: AtomicUsize = AtomicUsize::new(0);
        let count = LOGGED.fetch_add(1, Ordering::Relaxed) + 1;
        if count > 60 {
            if count.is_multiple_of(100) {
                crate::log!("slow draws so far: {count}");
            }
            return;
        }
        let ctm = self.state.ctm;
        let (top_left_x, top_left_y) = map(0.0, 0.0);
        let (bottom_right_x, bottom_right_y) = map(1.0, 1.0);
        let ((top_right_x, top_right_y), (bottom_left_x, bottom_left_y)) = (map(1.0, 0.0), map(0.0, 1.0));
        crate::log!(
            "slow draw cross terms {:.1e} {:.1e} {:.1e} {:.1e}",
            bottom_left_x - top_left_x,
            bottom_right_x - top_right_x,
            top_right_y - top_left_y,
            bottom_right_y - bottom_left_y
        );
        crate::log!(
            "slow draw {}x{} into {}x{} (info {:#x}, into {:#x}): ctm {:.3} {:.3} {:.3} {:.3}, blend {}, cover {}, source fast {}, canvas fast {}, map ({top_left_x:.2},{top_left_y:.2})-({bottom_right_x:.2},{bottom_right_y:.2}), rect {:.1}x{:.1}",
            bitmap.width,
            bitmap.height,
            self.width,
            self.height,
            bitmap.info,
            self.info,
            ctm.a,
            ctm.b,
            ctm.c,
            ctm.d,
            self.state.blend_mode,
            self.cover.is_some(),
            source.fast.is_some(),
            self.layout.fast.is_some(),
            rect.size.width,
            rect.size.height
        );
    }

    /// General fallback bitmap drawer using per-pixel float bilinear sampling through `paint`.
    pub(super) fn draw_bitmap_paint(
        &mut self,
        rect: Rect,
        bitmap: &Bitmap,
        source: &Layout,
        map: &dyn Fn(f64, f64) -> (f64, f64),
    ) {
        self.paint(rect, Blend::Over, &|user_x, user_y| {
            let across = (user_x - rect.origin.x) / rect.size.width;
            let down = (rect.origin.y + rect.size.height - user_y) / rect.size.height;
            let (sample_x, sample_y) = map(across, down);
            bitmap.sample(source, sample_x, sample_y)
        });
    }

    /// Fast fixed-point bitmap drawer for axis-aligned or quarter-turned 4-byte layouts.
    ///
    /// Precomputes column/row source offsets and bilinear weights once per axis and blends
    /// directly in fixed-point integer arithmetic across worker threads for large images.
    ///
    /// Returns `false` for arbitrary rotations, unsupported blend modes, or non-separable maps.
    fn draw_bitmap_fast(
        &mut self,
        rect: Rect,
        bitmap: &Bitmap,
        source: &Layout,
        map: &dyn Fn(f64, f64) -> (f64, f64),
    ) -> bool {
        // Large images split row bands across worker threads.
        const SPLIT_FROM: f64 = 128.0 * 128.0;
        let ctm = self.state.ctm;
        let area = (rect.size.width * rect.size.height * (ctm.a * ctm.d - ctm.b * ctm.c)).abs();
        let cores = if area < SPLIT_FROM { 1 } else { workers::cores() };
        self.draw_bitmap_fast_on(rect, bitmap, source, map, cores)
    }

    /// Runs `draw_bitmap_fast` across `cores` worker threads.
    pub(super) fn draw_bitmap_fast_on(
        &mut self,
        rect: Rect,
        bitmap: &Bitmap,
        source: &Layout,
        map: &dyn Fn(f64, f64) -> (f64, f64),
        cores: usize,
    ) -> bool {
        let ctm = without_turn_noise(self.state.ctm, rect);
        // Axis-aligned or quarter-turned: each device axis follows one picture axis alone.
        let swapped = ctm.a == 0.0 && ctm.d == 0.0 && ctm.b != 0.0 && ctm.c != 0.0;
        if !swapped && (ctm.b != 0.0 || ctm.c != 0.0 || ctm.a == 0.0 || ctm.d == 0.0) {
            return false;
        }
        // Only normal and clear blends without coverage tracking run on the integer path.
        if !matches!(self.state.blend_mode, shapes::BLEND_NORMAL | shapes::BLEND_CLEAR) || self.cover.is_some() {
            return false;
        }
        let (Some(source_fast), Some(target_fast)) = (source.fast, self.layout.fast) else {
            return false;
        };
        // Reject maps with cross-axis terms larger than rounding noise.
        const NOISE: f64 = 1e-3;
        let (top_left_x, top_left_y) = map(0.0, 0.0);
        let (top_right_x, top_right_y) = map(1.0, 0.0);
        let (bottom_left_x, bottom_left_y) = map(0.0, 1.0);
        let (bottom_right_x, bottom_right_y) = map(1.0, 1.0);
        let (pic_width, pic_height) = (bitmap.width as f64, bitmap.height as f64);
        if ((bottom_left_x - top_left_x) * pic_width).abs() > NOISE
            || ((bottom_right_x - top_right_x) * pic_width).abs() > NOISE
            || ((top_right_y - top_left_y) * pic_height).abs() > NOISE
            || ((bottom_right_y - bottom_left_y) * pic_height).abs() > NOISE
        {
            return false;
        }
        let Some(inverse) = geometry::invert(ctm) else {
            return false;
        };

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
        let (min_x, max_x) = (rect.origin.x, rect.origin.x + rect.size.width);
        let (min_y, max_y) = (rect.origin.y, rect.origin.y + rect.size.height);

        let (x_start, x_end) = (x0.floor() as usize, x1.ceil() as usize);
        let (y_start, y_end) = (y0.floor() as usize, y1.ceil() as usize);

        let source_bytes = source.bytes;
        let picture_x = |user_x: f64| {
            let across = (user_x.clamp(min_x, max_x) - min_x) / rect.size.width;
            let sample_x = (map(across, 0.0).0 * bitmap.width as f64 - 0.5).clamp(0.0, (bitmap.width - 1) as f64);
            let low_x = sample_x.floor() as usize;
            let high_x = (low_x + 1).min(bitmap.width - 1);
            (
                low_x * source_bytes,
                high_x * source_bytes,
                ((sample_x - low_x as f64) as f32 * FIX as f32).round() as u32,
            )
        };
        let picture_y = |user_y: f64| {
            let down = (max_y - user_y.clamp(min_y, max_y)) / rect.size.height;
            let sample_y = (map(0.0, down).1 * bitmap.height as f64 - 0.5).clamp(0.0, (bitmap.height - 1) as f64);
            let low_y = sample_y.floor() as usize;
            let high_y = (low_y + 1).min(bitmap.height - 1);
            (
                low_y * bitmap.bytes_per_row,
                high_y * bitmap.bytes_per_row,
                ((sample_y - low_y as f64) as f32 * FIX as f32).round() as u32,
            )
        };
        let mut columns: Vec<(f32, usize, usize, u32)> = Vec::with_capacity(x_end - x_start);
        for x in x_start..x_end {
            let float_x = x as f64;
            let coverage_x = (((float_x + 1.0).min(x1) - float_x.max(x0)).max(0.0)) as f32;
            let user = geometry::apply(inverse, float_x + 0.5, 0.0);
            let (first_off, second_off, weight) = if swapped { picture_y(user.1) } else { picture_x(user.0) };
            columns.push((coverage_x, first_off, second_off, weight));
        }
        let mut rows: Vec<(f32, usize, usize, u32)> = Vec::with_capacity(y_end - y_start);
        for y in y_start..y_end {
            let float_y = y as f64;
            let coverage_y = (((float_y + 1.0).min(y1) - float_y.max(y0)).max(0.0)) as f32;
            let user = geometry::apply(inverse, 0.0, float_y + 0.5);
            let (first_off, second_off, weight) = if swapped { picture_x(user.0) } else { picture_y(user.1) };
            rows.push((coverage_y, first_off, second_off, weight));
        }

        let alpha = self.state.alpha as f32;
        let clear = self.state.blend_mode == shapes::BLEND_CLEAR;
        let clip = self.state.clip.clone().filter(|clip| !clip.is_box());
        let premul = source_fast.alpha && !source.premultiplied;
        let data = bitmap.data.as_slice();
        let height = self.height;
        let (bytes_per_row, dest_bytes) = (self.bytes_per_row, self.layout.bytes);
        let memory = self.memory();
        #[cfg(feature = "own_tests")]
        let four_taps = FOUR_TAPS.with(|flag_cell| flag_cell.get());
        #[cfg(not(feature = "own_tests"))]
        let four_taps = false;

        let draw_row = |row_index: usize, memory: &mut [u8]| {
            let (coverage_y, y0_base, y1_base, weight_y) = rows[row_index];
            let dev_y = row_index + y_start;
            #[cfg(feature = "own_tests")]
            let mut reads = 0usize;
            for (col_index, &(coverage_x, x0_off, x1_off, weight_x)) in columns.iter().enumerate() {
                let coverage = coverage_x * coverage_y;
                if coverage <= 0.0 {
                    continue;
                }
                let dev_x = col_index + x_start;
                let mut factor = coverage * alpha;
                if let Some(clip) = &clip {
                    factor *= clip.share(dev_x, dev_y);
                }
                let factor_fix = (factor * FIX as f32).round().clamp(0.0, FIX as f32) as u32;
                if factor_fix == 0 {
                    // Fully transparent: still set skipped alpha byte to 255 like `blend`.
                    if !target_fast.alpha {
                        memory[dev_x * dest_bytes + target_fast.fourth] = 255;
                    }
                    continue;
                }
                // Skip fully transparent source samples without reading or blending destination.
                if !four_taps && source_fast.alpha {
                    let clear_at = |at: usize| {
                        if premul {
                            data[at + source_fast.fourth] == 0
                        } else {
                            data[at..at + 4] == [0, 0, 0, 0]
                        }
                    };
                    let clear_x = |base: usize| clear_at(base + x0_off) && (weight_x == 0 || clear_at(base + x1_off));
                    if clear_x(y0_base) && (weight_y == 0 || clear_x(y1_base)) {
                        if !target_fast.alpha {
                            memory[dev_x * dest_bytes + target_fast.fourth] = 255;
                        }
                        continue;
                    }
                }
                // Exact 0 or FIX weights need only one sample along that axis.
                let mix_x = |base: usize| {
                    if !four_taps && (weight_x == 0 || weight_x == FIX) {
                        return premul_fix(
                            data,
                            source_fast,
                            premul,
                            base + if weight_x == 0 { x0_off } else { x1_off },
                        );
                    }
                    let (first, second) = (
                        premul_fix(data, source_fast, premul, base + x0_off),
                        premul_fix(data, source_fast, premul, base + x1_off),
                    );
                    (
                        mix_fix(first.0, second.0, weight_x),
                        mix_fix(first.1, second.1, weight_x),
                        mix_fix(first.2, second.2, weight_x),
                        mix_fix(first.3, second.3, weight_x),
                    )
                };
                let (red, green, blue, source_alpha) = if !four_taps && (weight_y == 0 || weight_y == FIX) {
                    mix_x(if weight_y == 0 { y0_base } else { y1_base })
                } else {
                    let (top, low) = (mix_x(y0_base), mix_x(y1_base));
                    (
                        mix_fix(top.0, low.0, weight_y),
                        mix_fix(top.1, low.1, weight_y),
                        mix_fix(top.2, low.2, weight_y),
                        mix_fix(top.3, low.3, weight_y),
                    )
                };
                #[cfg(feature = "own_tests")]
                {
                    let single = |weight: u32| !four_taps && (weight == 0 || weight == FIX);
                    reads += if single(weight_x) { 1 } else { 2 } * if single(weight_y) { 1 } else { 2 };
                }
                let base = dev_x * dest_bytes;
                let dest_red = memory[base + target_fast.red] as u32;
                let dest_green = memory[base + target_fast.green] as u32;
                let dest_blue = memory[base + target_fast.blue] as u32;
                let dest_alpha = if target_fast.alpha {
                    memory[base + target_fast.fourth] as u32
                } else {
                    255
                };
                let keep = DENOM - source_alpha * factor_fix;
                let (out_red, out_green, out_blue, out_alpha) = if clear {
                    (
                        (dest_red * keep + HALF) / DENOM,
                        (dest_green * keep + HALF) / DENOM,
                        (dest_blue * keep + HALF) / DENOM,
                        (dest_alpha * keep + HALF) / DENOM,
                    )
                } else {
                    (
                        (red * factor_fix * 255 + dest_red * keep + HALF) / DENOM,
                        (green * factor_fix * 255 + dest_green * keep + HALF) / DENOM,
                        (blue * factor_fix * 255 + dest_blue * keep + HALF) / DENOM,
                        (source_alpha * factor_fix * 255 + dest_alpha * keep + HALF) / DENOM,
                    )
                };
                memory[base + target_fast.red] = out_red as u8;
                memory[base + target_fast.green] = out_green as u8;
                memory[base + target_fast.blue] = out_blue as u8;
                memory[base + target_fast.fourth] = if target_fast.alpha { out_alpha as u8 } else { 255 };
            }
            #[cfg(feature = "own_tests")]
            PICTURE_READS.with(|reads_cell| reads_cell.set(reads_cell.get() + reads));
        };
        // Collect target rows (stored top-first in memory) that overlap the draw rect.
        let mut bands: Vec<(usize, &mut [u8])> = memory
            .chunks_mut(bytes_per_row)
            .take(height)
            .enumerate()
            .filter_map(|(stored, bytes)| {
                let dev_y = (height - 1).checked_sub(stored)?;
                let row_index = dev_y
                    .checked_sub(y_start)
                    .filter(|&row_index| dev_y < y_end && rows[row_index].0 > 0.0)?;
                Some((row_index, bytes))
            })
            .collect();
        if cores <= 1 || bands.len() < 2 {
            for (row_index, bytes) in bands {
                draw_row(row_index, bytes);
            }
        } else {
            workers::split(&mut bands, cores, &|group| {
                for (row_index, bytes) in group {
                    draw_row(*row_index, bytes);
                }
            });
        }
        true
    }

    /// Draws a `CGImage` (`CGContextDrawImage`), using the 1:1 whole-pixel fast path when aligned.
    pub(super) fn draw_image(&mut self, rect: Rect, bitmap: &Bitmap) {
        if let Some(colours) = bitmap.unindexed() {
            return self.draw_image(rect, &colours);
        }
        if !self.draw_whole_pixels(rect, bitmap) {
            self.draw_bitmap(rect, bitmap, &|across, down| (across, down));
        }
    }

    pub(super) fn draw_whole_pixels(&mut self, rect: Rect, bitmap: &Bitmap) -> bool {
        let Some(source) = bitmap.layout() else { return false };
        let Some(area) = self.whole_pixels(rect) else {
            return false;
        };
        let (x0, x1, y0, y1) = area;
        if bitmap.width == 0 || (x1 - x0) as usize != bitmap.width || (y1 - y0) as usize != bitmap.height {
            return false;
        }
        let straight = self.is_clipped_to_box()
            && self.state.blend_mode == shapes::BLEND_NORMAL
            && self.cover.is_none()
            && self.state.alpha == 1.0
            && source.fast.is_some()
            && self.layout.fast.is_some();
        self.draw_whole_pixels_loop(x0, x1, y0, y1, bitmap, &source, straight)
    }

    /// Copies or blends a 1:1 aligned bitmap pixel by pixel across the clipped target box.
    pub(super) fn draw_whole_pixels_loop(
        &mut self,
        x0: i64,
        x1: i64,
        y0: i64,
        y1: i64,
        bitmap: &Bitmap,
        source: &Layout,
        straight: bool,
    ) -> bool {
        let (mirrored, upright) = (self.state.ctm.a < 0.0, self.state.ctm.d > 0.0);
        let alpha = self.state.alpha as f32;
        let (xs, ys) = self.cut((x0, x1, y0, y1));
        for y in ys {
            let row = (if upright { y1 - 1 - y as i64 } else { y as i64 - y0 }) as usize;
            for x in xs.clone() {
                let column = (if mirrored { x1 - 1 - x as i64 } else { x as i64 - x0 }) as usize;
                let at = row * bitmap.bytes_per_row + column * source.bytes;
                let pixel = &bitmap.data[at..at + source.bytes];
                if straight {
                    self.blend_straight(x, y, pixel, source);
                } else {
                    self.blend(x, y, scaled(source.read(pixel), alpha), 1.0, &Blend::Over);
                }
            }
        }
        true
    }

    /// Writes an opaque whole-pixel source directly by byte index, delegating partial alpha to `blend`.
    fn blend_straight(&mut self, x: usize, y: usize, pixel: &[u8], source: &Layout) {
        let (Some(source_fast), Some(target_fast)) = (source.fast, self.layout.fast) else {
            return;
        };
        let alpha = if source_fast.alpha {
            pixel[source_fast.fourth]
        } else {
            255
        };
        let at = (self.height - 1 - y) * self.bytes_per_row + x * self.layout.bytes;
        if alpha == 255 {
            let memory = self.memory();
            memory[at + target_fast.red] = pixel[source_fast.red];
            memory[at + target_fast.green] = pixel[source_fast.green];
            memory[at + target_fast.blue] = pixel[source_fast.blue];
            memory[at + target_fast.fourth] = 255;
        } else {
            self.blend(x, y, source.read(pixel), 1.0, &Blend::Over);
        }
    }
}

/// Zeroes tiny matrix terms that shift no corner of `rect` by even 0.001 device pixels.
///
/// 32-bit games rotate by single-precision `pi`, leaving `~1e-7` off-diagonal residuals on
/// quarter and half turns that would otherwise disable the fast bitmap path invisibly.
fn without_turn_noise(ctm: Transform, rect: Rect) -> Transform {
    let reach_x = rect.origin.x.abs().max((rect.origin.x + rect.size.width).abs());
    let reach_y = rect.origin.y.abs().max((rect.origin.y + rect.size.height).abs());
    let zero_if_tiny = |value: f64, reach: f64| if value.abs() * reach < 1e-3 { 0.0 } else { value };
    Transform {
        a: zero_if_tiny(ctm.a, reach_x),
        b: zero_if_tiny(ctm.b, reach_x),
        c: zero_if_tiny(ctm.c, reach_y),
        d: zero_if_tiny(ctm.d, reach_y),
        ..ctm
    }
}
