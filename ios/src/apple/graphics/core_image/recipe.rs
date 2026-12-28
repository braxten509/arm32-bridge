//! What a `CIImage` is: a recipe tree that renders any part of itself on demand.
//!
//! Used by `super::{image, filter_list, context}`. Uses `super::{raster, kernels}`, `drawing`'s
//! `Bitmap`, and `graphics::geometry`. Like Core Image, an image may be endless (a color, a
//! gradient, a clamped picture) until something crops it.
//!
//! Main parts, in order: `Recipe`, its extent and rendering, endless rectangles, and helpers
//! converting colors and rectangles.

use std::sync::Arc;

use super::effect::Effect;
use super::kernels::{Blend, Kernel};
use super::raster::{to_linear, Area, Raster};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{self, Rect, Transform};

/// How far past its sigma a Gaussian blur spreads an image.
const GAUSSIAN_REACH: f64 = 3.0;
/// The farthest a pixel coordinate is followed.
const COORDINATE_LIMIT: f64 = 1.0e12;

pub(super) enum Recipe {
    Empty,
    Bitmap(Arc<Bitmap>),
    /// An endless color: straight sRGB.
    Solid([f64; 4]),
    LinearGradient {
        from: (f64, f64),
        to: (f64, f64),
        colors: [[f64; 4]; 2],
    },
    RadialGradient {
        center: (f64, f64),
        radii: (f64, f64),
        colors: [[f64; 4]; 2],
    },
    Transformed(Arc<Recipe>, Transform),
    Cropped(Arc<Recipe>, Rect),
    /// The picture with its edge pixels repeated for ever.
    Clamped(Arc<Recipe>),
    Adjusted(Arc<Recipe>, Kernel),
    Gaussian(Arc<Recipe>, f64),
    Box(Arc<Recipe>, i64),
    Composite {
        front: Arc<Recipe>,
        back: Arc<Recipe>,
        blend: Blend,
    },
    Masked {
        front: Arc<Recipe>,
        back: Arc<Recipe>,
        mask: Arc<Recipe>,
        by_alpha: bool,
    },
    /// Anything that looks at more than one pixel.
    Made(Box<dyn Effect>),
}

impl Recipe {
    /// Where the image has pixels, as `-[CIImage extent]` reports it.
    pub(super) fn extent(&self) -> Rect {
        match self {
            Recipe::Empty => Rect::default(),
            Recipe::Bitmap(bitmap) => Rect::new(0.0, 0.0, bitmap.width as f64, bitmap.height as f64),
            Recipe::Solid(_) | Recipe::LinearGradient { .. } | Recipe::RadialGradient { .. } => endless(),
            Recipe::Transformed(input, transform) => bounds_after(input.extent(), *transform),
            Recipe::Cropped(input, rect) => intersection(input.extent(), *rect),
            Recipe::Clamped(input) => {
                if is_empty(input.extent()) {
                    Rect::default()
                } else {
                    endless()
                }
            }
            Recipe::Adjusted(input, Kernel::Clamp(low, _)) if low.iter().any(|&channel| channel > 0.0) => endless(),
            Recipe::Adjusted(input, _) => input.extent(),
            Recipe::Gaussian(input, sigma) => grown(input.extent(), (sigma * GAUSSIAN_REACH).floor()),
            Recipe::Box(input, radius) => grown(input.extent(), *radius as f64),
            Recipe::Composite { front, back, blend } => match blend {
                Blend::SourceAtop => back.extent(),
                Blend::SourceIn => intersection(front.extent(), back.extent()),
                Blend::SourceOut => front.extent(),
                _ => union(front.extent(), back.extent()),
            },
            Recipe::Masked { front, back, .. } => union(front.extent(), back.extent()),
            Recipe::Made(effect) => effect.extent(),
        }
    }

    /// The pixels of `area`, premultiplied, in linear light when `linear`.
    pub(super) fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let extent = self.extent();
        match self {
            Recipe::Empty => {}
            Recipe::Made(effect) => return effect.render(area, linear),
            Recipe::Bitmap(bitmap) => {
                let layout = bitmap.layout()?;
                let inside = area_within(area, extent);
                for y in inside.y..inside.top() {
                    // The bitmap's first row is the picture's top, the highest y.
                    let row = bitmap.height - 1 - y as usize;
                    for x in inside.x..inside.right() {
                        let at = row * bitmap.bytes_per_row + x as usize * layout.bytes;
                        let color = layout.read(&bitmap.data[at..at + layout.bytes]);
                        let index = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[index] = if linear { linear_premultiplied(color) } else { color };
                    }
                }
            }
            Recipe::Solid(color) => out.pixels.fill(premultiplied_color(*color, linear)),
            Recipe::LinearGradient { from, to, colors } => {
                let along = (to.0 - from.0, to.1 - from.1);
                let length = along.0 * along.0 + along.1 * along.1;
                fill_gradient(&mut out, colors, linear, |x, y| {
                    if length > 0.0 {
                        ((x - from.0) * along.0 + (y - from.1) * along.1) / length
                    } else {
                        0.0
                    }
                });
            }
            Recipe::RadialGradient { center, radii, colors } => {
                fill_gradient(&mut out, colors, linear, |x, y| {
                    let distance = (x - center.0).hypot(y - center.1);
                    if radii.1 == radii.0 {
                        f64::from(u8::from(distance > radii.0))
                    } else {
                        (distance - radii.0) / (radii.1 - radii.0)
                    }
                });
            }
            Recipe::Transformed(input, transform) => {
                let Some(inverse) = geometry::invert(*transform) else {
                    return Some(out);
                };
                let wanted = bounds_after(rect_of(area), inverse);
                let needed = area_within(covering(grown(wanted, 1.0)), grown(input.extent(), 1.0));
                let source = input.render(needed, linear)?;
                for (index, pixel) in out.pixels.iter_mut().enumerate() {
                    let (x, y) = centre(area, index);
                    let (from_x, from_y) = geometry::apply(inverse, x, y);
                    *pixel = source.sample(from_x, from_y);
                }
            }
            Recipe::Cropped(input, _) => {
                let inside = area_within(area, extent);
                let source = input.render(inside, linear)?;
                for y in inside.y..inside.top() {
                    for x in inside.x..inside.right() {
                        let index = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[index] = source.get(x, y);
                    }
                }
            }
            Recipe::Clamped(input) => {
                let edges = input.extent();
                if is_endless(edges) {
                    return input.render(area, linear);
                }
                if is_empty(edges) || area.width == 0 || area.height == 0 {
                    return Some(out);
                }
                let whole = covering(edges);
                if whole.width == 0 || whole.height == 0 {
                    return Some(out);
                }
                let needed = Area::from_edges(
                    area.x.clamp(whole.x, whole.right() - 1),
                    area.y.clamp(whole.y, whole.top() - 1),
                    (area.right() - 1).clamp(whole.x, whole.right() - 1) + 1,
                    (area.top() - 1).clamp(whole.y, whole.top() - 1) + 1,
                );
                let source = input.render(needed, linear)?;
                for y in area.y..area.top() {
                    for x in area.x..area.right() {
                        let index = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[index] = source.get_clamped(x, y);
                    }
                }
            }
            Recipe::Adjusted(input, kernel) => {
                let source = input.render(area, linear)?;
                let inside = area_within(area, extent);
                for y in inside.y..inside.top() {
                    for x in inside.x..inside.right() {
                        let index = (y - area.y) as usize * area.width + (x - area.x) as usize;
                        out.pixels[index] = kernel.apply(source.pixels[index], linear);
                    }
                }
            }
            Recipe::Gaussian(input, sigma) => {
                let reach = (sigma * GAUSSIAN_REACH).ceil() as i64;
                let mut source = input.render(area.grown(reach + 2), linear)?;
                source.gaussian_blur(*sigma);
                copy_area(&source, &mut out);
            }
            Recipe::Box(input, radius) => {
                let mut source = input.render(area.grown(*radius), linear)?;
                source.box_blur(*radius);
                copy_area(&source, &mut out);
            }
            Recipe::Composite { front, back, blend } => {
                let front = front.render(area, linear)?;
                let back = back.render(area, linear)?;
                for (index, pixel) in out.pixels.iter_mut().enumerate() {
                    *pixel = blend.mix(front.pixels[index], back.pixels[index]);
                }
            }
            Recipe::Masked {
                front,
                back,
                mask,
                by_alpha,
            } => {
                let front = front.render(area, linear)?;
                let back = back.render(area, linear)?;
                let mask = mask.render(area, linear)?;
                for (index, pixel) in out.pixels.iter_mut().enumerate() {
                    let cover = mask.pixels[index];
                    let share = if *by_alpha { cover[3] } else { cover[1] };
                    let (over, under) = (front.pixels[index], back.pixels[index]);
                    *pixel = std::array::from_fn(|i| under[i] + (over[i] - under[i]) * share);
                }
            }
        }
        Some(out)
    }
}

/// Core Image's `CGRectInfinite`.
pub(super) fn endless() -> Rect {
    Rect::new(-f64::MAX / 2.0, -f64::MAX / 2.0, f64::MAX, f64::MAX)
}

pub(super) fn is_endless(rect: Rect) -> bool {
    rect.size.width >= f64::MAX / 2.0 || rect.size.height >= f64::MAX / 2.0
}

pub(super) fn is_empty(rect: Rect) -> bool {
    !(rect.size.width > 0.0 && rect.size.height > 0.0)
}

/// The smallest area of whole pixels holding `rect`.
pub(super) fn covering(rect: Rect) -> Area {
    if is_empty(rect) {
        return Area::EMPTY;
    }
    let whole = |value: f64| value.clamp(-COORDINATE_LIMIT, COORDINATE_LIMIT) as i64;
    Area::from_edges(
        whole(rect.origin.x.floor()),
        whole(rect.origin.y.floor()),
        whole((rect.origin.x + rect.size.width).ceil()),
        whole((rect.origin.y + rect.size.height).ceil()),
    )
}

/// The pixels of `area` whose centres lie inside `rect`.
pub(super) fn area_within(area: Area, rect: Rect) -> Area {
    let first = |edge: f64, low: i64| ((edge - 0.5).ceil().clamp(-COORDINATE_LIMIT, COORDINATE_LIMIT) as i64).max(low);
    let last = |edge: f64, high: i64| ((edge - 0.5).ceil().clamp(-COORDINATE_LIMIT, COORDINATE_LIMIT) as i64).min(high);
    Area::from_edges(
        first(rect.origin.x, area.x),
        first(rect.origin.y, area.y),
        last(rect.origin.x + rect.size.width, area.right()),
        last(rect.origin.y + rect.size.height, area.top()),
    )
}

pub(super) fn rect_of(area: Area) -> Rect {
    Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64)
}

/// The box around a rectangle after a transform; endless stays endless.
fn bounds_after(rect: Rect, transform: Transform) -> Rect {
    if is_endless(rect) {
        return endless();
    }
    if is_empty(rect) {
        return Rect::default();
    }
    let (x0, y0) = (rect.origin.x, rect.origin.y);
    let (x1, y1) = (x0 + rect.size.width, y0 + rect.size.height);
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| geometry::apply(transform, x, y));
    let low = corners
        .iter()
        .fold((f64::MAX, f64::MAX), |low, at| (low.0.min(at.0), low.1.min(at.1)));
    let high = corners
        .iter()
        .fold((f64::MIN, f64::MIN), |high, at| (high.0.max(at.0), high.1.max(at.1)));
    Rect::new(low.0, low.1, high.0 - low.0, high.1 - low.1)
}

pub(super) fn intersection(first: Rect, second: Rect) -> Rect {
    if is_endless(first) {
        return second;
    }
    if is_endless(second) {
        return first;
    }
    let x0 = first.origin.x.max(second.origin.x);
    let y0 = first.origin.y.max(second.origin.y);
    let x1 = (first.origin.x + first.size.width).min(second.origin.x + second.size.width);
    let y1 = (first.origin.y + first.size.height).min(second.origin.y + second.size.height);
    if x1 <= x0 || y1 <= y0 {
        return Rect::default();
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

pub(super) fn union(first: Rect, second: Rect) -> Rect {
    if is_endless(first) || is_endless(second) {
        return endless();
    }
    if is_empty(first) {
        return second;
    }
    if is_empty(second) {
        return first;
    }
    let x0 = first.origin.x.min(second.origin.x);
    let y0 = first.origin.y.min(second.origin.y);
    let x1 = (first.origin.x + first.size.width).max(second.origin.x + second.size.width);
    let y1 = (first.origin.y + first.size.height).max(second.origin.y + second.size.height);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

pub(super) fn grown(rect: Rect, by: f64) -> Rect {
    if is_endless(rect) || is_empty(rect) {
        return rect;
    }
    Rect::new(
        rect.origin.x - by,
        rect.origin.y - by,
        rect.size.width + by * 2.0,
        rect.size.height + by * 2.0,
    )
}

/// The centre of the pixel at `index` of an area's row-by-row storage.
pub(super) fn centre(area: Area, index: usize) -> (f64, f64) {
    (
        (area.x + (index % area.width) as i64) as f64 + 0.5,
        (area.y + (index / area.width) as i64) as f64 + 0.5,
    )
}

fn copy_area(source: &Raster, out: &mut Raster) {
    let area = out.area;
    for y in area.y..area.top() {
        for x in area.x..area.right() {
            out.pixels[(y - area.y) as usize * area.width + (x - area.x) as usize] = source.get(x, y);
        }
    }
}

/// A straight sRGB color as a premultiplied working-space pixel.
pub(super) fn premultiplied_color(color: [f64; 4], linear: bool) -> [f32; 4] {
    let alpha = color[3].clamp(0.0, 1.0) as f32;
    let channel = |value: f64| {
        let value = value as f32;
        (if linear { to_linear(value) } else { value }) * alpha
    };
    [channel(color[0]), channel(color[1]), channel(color[2]), alpha]
}

/// A premultiplied sRGB pixel as a premultiplied linear one.
pub(super) fn linear_premultiplied(color: [f32; 4]) -> [f32; 4] {
    let alpha = color[3];
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    [
        to_linear(color[0] / alpha) * alpha,
        to_linear(color[1] / alpha) * alpha,
        to_linear(color[2] / alpha) * alpha,
        alpha,
    ]
}

/// Fills with the two colors mixed by `position(x, y)`, held to `0..=1`.
fn fill_gradient(out: &mut Raster, colors: &[[f64; 4]; 2], linear: bool, position: impl Fn(f64, f64) -> f64) {
    let ends = colors.map(|color| premultiplied_color(color, linear));
    let area = out.area;
    for (index, pixel) in out.pixels.iter_mut().enumerate() {
        let (x, y) = centre(area, index);
        let share = position(x, y).clamp(0.0, 1.0) as f32;
        *pixel = std::array::from_fn(|i| ends[0][i] + (ends[1][i] - ends[0][i]) * share);
    }
}
