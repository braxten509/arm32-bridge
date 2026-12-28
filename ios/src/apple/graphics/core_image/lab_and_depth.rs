//! Core Image CIE Lab conversions, Delta E, depth/disparity, headroom tone mapping, and depth blur.
//!
//! Used by `super::filter_list::build`. Uses `super::{effect, filter_list, raster, recipe}`
//! and `graphics::geometry`.
//!
//! Main parts, in order: `build_lab_or_depth`, CIE Lab conversion and Delta E,
//! depth/disparity reciprocals, HDR headroom tone mapping, and disparity-driven depth blur.

use std::sync::Arc;

use super::effect::{painted, Effect};
use super::filter_list::Inputs;
use super::raster::{to_encoded, to_linear, Area, Raster};
use super::recipe::{union, Recipe};
use crate::apple::graphics::geometry::Rect;

const RECIPROCAL_EPSILON: f32 = 1.0e-6;
const LAB_DELTA: f32 = 6.0 / 29.0;
const LAB_DELTA_CUBE: f32 = LAB_DELTA * LAB_DELTA * LAB_DELTA;
const LAB_LINEAR_SCALE: f32 = 1.0 / (3.0 * LAB_DELTA * LAB_DELTA);
const LAB_OFFSET: f32 = 4.0 / 29.0;
const DAYLIGHT_WHITE: [f32; 3] = [0.950_47, 1.0, 1.088_83];

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

/// Builds CIE Lab, Delta E, depth/disparity, headroom tone-map, and depth-blur filters.
pub(super) fn build_lab_or_depth(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    match name {
        "CIConvertRGBtoLab" => made(ConvertRgbLab {
            input: inputs.image("inputImage")?,
            to_lab: true,
        }),
        "CIConvertLabToRGB" => made(ConvertRgbLab {
            input: inputs.image("inputImage")?,
            to_lab: false,
        }),
        "CILabDeltaE" => made(LabDeltaE {
            first: inputs.image("inputImage")?,
            second: inputs.image("inputImage2")?,
        }),
        "CIDepthToDisparity" | "CIDisparityToDepth" => made(ReciprocalRed {
            input: inputs.image("inputImage")?,
        }),
        "CIToneMapHeadroom" => {
            let source_headroom = inputs.number("inputSourceHeadroom");
            let target_headroom = inputs.number("inputTargetHeadroom");
            let source_headroom = if source_headroom.is_finite() && source_headroom > 0.0 {
                source_headroom as f32
            } else {
                1.0
            };
            let target_headroom = if target_headroom.is_finite() && target_headroom > 0.0 {
                target_headroom as f32
            } else {
                1.0
            };
            made(ToneMapHeadroom {
                input: inputs.image("inputImage")?,
                source_headroom,
                target_headroom,
            })
        }
        "CIDepthBlurEffect" => {
            let input = inputs.image("inputImage")?;
            let Some(disparity) = inputs.image("inputDisparityImage") else {
                return Some(input);
            };
            let scale_factor = inputs.number("inputScaleFactor");
            if !scale_factor.is_finite() || scale_factor <= 0.0 {
                return Some(input);
            }
            let aperture = inputs.number("inputAperture");
            let radius = if aperture.is_finite() && aperture > 0.0 {
                (16.0 / aperture * scale_factor).clamp(0.0, 24.0)
            } else {
                0.0
            };
            if radius <= 0.0 {
                return Some(input);
            }
            made(DepthBlur {
                input,
                disparity,
                radius,
            })
        }
        _ => None,
    }
}

struct ConvertRgbLab {
    input: Arc<Recipe>,
    to_lab: bool,
}

fn lab_forward(value: f32) -> f32 {
    if value > LAB_DELTA_CUBE {
        value.cbrt()
    } else {
        value * LAB_LINEAR_SCALE + LAB_OFFSET
    }
}

fn lab_inverse(value: f32) -> f32 {
    if value > LAB_DELTA {
        value * value * value
    } else {
        3.0 * LAB_DELTA * LAB_DELTA * (value - LAB_OFFSET)
    }
}

fn rgb_to_lab(rgb: [f32; 3], linear: bool) -> [f32; 3] {
    let light = if linear { rgb } else { rgb.map(to_linear) };
    let x = (0.412_456_4 * light[0] + 0.357_576_1 * light[1] + 0.180_437_5 * light[2]) / DAYLIGHT_WHITE[0];
    let y = (0.212_672_9 * light[0] + 0.715_152_2 * light[1] + 0.072_175 * light[2]) / DAYLIGHT_WHITE[1];
    let z = (0.019_333_9 * light[0] + 0.119_192 * light[1] + 0.950_304_1 * light[2]) / DAYLIGHT_WHITE[2];
    let fx = lab_forward(x.max(0.0));
    let fy = lab_forward(y.max(0.0));
    let fz = lab_forward(z.max(0.0));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn lab_to_rgb(lab: [f32; 3], linear: bool) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let x = DAYLIGHT_WHITE[0] * lab_inverse(fx);
    let y = DAYLIGHT_WHITE[1] * lab_inverse(fy);
    let z = DAYLIGHT_WHITE[2] * lab_inverse(fz);
    let light = [
        (3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z).clamp(0.0, 1.0),
        (-0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z).clamp(0.0, 1.0),
        (0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z).clamp(0.0, 1.0),
    ];
    if linear {
        light
    } else {
        light.map(to_encoded)
    }
}

impl Effect for ConvertRgbLab {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let base = source.pixels[index];
            let alpha = base[3];
            if alpha <= 0.0 {
                continue;
            }
            let straight = [base[0] / alpha, base[1] / alpha, base[2] / alpha];
            let converted = if self.to_lab {
                rgb_to_lab(straight, linear)
            } else {
                lab_to_rgb(straight, linear)
            };
            *pixel = [converted[0] * alpha, converted[1] * alpha, converted[2] * alpha, alpha];
        }
        Some(out)
    }
}

struct LabDeltaE {
    first: Arc<Recipe>,
    second: Arc<Recipe>,
}

impl Effect for LabDeltaE {
    fn extent(&self) -> Rect {
        union(self.first.extent(), self.second.extent())
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let first = self.first.render(area, linear)?;
        let second = self.second.render(area, linear)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let left = first.pixels[index];
            let right = second.pixels[index];
            let alpha = left[3].max(right[3]);
            if alpha <= 0.0 {
                continue;
            }
            let left_rgb = if left[3] > 0.0 {
                [left[0] / left[3], left[1] / left[3], left[2] / left[3]]
            } else {
                [0.0; 3]
            };
            let right_rgb = if right[3] > 0.0 {
                [right[0] / right[3], right[1] / right[3], right[2] / right[3]]
            } else {
                [0.0; 3]
            };
            let lab_left = rgb_to_lab(left_rgb, linear);
            let lab_right = rgb_to_lab(right_rgb, linear);
            let delta = ((lab_left[0] - lab_right[0]).powi(2)
                + (lab_left[1] - lab_right[1]).powi(2)
                + (lab_left[2] - lab_right[2]).powi(2))
            .sqrt();
            *pixel = [delta * alpha, delta * alpha, delta * alpha, alpha];
        }
        Some(out)
    }
}

struct ReciprocalRed {
    input: Arc<Recipe>,
}

impl Effect for ReciprocalRed {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        let mut out = Raster::new(area)?;
        for (index, pixel) in out.pixels.iter_mut().enumerate() {
            let base = source.pixels[index];
            let alpha = base[3];
            if alpha <= 0.0 {
                continue;
            }
            let red = base[0] / alpha;
            let inverted = if red.abs() > RECIPROCAL_EPSILON { 1.0 / red } else { 0.0 };
            *pixel = [inverted * alpha, 0.0, 0.0, alpha];
        }
        Some(out)
    }
}

struct ToneMapHeadroom {
    input: Arc<Recipe>,
    source_headroom: f32,
    target_headroom: f32,
}

impl Effect for ToneMapHeadroom {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let mut out = self.input.render(area, linear)?;
        if self.source_headroom <= self.target_headroom {
            return Some(out);
        }
        let ratio = self.target_headroom / self.source_headroom;
        for pixel in &mut out.pixels {
            let alpha = pixel[3];
            if alpha <= 0.0 {
                continue;
            }
            for part in &mut pixel[..3] {
                let value = *part / alpha;
                let mapped = if value <= 1.0 {
                    value
                } else {
                    1.0 + (value - 1.0) * ratio
                };
                *part = mapped * alpha;
            }
        }
        Some(out)
    }
}

struct DepthBlur {
    input: Arc<Recipe>,
    disparity: Arc<Recipe>,
    radius: f64,
}

impl Effect for DepthBlur {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let reach = (self.radius * 3.0).ceil() as i64 + 1;
        let sharp = self.input.render(area, linear)?;
        let mut blurred = Recipe::Clamped(self.input.clone()).render(area.grown(reach), linear)?;
        blurred.gaussian_blur(self.radius);
        let depth = self.disparity.render(area, false)?;
        painted(area, self.extent(), |x, y| {
            let base = sharp.get(x, y);
            let soft = blurred.get(x, y);
            let blend = (1.0 - depth.get(x, y)[0]).clamp(0.0, 1.0);
            std::array::from_fn(|channel| base[channel] + (soft[channel] - base[channel]) * blend)
        })
    }
}
