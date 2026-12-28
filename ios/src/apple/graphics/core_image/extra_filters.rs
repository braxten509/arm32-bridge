//! Implementations of the extra Core Image filters listed in `super::extra_kinds`.
//!
//! Used by `super::filter_list::build` and `super::more_filters` (`VariableBlur`). Uses
//! `super::{effect, extra_warps, raster, recipe}` and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: `build_extra`, variable masked blur, and color/stylize/halftone effects.

use std::f64::consts::TAU;
use std::sync::Arc;

use super::effect::{held, luma_of, mixed, painted, Effect};
use super::extra_warps::{
    finite_clamped, finite_point, invert_projective, unit_to_quad, Displacement, ExtraTransition, ExtraWarp,
    ExtraWarpKind, StarGenerator,
};
use super::filter_list::Inputs;
use super::raster::{Area, Raster};
use super::recipe::{area_within, grown, premultiplied_color, Recipe};
use crate::apple::graphics::geometry::Rect;

const BAYER_4X4: [f32; 16] = [
    0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0,
];

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

fn numbers<const COUNT: usize>(inputs: &dyn Inputs, key: &'static str) -> [f64; COUNT] {
    let values = inputs.vector(key);
    std::array::from_fn(|i| values.get(i).copied().unwrap_or(0.0))
}

fn point(inputs: &dyn Inputs, key: &'static str) -> (f64, f64) {
    let [x, y] = numbers(inputs, key);
    finite_point((x, y))
}

/// Builds any filter declared in `super::extra_kinds::EXTRA`.
pub(super) fn build_extra(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    match name {
        "CISunbeamsGenerator" => {
            let center = point(inputs, "inputCenter");
            let radius = finite_clamped(inputs.number("inputSunRadius"), 1.0, 4096.0, 40.0);
            let max_striation = finite_clamped(inputs.number("inputMaxStriationRadius"), 1.0, 64.0, 2.58);
            return made(StarGenerator {
                center,
                color: inputs.color("inputColor"),
                radius,
                scale: max_striation,
                angle: finite_clamped(inputs.number("inputTime"), -1.0e6, 1.0e6, 0.0),
                strength: finite_clamped(inputs.number("inputStriationStrength"), 0.0, 10.0, 0.5),
                sunbeams: true,
            });
        }
        "CIStarShineGenerator" => {
            return made(StarGenerator {
                center: point(inputs, "inputCenter"),
                color: inputs.color("inputColor"),
                radius: finite_clamped(inputs.number("inputRadius"), 1.0, 4096.0, 50.0),
                scale: finite_clamped(inputs.number("inputCrossScale"), 1.0, 64.0, 15.0),
                angle: finite_clamped(inputs.number("inputCrossAngle"), -1.0e6, 1.0e6, 0.6),
                strength: finite_clamped(inputs.number("inputCrossWidth"), 0.5, 4096.0, 2.5),
                sunbeams: false,
            });
        }
        _ => {}
    }

    let input = inputs.image("inputImage")?;
    let number = |key| inputs.number(key);
    let safe = |key, low, high, fallback| finite_clamped(number(key), low, high, fallback);
    match name {
        "CIDocumentEnhancer" => made(PixelStyle {
            input,
            mode: StyleMode::Document(number("inputAmount").clamp(0.0, 4.0) as f32),
        }),
        "CIThermal" => made(PixelStyle {
            input,
            mode: StyleMode::Thermal,
        }),
        "CIXRay" => made(PixelStyle {
            input,
            mode: StyleMode::XRay,
        }),
        "CIDither" => made(PixelStyle {
            input,
            mode: StyleMode::Dither(number("inputIntensity").clamp(0.0, 5.0) as f32),
        }),
        "CISpotColor" => {
            let slots = [
                (
                    inputs.color("inputCenterColor1"),
                    inputs.color("inputReplacementColor1"),
                    number("inputCloseness1") as f32,
                    number("inputContrast1") as f32,
                ),
                (
                    inputs.color("inputCenterColor2"),
                    inputs.color("inputReplacementColor2"),
                    number("inputCloseness2") as f32,
                    number("inputContrast2") as f32,
                ),
                (
                    inputs.color("inputCenterColor3"),
                    inputs.color("inputReplacementColor3"),
                    number("inputCloseness3") as f32,
                    number("inputContrast3") as f32,
                ),
            ];
            made(PixelStyle {
                input,
                mode: StyleMode::SpotColor(slots),
            })
        }
        "CIDotScreen" | "CILineScreen" | "CICircularScreen" => made(PixelStyle {
            input,
            mode: StyleMode::Halftone {
                kind: if name == "CIDotScreen" {
                    0
                } else if name == "CILineScreen" {
                    1
                } else {
                    2
                },
                center: point(inputs, "inputCenter"),
                angle: number("inputAngle"),
                width: number("inputWidth").max(1.0),
                sharpness: number("inputSharpness").clamp(0.0, 0.999),
            },
        }),
        "CISpotLight" => made(PixelStyle {
            input,
            mode: StyleMode::SpotLight {
                position: numbers::<3>(inputs, "inputLightPosition"),
                target: numbers::<3>(inputs, "inputLightPointsAt"),
                brightness: number("inputBrightness") as f32,
                concentration: number("inputConcentration").clamp(0.001, 2.0) as f32,
                color: inputs.color("inputColor"),
            },
        }),
        "CIEdgeWork" => made(EdgeAndSmooth {
            input,
            mode: SmoothMode::EdgeWork(number("inputRadius").clamp(0.5, 40.0)),
        }),
        "CIComicEffect" => made(EdgeAndSmooth {
            input,
            mode: SmoothMode::Comic,
        }),
        "CINoiseReduction" => made(EdgeAndSmooth {
            input,
            mode: SmoothMode::Denoise {
                level: number("inputNoiseLevel").clamp(0.0, 1.0) as f32,
                sharpness: number("inputSharpness").clamp(0.0, 2.0) as f32,
            },
        }),
        "CIDepthOfField" => made(EdgeAndSmooth {
            input,
            mode: SmoothMode::DepthOfField {
                point0: point(inputs, "inputPoint0"),
                point1: point(inputs, "inputPoint1"),
                saturation: number("inputSaturation") as f32,
                radius: number("inputRadius").clamp(0.0, 30.0),
            },
        }),
        "CICircleSplashDistortion" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::CircleSplash {
                center: point(inputs, "inputCenter"),
                radius: safe("inputRadius", 1.0e-3, 16384.0, 150.0),
            },
        }),
        "CIVortexDistortion" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::Vortex {
                center: point(inputs, "inputCenter"),
                radius: safe("inputRadius", 1.0e-3, 16384.0, 300.0),
                angle: safe("inputAngle", -1.0e6, 1.0e6, 56.55),
            },
        }),
        "CILightTunnel" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::LightTunnel {
                center: point(inputs, "inputCenter"),
                rotation: safe("inputRotation", -1.0e6, 1.0e6, 0.0),
                radius: safe("inputRadius", 1.0e-3, 16384.0, 100.0),
            },
        }),
        "CIDisplacementDistortion" => made(Displacement {
            input,
            map: inputs.image("inputDisplacementImage")?,
            scale: safe("inputScale", -4096.0, 4096.0, 50.0),
        }),
        "CIPerspectiveCorrection" => {
            let corners =
                ["inputTopLeft", "inputTopRight", "inputBottomRight", "inputBottomLeft"].map(|key| point(inputs, key));
            let whole = input.extent();
            let crop = inputs.optional_number("inputCrop").unwrap_or(1.0) != 0.0;
            let low_x = corners.iter().fold(f64::INFINITY, |low, corner| low.min(corner.0));
            let high_x = corners
                .iter()
                .fold(f64::NEG_INFINITY, |high, corner| high.max(corner.0));
            let low_y = corners.iter().fold(f64::INFINITY, |low, corner| low.min(corner.1));
            let high_y = corners
                .iter()
                .fold(f64::NEG_INFINITY, |high, corner| high.max(corner.1));
            let outside = crop
                && !super::recipe::is_endless(whole)
                && (high_x <= whole.origin.x
                    || low_x >= whole.origin.x + whole.size.width
                    || high_y <= whole.origin.y
                    || low_y >= whole.origin.y + whole.size.height);
            let (width, height) = if outside {
                (0.0, 0.0)
            } else {
                let top_width = (corners[1].0 - corners[0].0).hypot(corners[1].1 - corners[0].1);
                let bottom_width = (corners[2].0 - corners[3].0).hypot(corners[2].1 - corners[3].1);
                let left_height = (corners[0].0 - corners[3].0).hypot(corners[0].1 - corners[3].1);
                let right_height = (corners[1].0 - corners[2].0).hypot(corners[1].1 - corners[2].1);
                (
                    finite_clamped((top_width + bottom_width) * 0.5, 1.0, 16384.0, 1.0).round(),
                    finite_clamped((left_height + right_height) * 0.5, 1.0, 16384.0, 1.0).round(),
                )
            };
            let forward = unit_to_quad(corners)?;
            made(ExtraWarp {
                input,
                kind: ExtraWarpKind::PerspectiveCorrection {
                    forward,
                    size: (width, height),
                },
            })
        }
        "CIPerspectiveTile" => {
            let corners =
                ["inputTopLeft", "inputTopRight", "inputBottomRight", "inputBottomLeft"].map(|key| point(inputs, key));
            let inverse = invert_projective(unit_to_quad(corners)?)?;
            made(ExtraWarp {
                input,
                kind: ExtraWarpKind::PerspectiveTile { inverse },
            })
        }
        "CIKaleidoscope" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::Kaleidoscope {
                count: safe("inputCount", 1.0, 64.0, 6.0).round(),
                center: point(inputs, "inputCenter"),
                angle: safe("inputAngle", -1.0e6, 1.0e6, 0.0),
            },
        }),
        "CIHexagonalPixellate" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::Hexagonal {
                center: point(inputs, "inputCenter"),
                scale: safe("inputScale", 1.0, 4096.0, 8.0),
            },
        }),
        "CICrystallize" | "CIPointillize" => made(ExtraWarp {
            input,
            kind: ExtraWarpKind::Voronoi {
                center: point(inputs, "inputCenter"),
                radius: safe("inputRadius", 1.0, 4096.0, 20.0),
                dots: name == "CIPointillize",
            },
        }),
        "CIBarsSwipeTransition"
        | "CIModTransition"
        | "CIFlashTransition"
        | "CICopyMachineTransition"
        | "CIDisintegrateWithMaskTransition"
        | "CIPageCurlTransition"
        | "CIRippleTransition" => {
            let target = inputs.image("inputTargetImage")?;
            let mask = inputs.image("inputMaskImage");
            made(ExtraTransition {
                from: input,
                to: target,
                mask,
                time: safe("inputTime", 0.0, 1.0, 0.0) as f32,
                center: point(inputs, "inputCenter"),
                angle: safe("inputAngle", -1.0e6, 1.0e6, 0.0),
                width: safe("inputWidth", 1.0, 16384.0, 30.0),
                radius: safe("inputRadius", 1.0, 16384.0, 150.0),
                scale: safe("inputScale", 0.0, 16384.0, 50.0),
                bar_offset: safe("inputBarOffset", 0.0, 16384.0, 10.0),
                fade_threshold: safe("inputFadeThreshold", 0.05, 0.99, 0.85),
                opacity: safe("inputOpacity", 0.0, 4.0, 1.3),
                shadow_density: safe("inputShadowDensity", 0.0, 1.0, 0.65),
                color: inputs.color("inputColor"),
                kind: name.to_string(),
            })
        }
        _ => None,
    }
}

enum StyleMode {
    Document(f32),
    Thermal,
    XRay,
    Dither(f32),
    SpotColor([([f64; 4], [f64; 4], f32, f32); 3]),
    Halftone {
        kind: u8,
        center: (f64, f64),
        angle: f64,
        width: f64,
        sharpness: f64,
    },
    SpotLight {
        position: [f64; 3],
        target: [f64; 3],
        brightness: f32,
        concentration: f32,
        color: [f64; 4],
    },
}

struct PixelStyle {
    input: Arc<Recipe>,
    mode: StyleMode,
}

fn ramp_lookup(stops: &[(f32, [f32; 3])], level: f32) -> [f32; 3] {
    let clamped = level.clamp(0.0, 1.0);
    for pair in stops.windows(2) {
        if clamped <= pair[1].0 {
            let share = (clamped - pair[0].0) / (pair[1].0 - pair[0].0).max(1.0e-5);
            return std::array::from_fn(|i| pair[0].1[i] + (pair[1].1[i] - pair[0].1[i]) * share);
        }
    }
    stops.last().map_or([0.0; 3], |last| last.1)
}

fn bt601_luma(rgb: [f32; 3]) -> f32 {
    (0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]).clamp(0.0, 1.0)
}

fn thermal_ramp(level: f32) -> [f32; 3] {
    const STOPS: [(f32, [f32; 3]); 9] = [
        (0.0, [0.0, 0.0, 0.0]),
        (0.12, [241.0 / 255.0, 0.0, 62.0 / 255.0]),
        (0.157, [253.0 / 255.0, 71.0 / 255.0, 51.0 / 255.0]),
        (0.195, [253.0 / 255.0, 133.0 / 255.0, 58.0 / 255.0]),
        (0.298, [240.0 / 255.0, 253.0 / 255.0, 76.0 / 255.0]),
        (0.516, [20.0 / 255.0, 1.0, 66.0 / 255.0]),
        (0.694, [32.0 / 255.0, 1.0, 224.0 / 255.0]),
        (0.844, [27.0 / 255.0, 128.0 / 255.0, 246.0 / 255.0]),
        (1.0, [20.0 / 255.0, 0.0, 1.0]),
    ];
    ramp_lookup(&STOPS, level)
}

fn xray_ramp(level: f32) -> [f32; 3] {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (0.0, [252.0 / 255.0, 1.0, 217.0 / 255.0]),
        (0.12, [205.0 / 255.0, 208.0 / 255.0, 169.0 / 255.0]),
        (0.40, [97.0 / 255.0, 100.0 / 255.0, 61.0 / 255.0]),
        (0.568, [39.0 / 255.0, 41.0 / 255.0, 5.0 / 255.0]),
        (0.684, [0.0, 0.0, 0.0]),
        (1.0, [0.0, 0.0, 0.0]),
    ];
    ramp_lookup(&STOPS, level)
}

fn triangle_wave(phase: f64) -> f64 {
    1.0 - 4.0 * ((phase + 0.5).rem_euclid(1.0) - 0.5).abs()
}

impl Effect for PixelStyle {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        painted(area, self.extent(), |x, y| {
            let pixel = source.get(x, y);
            let alpha = pixel[3];
            if alpha <= 0.0 {
                return [0.0; 4];
            }
            let own = [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha];
            if let StyleMode::SpotLight {
                position,
                target,
                brightness,
                concentration,
                color,
            } = &self.mode
            {
                let spot_color = premultiplied_color(*color, linear);
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let to_pixel = [px - position[0], py - position[1], -position[2]];
                let aim = [
                    target[0] - position[0],
                    target[1] - position[1],
                    target[2] - position[2],
                ];
                let pixel_len = (to_pixel[0].powi(2) + to_pixel[1].powi(2) + to_pixel[2].powi(2))
                    .sqrt()
                    .max(1e-6);
                let aim_len = (aim[0].powi(2) + aim[1].powi(2) + aim[2].powi(2)).sqrt().max(1e-6);
                let cosine = ((to_pixel[0] * aim[0] + to_pixel[1] * aim[1] + to_pixel[2] * aim[2])
                    / (pixel_len * aim_len))
                    .clamp(0.0, 1.0) as f32;
                let light_z = (position[2] / pixel_len).max(0.0) as f32;
                let cone = light_z * cosine.powf(1.0 / *concentration);
                let out_alpha = (alpha * cone).clamp(0.0, 1.0);
                return [
                    (own[0] * spot_color[0] * brightness * cone).clamp(0.0, out_alpha),
                    (own[1] * spot_color[1] * brightness * cone).clamp(0.0, out_alpha),
                    (own[2] * spot_color[2] * brightness * cone).clamp(0.0, out_alpha),
                    out_alpha,
                ];
            }
            let out_rgb = match &self.mode {
                StyleMode::Document(amount) => {
                    let gain = 1.0 + 0.15 * amount;
                    let bias = -0.05 * amount;
                    own.map(|channel| (channel * gain + bias).clamp(0.0, 1.0))
                }
                StyleMode::Thermal => thermal_ramp(bt601_luma(own)),
                StyleMode::XRay => xray_ramp(bt601_luma(own)),
                StyleMode::Dither(intensity) => {
                    let threshold = (BAYER_4X4[((y & 3) * 4 + (x & 3)) as usize] / 16.0 - 0.5) * intensity * 0.15;
                    own.map(|channel| (channel + threshold).clamp(0.0, 1.0))
                }
                StyleMode::SpotColor(slots) => {
                    let mut result = [1.0f32; 3];
                    for (center, replace, closeness, contrast) in slots {
                        let distance = ((own[0] - center[0] as f32).powi(2)
                            + (own[1] - center[1] as f32).powi(2)
                            + (own[2] - center[2] as f32).powi(2))
                        .sqrt();
                        let width = (1.0 - contrast).max(0.01);
                        let weight = ((closeness - distance) / width + 0.5).clamp(0.0, 1.0);
                        for i in 0..3 {
                            result[i] += (replace[i] as f32 - result[i]) * weight;
                        }
                    }
                    result
                }
                StyleMode::Halftone {
                    kind,
                    center,
                    angle,
                    width,
                    sharpness,
                } => {
                    let (dx, dy) = (x as f64 + 0.5 - center.0, y as f64 + 0.5 - center.1);
                    let (sine, cosine) = angle.sin_cos();
                    let (rx, ry) = (dx * cosine + dy * sine, -dx * sine + dy * cosine);
                    let sharp = *sharpness as f32;
                    let denom = (1.0 - sharp).max(1.0e-4);
                    let shade = if *kind == 0 {
                        let freq = TAU / width;
                        let pattern = (-0.5 * ((rx * freq).sin() + (ry * freq).sin())) as f32;
                        ((luma_of(pixel) - 0.5 + pattern * 0.5 * sharp) / denom + 0.5).clamp(0.0, 1.0)
                    } else {
                        let pattern = if *kind == 1 {
                            triangle_wave(rx / width)
                        } else {
                            triangle_wave(dx.hypot(dy) / width)
                        } as f32;
                        ((luma_of(pixel) - 0.5 + pattern * 0.5) / denom + 0.5).clamp(0.0, 1.0)
                    };
                    [shade, shade, shade]
                }
                StyleMode::SpotLight { .. } => unreachable!(),
            };
            [out_rgb[0] * alpha, out_rgb[1] * alpha, out_rgb[2] * alpha, alpha]
        })
    }
}

enum SmoothMode {
    EdgeWork(f64),
    Comic,
    Denoise {
        level: f32,
        sharpness: f32,
    },
    DepthOfField {
        point0: (f64, f64),
        point1: (f64, f64),
        saturation: f32,
        radius: f64,
    },
}

struct EdgeAndSmooth {
    input: Arc<Recipe>,
    mode: SmoothMode,
}

impl Effect for EdgeAndSmooth {
    fn extent(&self) -> Rect {
        match self.mode {
            SmoothMode::EdgeWork(radius) => grown(self.input.extent(), (radius * 3.0).ceil()),
            SmoothMode::Comic => grown(self.input.extent(), 1.0),
            SmoothMode::Denoise { .. } | SmoothMode::DepthOfField { .. } => self.input.extent(),
        }
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let extent = self.extent();
        let inside = area_within(area, extent);
        match self.mode {
            SmoothMode::EdgeWork(radius) => {
                let reach = (radius * 3.0).ceil() as i64 + 1;
                let source = self.input.render(inside.grown(reach), linear)?;
                let mut wide = source.clone();
                wide.gaussian_blur(radius);
                painted(area, extent, |x, y| {
                    let center = source.get(x, y);
                    let diff = (luma_of(center) - luma_of(wide.get(x, y))) * 16.0 + 0.5;
                    let value = (diff.clamp(0.0, 1.0) * center[3]).clamp(0.0, 1.0);
                    [value, value, value, value]
                })
            }
            SmoothMode::Comic => {
                let source = self.input.render(inside.grown(1), linear)?;
                painted(area, extent, |x, y| {
                    let center = source.get(x, y);
                    if center[3] <= 0.0 {
                        return [0.0; 4];
                    }
                    let sample = |ox: i64, oy: i64| luma_of(source.get(x + ox, y + oy));
                    let gx = (sample(1, 1) + 2.0 * sample(1, 0) + sample(1, -1))
                        - (sample(-1, 1) + 2.0 * sample(-1, 0) + sample(-1, -1));
                    let gy = (sample(-1, 1) + 2.0 * sample(0, 1) + sample(1, 1))
                        - (sample(-1, -1) + 2.0 * sample(0, -1) + sample(1, -1));
                    let edge = (gx * gx + gy * gy).sqrt();
                    if edge > 0.05 {
                        return [0.0, 0.0, 0.0, center[3]];
                    }
                    let quant = |value: f32| (value * 4.0).round() / 4.0;
                    [quant(center[0]), quant(center[1]), quant(center[2]), center[3]]
                })
            }
            SmoothMode::Denoise { level, sharpness } => {
                let source = self.input.render(inside.grown(1), linear)?;
                let sigma = level.max(0.005);
                painted(area, extent, |x, y| {
                    let center = source.get(x, y);
                    let mut sum = [0.0f32; 4];
                    let mut weight_sum = 0.0f32;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let near = source.get(x + dx, y + dy);
                            let diff = (near[0] - center[0]).powi(2)
                                + (near[1] - center[1]).powi(2)
                                + (near[2] - center[2]).powi(2);
                            let weight = (-diff / (2.0 * sigma * sigma)).exp();
                            for i in 0..4 {
                                sum[i] += near[i] * weight;
                            }
                            weight_sum += weight;
                        }
                    }
                    let smooth = sum.map(|value| value / weight_sum.max(1e-6));
                    held(std::array::from_fn(|i| {
                        if i == 3 {
                            center[3]
                        } else {
                            smooth[i] + (center[i] - smooth[i]) * sharpness
                        }
                    }))
                })
            }
            SmoothMode::DepthOfField {
                point0,
                point1,
                saturation,
                radius,
            } => {
                let reach = (radius * 3.0).ceil() as i64 + 1;
                let source = Recipe::Clamped(self.input.clone()).render(inside.grown(reach), linear)?;
                let mut blurred = source.clone();
                blurred.gaussian_blur(radius);
                let (seg_x, seg_y) = (point1.0 - point0.0, point1.1 - point0.1);
                let seg_len_sq = (seg_x * seg_x + seg_y * seg_y).max(1e-6);
                let band = seg_len_sq.sqrt().max(1.0);
                painted(area, extent, |x, y| {
                    let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                    let proj = (((px - point0.0) * seg_x + (py - point0.1) * seg_y) / seg_len_sq).clamp(0.0, 1.0);
                    let dist = (px - (point0.0 + seg_x * proj)).hypot(py - (point0.1 + seg_y * proj));
                    let share = (dist / band).clamp(0.0, 1.0) as f32;
                    let base = mixed(source.get(x, y), blurred.get(x, y), share);
                    let luma = luma_of(base);
                    held([
                        luma + (base[0] - luma) * saturation,
                        luma + (base[1] - luma) * saturation,
                        luma + (base[2] - luma) * saturation,
                        base[3],
                    ])
                })
            }
        }
    }
}
