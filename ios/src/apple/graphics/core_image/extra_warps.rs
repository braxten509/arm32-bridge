//! Spatial warps, displacements, generators, and transitions for Core Image's extra filters.
//!
//! Used by `super::extra_filters::build_extra`. Uses `super::{code128, effect, qr_code, raster,
//! recipe}` and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: numeric bounds helpers, `ExtraWarpKind` and `ExtraWarp`, `Displacement`,
//! `StarGenerator`, `QrCodeGenerator`, `Code128Generator`, and `ExtraTransition`.

use std::f64::consts::TAU;
use std::sync::Arc;

use super::code128::encode_code128;
use super::effect::{eased, luma_of, mixed, painted, Effect};
use super::qr_code::{encode_qr, CorrectionLevel, QrSymbol};
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, endless, grown, is_empty, is_endless, premultiplied_color, union, Recipe};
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
        corners: [(f64, f64); 4],
        size: (f64, f64),
    },
    PerspectiveTile {
        corners: [(f64, f64); 4],
    },
    Kaleidoscope {
        count: f64,
        center: (f64, f64),
        angle: f64,
    },
    Fourfold {
        center: (f64, f64),
        angle: f64,
        width: f64,
        acute: f64,
        reflected: bool,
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
                if !dist.is_finite() || dist >= radius || radius <= 0.0 {
                    return Some((x, y));
                }
                let share = (radius - dist) / radius;
                let (sine, cosine) = (angle * share * share).sin_cos();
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
            ExtraWarpKind::PerspectiveCorrection { corners, size } => {
                let (across, down) = (x / size.0.max(1.0), y / size.1.max(1.0));
                if !(0.0..=1.0).contains(&across) || !(0.0..=1.0).contains(&down) {
                    return None;
                }
                let [top_left, top_right, bottom_right, bottom_left] = corners;
                let bottom_x = bottom_left.0 + (bottom_right.0 - bottom_left.0) * across;
                let bottom_y = bottom_left.1 + (bottom_right.1 - bottom_left.1) * across;
                let top_x = top_left.0 + (top_right.0 - top_left.0) * across;
                let top_y = top_left.1 + (top_right.1 - top_left.1) * across;
                Some((
                    bottom_x + (top_x - bottom_x) * down,
                    bottom_y + (top_y - bottom_y) * down,
                ))
            }
            ExtraWarpKind::PerspectiveTile { corners } => {
                let [top_left, _, bottom_right, bottom_left] = corners;
                let span_x = finite_clamped((bottom_right.0 - bottom_left.0).abs(), 1.0, MAX_WARP_SPAN, 1.0);
                let span_y = finite_clamped((top_left.1 - bottom_left.1).abs(), 1.0, MAX_WARP_SPAN, 1.0);
                let across = ((x - bottom_left.0) / span_x).rem_euclid(1.0);
                let down = ((y - bottom_left.1) / span_y).rem_euclid(1.0);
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
                let slice = TAU / finite_clamped(count, 1.0, 64.0, 6.0);
                let mut theta = (dy.atan2(dx) - angle).rem_euclid(slice * 2.0);
                if theta > slice {
                    theta = slice * 2.0 - theta;
                }
                let (sine, cosine) = (theta + angle).sin_cos();
                Some((center.0 + dist * cosine, center.1 + dist * sine))
            }
            ExtraWarpKind::Fourfold {
                center,
                angle,
                width,
                acute,
                reflected,
            } => {
                let safe_width = finite_clamped(width, 1.0, MAX_WARP_SPAN, 100.0);
                let (dx, dy) = (x - center.0, y - center.1);
                let (sine, cosine) = (-angle).sin_cos();
                let (rot_x, rot_y) = (dx * cosine - dy * sine, dx * sine + dy * cosine);
                let fold = |coord: f64| {
                    let cell = (coord / safe_width).rem_euclid(2.0);
                    if reflected && cell > 1.0 {
                        (2.0 - cell) * safe_width
                    } else {
                        (cell % 1.0) * safe_width
                    }
                };
                let (fold_x, fold_y) = (fold(rot_x), fold(rot_y));
                let shear = acute.cos() * 0.25;
                let span_x = whole.size.width.max(1.0);
                let span_y = whole.size.height.max(1.0);
                Some((
                    whole.origin.x + ((fold_x + fold_y * shear).rem_euclid(span_x)),
                    whole.origin.y + (fold_y.rem_euclid(span_y)),
                ))
            }
            ExtraWarpKind::Hexagonal { center, scale } => {
                let safe_scale = finite_clamped(scale, 1.0, MAX_CELL_RADIUS, 8.0);
                let (dx, dy) = ((x - center.0) / safe_scale, (y - center.1) / safe_scale);
                let row = (dy / 0.866_025_4).round();
                let shift = if row.rem_euclid(2.0) >= 1.0 { 0.5 } else { 0.0 };
                let col = (dx - shift).round();
                let hex_x = center.0 + (col + shift) * safe_scale;
                let hex_y = center.1 + row * 0.866_025_4 * safe_scale;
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
            | ExtraWarpKind::PerspectiveTile { .. }
            | ExtraWarpKind::Fourfold { .. } => endless(),
            ExtraWarpKind::PerspectiveCorrection { size, .. } => Rect::new(
                0.0,
                0.0,
                finite_clamped(size.0, 1.0, MAX_WARP_SPAN, 1.0),
                finite_clamped(size.1, 1.0, MAX_WARP_SPAN, 1.0),
            ),
            ExtraWarpKind::Kaleidoscope { .. } => grown(whole, 2.0),
            ExtraWarpKind::Hexagonal { scale, .. } => {
                grown(whole, finite_clamped(scale, 1.0, MAX_CELL_RADIUS, 8.0).ceil())
            }
            ExtraWarpKind::Voronoi { radius, .. } => {
                grown(whole, (finite_clamped(radius, 1.0, MAX_CELL_RADIUS, 20.0) * 1.8).ceil())
            }
            ExtraWarpKind::Vortex { .. } => whole,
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
        let source = self.input.render(needed, linear)?;
        let extent = self.extent();
        painted(area, extent, |x, y| {
            match self.sample_point(x as f64 + 0.5, y as f64 + 0.5, whole) {
                Some((sx, sy)) => source.sample(sx, sy),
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

/// Core Image `CIQRCodeGenerator` backed by the ISO/IEC 18004 encoder (`super::qr_code`).
pub(super) struct QrCodeGenerator {
    symbol: QrSymbol,
}

impl QrCodeGenerator {
    pub(super) fn new(message: &[u8], correction: &str) -> Option<Self> {
        let level = CorrectionLevel::from_text(correction);
        let symbol = encode_qr(message, level)?;
        Some(Self { symbol })
    }
}

impl Effect for QrCodeGenerator {
    fn extent(&self) -> Rect {
        // Apple's `CIQRCodeGenerator` surrounds the symbol with a 1-module white quiet zone.
        let side = (self.symbol.side + 2) as f64;
        Rect::new(0.0, 0.0, side, side)
    }

    fn render(&self, area: Area, _linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let side = self.symbol.side as i64;
        painted(area, extent, |x, y| {
            let col = x - 1;
            let row = side - y;
            let dark = if (0..side).contains(&col) && (0..side).contains(&row) {
                self.symbol.dark[row as usize * self.symbol.side + col as usize]
            } else {
                false
            };
            if dark {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            }
        })
    }
}

/// Core Image `CICode128BarcodeGenerator` backed by the ISO/IEC 15417 encoder (`super::code128`).
pub(super) struct Code128Generator {
    modules: Vec<bool>,
    quiet: usize,
    height: usize,
}

impl Code128Generator {
    pub(super) fn new(message: &[u8], quiet: usize, height: usize) -> Option<Self> {
        let modules = encode_code128(message);
        let total_width = quiet.checked_mul(2)?.checked_add(modules.len())?;
        if total_width == 0 || total_width > 16384 || height == 0 {
            return None;
        }
        Some(Self { modules, quiet, height })
    }
}

impl Effect for Code128Generator {
    fn extent(&self) -> Rect {
        let width = self.quiet * 2 + self.modules.len();
        Rect::new(0.0, 0.0, width as f64, self.height as f64)
    }

    fn render(&self, area: Area, _linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let quiet = self.quiet as i64;
        painted(area, extent, |x, _y| {
            let dark = x
                .checked_sub(quiet)
                .and_then(|offset| usize::try_from(offset).ok())
                .and_then(|index| self.modules.get(index).copied())
                .unwrap_or(false);
            if dark {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            }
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
    pub(super) color: [f64; 4],
    pub(super) kind: String,
}

impl Effect for ExtraTransition {
    fn extent(&self) -> Rect {
        union(self.from.extent(), self.to.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let from = self.from.render(area, linear)?;
        let to = self.to.render(area, linear)?;
        let mask = match &self.mask {
            Some(recipe) => Some(recipe.render(area, linear)?),
            None => None,
        };
        let flash = premultiplied_color(self.color, linear);
        let safe_width = finite_clamped(self.width, 1.0, MAX_WARP_SPAN, 30.0);
        let safe_angle = finite_clamped(self.angle, -1.0e6, 1.0e6, 0.0);
        let safe_time = if self.time.is_finite() {
            self.time.clamp(0.0, 1.0)
        } else {
            0.0
        };
        painted(area, self.extent(), |x, y| {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let share = match self.kind.as_str() {
                "CIDisintegrateWithMaskTransition" => {
                    let level = mask.as_ref().map_or(0.5, |raster| luma_of(raster.get(x, y)));
                    ((safe_time - level) * 8.0 + 0.5).clamp(0.0, 1.0)
                }
                "CIRippleTransition" => {
                    let dist = (px - self.center.0).hypot(py - self.center.1);
                    let wave = (dist / safe_width - f64::from(safe_time) * 4.0).clamp(-1.0, 1.0);
                    eased(0.5 - wave * 0.5) as f32
                }
                "CIModTransition" => {
                    let dist = (px - self.center.0).hypot(py - self.center.1);
                    let edge = f64::from(safe_time) * safe_width * 2.0;
                    eased((edge - dist) / 20.0 + 0.5) as f32
                }
                "CIFlashTransition" => {
                    let base = mixed(from.get(x, y), to.get(x, y), safe_time);
                    let pulse = (1.0 - (safe_time - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                    return mixed(base, flash, pulse * 0.7);
                }
                _ => {
                    let (sine, cosine) = safe_angle.sin_cos();
                    let span = (self.extent().size.width.hypot(self.extent().size.height)).max(1.0);
                    let along = (px - self.extent().origin.x) * cosine + (py - self.extent().origin.y) * sine;
                    let edge = f64::from(safe_time) * (span + safe_width) - safe_width * 0.5;
                    eased((edge - along) / safe_width + 0.5) as f32
                }
            };
            mixed(from.get(x, y), to.get(x, y), share)
        })
    }
}
