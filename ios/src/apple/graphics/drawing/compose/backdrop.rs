//! What a layer does with the picture behind it: showing it blurred or recoloured, and mixing with it.
//!
//! Used by `graphics::pictures`, which hands over what lies below a layer. Uses `super::{bounds, cache, composite,
//! fingerprint}`, `drawing::shapes` for the blend modes, and `graphics::{geometry, layers, pictures}`.
//!
//! Main parts, in order: applying filters to pixels, the picture of a blurred backdrop, and a picture mixed
//! with what is below it.

use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::graphics::layers::{reach, ColorTable, Filter, Material, LUMA};
use crate::apple::graphics::pictures::{meet, Corner, Picture};
use crate::apple_objects::runtime::Id;

use super::super::{encode_png, make_image, over, premultiply, shapes, write_png_file};
use super::bounds::{covered, group_flat, group_projective, picture_box, projected_box, scale_of};
use super::cache::{canvas_at, capped, made, pixels};
use super::composite::{blur, draw_pictures, premultiplied, straight_bytes};
use super::fingerprint::fingerprint;

/// A blur this many pixels wide or more is worked out on a smaller picture, which looks the same.
const FINE_BLUR: f64 = 4.0;
/// The coarsest such picture: this many screen pixels for one of its own.
const COARSEST: f64 = 8.0;
/// How solid a backdrop must be to be replaced and not only covered.
const SOLID: f32 = 0.999;
/// The first blend mode that isn't a way to mix two colours (`kCGBlendModeClear`).
const FIRST_RULE: i32 = 16;

/// Changes finished pixels (premultiplied, rows from the top) as `filters` say, one after the other.
pub(super) fn apply_filters(all: &mut [[f32; 4]], (width, height): (usize, usize), filters: &[Filter], scale: f64) {
    for filter in filters {
        match filter {
            Filter::Blur(radius) => {
                let blurred: [Vec<f32>; 4] = std::array::from_fn(|channel| {
                    let values = all.iter().map(|pixel| pixel[channel]).collect();
                    blur(values, width, height, radius * scale)
                });
                for (index, pixel) in all.iter_mut().enumerate() {
                    *pixel = std::array::from_fn(|channel| blurred[channel][index]);
                }
            }
            Filter::Colors(table) => all.iter_mut().for_each(|pixel| *pixel = recolored(*pixel, table)),
            Filter::Material(material) => all.iter_mut().for_each(|pixel| *pixel = through(*pixel, material)),
            Filter::Threshold(least, color) => {
                let color = premultiply(color.map(f64::from));
                let shown = |pixel: &[f32; 4]| if pixel[3] >= *least { color } else { [0.0; 4] };
                all.iter_mut().for_each(|pixel| *pixel = shown(pixel));
            }
        }
    }
}

/// Each colour of `pixel` as `table` weighs them all.
fn weighed(pixel: [f32; 4], table: &ColorTable) -> [f32; 4] {
    std::array::from_fn(|row| {
        let weights = &table[row * 5..row * 5 + 5];
        let sum: f32 = (0..4).map(|column| weights[column] * pixel[column]).sum();
        (sum + weights[4]).clamp(0.0, 1.0)
    })
}

/// A pixel seen through a material. Where nothing is known to be behind, as over a game's own picture, it is
/// see-through as far as the material's greys differ.
fn through(pixel: [f32; 4], material: &Material) -> [f32; 4] {
    let greys = &material.greys;
    let last = greys.len() - 1;
    let clear = (greys[last] - greys[0]).clamp(0.0, 1.0);
    let alpha = pixel[3];
    let mut out = [greys[0] * (1.0 - alpha); 4];
    out[3] = alpha + (1.0 - alpha) * (1.0 - clear);
    if alpha > 0.0 {
        let color = [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha];
        let own: f32 = color.iter().zip(LUMA).map(|(value, share)| value * share).sum();
        let grey_of = |value: f32| {
            let step = value.clamp(0.0, 1.0) * last as f32;
            let below = (step as usize).min(last - 1);
            greys[below] + (greys[below + 1] - greys[below]) * (step - below as f32)
        };
        for (channel, value) in color.iter().enumerate() {
            let more = (value - own) * material.strength;
            let new = if material.first {
                grey_of(own + more)
            } else {
                grey_of(own) + more
            };
            out[channel] += new.clamp(0.0, 1.0) * alpha;
        }
    }
    out.map(|value| value.min(out[3]))
}

fn recolored(pixel: [f32; 4], table: &ColorTable) -> [f32; 4] {
    // A clear pixel has no colour that could change; only one made solid by the table itself shows.
    if pixel[3] <= 0.0 && table[19] <= 0.0 {
        return [0.0; 4];
    }
    let alpha = pixel[3].max(f32::MIN_POSITIVE);
    let straight = [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha, pixel[3]];
    let new = weighed(straight, table);
    [new[0] * new[3], new[1] * new[3], new[2] * new[3], new[3]]
}

/// The pictures drawn over each other, over `area` (screen points), rows from the top.
fn flattened(pictures: &[Picture], area: Rect, scale: f64) -> Option<(Vec<[f32; 4]>, (usize, usize))> {
    let size = (pixels(area.size.width, scale), pixels(area.size.height, scale));
    let mut canvas = canvas_at(area.origin, size.0, size.1, scale)?;
    let screen = canvas.state.ctm;
    draw_pictures(&mut canvas, pictures, screen, None);
    Some((premultiplied(&mut canvas), size))
}

/// A `CGImage` of the pictures over each other (0 when there is nothing to draw on).
pub fn image_of_pictures(pictures: &[Picture], area: Rect, scale: f64) -> Id {
    let size = (pixels(area.size.width, scale), pixels(area.size.height, scale));
    let Some(mut canvas) = canvas_at(area.origin, size.0, size.1, scale) else {
        return 0;
    };
    let screen = canvas.state.ctm;
    draw_pictures(&mut canvas, pictures, screen, None);
    make_image(canvas.snapshot())
}

/// Those of `below` that show inside `area`, without the marks between them.
fn seen_in(area: Rect, below: &[Picture]) -> Vec<Picture> {
    let shows = |picture: &&Picture| {
        let own = picture_box(picture, Rect::new(0.0, 0.0, picture.area.0, picture.area.1));
        let seen = meet(meet(own, picture.clip), area);
        !picture.path.starts_with('\u{1}') && seen.size.width > 0.0 && seen.size.height > 0.0
    };
    below.iter().filter(shows).cloned().collect()
}

/// A made picture over `area`, `size` pixels large.
fn placed(file: String, area: Rect, size: (usize, usize), scale: f64, like: &Picture) -> Picture {
    let size = (size.0 as f64 / scale, size.1 as f64 / scale);
    Picture {
        path: file,
        place: Transform {
            tx: area.origin.x,
            ty: area.origin.y,
            ..IDENTITY
        },
        area: size,
        alpha: 1.0,
        mode: 0,
        size,
        text: None,
        clip: like.clip,
        group: None,
        corner: like.corner,
        perspective: None,
    }
}

/// What is below a layer, changed by its `behind` filters and cut to its bounds and its mask.
///
/// `start` is the group's mark, `screen` the area that has anything at all: past it the last colours go on,
/// so that a blur doesn't grow dark at the screen's edges.
pub fn backdrop_picture(
    start: &Picture,
    below: &[Picture],
    mask: &[Picture],
    screen: Rect,
    scale: f64,
) -> Option<Picture> {
    let group = start.group.as_deref()?;
    // A mask with nothing that shows lets none of it through; no pictures of it does not mean no mask.
    if group.masked && mask.is_empty() {
        return None;
    }
    let bounds = projected_box(&group_projective(group), group.bounds);
    let shown = meet(meet(bounds, start.clip), screen);
    if shown.size.width <= 0.0 || shown.size.height <= 0.0 {
        return None;
    }
    let filters = &group.effects.behind;
    let on_screen = scale_of(group_flat(group));
    let margin = reach(filters) * on_screen;
    let wide = Rect::new(
        shown.origin.x - margin,
        shown.origin.y - margin,
        shown.size.width + 2.0 * margin,
        shown.size.height + 2.0 * margin,
    );
    let wide = meet(wide, screen);
    let coarse = (margin / 3.0 * scale / FINE_BLUR).clamp(1.0, COARSEST);
    let scale = capped(scale / coarse, wide.size.width, wide.size.height);
    let below = seen_in(wide, below);
    if below.is_empty() && !filters.iter().any(|filter| matches!(filter, Filter::Material(_))) {
        return None;
    }
    let key = format!(
        "behind {:032x}",
        fingerprint(&(scale, wide, filters, &below, (&mask.to_vec(), on_screen)))
    );
    let size = (pixels(wide.size.width, scale), pixels(wide.size.height, scale));
    let file = made(key, || {
        let (mut all, size) = flattened(&below, wide, scale)?;
        for filter in filters {
            apply_filters(&mut all, size, std::slice::from_ref(filter), on_screen * scale);
            if let Filter::Blur(radius) = filter {
                let whole = blur(vec![1.0; all.len()], size.0, size.1, radius * on_screen * scale);
                for (pixel, share) in all.iter_mut().zip(whole) {
                    *pixel = pixel.map(|value| (value / share.max(0.01)).min(1.0));
                }
            }
        }
        if !mask.is_empty() {
            let (shape, _) = flattened(mask, wide, scale)?;
            for (pixel, inside) in all.iter_mut().zip(shape) {
                *pixel = pixel.map(|value| value * inside[3]);
            }
        }
        let bytes = encode_png(size.0, size.1, &straight_bytes(&all), true)?;
        write_png_file("what lies behind a layer", &bytes)
    })?;
    let mut picture = placed(file, wide, size, scale, start);
    picture.clip = shown;
    picture.alpha = group.opacity;
    let flat = group_flat(group);
    if group.radius > 0.0 && flat.b == 0.0 && flat.c == 0.0 && picture.corner.is_none() {
        picture.corner = Some(Corner::of_layer(group.bounds, group.radius, group.square_corners, flat));
    }
    Some(picture)
}

/// `source` drawn on what is `below` it in a blend mode, as a picture to lay over that.
pub fn mixed_picture(
    start: &Picture,
    source: &[Picture],
    below: &[Picture],
    blend: i32,
    scale: f64,
) -> Option<Picture> {
    let area = meet(covered(source)?, start.clip);
    let scale = capped(scale, area.size.width, area.size.height);
    let below = seen_in(area, below);
    let key = format!("mixed {:032x}", fingerprint(&(scale, area, blend, source, &below)));
    let size = (pixels(area.size.width, scale), pixels(area.size.height, scale));
    let file = made(key, || {
        let (mut all, size) = flattened(source, area, scale)?;
        let (under, _) = flattened(&below, area, scale)?;
        for (pixel, under) in all.iter_mut().zip(under) {
            *pixel = over_giving(blend, *pixel, under);
        }
        let bytes = encode_png(size.0, size.1, &straight_bytes(&all), true)?;
        write_png_file("a layer mixed with what is behind it", &bytes)
    })?;
    Some(placed(file, area, size, scale, start))
}

const COLOR_DODGE: i32 = 6;
const COLOR_BURN: i32 = 7;
const SOFT_LIGHT: i32 = 8;
const PLUS_DARKER: i32 = 26;

/// `source` mixed with what is `under` it, as Core Animation does (both premultiplied).
///
/// Core Graphics cuts the colours of a few modes off at white and black before opacity counts; layers do not.
fn layers_mixed(blend: i32, source: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    let (over, below) = (source[3], under[3]);
    let mix: fn(f32, f32) -> f32 = match blend {
        COLOR_DODGE => |own, back| back / (1.0 - own).max(f32::MIN_POSITIVE),
        COLOR_BURN => |own, back| 1.0 - (1.0 - back) / own.max(f32::MIN_POSITIVE),
        SOFT_LIGHT => |own, back| (1.0 - 2.0 * own) * back * back + 2.0 * own * back,
        PLUS_DARKER => |own, back| own + back - 1.0,
        _ => return shapes::composite(blend, source, under),
    };
    let alpha = over + below - over * below;
    std::array::from_fn(|channel| {
        if channel == 3 {
            return alpha;
        }
        let (own, back) = (source[channel], under[channel]);
        let both = over * below;
        let apart = own * (1.0 - below) + back * (1.0 - over);
        let mixed = if both > 0.0 {
            (both * mix(own / over, back / below)).min(over)
        } else {
            0.0
        };
        (apart + mixed).clamp(0.0, alpha)
    })
}

/// The pixel that, laid over `under`, gives what the blend mode makes of `source` and `under`.
fn over_giving(blend: i32, source: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    if source[3] <= 0.0 {
        return [0.0; 4];
    }
    let wanted = layers_mixed(blend, source, under);
    let alpha = if blend < FIRST_RULE {
        source[3]
    } else if under[3] >= SOLID {
        1.0
    } else {
        wanted[3]
    };
    let color = |channel: usize| (wanted[channel] - under[channel] * (1.0 - alpha)).clamp(0.0, alpha);
    [color(0), color(1), color(2), alpha]
}

/// Whether no picture laid over the other can show the blend mode: rules for what stays of both, and the two
/// modes that go past black and white.
pub fn takes_away(blend: i32) -> bool {
    blend >= FIRST_RULE || matches!(blend, COLOR_DODGE | COLOR_BURN)
}

/// `source` and all that is `below` it as one picture, for the modes that take away.
pub fn merged_picture(
    start: &Picture,
    source: &[Picture],
    below: &[Picture],
    blend: i32,
    scale: f64,
) -> Option<Picture> {
    let all: Vec<Picture> = below.iter().chain(source).cloned().collect();
    let area = covered(&seen_in(Rect::new(-1e9, -1e9, 2e9, 2e9), &all))?;
    let scale = capped(scale, area.size.width, area.size.height);
    let below = seen_in(area, below);
    let key = format!("merged {:032x}", fingerprint(&(scale, area, blend, source, &below)));
    let size = (pixels(area.size.width, scale), pixels(area.size.height, scale));
    let file = made(key, || {
        let (upper, size) = flattened(source, area, scale)?;
        let (mut all, _) = flattened(&below, area, scale)?;
        for (under, pixel) in all.iter_mut().zip(upper) {
            *under = if pixel[3] > 0.0 || shapes::clear_source_counts(blend) {
                layers_mixed(blend, pixel, *under)
            } else {
                over(pixel, *under)
            };
        }
        let bytes = encode_png(size.0, size.1, &straight_bytes(&all), true)?;
        write_png_file("a layer that takes away from what is behind it", &bytes)
    })?;
    Some(Picture {
        corner: None,
        ..placed(file, area, size, scale, start)
    })
}
