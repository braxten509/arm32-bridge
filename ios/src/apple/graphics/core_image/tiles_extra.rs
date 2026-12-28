//! Symmetry and optical tile effects for Core Image.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_tile_extra`, `TileKind`, `TileEffect`, and the coordinate
//! folding helpers for polygonal, glide, parallelogram, triangle, kaleidoscope, and op tiles.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use super::effect::{painted, Effect};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, covering, endless, grown, is_empty, is_endless, Recipe};
use crate::apple::graphics::geometry::Rect;

const MAX_SPAN: f64 = 16_384.0;
const SQRT_3: f64 = 1.732_050_807_568_877_2;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn clamped(value: f64, low: f64, high: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

fn point_of(inputs: &dyn Inputs, key: &'static str) -> (f64, f64) {
    let values = inputs.vector(key);
    (
        clamped(values.first().copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
        clamped(values.get(1).copied().unwrap_or(0.0), -1.0e6, 1.0e6, 0.0),
    )
}

/// Builds the ten symmetry, kaleidoscope, and optical tile filters.
pub(super) fn build_tile_extra(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let input = inputs.image("inputImage")?;
    let center = point_of(inputs, "inputCenter");
    let angle = clamped(inputs.number("inputAngle"), -1.0e6, 1.0e6, 0.0);
    let width = clamped(inputs.number("inputWidth"), 1.0, MAX_SPAN, 100.0);
    match name {
        "CIFourfoldReflectedTile" => made(TileEffect {
            input,
            kind: TileKind::Fourfold {
                center,
                angle,
                width,
                acute: clamped(inputs.number("inputAcuteAngle"), 0.05, PI - 0.05, FRAC_PI_2),
                reflected: true,
            },
        }),
        "CIFourfoldTranslatedTile" => made(TileEffect {
            input,
            kind: TileKind::Fourfold {
                center,
                angle,
                width,
                acute: clamped(inputs.number("inputAcuteAngle"), 0.05, PI - 0.05, FRAC_PI_2),
                reflected: false,
            },
        }),
        "CIEightfoldReflectedTile" => made(TileEffect {
            input,
            kind: TileKind::Polygon {
                center,
                angle,
                width,
                folds: 8,
                reflected: true,
            },
        }),
        "CIFourfoldRotatedTile" => made(TileEffect {
            input,
            kind: TileKind::Polygon {
                center,
                angle,
                width,
                folds: 4,
                reflected: false,
            },
        }),
        "CISixfoldReflectedTile" => made(TileEffect {
            input,
            kind: TileKind::Polygon {
                center,
                angle,
                width,
                folds: 6,
                reflected: true,
            },
        }),
        "CISixfoldRotatedTile" => made(TileEffect {
            input,
            kind: TileKind::Polygon {
                center,
                angle,
                width,
                folds: 6,
                reflected: false,
            },
        }),
        "CITwelvefoldReflectedTile" => made(TileEffect {
            input,
            kind: TileKind::Polygon {
                center,
                angle,
                width,
                folds: 12,
                reflected: true,
            },
        }),
        "CIGlideReflectedTile" => made(TileEffect {
            input,
            kind: TileKind::Glide { center, angle, width },
        }),
        "CIParallelogramTile" => made(TileEffect {
            input,
            kind: TileKind::Parallelogram {
                center,
                angle,
                width,
                acute: clamped(inputs.number("inputAcuteAngle"), 0.05, PI - 0.05, FRAC_PI_2),
            },
        }),
        "CITriangleTile" => made(TileEffect {
            input,
            kind: TileKind::Triangle { center, angle, width },
        }),
        "CITriangleKaleidoscope" => made(TileEffect {
            input,
            kind: TileKind::TriangleKaleidoscope {
                point: point_of(inputs, "inputPoint"),
                size: clamped(inputs.number("inputSize"), 1.0, MAX_SPAN, 700.0),
                rotation: clamped(inputs.number("inputRotation"), -1.0e6, 1.0e6, 5.924_285),
                decay: clamped(inputs.number("inputDecay"), 0.0, 1.0, 0.85),
            },
        }),
        "CIOpTile" => made(TileEffect {
            input,
            kind: TileKind::OpTile {
                center,
                scale: clamped(inputs.number("inputScale"), 0.1, 100.0, 2.8),
                angle,
                width: clamped(inputs.number("inputWidth"), 1.0, MAX_SPAN, 65.0),
            },
        }),
        _ => None,
    }
}

enum TileKind {
    Fourfold {
        center: (f64, f64),
        angle: f64,
        width: f64,
        acute: f64,
        reflected: bool,
    },
    Polygon {
        center: (f64, f64),
        angle: f64,
        width: f64,
        folds: u32,
        reflected: bool,
    },
    Glide {
        center: (f64, f64),
        angle: f64,
        width: f64,
    },
    Parallelogram {
        center: (f64, f64),
        angle: f64,
        width: f64,
        acute: f64,
    },
    Triangle {
        center: (f64, f64),
        angle: f64,
        width: f64,
    },
    TriangleKaleidoscope {
        point: (f64, f64),
        size: f64,
        rotation: f64,
        decay: f64,
    },
    OpTile {
        center: (f64, f64),
        scale: f64,
        angle: f64,
        width: f64,
    },
}

struct TileEffect {
    input: Arc<Recipe>,
    kind: TileKind,
}

fn rotate(offset_x: f64, offset_y: f64, angle: f64) -> (f64, f64) {
    let (sine, cosine) = angle.sin_cos();
    (offset_x * cosine - offset_y * sine, offset_x * sine + offset_y * cosine)
}

fn mirror_fold(value: f64, period: f64) -> f64 {
    let safe_period = period.max(1.0e-6);
    let wrapped = value.rem_euclid(safe_period * 2.0);
    if wrapped > safe_period {
        safe_period * 2.0 - wrapped
    } else {
        wrapped
    }
}

impl TileEffect {
    fn map_point(&self, pixel_x: f64, pixel_y: f64) -> ((f64, f64), f32) {
        match self.kind {
            TileKind::Fourfold {
                center,
                angle,
                width,
                acute,
                reflected,
            } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let height = (width * acute.sin()).max(1.0);
                let shear = acute.cos() / acute.sin().max(1.0e-4);
                let (local_x, local_y) = if reflected {
                    let row = (rot_y / height).floor();
                    let folded_y = mirror_fold(rot_y, height);
                    let shifted_x = rot_x - row * height * shear;
                    (mirror_fold(shifted_x, width), folded_y)
                } else {
                    (rot_x.rem_euclid(width), rot_y.rem_euclid(height))
                };
                let (out_x, out_y) = rotate(local_x, local_y, angle);
                ((center.0 + out_x, center.1 + out_y), 1.0)
            }
            TileKind::Polygon {
                center,
                angle,
                width,
                folds,
                reflected,
            } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let cell_x = mirror_fold(rot_x + width * 0.5, width) - width * 0.5;
                let cell_y = mirror_fold(rot_y + width * 0.5, width) - width * 0.5;
                let radius = cell_x.hypot(cell_y);
                let sector = TAU / f64::from(folds);
                let mut theta = cell_y.atan2(cell_x).rem_euclid(TAU);
                if reflected {
                    let pair = sector * 2.0;
                    theta = theta.rem_euclid(pair);
                    if theta > sector {
                        theta = pair - theta;
                    }
                } else if folds == 6 {
                    theta = (theta + sector * 0.5).rem_euclid(sector) - sector * 0.5;
                } else {
                    theta = theta.rem_euclid(sector);
                }
                let (sine, cosine) = (theta + angle).sin_cos();
                ((center.0 + radius * cosine, center.1 + radius * sine), 1.0)
            }
            TileKind::Glide { center, angle, width } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let band_x = (rot_x / width).floor() as i64;
                let local_x = rot_x - band_x as f64 * width;
                let local_y = if band_x.rem_euclid(2) == 1 {
                    width - rot_y.rem_euclid(width)
                } else {
                    rot_y.rem_euclid(width)
                };
                let (out_x, out_y) = rotate(local_x, local_y, angle);
                ((center.0 + out_x, center.1 + out_y), 1.0)
            }
            TileKind::Parallelogram {
                center,
                angle,
                width,
                acute,
            } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let height = (width * acute.sin()).max(1.0);
                let shear = acute.cos() / acute.sin().max(1.0e-4);
                let row = (rot_y / height).floor();
                let local_y = mirror_fold(rot_y, height);
                let shifted_x = rot_x - row * height * shear;
                let local_x = mirror_fold(shifted_x, width);
                let (out_x, out_y) = rotate(local_x, local_y, angle);
                ((center.0 + out_x, center.1 + out_y), 1.0)
            }
            TileKind::Triangle { center, angle, width } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let row_height = width * SQRT_3 * 0.5;
                let row = (rot_y / row_height).floor();
                let local_y = mirror_fold(rot_y, row_height);
                let shift = if (row as i64).rem_euclid(2) != 0 {
                    width * 0.5
                } else {
                    0.0
                };
                let local_x = mirror_fold(rot_x - shift, width);
                let (out_x, out_y) = rotate(local_x, local_y, angle);
                ((center.0 + out_x, center.1 + out_y), 1.0)
            }
            TileKind::TriangleKaleidoscope {
                point,
                size,
                rotation,
                decay,
            } => {
                let (rot_x, rot_y) = rotate(pixel_x - point.0, pixel_y - point.1, -rotation);
                let row_height = size * SQRT_3 * 0.5;
                let shifted_x = rot_x + size * 0.5;
                let shifted_y = rot_y + row_height * 0.5;
                let step_x = (shifted_x / size).floor().abs();
                let step_y = (shifted_y / row_height).floor().abs();
                let fade = decay.powf((step_x + step_y).min(32.0)) as f32;
                let local_x = mirror_fold(shifted_x, size) - size * 0.5;
                let local_y = mirror_fold(shifted_y, row_height) - row_height * 0.5;
                let (out_x, out_y) = rotate(local_x, local_y, rotation);
                ((point.0 + out_x, point.1 + out_y), fade)
            }
            TileKind::OpTile {
                center,
                scale,
                angle,
                width,
            } => {
                let (rot_x, rot_y) = rotate(pixel_x - center.0, pixel_y - center.1, -angle);
                let cell_x = (rot_x / width).floor();
                let cell_y = (rot_y / width).floor();
                let local_x = rot_x - cell_x * width;
                let local_y = rot_y - cell_y * width;
                let scaled_x = cell_x * width * scale + local_x;
                let scaled_y = cell_y * width * scale + local_y;
                let (out_x, out_y) = rotate(scaled_x, scaled_y, angle);
                ((center.0 + out_x, center.1 + out_y), 1.0)
            }
        }
    }
}

impl Effect for TileEffect {
    fn extent(&self) -> Rect {
        if is_empty(self.input.extent()) {
            Rect::default()
        } else {
            endless()
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let whole = self.input.extent();
        if is_empty(whole) || area.width == 0 || area.height == 0 {
            return Raster::new(area);
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for y in area.y..area.top() {
            for x in area.x..area.right() {
                let ((sample_x, sample_y), _) = self.map_point(x as f64 + 0.5, y as f64 + 0.5);
                if sample_x.is_finite() && sample_y.is_finite() {
                    min_x = min_x.min(sample_x);
                    min_y = min_y.min(sample_y);
                    max_x = max_x.max(sample_x);
                    max_y = max_y.max(sample_y);
                }
            }
        }
        if min_x > max_x {
            return Raster::new(area);
        }
        let seen = Rect::new(min_x - 1.0, min_y - 1.0, max_x - min_x + 2.0, max_y - min_y + 2.0);
        let needed = if is_endless(whole) {
            covering(seen)
        } else {
            area_within(covering(seen), grown(whole, 1.0))
        };
        let source = self.input.render(needed, linear)?;
        painted(area, endless(), |x, y| {
            let ((sample_x, sample_y), fade) = self.map_point(x as f64 + 0.5, y as f64 + 0.5);
            let sample = source.sample(sample_x, sample_y);
            [sample[0] * fade, sample[1] * fade, sample[2] * fade, sample[3]]
        })
    }
}
