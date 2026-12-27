//! Procedural UIKit helper images: solid colors, page dots, button glow, gloss, darkened and tinted copies.
//!
//! Used by `super` (`apple::graphics::drawing`), `pictures`, `controls`, `pickers`, and `uikit`
//! to synthesize cached single-pixel color swatches, page-control dots, highlight glows, iOS 6
//! glossy chrome buttons/alerts, pressed-button darkened copies, and template pictures in a color.
//!
//! Uses `super::image_objects`, `super::picture_files`, `super::pixel_format`, `super::ui_image`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: dot-size constant and the caches of copies, `Gloss` style struct,
//! public image generators, `forget_copies` cleanup hook, and `dot_pixels` rasterizer.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::image_objects::{image, make_image};
use super::picture_files::write_png_file;
use super::pixel_format::{Bitmap, Space, PREMULTIPLIED_LAST};
use super::ui_image::{encode_png, upright_rgba};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Width and height in pixels of a cached page-control dot image.
pub const DOT_PIXELS: usize = 28;

/// Darkened copies generated for highlighted buttons, keyed by original `UIImage` id.
static DARKER: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

/// A picture's copies, each with its color as bytes.
type Tints = Vec<([u8; 4], Id)>;
/// Template pictures in the colors they were shown in, by original `UIImage` id.
static TINTED: Mutex<Option<HashMap<Id, Tints>>> = Mutex::new(None);
/// How many colors of one picture are kept, for one whose color keeps changing. A small picture keeps more
/// than are on a screen at once, since one dropped while it is shown would vanish.
const TINTS_KEPT: std::ops::RangeInclusive<usize> = 16..=256;
/// The bytes the copies of one picture may take when there are more than the fewest.
const TINTED_BYTES: usize = 8 << 20;

/// Styling parameters for an iOS 6 glossy rounded box (alerts, action sheets, and buttons).
///
/// All colors use straight RGBA (`0.0..=1.0`); `shine` controls top highlight strength and
/// `shine_depth` sets how far down the height the highlight band extends.
#[derive(Clone, Copy)]
pub struct Gloss {
    pub top: [f64; 4],
    pub bottom: [f64; 4],
    /// White highlight strength at the top edge (`0.0` disables shine).
    pub shine: f64,
    /// Fraction of height covered by the upper shine band.
    pub shine_depth: f64,
    pub edge: [f64; 4],
    pub edge_width: f64,
    pub radius: f64,
}

/// Returns a cached one-pixel PNG file path for a straight RGBA background color.
pub fn color_picture(rgba: [f64; 4]) -> Option<String> {
    static MADE: Mutex<Option<HashMap<[u8; 4], Option<String>>>> = Mutex::new(None);
    let pixel = rgba.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    made.get_or_insert_with(Default::default)
        .entry(pixel)
        .or_insert_with(|| {
            encode_png(1, 1, &pixel, true).and_then(|bytes| write_png_file(&format!("colour {pixel:?}"), &bytes))
        })
        .clone()
}

/// Returns a cached PNG file path of an anti-aliased round-ended dot in straight RGBA.
///
/// It is `DOT_PIXELS` high; a `width` above that draws the capsule a page control shows its progress in.
pub fn dot_picture(rgba: [f64; 4], width: usize) -> Option<String> {
    static MADE: Mutex<Option<HashMap<([u8; 4], usize), Option<String>>>> = Mutex::new(None);
    let width = width.clamp(DOT_PIXELS, DOT_PIXELS * 16);
    let key = rgba.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    made.get_or_insert_with(Default::default)
        .entry((key, width))
        .or_insert_with(|| {
            encode_png(width, DOT_PIXELS, &dot_pixels(rgba, width), true)
                .and_then(|bytes| write_png_file(&format!("dot {key:?} {width}"), &bytes))
        })
        .clone()
}

/// Returns a lazily created, permanently retained 2x soft white button-highlight glow `UIImage`.
pub fn glow_image() -> Id {
    const GLOW_POINTS: usize = 20;
    static MADE: OnceLock<usize> = OnceLock::new();
    *MADE.get_or_init(|| {
        let size = GLOW_POINTS * 2;
        let radius = size as f64 / 2.0;
        let mut data = Vec::with_capacity(size * size * 4);
        for y in 0..size {
            for x in 0..size {
                let distance = (x as f64 + 0.5 - radius).hypot(y as f64 + 0.5 - radius) / radius;
                // Solid to one third of the radius, then smoothstep fade to zero at the edge.
                let falloff = ((distance - 0.33) / 0.67).clamp(0.0, 1.0);
                let alpha = ((1.0 - falloff * falloff * (3.0 - 2.0 * falloff)) * 255.0).round() as u8;
                // Premultiplied white.
                data.extend([alpha, alpha, alpha, alpha]);
            }
        }
        let bitmap = Bitmap {
            width: size,
            height: size,
            bits_per_pixel: 32,
            bytes_per_row: size * 4,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data,
        };
        let info = views::ImageInfo {
            pixels: (size as u32, size as u32),
            scale: 2.0,
            cg: OnceLock::from(make_image(bitmap)),
            ..Default::default()
        };
        views::make_image(info)
    })
}

/// Synthesizes a 2x `UIImage` of an iOS 6 glossy rounded box with gradient, shine, and border.
pub fn glossy_image(width: f64, height: f64, look: &Gloss) -> Id {
    let (w, h) = (
        (width * 2.0).round().max(1.0) as usize,
        (height * 2.0).round().max(1.0) as usize,
    );
    let (radius, edge) = (look.radius * 2.0, look.edge_width * 2.0);
    let mix = |first: [f64; 4], second: [f64; 4], fraction: f64| -> [f64; 4] {
        std::array::from_fn(|i| first[i] + (second[i] - first[i]) * fraction)
    };
    // Straight-alpha source-over (`top` laid onto `under`).
    let over = |under: [f64; 4], top: [f64; 4]| -> [f64; 4] {
        let alpha = top[3] + under[3] * (1.0 - top[3]);
        if alpha <= 0.0 {
            return [0.0; 4];
        }
        let channel = |i: usize| (top[i] * top[3] + under[i] * under[3] * (1.0 - top[3])) / alpha;
        [channel(0), channel(1), channel(2), alpha]
    };
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (pixel_x, pixel_y) = (x as f64 + 0.5, y as f64 + 0.5);
            // Signed distance inside the rounded rectangle's edge (negative outside).
            let (clamp_x, clamp_y) = (
                pixel_x.clamp(radius, w as f64 - radius),
                pixel_y.clamp(radius, h as f64 - radius),
            );
            let inside = if (pixel_x - clamp_x).abs() > 0.0 || (pixel_y - clamp_y).abs() > 0.0 {
                radius - (pixel_x - clamp_x).hypot(pixel_y - clamp_y)
            } else {
                pixel_x
                    .min(pixel_y)
                    .min(w as f64 - pixel_x)
                    .min(h as f64 - pixel_y)
                    .max(radius)
            };
            let cover = (inside + 0.5).clamp(0.0, 1.0);
            let vertical = pixel_y / h as f64;
            let mut colour = mix(look.top, look.bottom, vertical);
            if look.shine > 0.0 && vertical < look.shine_depth {
                // Brightest at the top with a crisp lower edge where the shine band ends.
                let shine = look.shine * (0.55 + 0.45 * (1.0 - vertical / look.shine_depth));
                colour = over(colour, [1.0, 1.0, 1.0, shine]);
            }
            if inside < edge {
                colour = over(colour, look.edge);
            }
            let alpha = colour[3] * cover;
            data.extend(
                [colour[0] * alpha, colour[1] * alpha, colour[2] * alpha, alpha]
                    .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8),
            );
        }
    }
    let bitmap = Bitmap {
        width: w,
        height: h,
        bits_per_pixel: 32,
        bytes_per_row: w * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    let info = views::ImageInfo {
        pixels: (w as u32, h as u32),
        scale: 2.0,
        cg: OnceLock::from(make_image(bitmap)),
        ..Default::default()
    };
    views::make_image(info)
}

/// Returns a cached darkened upright copy of `picture` for highlighted buttons, or 0 on failure.
pub fn darker_image(picture: Id) -> Id {
    if let Some(&made) = DARKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|made| made.get(&picture))
    {
        return made;
    }
    let Some(info) = views::image_info(picture) else {
        return 0;
    };
    let Some((width, height, rgba, _)) = upright_rgba(picture) else {
        return 0;
    };
    // Roughly half brightness, stored premultiplied as declared by bitmap info.
    let data: Vec<u8> = rgba
        .chunks(4)
        .flat_map(|pixel| {
            let alpha = u32::from(pixel[3]);
            let shade = |channel: u8| (u32::from(channel) * 11 / 20 * alpha / 255) as u8;
            [shade(pixel[0]), shade(pixel[1]), shade(pixel[2]), pixel[3]]
        })
        .collect();
    let made = copy_with(info, width, height, data);
    DARKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(Default::default)
        .insert(picture, made);
    made
}

/// A picture like `info`'s with other pixels (premultiplied), the right way up.
fn copy_with(info: &views::ImageInfo, width: usize, height: usize, data: Vec<u8>) -> Id {
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    views::make_image(views::ImageInfo {
        pixels: (width as u32, height as u32),
        scale: info.scale,
        caps: info.caps,
        tile: info.tile,
        aligned: info.aligned,
        cg: OnceLock::from(make_image(bitmap)),
        ..Default::default()
    })
}

/// An autoreleased copy of a `UIImage`, drawn into a picture of `size` points at the screen's scale.
pub fn drawn_at_size(picture: Id, size: Size) -> Id {
    graphics_begin_image_context_with_options(size, false, 0.0);
    send_struct(picture, "drawInRect:", Rect::new(0.0, 0.0, size.width, size.height));
    let made = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    made
}

/// A template picture in a color: only how see-through it is counts. 0 when it can't be read.
///
/// The last few colors of each picture are kept.
pub fn tinted_image(picture: Id, rgba: [f64; 4]) -> Id {
    let tint = rgba.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let known = TINTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|made| made.get_mut(&picture))
        .and_then(|made| {
            // The one used last goes to the end, furthest from being dropped.
            let place = made.iter().position(|(color, _)| *color == tint)?;
            let found = made.remove(place);
            made.push(found);
            Some(found.1)
        });
    if let Some(known) = known {
        return known;
    }
    let (Some(info), Some((width, height, pixels, _))) = (views::image_info(picture), upright_rgba(picture)) else {
        return 0;
    };
    let data: Vec<u8> = pixels
        .chunks(4)
        .flat_map(|pixel| {
            let alpha = u32::from(pixel[3]) * u32::from(tint[3]) / 255;
            let part = |channel: u8| (u32::from(channel) * alpha / 255) as u8;
            [part(tint[0]), part(tint[1]), part(tint[2]), alpha as u8]
        })
        .collect();
    let most = (TINTED_BYTES / data.len().max(1)).clamp(*TINTS_KEPT.start(), *TINTS_KEPT.end());
    let made = copy_with(info, width, height, data);
    let mut table = TINTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let kept = table.get_or_insert_with(Default::default).entry(picture).or_default();
    kept.push((tint, made));
    let oldest = (kept.len() > most).then(|| kept.remove(0).1);
    drop(table);
    if let Some(oldest) = oldest {
        counted::release(oldest);
    }
    made
}

/// A `CGImage` with its colors multiplied by a color of `COLOR_STEPS` shades each way.
///
/// White gives the picture itself, and so does one that can't be read. The copies last as long as the app:
/// there are few pictures, and the shades keep their number down. When `COPIES_BYTES` are used up, the
/// nearest shade made so far stands in.
pub fn multiplied_picture(picture: Id, color: [f64; 3]) -> Id {
    static MADE: Mutex<(BTreeMap<(Id, [u8; 3]), Id>, usize)> = Mutex::new((BTreeMap::new(), 0));
    const COLOR_STEPS: f64 = 15.0;
    const COPIES_BYTES: usize = 24 << 20;
    let shade = color.map(|part| (part.clamp(0.0, 1.0) * COLOR_STEPS).round() as u8);
    if shade == [COLOR_STEPS as u8; 3] {
        return picture;
    }
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (made, bytes) = &mut *made;
    if let Some(&known) = made.get(&(picture, shade)) {
        return known;
    }
    if *bytes >= COPIES_BYTES {
        let away = |other: &[u8; 3]| -> u32 {
            shade
                .iter()
                .zip(other)
                .map(|(&own, &its)| u32::from(own.abs_diff(its)))
                .sum()
        };
        let ours = made.range((picture, [0; 3])..=(picture, [u8::MAX; 3]));
        let nearest = ours.min_by_key(|((_, other), _)| away(other));
        return nearest.map_or(picture, |(_, &copy)| copy);
    }
    let Some((copy, size)) = multiplied(picture, shade.map(|part| f64::from(part) / COLOR_STEPS)) else {
        return picture;
    };
    // Held, so that no other picture can come to its address while the copies are known by it.
    counted::keep(picture);
    made.insert((picture, shade), copy);
    *bytes += size;
    copy
}

/// The copy, and its bytes.
fn multiplied(picture: Id, color: [f64; 3]) -> Option<(Id, usize)> {
    let source = image(picture)?;
    let (width, height) = (source.width, source.height);
    let mut data = source.straight_rgba()?;
    for pixel in data.chunks_exact_mut(4) {
        let alpha = f64::from(pixel[3]) / 255.0;
        for (part, by) in pixel.iter_mut().zip(color) {
            *part = (f64::from(*part) * by * alpha).round() as u8;
        }
    }
    let size = data.len();
    let copy = make_image(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    });
    Some((copy, size))
}

/// Releases the darkened and tinted copies of a `UIImage` being deallocated.
pub(super) fn forget_copies(picture: Id) {
    let tinted = TINTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|made| made.remove(&picture));
    for (_, copy) in tinted.into_iter().flatten() {
        counted::release(copy);
    }
    let darker = DARKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|made| made.remove(&picture));
    if let Some(darker) = darker {
        counted::release(darker);
    }
}

/// Rasterizes an anti-aliased capsule `DOT_PIXELS` high in straight RGBA bytes; a square one is a circle.
fn dot_pixels(rgba: [f64; 4], width: usize) -> Vec<u8> {
    let height = DOT_PIXELS;
    let radius = height as f64 / 2.0;
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            // Measured from the nearest point of the line between the two ends' centers.
            let across = x as f64 + 0.5;
            let nearest = across.clamp(radius, width as f64 - radius);
            let distance = (across - nearest).hypot(y as f64 + 0.5 - radius);
            let cover = (radius - distance + 0.5).clamp(0.0, 1.0);
            let [red, green, blue, alpha] = rgba.map(|channel| channel.clamp(0.0, 1.0));
            pixels.extend([red, green, blue, alpha * cover].map(|channel| (channel * 255.0).round() as u8));
        }
    }
    pixels
}
