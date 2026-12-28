//! Core Image pictures made from nothing: stripes, squares, gradients, noise, a round box.
//!
//! Used by `super::more_filters`. Uses `super::{effect, raster, recipe}`. The formulas were
//! found by measuring Apple's.
//!
//! Main parts, in order: `Pattern`, how much of the first color shows where, and its `Effect`.

use super::effect::{eased, mixed, Effect};
use super::raster::{Area, Raster};
use super::recipe::{centre, endless, premultiplied_color};
use crate::apple::graphics::geometry::Rect;

pub(super) enum Pattern {
    Stripes(Bands),
    Squares(Bands),
    /// Thinning out from a point, from the first color to the second.
    Glow {
        center: (f64, f64),
        radius: f64,
        colors: [[f64; 4]; 2],
    },
    /// From one point to another, slow at both ends.
    Between {
        from: (f64, f64),
        to: (f64, f64),
        colors: [[f64; 4]; 2],
    },
    /// Every pixel a color of its own.
    Noise,
    RoundBox {
        around: Rect,
        radius: f64,
        color: [f64; 4],
    },
}

/// Bands of two colors by turns.
pub(super) struct Bands {
    pub(super) center: (f64, f64),
    pub(super) width: f64,
    pub(super) sharpness: f64,
    pub(super) colors: [[f64; 4]; 2],
}

impl Bands {
    /// How much of the second color a band shows `off` from the center: all of it in the
    /// first band, half of it where two bands meet.
    fn share(&self, off: f64) -> f64 {
        let place = (off / self.width.max(1.0e-6)).rem_euclid(2.0);
        let part = place % 1.0;
        let edge = part.min(1.0 - part);
        let soft = ((1.0 - self.sharpness) / 2.0).max(1.0e-6);
        let full = (edge / soft).min(1.0);
        if place < 1.0 {
            (1.0 + full) / 2.0
        } else {
            (1.0 - full) / 2.0
        }
    }
}

/// A scattered number for a pixel.
fn scattered(x: i64, y: i64) -> u32 {
    let mut value = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    value = (value ^ (value >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (value ^ (value >> 32)) as u32
}

impl Pattern {
    /// The two colors, and how much of the second shows at a point.
    fn share(&self, x: f64, y: f64) -> f64 {
        match self {
            Pattern::Stripes(bands) => eased(bands.share(x - bands.center.0)),
            Pattern::Squares(bands) => {
                let (across, up) = (bands.share(x - bands.center.0), bands.share(y - bands.center.1));
                eased((across - up).abs())
            }
            Pattern::Glow { center, radius, .. } => {
                let far = (x - center.0).hypot(y - center.1);
                1.0 - eased(1.0 - far / radius.max(1.0e-6))
            }
            Pattern::Between { from, to, .. } => {
                let (across, up) = (to.0 - from.0, to.1 - from.1);
                let long = across * across + up * up;
                eased(((x - from.0) * across + (y - from.1) * up) / long.max(1.0e-9))
            }
            Pattern::Noise | Pattern::RoundBox { .. } => 0.0,
        }
    }
}

impl Effect for Pattern {
    fn extent(&self) -> Rect {
        match self {
            Pattern::RoundBox { around, .. } => *around,
            Pattern::Glow { center, radius, colors } if colors[1] == [0.0; 4] => {
                let reach = radius.max(0.0);
                Rect::new(center.0 - reach, center.1 - reach, reach * 2.0, reach * 2.0)
            }
            _ => endless(),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = Raster::new(area)?;
        let ends = match self {
            Pattern::Stripes(bands) | Pattern::Squares(bands) => bands.colors,
            Pattern::Glow { colors, .. } | Pattern::Between { colors, .. } => *colors,
            Pattern::Noise => [[0.0; 4]; 2],
            Pattern::RoundBox { color, .. } => [*color; 2],
        }
        .map(|color| premultiplied_color(color, linear));
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let (x, y) = centre(area, index);
            *pixel = match self {
                Pattern::Noise => {
                    let parts = scattered(x.floor() as i64, y.floor() as i64).to_le_bytes();
                    let parts = parts.map(|part| f32::from(part) / 255.0);
                    [0, 1, 2, 3].map(|i| parts[i].min(parts[3]))
                }
                Pattern::RoundBox { around, radius, .. } => {
                    let half = (around.size.width / 2.0, around.size.height / 2.0);
                    let radius = radius.max(0.0).min(half.0.min(half.1).max(0.0));
                    let past = |place: f64, start: f64, half: f64| (place - start - half).abs() - half + radius;
                    let (across, up) = (past(x, around.origin.x, half.0), past(y, around.origin.y, half.1));
                    let far = across.max(0.0).hypot(up.max(0.0)) + across.max(up).min(0.0) - radius;
                    ends[0].map(|part| part * (0.5 - far).clamp(0.0, 1.0) as f32)
                }
                _ => mixed(ends[0], ends[1], self.share(x, y) as f32),
            };
        }
        Some(out)
    }
}
