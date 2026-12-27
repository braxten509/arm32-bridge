//! Pixel compositing, perspective sampling, Gaussian shadow blur, and straight-alpha PNG output.
//!
//! Used by `compose::group` (to composite a layer group into a PNG file), `drawing/mod.rs` (via
//! `blur` for context shadows), and `compose_tests`. Uses `bounds`, `cache`, `layer_pictures`,
//! `drawing`'s pixel blending and PNG helpers, and `shapes::Outline`.
//!
//! Main parts, in order: blur and content-mode constants, `blur()`, `composite()`,
//! `straight_bytes()`, picture and perspective drawing, and buffer/box-blur helpers.

use std::sync::OnceLock;

use crate::apple::graphics::geometry::{self, Point, Rect, Transform};
use crate::apple::graphics::pictures::{meet, screen_box, Corner, Group, Picture};

use super::super::{encode_png, over, premultiply, render, scaled, shapes, to_byte, write_png_file, Bitmap, Canvas};
use super::backdrop::apply_filters;
use super::bounds::{group_flat, group_point, invert_3, picture_box, project, projective, scale_of, screen_offset};
use super::cache::{canvas_at, decoded, pixels};
use super::layer_pictures::outline_of;

/// UIViewContentModeScaleAspectFill crops to the view's area.
const CONTENT_MODE_ASPECT_FILL: i64 = 2;

/// Minimum Gaussian standard deviation worth running box blur passes for.
const MIN_BLUR_SIGMA: f64 = 0.5;

/// Number of separable box-blur passes approximating a Gaussian kernel.
const BOX_BLUR_PASSES: usize = 3;

/// A Gaussian blur of `sigma` pixels, as three box blurs each way.
pub(in crate::apple::graphics::drawing) fn blur(values: Vec<f32>, width: usize, height: usize, sigma: f64) -> Vec<f32> {
    if sigma < MIN_BLUR_SIGMA {
        return values;
    }
    // Each box is as wide as makes its deviation exact: whole pixels, and a part of one more at each end.
    let spread = sigma * sigma / BOX_BLUR_PASSES as f64;
    let reach = (((12.0 * spread + 1.0).sqrt() - 1.0) / 2.0).floor();
    let end = (2.0 * reach + 1.0) * (spread - reach * (reach + 1.0) / 3.0) / (2.0 * ((reach + 1.0).powi(2) - spread));
    let (reach, end) = (reach as usize, end as f32);
    let mut values = values;
    let mut other = vec![0f32; values.len()];
    for _ in 0..BOX_BLUR_PASSES {
        box_blur(&values, &mut other, (width, height), (reach, end), (1, width));
        box_blur(&other, &mut values, (height, width), (reach, end), (width, 1));
    }
    values
}

/// The group's picture over `area` (screen points) at `pixel_scale` pixels per point.
pub(super) fn composite(
    group: &Group,
    area: Rect,
    pixel_scale: f64,
    content: &[Picture],
    mask: &[Picture],
    only_shadow: bool,
    outer: Option<Corner>,
) -> Option<String> {
    let (width, height) = (
        pixels(area.size.width, pixel_scale),
        pixels(area.size.height, pixel_scale),
    );
    let mut canvas = canvas_at(area.origin, width, height, pixel_scale)?;
    let screen = canvas.state.ctm;
    let layer = |(x, y): (f64, f64)| group_point(group, screen, x, y);
    draw_pictures(&mut canvas, content, screen, outer);
    let mut out = premultiplied(&mut canvas);
    let own_scale = scale_of(group_flat(group)) * pixel_scale;
    apply_filters(&mut out, (width, height), &group.effects.filters, own_scale);
    if let Some(shadow) = &group.shadow {
        let alpha = match &shadow.path {
            Some(figures) => from_top(outline_of(figures, &layer).cover(false, width, height), width, height),
            None => out.iter().map(|pixel| pixel[3]).collect(),
        };
        // Core Animation's blur: a Gaussian whose deviation is shadowRadius
        // (renderInContext: gives Quartz a blur of twice the radius).
        let alpha = blur(
            alpha,
            width,
            height,
            shadow.radius * scale_of(group_flat(group)) * pixel_scale,
        );
        let (offset_x, offset_y) = screen_offset(group, shadow.offset);
        let (step_x, step_y) = (
            (offset_x * pixel_scale).round() as isize,
            (offset_y * pixel_scale).round() as isize,
        );
        let color = premultiply(shadow.color);
        for y in 0..height {
            for x in 0..width {
                let (source_x, source_y) = (x as isize - step_x, y as isize - step_y);
                let cover =
                    if source_x >= 0 && source_y >= 0 && (source_x as usize) < width && (source_y as usize) < height {
                        alpha[source_y as usize * width + source_x as usize]
                    } else {
                        0.0
                    };
                let under = scaled(color, cover.min(1.0));
                let pixel = &mut out[y * width + x];
                *pixel = if only_shadow { under } else { over(*pixel, under) };
            }
        }
    }
    let mut keep = |cover: &[f32]| {
        out.iter_mut()
            .zip(cover)
            .for_each(|(pixel, &factor)| *pixel = scaled(*pixel, factor))
    };
    if group.clips {
        let mut outline = shapes::Outline::default();
        outline.partly_rounded_rect(group.bounds, group.radius, group.square_corners, &layer);
        keep(&from_top(outline.cover(false, width, height), width, height));
    }
    if group.masked {
        let mut mask_canvas = canvas_at(area.origin, width, height, pixel_scale)?;
        draw_pictures(&mut mask_canvas, mask, screen, outer);
        let alpha: Vec<f32> = premultiplied(&mut mask_canvas).iter().map(|pixel| pixel[3]).collect();
        keep(&alpha);
    }
    if out.iter().all(|pixel| pixel[3] <= 0.0) {
        return None;
    }
    write_png_file(
        "a layer drawn with its corners, mask or shadow",
        &encode_png(width, height, &straight_bytes(&out), true)?,
    )
}

/// Premultiplied colours as a picture file's straight RGBA bytes: each
/// rounded to a byte, then divided by the rounded alpha, as a premultiplied
/// canvas holding them reads back (by table: one pass, no canvas).
pub(super) fn straight_bytes(colours: &[[f32; 4]]) -> Vec<u8> {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = vec![0u8; 256 * 256];
        for alpha in 1..256 {
            let alpha_norm = alpha as f32 / 255.0;
            for channel in 0..256 {
                table[alpha * 256 + channel] = to_byte((channel as f32 / 255.0) / alpha_norm);
            }
        }
        table
    });
    let mut out = Vec::with_capacity(colours.len() * 4);
    for colour in colours {
        let alpha = to_byte(colour[3]);
        let row = &table[alpha as usize * 256..][..256];
        out.extend([
            row[to_byte(colour[0]) as usize],
            row[to_byte(colour[1]) as usize],
            row[to_byte(colour[2]) as usize],
            to_byte(alpha as f32 / 255.0),
        ]);
    }
    out
}

/// Draws resolved pictures as the phone app does: each over its area by its
/// content mode, with its alpha, inside the screen area it may draw in.
/// `screen`: screen points to the canvas's pixels. `outer`: the group's own
/// round corners, which cut its finished picture (after its shadow is made).
pub(super) fn draw_pictures(canvas: &mut Canvas, pictures: &[Picture], screen: Transform, outer: Option<Corner>) {
    let whole = Rect::new(0.0, 0.0, canvas.width as f64, canvas.height as f64);
    for picture in pictures {
        let Some(bitmap) = decoded(&picture.path) else { continue };
        canvas.state.clip = None;
        let clip = screen_box(screen, picture.clip);
        if meet(clip, whole) != whole {
            let mut outline = shapes::Outline::default();
            outline.rect(clip, &|point| point);
            canvas.clip_to(&outline, false);
        }
        // Round corners of a layer inside the group (`pictures::Corner`).
        if let Some(corner) = picture.corner.filter(|&corner| Some(corner) != outer) {
            let bounds = screen_box(screen, corner.rect);
            let (radius_x, radius_y) = (corner.radius.0 * screen.a.abs(), corner.radius.1 * screen.d.abs());
            // Corners wider than tall: drawn round with x squeezed by ry / rx, then stretched back.
            let squeeze = if radius_x > 0.0 && radius_y > 0.0 {
                radius_y / radius_x
            } else {
                1.0
            };
            let mut outline = shapes::Outline::default();
            outline.rounded_rect(
                Rect::new(
                    bounds.origin.x * squeeze,
                    bounds.origin.y,
                    bounds.size.width * squeeze,
                    bounds.size.height,
                ),
                radius_y,
                &|(x, y)| (x / squeeze, y),
            );
            canvas.clip_to(&outline, false);
        }
        canvas.state.alpha = picture.alpha.clamp(0.0, 1.0);
        let ((area_width, area_height), (size_width, size_height)) = (picture.area, picture.size);
        let rect = render::content_rect(
            Rect::new(0.0, 0.0, area_width, area_height),
            (size_width, size_height),
            picture.mode,
        );
        if picture.perspective.is_some() {
            draw_in_perspective(canvas, picture, &bitmap, rect, screen);
            continue;
        }
        canvas.state.ctm = geometry::tidy(geometry::concat(picture.place, screen));
        if picture.mode == CONTENT_MODE_ASPECT_FILL {
            // Filling and cropped to its area.
            let mut outline = shapes::Outline::default();
            outline.rect(Rect::new(0.0, 0.0, area_width, area_height), &canvas.to_device());
            canvas.clip_to(&outline, false);
        }
        // The picture's first row at the top of its rect (UIKit's way up).
        canvas.draw_bitmap(rect, &bitmap, &|unit_x, unit_y| (unit_x, 1.0 - unit_y));
    }
    canvas.state.clip = None;
}

/// A picture inside a layer turned in 3D (`Picture::perspective`), as the
/// phone draws one: its content `rect` (its own points) cut to where the
/// projective place puts it, each pixel taken from the point it shows.
fn draw_in_perspective(canvas: &mut Canvas, picture: &Picture, bitmap: &Bitmap, rect: Rect, screen: Transform) {
    let matrix = projective(picture);
    let Some(back) = invert_3(&matrix) else { return };
    let shown = if picture.mode == CONTENT_MODE_ASPECT_FILL {
        meet(rect, Rect::new(0.0, 0.0, picture.area.0, picture.area.1))
    } else {
        rect
    };
    let corners: Option<Vec<Point>> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
        .iter()
        .map(|(unit_x, unit_y)| {
            project(
                &matrix,
                shown.origin.x + unit_x * shown.size.width,
                shown.origin.y + unit_y * shown.size.height,
            )
            .map(|(x, y)| Point { x, y })
        })
        .collect();
    let Some(corners) = corners else { return };
    canvas.clip_to(&outline_of(&[corners], &|(x, y)| geometry::apply(screen, x, y)), false);
    let area = picture_box(picture, shown);
    if area.size.width <= 0.0 || area.size.height <= 0.0 || rect.size.width <= 0.0 || rect.size.height <= 0.0 {
        return;
    }
    canvas.state.ctm = screen;
    canvas.draw_bitmap(area, bitmap, &|unit_x, unit_y| {
        // (unit_x, unit_y) across the screen area (unit_y up from its bottom) back to the picture's own points.
        let (x, y) = (
            area.origin.x + unit_x * area.size.width,
            area.origin.y + (1.0 - unit_y) * area.size.height,
        );
        let w = x * back[2] + y * back[5] + back[8];
        let (source_x, source_y) = (
            (x * back[0] + y * back[3] + back[6]) / w,
            (x * back[1] + y * back[4] + back[7]) / w,
        );
        (
            (source_x - rect.origin.x) / rect.size.width,
            (source_y - rect.origin.y) / rect.size.height,
        )
    });
}

/// The canvas's pixels, premultiplied, rows from the top.
pub(super) fn premultiplied(canvas: &mut Canvas) -> Vec<[f32; 4]> {
    let (layout, width, height, bytes_per_row) = (canvas.layout, canvas.width, canvas.height, canvas.bytes_per_row);
    let memory = canvas.memory();
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        for x in 0..width {
            let at = row * bytes_per_row + x * layout.bytes;
            out.push(layout.read(&memory[at..at + layout.bytes]));
        }
    }
    out
}

/// A coverage mask (rows from the bottom, as the canvas keeps them) with rows from the top.
fn from_top(cover: Vec<f32>, width: usize, height: usize) -> Vec<f32> {
    cover
        .chunks(width)
        .rev()
        .flatten()
        .copied()
        .take(width * height)
        .collect()
}

/// One box blur along `count` lines of `length`: `step` is (along a line, between lines) in the buffer. The
/// box reaches `reach` pixels to each side, and `end` of the one after that.
fn box_blur(
    from: &[f32],
    to: &mut [f32],
    (length, count): (usize, usize),
    (reach, end): (usize, f32),
    (along, between): (usize, usize),
) {
    let share = 1.0 / ((2 * reach + 1) as f32 + 2.0 * end);
    if between == 1 && along >= count {
        return box_blur_down(from, to, (length, count), (reach, end, share), along);
    }
    for line in 0..count {
        let at = |i: usize| from[line * between + i * along];
        let mut sum: f32 = (0..reach.min(length)).map(at).sum();
        for i in 0..length {
            if i + reach < length {
                sum += at(i + reach);
            }
            let after = if i + reach + 1 < length { at(i + reach + 1) } else { 0.0 };
            let before = if i > reach { at(i - reach - 1) } else { 0.0 };
            to[line * between + i * along] = (sum + (after + before) * end) * share;
            if i >= reach {
                sum -= at(i - reach);
            }
        }
    }
}

/// `box_blur` down the columns, a whole row at a time: far quicker, as memory is read in order.
fn box_blur_down(
    from: &[f32],
    to: &mut [f32],
    (rows, columns): (usize, usize),
    (reach, end, share): (usize, f32, f32),
    stride: usize,
) {
    let row = |index: usize| &from[index * stride..index * stride + columns];
    let blank = vec![0f32; columns];
    let mut sums = vec![0f32; columns];
    let add = |sums: &mut [f32], line: &[f32]| sums.iter_mut().zip(line).for_each(|(sum, value)| *sum += value);
    (0..reach.min(rows)).for_each(|index| add(&mut sums, row(index)));
    for index in 0..rows {
        if index + reach < rows {
            add(&mut sums, row(index + reach));
        }
        let after = if index + reach + 1 < rows {
            row(index + reach + 1)
        } else {
            &blank
        };
        let before = if index > reach { row(index - reach - 1) } else { &blank };
        let target = &mut to[index * stride..index * stride + columns];
        for (((value, sum), after), before) in target.iter_mut().zip(&sums).zip(after).zip(before) {
            *value = (sum + (after + before) * end) * share;
        }
        if index >= reach {
            let line = row(index - reach);
            sums.iter_mut().zip(line).for_each(|(sum, value)| *sum -= value);
        }
    }
}
