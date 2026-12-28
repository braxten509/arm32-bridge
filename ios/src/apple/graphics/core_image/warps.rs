//! Core Image filters that move a picture's pixels to other places.
//!
//! Used by `super::more_filters`. Uses `super::{effect, raster, recipe}` and
//! `graphics::geometry`. The formulas were found by measuring what Apple's filters make of a
//! small picture of our own.
//!
//! Main parts, in order: `Warp`, where each pixel comes from, `Warped`, tiles, the square to
//! four corners, and `Resized` (Lanczos).

use std::sync::Arc;

use super::effect::{eased, held, painted, Effect};
use super::raster::{Area, Raster};
use super::recipe::{
    area_within, centre, covering, endless, grown, is_empty, is_endless, linear_premultiplied, union, Recipe,
};
use crate::apple::graphics::geometry::{self, Rect, Transform};

/// A way of moving pixels about.
pub(super) enum Warp {
    /// Squares of one color, the first starting at the point.
    Squares { center: (f64, f64), side: f64 },
    /// Turned most in the middle of a circle.
    Twirl {
        center: (f64, f64),
        radius: f64,
        angle: f64,
    },
    /// Larger (or smaller) in the middle of a circle.
    Bump {
        center: (f64, f64),
        radius: f64,
        scale: f64,
    },
    /// Larger near a line through the point at this angle.
    LongBump {
        center: (f64, f64),
        radius: f64,
        angle: f64,
        scale: f64,
    },
    Pinch {
        center: (f64, f64),
        radius: f64,
        scale: f64,
    },
    /// Pushed away from a round hole.
    Hole { center: (f64, f64), radius: f64 },
    /// Turned about the middle, and enlarged so that no corner stays empty.
    Straightened { angle: f64 },
    /// Repeated for ever, then transformed: the way back from there.
    Tiles { back: Transform },
    /// Stretched onto four corners: the way back from there, and the box around them.
    Corners { back: [f64; 9], around: Rect },
}

/// A picture with its pixels moved.
pub(super) struct Warped {
    pub(super) input: Arc<Recipe>,
    pub(super) warp: Warp,
}

/// The power of the distance a pinch looks at.
fn bend_of(scale: f64) -> f64 {
    (1.0 - scale / 2.0).max(0.05)
}

/// How far (`x`, `y`) is from `center`: the offset and its length.
fn away(center: (f64, f64), x: f64, y: f64) -> (f64, f64, f64) {
    let (across, up) = (x - center.0, y - center.1);
    (across, up, across.hypot(up))
}

impl Warped {
    /// The point of the input that shows at (`x`, `y`), or `None` for nothing.
    fn from(&self, x: f64, y: f64, whole: Rect) -> Option<(f64, f64)> {
        match &self.warp {
            Warp::Squares { center, side } => {
                let middle = |place: f64, start: f64| start + (((place - start) / side).floor() + 0.5) * side;
                Some((middle(x, center.0), middle(y, center.1)))
            }
            Warp::Twirl { center, radius, angle } => {
                let (across, up, far) = away(*center, x, y);
                if far >= *radius {
                    return Some((x, y));
                }
                let (sine, cosine) = (-angle * (1.0 - eased(far / radius))).sin_cos();
                Some((
                    center.0 + across * cosine - up * sine,
                    center.1 + across * sine + up * cosine,
                ))
            }
            Warp::Bump { center, radius, scale } => {
                let (across, up, far) = away(*center, x, y);
                if far >= *radius {
                    return Some((x, y));
                }
                let share = 1.0 - scale * (1.0 - eased(far / radius));
                Some((center.0 + across * share, center.1 + up * share))
            }
            Warp::LongBump {
                center,
                radius,
                angle,
                scale,
            } => {
                let (across, up, _) = away(*center, x, y);
                let (sine, cosine) = angle.sin_cos();
                let off = up * cosine - across * sine;
                if off.abs() >= *radius {
                    return Some((x, y));
                }
                let moved = off * scale * (1.0 - eased(off.abs() / radius));
                Some((x + moved * sine, y - moved * cosine))
            }
            Warp::Pinch { center, radius, scale } => {
                let (across, up, far) = away(*center, x, y);
                if far <= 0.0 {
                    return Some((x, y));
                }
                let ratio = far / radius;
                let clamped_scale = scale.clamp(-1.0, 1.0);
                let share = if clamped_scale >= 0.0 {
                    (1.0 - clamped_scale) + clamped_scale / ratio.sqrt()
                } else {
                    ratio.powf(bend_of(clamped_scale) - 1.0)
                };
                Some((center.0 + across * share, center.1 + up * share))
            }
            Warp::Hole { center, radius } => {
                let (across, up, far) = away(*center, x, y);
                if far <= *radius {
                    return None;
                }
                let share = 1.0 - (radius / far).powi(2);
                Some((center.0 + across * share, center.1 + up * share))
            }
            Warp::Straightened { angle } => {
                let middle = (
                    whole.origin.x + whole.size.width / 2.0,
                    whole.origin.y + whole.size.height / 2.0,
                );
                let (across, up, _) = away(middle, x, y);
                let (sine, cosine) = angle.sin_cos();
                let slim = whole.size.width / whole.size.height;
                let share = 1.0 / (cosine.abs() + sine.abs() * slim.max(1.0 / slim));
                Some((
                    middle.0 + (across * cosine + up * sine) * share,
                    middle.1 + (up * cosine - across * sine) * share,
                ))
            }
            Warp::Tiles { back } => Some(geometry::apply(*back, x, y)),
            Warp::Corners { back, .. } => {
                let depth = back[6] * x + back[7] * y + back[8];
                (depth > 1.0e-9).then(|| {
                    (
                        whole.origin.x + (back[0] * x + back[1] * y + back[2]) / depth * whole.size.width,
                        whole.origin.y + (back[3] * x + back[4] * y + back[5]) / depth * whole.size.height,
                    )
                })
            }
        }
    }
}

impl Effect for Warped {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        match &self.warp {
            _ if is_empty(whole) => Rect::default(),
            Warp::Tiles { .. } => endless(),
            Warp::Corners { around, .. } => *around,
            Warp::Squares { side, .. } => grown(whole, (side / 2.0).floor()),
            Warp::Hole { center, radius } if !is_endless(whole) => {
                let pushed = |edge: f64| {
                    let positive = edge.max(0.0);
                    (positive + (positive * positive + 4.0 * radius * radius).sqrt()) / 2.0
                };
                let left = (center.0 - pushed(center.0 - whole.origin.x))
                    .min(whole.origin.x)
                    .floor();
                let right = (center.0 + pushed(whole.origin.x + whole.size.width - center.0))
                    .max(whole.origin.x + whole.size.width)
                    .ceil();
                let bottom = (center.1 - pushed(center.1 - whole.origin.y))
                    .min(whole.origin.y)
                    .floor();
                let top = (center.1 + pushed(whole.origin.y + whole.size.height - center.1))
                    .max(whole.origin.y + whole.size.height)
                    .ceil();
                Rect::new(left, bottom, right - left, top - bottom)
            }
            Warp::Bump { center, radius, .. } | Warp::Twirl { center, radius, .. } if !is_endless(whole) => {
                let reach = radius.max(0.0);
                union(
                    whole,
                    Rect::new(center.0 - reach, center.1 - reach, reach * 2.0, reach * 2.0),
                )
            }
            Warp::Pinch { center, radius, scale } if !is_endless(whole) => {
                let clamped_scale = scale.clamp(-1.0, 1.0);
                let map_point = |x: f64, y: f64| {
                    let (across, up, far) = away(*center, x, y);
                    if far <= 0.0 {
                        return (x, y);
                    }
                    let source_ratio = far / radius;
                    let out_ratio = if clamped_scale >= 0.0 {
                        let root = if (1.0 - clamped_scale).abs() < 1.0e-6 {
                            source_ratio / clamped_scale.max(1.0e-6)
                        } else {
                            let disc = clamped_scale * clamped_scale + 4.0 * (1.0 - clamped_scale) * source_ratio;
                            (-clamped_scale + disc.max(0.0).sqrt()) / (2.0 * (1.0 - clamped_scale))
                        };
                        root * root
                    } else {
                        source_ratio.powf(1.0 / bend_of(clamped_scale))
                    };
                    let share = (out_ratio * radius) / far;
                    (center.0 + across * share, center.1 + up * share)
                };
                let (x0, y0) = (whole.origin.x, whole.origin.y);
                let (x1, y1) = (x0 + whole.size.width, y0 + whole.size.height);
                let samples = [
                    (x0, y0),
                    (x1, y0),
                    (x0, y1),
                    (x1, y1),
                    (center.0.clamp(x0, x1), y0),
                    (center.0.clamp(x0, x1), y1),
                    (x0, center.1.clamp(y0, y1)),
                    (x1, center.1.clamp(y0, y1)),
                ]
                .map(|(x, y)| map_point(x, y));
                let low = samples.iter().fold((f64::MAX, f64::MAX), |low, point| {
                    (low.0.min(point.0), low.1.min(point.1))
                });
                let high = samples.iter().fold((f64::MIN, f64::MIN), |high, point| {
                    (high.0.max(point.0), high.1.max(point.1))
                });
                let left = low.0.floor();
                let bottom = low.1.floor();
                Rect::new(left, bottom, high.0.ceil() - left, high.1.ceil() - bottom)
            }
            _ => whole,
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        let mut out = Raster::new(area)?;
        if is_empty(whole) {
            return Some(out);
        }
        if let Warp::Tiles { .. } = self.warp {
            if is_endless(whole) {
                return self.input.render(area, linear);
            }
            return self.tiles(out, covering(whole), linear);
        }
        let inside = area_within(area, self.extent());
        let mut from = Vec::with_capacity(inside.width * inside.height);
        let (mut low, mut high) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for index in 0..inside.width * inside.height {
            let (x, y) = centre(inside, index);
            let place = self.from(x, y, whole);
            if let Some((x, y)) = place {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            from.push(place);
        }
        if low.0 > high.0 {
            return Some(out);
        }
        let seen = Rect::new(low.0 - 1.0, low.1 - 1.0, high.0 - low.0 + 2.0, high.1 - low.1 + 2.0);
        // A picture's own pixels are mixed as the numbers they are, and turned into light after that.
        let is_picture = matches!(*self.input, Recipe::Bitmap(_));
        let needed = area_within(covering(seen), grown(whole, 1.0));
        let source = self.input.render(needed, linear && !is_picture)?;
        for (index, place) in from.into_iter().enumerate() {
            let Some((from_x, from_y)) = place else { continue };
            let (column, row) = (index % inside.width, index / inside.width);
            let at = (inside.y - area.y) as usize + row;
            out.pixels[at * area.width + (inside.x - area.x) as usize + column] = if linear && is_picture {
                linear_premultiplied(source.sample(from_x, from_y))
            } else {
                source.sample(from_x, from_y)
            };
        }
        Some(out)
    }
}

impl Warped {
    /// The picture over and over, its edges meeting each other.
    fn tiles(&self, mut out: Raster, tile: Area, linear: bool) -> Option<Raster> {
        if tile.width == 0 || tile.height == 0 {
            return Some(out);
        }
        let source = self.input.render(tile, linear)?;
        let (width, height) = (tile.width as i64, tile.height as i64);
        let area = out.area;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (x, y) = centre(area, index);
            let Some((x, y)) = self.from(x, y, Rect::default()) else {
                continue;
            };
            let (x, y) = (x - 0.5 - tile.x as f64, y - 0.5 - tile.y as f64);
            let (left, bottom) = (x.floor(), y.floor());
            let (across, up) = ((x - left) as f32, (y - bottom) as f32);
            let near = |right: i64, over: i64| {
                source.get(
                    tile.x + (left as i64 + right).rem_euclid(width),
                    tile.y + (bottom as i64 + over).rem_euclid(height),
                )
            };
            let corners = [near(0, 0), near(1, 0), near(0, 1), near(1, 1)];
            *pixel = std::array::from_fn(|i| {
                let lower = corners[0][i] * (1.0 - across) + corners[1][i] * across;
                let upper = corners[2][i] * (1.0 - across) + corners[3][i] * across;
                lower * (1.0 - up) + upper * up
            });
        }
        Some(out)
    }
}

/// Stretches a picture onto the four corners, given top left, top right, bottom right and
/// bottom left. `None` when they don't make a shape.
pub(super) fn onto_corners([top_left, top_right, bottom_right, bottom_left]: [(f64, f64); 4]) -> Option<Warp> {
    // From the unit square (lower left first) to the corners, after Heckbert.
    let ends = [bottom_left, bottom_right, top_right, top_left];
    let bend = |part: fn((f64, f64)) -> f64| part(ends[0]) - part(ends[1]) + part(ends[2]) - part(ends[3]);
    let (bend_x, bend_y) = (bend(|end| end.0), bend(|end| end.1));
    let (one_x, one_y) = (ends[1].0 - ends[2].0, ends[1].1 - ends[2].1);
    let (two_x, two_y) = (ends[3].0 - ends[2].0, ends[3].1 - ends[2].1);
    let size = one_x * two_y - two_x * one_y;
    if size.abs() < 1.0e-9 {
        return None;
    }
    let (slant_x, slant_y) = (
        (bend_x * two_y - two_x * bend_y) / size,
        (one_x * bend_y - bend_x * one_y) / size,
    );
    let out = [
        ends[1].0 - ends[0].0 + slant_x * ends[1].0,
        ends[3].0 - ends[0].0 + slant_y * ends[3].0,
        ends[0].0,
        ends[1].1 - ends[0].1 + slant_x * ends[1].1,
        ends[3].1 - ends[0].1 + slant_y * ends[3].1,
        ends[0].1,
        slant_x,
        slant_y,
        1.0,
    ];
    // The way back is the matrix of cofactors; its scale falls out when dividing by the depth.
    let minor =
        |first: usize, second: usize, third: usize, last: usize| out[first] * out[last] - out[second] * out[third];
    let whole = out[0] * minor(4, 5, 7, 8) - out[1] * minor(3, 5, 6, 8) + out[2] * minor(3, 4, 6, 7);
    if whole.abs() < 1.0e-12 {
        return None;
    }
    let back = [
        minor(4, 5, 7, 8),
        -minor(1, 2, 7, 8),
        minor(1, 2, 4, 5),
        -minor(3, 5, 6, 8),
        minor(0, 2, 6, 8),
        -minor(0, 2, 3, 5),
        minor(3, 4, 6, 7),
        -minor(0, 1, 6, 7),
        minor(0, 1, 3, 4),
    ]
    .map(|part| part / whole);
    let low = ends
        .iter()
        .fold((f64::MAX, f64::MAX), |low, end| (low.0.min(end.0), low.1.min(end.1)));
    let high = ends
        .iter()
        .fold((f64::MIN, f64::MIN), |high, end| (high.0.max(end.0), high.1.max(end.1)));
    let around = Rect::new(low.0, low.1, high.0 - low.0, high.1 - low.1);
    Some(Warp::Corners { back, around })
}

/// A picture made larger or smaller with sharp edges.
pub(super) struct Resized {
    pub(super) input: Arc<Recipe>,
    /// Across and up.
    pub(super) scale: (f64, f64),
}

/// How many humps of the wave Lanczos looks at.
const HUMPS: f64 = 3.0;

fn wave(place: f64) -> f64 {
    if place == 0.0 {
        return 1.0;
    }
    let turn = place * std::f64::consts::PI;
    turn.sin() / turn
}

/// The input pixels that make up the output pixel with its middle at `place`, with weights.
fn looks(place: f64, scale: f64) -> Vec<(i64, f32)> {
    let middle = place / scale;
    let wide = (1.0 / scale).max(1.0);
    let first = (middle - HUMPS * wide).floor() as i64;
    let last = (middle + HUMPS * wide).ceil() as i64;
    let all: Vec<(i64, f64)> = (first..=last)
        .map(|at| (at, (at as f64 + 0.5 - middle) / wide))
        .filter(|(_, off)| off.abs() < HUMPS)
        .map(|(at, off)| (at, wave(off) * wave(off / HUMPS)))
        .collect();
    let whole: f64 = all.iter().map(|look| look.1).sum();
    all.into_iter()
        .map(|(at, weight)| (at, (weight / whole) as f32))
        .collect()
}

fn weighed(looks: &[(i64, f32)], pixel: impl Fn(i64) -> [f32; 4]) -> [f32; 4] {
    let mut sum = [0.0; 4];
    for (at, weight) in looks {
        for (total, part) in sum.iter_mut().zip(pixel(*at)) {
            *total += part * weight;
        }
    }
    sum
}

impl Effect for Resized {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_endless(whole) || is_empty(whole) {
            return whole;
        }
        let (left, bottom) = (whole.origin.x * self.scale.0, whole.origin.y * self.scale.1);
        let (right, top) = (
            left + whole.size.width * self.scale.0,
            bottom + whole.size.height * self.scale.1,
        );
        let (x, y) = (left.floor(), bottom.floor());
        Rect::new(x, y, (right - 1.0e-6).ceil() - x, (top - 1.0e-6).ceil() - y)
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        if inside.width == 0 || inside.height == 0 {
            return Raster::new(area);
        }
        let columns: Vec<_> = (inside.x..inside.right())
            .map(|x| looks(x as f64 + 0.5, self.scale.0))
            .collect();
        let rows: Vec<_> = (inside.y..inside.top())
            .map(|y| looks(y as f64 + 0.5, self.scale.1))
            .collect();
        let ends = |all: &[Vec<(i64, f32)>]| {
            let first = all.first().and_then(|look| look.first()).map_or(0, |look| look.0);
            let last = all.last().and_then(|look| look.last()).map_or(0, |look| look.0);
            (first, last + 1)
        };
        let ((left, right), (bottom, top)) = (ends(&columns), ends(&rows));
        let source = Recipe::Clamped(self.input.clone()).render(Area::from_edges(left, bottom, right, top), linear)?;
        let across = Area::from_edges(inside.x, bottom, inside.right(), top);
        let wide = painted(across, endless(), |x, y| {
            weighed(&columns[(x - inside.x) as usize], |at| source.get(at, y))
        })?;
        painted(area, extent, |x, y| {
            held(weighed(&rows[(y - inside.y) as usize], |at| wide.get(x, at)))
        })
    }
}
