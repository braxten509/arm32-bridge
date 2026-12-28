//! Spatial warps, displacements, generators, and transitions for Core Image's extra filters.
//!
//! Used by `super::extra_filters::build_extra`. Uses `super::{effect, raster,
//! recipe}` and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: numeric bounds helpers, `ExtraWarpKind` and `ExtraWarp`, `Displacement`,
//! `StarGenerator`, and `ExtraTransition`.

use std::f64::consts::PI;
use std::sync::Arc;

use super::effect::{eased, luma_of, mixed, painted, Effect};
use super::raster::{Area, Raster};
use super::recipe::{
    area_within, covering, endless, grown, is_empty, is_endless, linear_premultiplied, premultiplied_color, union,
    Recipe,
};
use crate::apple::graphics::geometry::Rect;

const MAX_DISPLACEMENT_SCALE: f64 = 4096.0;
const MAX_WARP_SPAN: f64 = 16384.0;
const MAX_CELL_RADIUS: f64 = 4096.0;

pub(super) fn finite_clamped(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

pub(super) fn finite_point(point: (f64, f64)) -> (f64, f64) {
    (
        finite_clamped(point.0, -1.0e6, 1.0e6, 0.0),
        finite_clamped(point.1, -1.0e6, 1.0e6, 0.0),
    )
}

/// Forward projective matrix from unit square `[0, 1]^2` to `[bottom_left, bottom_right, top_right, top_left]`.
pub(super) fn unit_to_quad([top_left, top_right, bottom_right, bottom_left]: [(f64, f64); 4]) -> Option<[f64; 9]> {
    let ends = [bottom_left, bottom_right, top_right, top_left];
    let bend = |part: fn((f64, f64)) -> f64| part(ends[0]) - part(ends[1]) + part(ends[2]) - part(ends[3]);
    let (bend_x, bend_y) = (bend(|end| end.0), bend(|end| end.1));
    let (one_x, one_y) = (ends[1].0 - ends[2].0, ends[1].1 - ends[2].1);
    let (two_x, two_y) = (ends[3].0 - ends[2].0, ends[3].1 - ends[2].1);
    let size = one_x * two_y - two_x * one_y;
    if size.abs() < 1.0e-9 {
        return None;
    }
    let slant_x = (bend_x * two_y - two_x * bend_y) / size;
    let slant_y = (one_x * bend_y - bend_x * one_y) / size;
    Some([
        ends[1].0 - ends[0].0 + slant_x * ends[1].0,
        ends[3].0 - ends[0].0 + slant_y * ends[3].0,
        ends[0].0,
        ends[1].1 - ends[0].1 + slant_x * ends[1].1,
        ends[3].1 - ends[0].1 + slant_y * ends[3].1,
        ends[0].1,
        slant_x,
        slant_y,
        1.0,
    ])
}

/// Inverse of a 3x3 projective matrix.
pub(super) fn invert_projective(matrix: [f64; 9]) -> Option<[f64; 9]> {
    let minor = |first: usize, second: usize, third: usize, last: usize| {
        matrix[first] * matrix[last] - matrix[second] * matrix[third]
    };
    let det = matrix[0] * minor(4, 5, 7, 8) - matrix[1] * minor(3, 5, 6, 8) + matrix[2] * minor(3, 4, 6, 7);
    if det.abs() < 1.0e-12 {
        return None;
    }
    Some(
        [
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
        .map(|entry| entry / det),
    )
}

pub(super) enum ExtraWarpKind {
    CircleSplash {
        center: (f64, f64),
        radius: f64,
    },
    Vortex {
        center: (f64, f64),
        radius: f64,
        angle: f64,
    },
    LightTunnel {
        center: (f64, f64),
        rotation: f64,
        radius: f64,
    },
    PerspectiveCorrection {
        forward: [f64; 9],
        size: (f64, f64),
    },
    PerspectiveTile {
        inverse: [f64; 9],
    },
    Kaleidoscope {
        count: f64,
        center: (f64, f64),
        angle: f64,
    },
    Hexagonal {
        center: (f64, f64),
        scale: f64,
    },
    Voronoi {
        center: (f64, f64),
        radius: f64,
        dots: bool,
    },
}

pub(super) struct ExtraWarp {
    pub(super) input: Arc<Recipe>,
    pub(super) kind: ExtraWarpKind,
}

fn cell_hash(cell_x: i64, cell_y: i64) -> (f64, f64) {
    let mut hash =
        (cell_x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (cell_y as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0x94D0_49BB_1331_11EB);
    let offset_x = ((hash & 0xffff) as f64) / 65536.0;
    let offset_y = (((hash >> 16) & 0xffff) as f64) / 65536.0;
    (offset_x, offset_y)
}

impl ExtraWarp {
    fn sample_point(&self, x: f64, y: f64, whole: Rect) -> Option<(f64, f64)> {
        let point = match self.kind {
            ExtraWarpKind::CircleSplash { center, radius } => {
                let (dx, dy) = (x - center.0, y - center.1);
                let dist = dx.hypot(dy);
                if !dist.is_finite() || dist <= radius || dist <= 0.0 {
                    Some((x, y))
                } else {
                    Some((center.0 + dx * radius / dist, center.1 + dy * radius / dist))
                }
            }
            ExtraWarpKind::Vortex { center, radius, angle } => {
                let (dx, dy) = (x - center.0, y - center.1);
                let dist = dx.hypot(dy);
                if !dist.is_finite() || dist >= radius || dist <= 1.0e-4 || radius <= 0.0 {
                    return Some((x, y));
                }
                let share = (radius - dist) / radius;
                let (sine, cosine) = (-angle * share * share / dist).sin_cos();
                Some((center.0 + dx * cosine - dy * sine, center.1 + dx * sine + dy * cosine))
            }
            ExtraWarpKind::LightTunnel {
                center,
                rotation,
                radius,
            } => {
                let (dx, dy) = (x - center.0, y - center.1);
                let dist = dx.hypot(dy);
                if !dist.is_finite() {
                    return Some((x, y));
                }
                let use_dist = dist.min(radius);
                let theta = dy.atan2(dx) + rotation;
                let (sine, cosine) = theta.sin_cos();
                Some((center.0 + use_dist * cosine, center.1 + use_dist * sine))
            }
            ExtraWarpKind::PerspectiveCorrection { forward, size } => {
                let (across, down) = (x / size.0.max(1.0), y / size.1.max(1.0));
                if !(0.0..=1.0).contains(&across) || !(0.0..=1.0).contains(&down) {
                    return None;
                }
                let depth = forward[6] * across + forward[7] * down + forward[8];
                (depth.abs() > 1.0e-9).then(|| {
                    (
                        (forward[0] * across + forward[1] * down + forward[2]) / depth,
                        (forward[3] * across + forward[4] * down + forward[5]) / depth,
                    )
                })
            }
            ExtraWarpKind::PerspectiveTile { inverse } => {
                let depth = inverse[6] * x + inverse[7] * y + inverse[8];
                if depth.abs() <= 1.0e-9 {
                    return None;
                }
                let across = ((inverse[0] * x + inverse[1] * y + inverse[2]) / depth).rem_euclid(1.0);
                let down = ((inverse[3] * x + inverse[4] * y + inverse[5]) / depth).rem_euclid(1.0);
                Some((
                    whole.origin.x + across * whole.size.width,
                    whole.origin.y + down * whole.size.height,
                ))
            }
            ExtraWarpKind::Kaleidoscope { count, center, angle } => {
                let (dx, dy) = (x - center.0, y - center.1);
                let dist = dx.hypot(dy);
                if !dist.is_finite() {
                    return Some((x, y));
                }
                let slice = PI / finite_clamped(count, 1.0, 64.0, 6.0);
                let mut theta = (dy.atan2(dx) - angle).rem_euclid(slice * 2.0);
                if theta > slice {
                    theta = slice * 2.0 - theta;
                }
                let (sine, cosine) = (theta + angle).sin_cos();
                Some((center.0 + dist * cosine, center.1 + dist * sine))
            }
            ExtraWarpKind::Hexagonal { center, scale } => {
                let safe_scale = finite_clamped(scale, 1.0, MAX_CELL_RADIUS, 8.0);
                let (dx, dy) = ((x - center.0) / safe_scale, (y - center.1) / safe_scale);
                let row = (dy / 0.866_025_4).round();
                let shift = if row.rem_euclid(2.0) >= 1.0 { 0.5 } else { 0.0 };
                let col = (dx - shift).round();
                let mut hex_x = center.0 + (col + shift) * safe_scale;
                let mut hex_y = center.1 + row * 0.866_025_4 * safe_scale;
                if !is_endless(whole)
                    && x >= whole.origin.x
                    && x <= whole.origin.x + whole.size.width
                    && y >= whole.origin.y
                    && y <= whole.origin.y + whole.size.height
                {
                    hex_x = hex_x.clamp(whole.origin.x + 0.5, whole.origin.x + whole.size.width - 0.5);
                    hex_y = hex_y.clamp(whole.origin.y + 0.5, whole.origin.y + whole.size.height - 0.5);
                }
                Some((hex_x, hex_y))
            }
            ExtraWarpKind::Voronoi { center, radius, dots } => {
                let safe_radius = finite_clamped(radius, 1.0, MAX_CELL_RADIUS, 20.0);
                let (grid_x, grid_y) = ((x - center.0) / safe_radius, (y - center.1) / safe_radius);
                if !grid_x.is_finite() || !grid_y.is_finite() {
                    return Some((x, y));
                }
                let cell_x = grid_x.floor().clamp(-1.0e9, 1.0e9) as i64;
                let cell_y = grid_y.floor().clamp(-1.0e9, 1.0e9) as i64;
                let (mut best_dist, mut best_point) = (f64::MAX, (x, y));
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let (Some(near_x), Some(near_y)) = (cell_x.checked_add(dx), cell_y.checked_add(dy)) else {
                            continue;
                        };
                        let (offset_x, offset_y) = cell_hash(near_x, near_y);
                        let px = center.0 + (near_x as f64 + offset_x) * safe_radius;
                        let py = center.1 + (near_y as f64 + offset_y) * safe_radius;
                        let dist = (x - px).hypot(y - py);
                        if dist < best_dist {
                            best_dist = dist;
                            best_point = (px, py);
                        }
                    }
                }
                if dots && best_dist > safe_radius * 0.45 {
                    return None;
                }
                Some(best_point)
            }
        }?;
        (point.0.is_finite() && point.1.is_finite()).then_some(point)
    }
}

impl Effect for ExtraWarp {
    fn extent(&self) -> Rect {
        let whole = self.input.extent();
        if is_empty(whole) {
            return Rect::default();
        }
        match self.kind {
            ExtraWarpKind::CircleSplash { .. }
            | ExtraWarpKind::LightTunnel { .. }
            | ExtraWarpKind::PerspectiveTile { .. } => endless(),
            ExtraWarpKind::PerspectiveCorrection { size, .. } => {
                if size.0 <= 0.0 || size.1 <= 0.0 {
                    Rect::new(f64::INFINITY, f64::INFINITY, 0.0, 0.0)
                } else {
                    Rect::new(
                        0.0,
                        0.0,
                        finite_clamped(size.0, 1.0, MAX_WARP_SPAN, 1.0),
                        finite_clamped(size.1, 1.0, MAX_WARP_SPAN, 1.0),
                    )
                }
            }
            ExtraWarpKind::Kaleidoscope { count, center, .. } => {
                if is_endless(whole) {
                    endless()
                } else {
                    let safe_count = finite_clamped(count, 1.0, 64.0, 6.0);
                    let max_dx = (whole.origin.x - center.0)
                        .abs()
                        .max((whole.origin.x + whole.size.width - center.0).abs());
                    let max_dy = (whole.origin.y - center.1)
                        .abs()
                        .max((whole.origin.y + whole.size.height - center.1).abs());
                    let reach = (max_dx.max(max_dy) / (PI / safe_count).cos().max(0.2)).ceil();
                    Rect::new(center.0 - reach, center.1 - reach, reach * 2.0, reach * 2.0)
                }
            }
            ExtraWarpKind::Hexagonal { scale, .. } => {
                grown(whole, finite_clamped(scale, 1.0, MAX_CELL_RADIUS, 8.0).ceil())
            }
            ExtraWarpKind::Voronoi { radius, .. } => {
                grown(whole, (finite_clamped(radius, 1.0, MAX_CELL_RADIUS, 20.0) * 1.5).ceil())
            }
            ExtraWarpKind::Vortex { center, radius, .. } => {
                let reach = radius.max(0.0);
                union(
                    whole,
                    Rect::new(center.0 - reach, center.1 - reach, reach * 2.0, reach * 2.0),
                )
            }
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_empty(whole) {
            return Raster::new(area);
        }
        let needed = if is_endless(whole) {
            area
        } else {
            covering(grown(whole, 1.0))
        };
        let is_picture = matches!(*self.input, Recipe::Bitmap(_));
        let source = self.input.render(needed, linear && !is_picture)?;
        let extent = self.extent();
        painted(area, extent, |x, y| {
            match self.sample_point(x as f64 + 0.5, y as f64 + 0.5, whole) {
                Some((sx, sy)) => {
                    let pixel = source.sample(sx, sy);
                    if linear && is_picture {
                        linear_premultiplied(pixel)
                    } else {
                        pixel
                    }
                }
                None => [0.0; 4],
            }
        })
    }
}

pub(super) struct Displacement {
    pub(super) input: Arc<Recipe>,
    pub(super) map: Arc<Recipe>,
    pub(super) scale: f64,
}

impl Effect for Displacement {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        let safe_scale = finite_clamped(self.scale, -MAX_DISPLACEMENT_SCALE, MAX_DISPLACEMENT_SCALE, 0.0);
        let reach = (safe_scale.abs().ceil() as i64).saturating_add(1);
        let source_area = if is_endless(extent) {
            inside.grown(reach)
        } else {
            area_within(inside.grown(reach), extent)
        };
        let source = self.input.render(source_area, linear)?;
        let map = self.map.render(inside, false)?;
        painted(area, extent, |x, y| {
            let offset = map.get(x, y);
            let sx = x as f64 + 0.5 + (f64::from(offset[0]) - 0.5) * safe_scale;
            let sy = y as f64 + 0.5 + (f64::from(offset[1]) - 0.5) * safe_scale;
            if sx.is_finite() && sy.is_finite() {
                source.sample(sx, sy)
            } else {
                [0.0; 4]
            }
        })
    }
}

pub(super) struct StarGenerator {
    pub(super) center: (f64, f64),
    pub(super) color: [f64; 4],
    pub(super) radius: f64,
    pub(super) scale: f64,
    pub(super) angle: f64,
    pub(super) strength: f64,
    pub(super) sunbeams: bool,
}

impl Effect for StarGenerator {
    fn extent(&self) -> Rect {
        if self.sunbeams {
            let radius = finite_clamped(self.radius, 1.0, MAX_CELL_RADIUS, 40.0);
            let scale = finite_clamped(self.scale, 1.0, 64.0, 2.58);
            let span = (radius * scale).ceil().min(MAX_WARP_SPAN);
            Rect::new(self.center.0 - span, self.center.1 - span, span * 2.0, span * 2.0)
        } else {
            endless()
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let tint = premultiplied_color(self.color, linear);
        let extent = self.extent();
        let radius = finite_clamped(self.radius, 1.0, MAX_CELL_RADIUS, 40.0);
        let scale = finite_clamped(self.scale, 1.0, 64.0, 15.0);
        let strength = finite_clamped(self.strength, 0.01, MAX_CELL_RADIUS, 0.5);
        let angle = finite_clamped(self.angle, -1.0e6, 1.0e6, 0.0);
        painted(area, extent, |x, y| {
            let (dx, dy) = (x as f64 + 0.5 - self.center.0, y as f64 + 0.5 - self.center.1);
            let dist = dx.hypot(dy);
            let glow = if self.sunbeams {
                let outer = (radius * scale).max(1.0);
                let rays = ((dy.atan2(dx) * 12.0 + angle).sin() * 0.5 + 0.5) * strength;
                ((1.0 - dist / outer).clamp(0.0, 1.0) * (1.0 - strength + rays)) as f32
            } else {
                let core = (radius / (dist + radius * 0.5)).powi(2);
                let (sine, cosine) = (-angle).sin_cos();
                let (rot_x, rot_y) = (dx * cosine - dy * sine, dx * sine + dy * cosine);
                let cross = (1.0 / (1.0 + (rot_x.abs() / strength).powi(2)))
                    .max(1.0 / (1.0 + (rot_y.abs() / strength).powi(2)))
                    * (1.0 - dist / (radius * scale).max(1.0)).clamp(0.0, 1.0);
                (core + cross * 0.5).clamp(0.0, 1.0) as f32
            };
            [tint[0] * glow, tint[1] * glow, tint[2] * glow, glow]
        })
    }
}

pub(super) struct ExtraTransition {
    pub(super) from: Arc<Recipe>,
    pub(super) to: Arc<Recipe>,
    pub(super) mask: Option<Arc<Recipe>>,
    pub(super) time: f32,
    pub(super) center: (f64, f64),
    pub(super) angle: f64,
    pub(super) width: f64,
    pub(super) radius: f64,
    pub(super) scale: f64,
    pub(super) bar_offset: f64,
    pub(super) fade_threshold: f64,
    pub(super) opacity: f64,
    pub(super) shadow_density: f64,
    pub(super) color: [f64; 4],
    pub(super) kind: String,
}

impl Effect for ExtraTransition {
    fn extent(&self) -> Rect {
        union(self.from.extent(), self.to.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let safe_time = if self.time.is_finite() {
            self.time.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if safe_time <= 0.0 {
            return self.from.render(area, linear);
        }
        if safe_time >= 1.0 {
            return self.to.render(area, linear);
        }
        let extent = self.extent();
        let from_area = if is_endless(extent) {
            area
        } else {
            covering(grown(self.from.extent(), 1.0))
        };
        let from = self.from.render(from_area, linear)?;
        let to = self.to.render(area, linear)?;
        let mask = match &self.mask {
            Some(recipe) => Some(recipe.render(area, linear)?),
            None => None,
        };
        let flash = premultiplied_color(self.color, linear);
        let safe_width = finite_clamped(self.width, 1.0, MAX_WARP_SPAN, 30.0);
        let safe_angle = finite_clamped(self.angle, -1.0e6, 1.0e6, 0.0);
        let safe_radius = finite_clamped(self.radius, 1.0, MAX_WARP_SPAN, 150.0);
        let safe_scale = finite_clamped(self.scale, 0.0, MAX_WARP_SPAN, 50.0);
        let safe_fade = finite_clamped(self.fade_threshold, 0.05, 0.99, 0.85) as f32;
        painted(area, extent, |x, y| {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            match self.kind.as_str() {
                "CIDisintegrateWithMaskTransition" => {
                    let level = mask.as_ref().map_or(0.5, |raster| luma_of(raster.get(x, y)));
                    if level < safe_time {
                        let shade = (1.0 - self.shadow_density.clamp(0.0, 1.0) as f32 * 0.23).clamp(0.0, 1.0);
                        let base = to.get(x, y);
                        [base[0] * shade, base[1] * shade, base[2] * shade, base[3]]
                    } else {
                        let base = from.get(x, y);
                        let lift = 1.10f32;
                        let alpha = base[3];
                        [
                            (base[0] * lift).min(alpha),
                            (base[1] * lift).min(alpha),
                            (base[2] * lift).min(alpha),
                            alpha,
                        ]
                    }
                }
                "CIRippleTransition" => {
                    let (dx, dy) = (px - self.center.0, py - self.center.1);
                    let dist = dx.hypot(dy).max(1.0e-4);
                    let wave = (dist / safe_width - f64::from(safe_time) * 4.0) * PI;
                    let shift = safe_scale * wave.cos() * f64::from(1.0 - (safe_time - 0.5).abs() * 2.0);
                    let (sx, sy) = (px + dx / dist * shift, py + dy / dist * shift);
                    let share = eased((f64::from(safe_time) * 2.0 - dist / safe_width * 0.25).clamp(0.0, 1.0)) as f32;
                    mixed(from.sample(sx, sy), to.sample(sx, sy), share)
                }
                "CIModTransition" => {
                    let dist = (px - self.center.0).hypot(py - self.center.1);
                    let edge = f64::from(safe_time) * safe_radius;
                    let share = eased((edge - dist) / 20.0 + 0.5) as f32;
                    mixed(from.get(x, y), to.get(x, y), share)
                }
                "CIFlashTransition" => {
                    if safe_time <= safe_fade * 0.5 {
                        from.get(x, y)
                    } else if safe_time <= safe_fade {
                        let pulse = ((safe_time - safe_fade * 0.5) / (safe_fade * 0.5)).clamp(0.0, 1.0);
                        mixed(from.get(x, y), flash, pulse)
                    } else {
                        let fade = ((safe_time - safe_fade) / (1.0 - safe_fade).max(1.0e-4)).clamp(0.0, 1.0);
                        mixed(flash, to.get(x, y), fade)
                    }
                }
                "CIBarsSwipeTransition" => {
                    let (sine, cosine) = safe_angle.sin_cos();
                    let along = (px - extent.origin.x) * (-sine) + (py - extent.origin.y) * cosine;
                    let across = (px - extent.origin.x) * cosine + (py - extent.origin.y) * sine;
                    let bar_index = (across / safe_width).floor();
                    let span = if sine.abs() > cosine.abs() {
                        extent.size.width
                    } else {
                        extent.size.height
                    };
                    let slide = (span + self.bar_offset * 0.2) * f64::from(safe_time)
                        + bar_index.rem_euclid(2.0) * self.bar_offset * f64::from(safe_time);
                    let moved = along - slide;
                    let sx = px - (-sine) * slide;
                    let sy = py - cosine * slide;
                    let whole = self.from.extent();
                    if moved >= 0.0
                        && sx >= whole.origin.x
                        && sx <= whole.origin.x + whole.size.width
                        && sy >= whole.origin.y
                        && sy <= whole.origin.y + whole.size.height
                    {
                        from.sample(sx, sy)
                    } else {
                        to.get(x, y)
                    }
                }
                "CICopyMachineTransition" => {
                    let (sine, cosine) = safe_angle.sin_cos();
                    let span = extent.size.width.hypot(extent.size.height).max(1.0);
                    let along = (px - extent.origin.x) * cosine + (py - extent.origin.y) * sine;
                    let edge = f64::from(safe_time) * span;
                    let base = if along < edge { to.get(x, y) } else { from.get(x, y) };
                    let band = (1.0 - ((along - edge).abs() / (safe_width * 0.5).max(1.0))).clamp(0.0, 1.0) as f32;
                    let boost = band * self.opacity.clamp(0.0, 4.0) as f32;
                    let alpha = base[3].max(flash[3] * band);
                    [
                        (base[0] + flash[0] * boost).clamp(0.0, alpha),
                        (base[1] + flash[1] * boost).clamp(0.0, alpha),
                        (base[2] + flash[2] * boost).clamp(0.0, alpha),
                        alpha,
                    ]
                }
                _ => {
                    let (sine, cosine) = safe_angle.sin_cos();
                    let span = extent.size.width.hypot(extent.size.height).max(1.0);
                    let along = (px - extent.origin.x) * cosine + (py - extent.origin.y) * sine;
                    let edge = f64::from(safe_time) * (span + safe_width) - safe_width * 0.5;
                    let share = eased((edge - along) / safe_width + 0.5) as f32;
                    mixed(from.get(x, y), to.get(x, y), share)
                }
            }
        })
    }
}
