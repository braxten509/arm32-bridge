//! Painting a canvas row by row, and laying a finished transparency layer back down with its shadow.
//!
//! Used by `canvas_state` (`end_layer`), `canvas_paint` and `shapes`, which paint most large areas.
//! Uses `clip`, `compose::blur`, `pixel_format` and `shapes`.
//!
//! Main parts, in order: `Canvas::blend_row`, the four-byte pixel steps it uses, and `put_down`.

use std::ops::Range;

use super::canvas_state::{Area, Blend, Canvas};
use super::compose;
use super::pixel_format::{layout, over, premultiply, scaled, to_byte, Fast, Space, PREMULTIPLIED_LAST};
use super::shapes;

type Color = [f32; 4];

impl Canvas {
    /// Blends one row, counted from the bottom.
    ///
    /// `paint` gives each column's premultiplied color and how much of the pixel it covers, or `None`
    /// to leave the pixel alone. Gives exactly what `blend` gives for each pixel, but settles once per row what is the same
    /// for the whole row.
    pub(super) fn blend_row(
        &mut self,
        y: usize,
        columns: Range<usize>,
        mut paint: impl FnMut(usize) -> Option<(Color, f32)>,
    ) {
        let (across, up) = self.limits();
        let columns = columns.start.max(across.start)..columns.end.min(across.end);
        if columns.is_empty() || !up.contains(&y) {
            return;
        }
        let multiplied = self.layout.premultiplied;
        let fast = self.layout.fast.filter(|fast| multiplied || !fast.alpha);
        let plain = self.tile.is_none() && self.cover.is_none() && self.state.blend_mode == shapes::BLEND_NORMAL;
        let Some(fast) = fast.filter(|_| plain) else {
            for x in columns {
                if let Some((color, cover)) = paint(x) {
                    self.blend(x, y, color, cover, &Blend::Over);
                }
            }
            return;
        };
        let clip = self.state.clip.clone();
        let shares = clip.as_ref().and_then(|clip| clip.shares_of_row(y));
        let row = (self.height - 1 - y) * self.bytes_per_row;
        let pixels = &mut self.memory()[row + columns.start * 4..row + columns.end * 4];
        // Neighbours are mostly alike, so the last answer often serves again.
        let mut last: Option<(Color, [u8; 4], [u8; 4])> = None;
        for (pixel, x) in pixels.chunks_exact_mut(4).zip(columns) {
            // What the clip hides is not even worked out.
            let share = shares.map_or(1.0, |shares| shares[x - across.start]);
            if share == 0.0 {
                continue;
            }
            let Some((color, cover)) = paint(x) else { continue };
            let weight = cover * share;
            if weight == 0.0 {
                continue;
            }
            let source = scaled(color, weight);
            let before = [pixel[0], pixel[1], pixel[2], pixel[3]];
            if let Some((asked, was, answer)) = last {
                if asked == source && was == before {
                    pixel.copy_from_slice(&answer);
                    continue;
                }
            }
            let answer = match source[3] == 1.0 {
                true => stored(fast, source),
                false => stored(fast, over(source, read(fast, before))),
            };
            pixel.copy_from_slice(&answer);
            last = Some((source, before, answer));
        }
    }
}

/// `Layout::read` for a four-byte pixel whose colors are multiplied by alpha.
#[inline(always)]
fn read(fast: Fast, pixel: [u8; 4]) -> Color {
    let channel = |at: usize| pixel[at & 3] as f32 / 255.0;
    let alpha = if fast.alpha { channel(fast.fourth) } else { 1.0 };
    [channel(fast.red), channel(fast.green), channel(fast.blue), alpha]
}

/// `Layout::write` for a four-byte pixel whose colors are multiplied by alpha.
#[inline(always)]
fn stored(fast: Fast, color: Color) -> [u8; 4] {
    let mut pixel = [0u8; 4];
    pixel[fast.red & 3] = to_byte(color[0]);
    pixel[fast.green & 3] = to_byte(color[1]);
    pixel[fast.blue & 3] = to_byte(color[2]);
    pixel[fast.fourth & 3] = if fast.alpha { to_byte(color[3]) } else { 255 };
    pixel
}

impl Canvas {
    /// The part of the canvas a layer has to hold for all that can show of it, and of its shadow.
    pub(super) fn layer_reach(&self) -> Area {
        let (across, up) = self.limits();
        let shown = Area {
            x0: across.start as i64,
            y0: up.start as i64,
            x1: across.end as i64,
            y1: up.end as i64,
        };
        match self.state.shadow {
            Some(shadow) if !shown.is_empty() => {
                let (step_x, step_y) = shadow.step();
                shown.join(shown.moved((-step_x, -step_y)).grown(shadow.reach()))
            }
            _ => shown,
        }
    }

    /// The columns of a layer's row that fall on the canvas, as places on the canvas.
    fn columns_from(&self, start: i64, length: usize) -> Range<usize> {
        let within = |place: i64| place.clamp(0, self.width as i64) as usize;
        within(start)..within(start + length as i64)
    }

    /// Composites a transparency layer's RGBA pixels (and optional shadow) back onto the canvas.
    ///
    /// Applies the active alpha, blend mode, clip mask, and drop shadow; transparent layer
    /// pixels only affect modes where clear source pixels matter, bounded by `cover`.
    pub(super) fn put_down(&mut self, pixels: &[u8], (w, h): (usize, usize), at: Area, cover: Option<&[f32]>) {
        self.put_down_shadow(pixels, (w, h), at);
        let source = layout(Space::Rgb, 8, 32, PREMULTIPLIED_LAST).expect("RGBA layout");
        let alpha = self.state.alpha as f32;
        let clear_counts = shapes::clear_source_counts(self.state.blend_mode);
        let columns = self.columns_from(at.x0, w);
        for row in 0..h {
            // The layer's rows are stored from the top; the canvas counts from the bottom.
            let Ok(y) = usize::try_from(at.y0 + (h - 1 - row) as i64) else {
                continue;
            };
            let line = &pixels[row * w * 4..(row + 1) * w * 4];
            let covered = cover.map(|cover| &cover[(h - 1 - row) * w..(h - row) * w]);
            self.blend_row(y, columns.clone(), |x| {
                let column = (x as i64 - at.x0) as usize;
                let pixel = &line[column * 4..column * 4 + 4];
                if pixel[3] == 0 && !clear_counts {
                    return None;
                }
                let color = source.read(pixel);
                // Unscale partially covered shadow-layer pixels back to their own color.
                let (color, weight) = match covered.map(|covered| covered[column]) {
                    Some(amount) if amount <= 0.0 => return None,
                    Some(amount) if amount < 1.0 => {
                        (scaled(color, 1.0 / amount).map(|channel| channel.min(1.0)), amount)
                    }
                    _ => (color, 1.0),
                };
                Some((scaled(color, alpha), weight))
            });
        }
    }

    fn put_down_shadow(&mut self, pixels: &[u8], (w, h): (usize, usize), at: Area) {
        let Some(shadow) = self.state.shadow else { return };
        // Pad alpha coverage around the layer so the blur can spread outward.
        let reach = shadow.reach() as usize;
        let (blur_width, blur_height) = (w + 2 * reach, h + 2 * reach);
        let mut alphas = vec![0f32; blur_width * blur_height];
        for (row, line) in pixels.chunks_exact(w * 4).enumerate() {
            let start = (row + reach) * blur_width + reach;
            for (target, pixel) in alphas[start..start + w].iter_mut().zip(line.chunks_exact(4)) {
                *target = pixel[3] as f32 / 255.0;
            }
        }
        // Quartz's blur radius is roughly twice the Gaussian standard deviation.
        let blurred = compose::blur(alphas, blur_width, blur_height, shadow.blur / 2.0);
        let (step_x, step_y) = shadow.step();
        let color = scaled(premultiply(shadow.color), self.state.alpha as f32);
        let left = at.x0 - reach as i64 + step_x;
        let columns = self.columns_from(left, blur_width);
        for (row, weights) in blurred.chunks_exact(blur_width).enumerate() {
            let y = at.y0 + h as i64 - 1 + reach as i64 - row as i64 + step_y;
            let Ok(y) = usize::try_from(y) else { continue };
            self.blend_row(y, columns.clone(), |x| {
                let weight = weights[(x as i64 - left) as usize];
                (weight > 0.0).then(|| (scaled(color, weight.min(1.0)), 1.0))
            });
        }
    }
}
