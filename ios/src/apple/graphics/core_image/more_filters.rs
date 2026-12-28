//! Builds the larger half of the built-in Core Image filters from their inputs.
//!
//! Used by `super::filter_list`, whose `build` goes on here; `super::more_kinds` lists them. Uses
//! `super::{effect, looks, neighbors, patterns, warps, kernels, recipe}`.
//!
//! Main parts, in order: helpers reading inputs, `build_more`, and a function per group.

use std::sync::Arc;

use super::effect::{Along, Disc, Effect, Glowing, Shaded, Sharpened, Smeared, Vignette};
use super::filter_list::Inputs;
use super::kernels::Blend;
use super::looks::{photo_look, smooth_curve, Recolor, Recolored, Taken};
use super::neighbors::{Around, Boiled, Mapped, Neighbors, Reduced, Share, Turning};
use super::patterns::{Bands, Pattern};
use super::recipe::Recipe;
use super::variable_blur::VariableBlur;
use super::warmth::warmer;
use super::warps::{onto_corners, Resized, Warp, Warped};
use crate::apple::core_data::{exception, string};
use crate::apple::graphics::geometry::{self, Rect};
use crate::apple_objects::runtime;

/// The largest blur radius rendered.
const LARGEST: f64 = 500.0;
/// How much of a motion blur's radius is one sigma.
const MOTION_SIGMA: f64 = 1.05;
/// How quickly a zoom blur's reach approaches the center per unit of amount.
const ZOOM_RATE: f64 = 0.025;
/// A picture made smaller than this would need far too many pixels to be read for each one.
const LEAST_SCALE: f64 = 1.0e-3;

fn made(effect: impl Effect + 'static) -> Option<Arc<Recipe>> {
    Some(Arc::new(Recipe::Made(Box::new(effect))))
}

/// The numbers of a vector input, missing ones 0.
fn numbers<const COUNT: usize>(inputs: &dyn Inputs, key: &'static str) -> [f64; COUNT] {
    let values = inputs.vector(key);
    std::array::from_fn(|i| values.get(i).copied().unwrap_or(0.0))
}

fn point(inputs: &dyn Inputs, key: &'static str) -> (f64, f64) {
    let [x, y] = numbers(inputs, key);
    (x, y)
}

fn rectangle(inputs: &dyn Inputs, key: &'static str) -> Rect {
    let [x, y, width, height] = numbers(inputs, key);
    Rect::new(x, y, width, height)
}

/// What the `outputImage` of a filter of `MORE` is; `None` (nil) when a needed input is
/// missing or unusable.
pub(super) fn build_more(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    if matches!(
        name,
        "CIQRCodeGenerator"
            | "CIAztecCodeGenerator"
            | "CIPDF417BarcodeGenerator"
            | "CICode128BarcodeGenerator"
            | "CIBarcodeGenerator"
    ) {
        return super::barcode_linear::build_barcode_filter(name, inputs);
    }
    if let Some(pattern) = pattern_named(name, inputs) {
        return made(pattern);
    }
    let input = inputs.image("inputImage")?;
    if let Some(blend) = blend_named(name) {
        return Some(Arc::new(Recipe::Composite {
            front: input,
            back: inputs.image("inputBackgroundImage")?,
            blend,
        }));
    }
    if let Some(how) = recolor_named(name, inputs) {
        return made(Recolored { input, how });
    }
    if let Some(to) = reduction_named(name) {
        let part = rectangle(inputs, "inputExtent");
        return made(Reduced { input, part, to });
    }
    if let Some(warp) = warp_named(name, inputs) {
        return made(Warped { input, warp });
    }
    let number = |key| inputs.number(key);
    let radius = || number("inputRadius").clamp(0.0, LARGEST);
    let whole_radius = || radius().round() as i64;
    match name {
        "CIDiscBlur" => made(Disc {
            input,
            radius: radius(),
        }),
        "CIMotionBlur" => {
            let (sine, cosine) = number("inputAngle").sin_cos();
            let blur_radius = radius();
            let sigma = blur_radius * MOTION_SIGMA;
            made(Smeared {
                input,
                along: Along::Way {
                    sigma_x: cosine * sigma,
                    sigma_y: sine * sigma,
                    radius: blur_radius,
                    cosine,
                    sine,
                },
            })
        }
        "CIZoomBlur" => {
            let amount = number("inputAmount");
            let magnitude = 1.0 - 1.0 / (1.0 + amount.abs() * ZOOM_RATE);
            let share = magnitude.copysign(amount).clamp(-0.95, 0.95);
            made(Smeared {
                input,
                along: Along::Towards {
                    center: point(inputs, "inputCenter"),
                    share,
                },
            })
        }
        "CIMedianFilter" => made(Neighbors {
            input,
            how: Around::Middle,
        }),
        "CIMorphologyMaximum" => made(Neighbors {
            input,
            how: Around::Most(whole_radius()),
        }),
        "CIMorphologyMinimum" => made(Neighbors {
            input,
            how: Around::Least(whole_radius()),
        }),
        "CIMorphologyGradient" => made(Neighbors {
            input,
            how: Around::Between(whole_radius()),
        }),
        "CIEdges" => made(Neighbors {
            input,
            how: Around::Change(number("inputIntensity") as f32),
        }),
        "CIConvolution3X3" | "CIConvolution5X5" => {
            let weights: Vec<f32> = inputs
                .vector("inputWeights")
                .iter()
                .map(|&weight| weight as f32)
                .collect();
            let expected = if name.ends_with("3X3") { 9 } else { 25 };
            if weights.len() != expected {
                let raised = runtime::send(
                    runtime::class_named("NSException"),
                    "exceptionWithName:reason:userInfo:",
                    &[
                        string::hand_out("NSInvalidArgumentException"),
                        string::hand_out(&format!("{name} requires {expected} weights")),
                        0,
                    ],
                );
                exception::raise(raised);
                return None;
            }
            let how = Around::Weighed(weights, number("inputBias") as f32);
            made(Neighbors { input, how })
        }
        "CIVignette" => made(Shaded {
            input,
            by: Vignette::Corners {
                intensity: number("inputIntensity"),
                radius: number("inputRadius"),
            },
        }),
        "CIVignetteEffect" => made(Shaded {
            input,
            by: Vignette::Circle {
                center: point(inputs, "inputCenter"),
                radius: number("inputRadius"),
                intensity: number("inputIntensity"),
                falloff: number("inputFalloff"),
            },
        }),
        "CIBloom" | "CIGloom" => made(Glowing {
            input,
            sigma: radius(),
            intensity: number("inputIntensity") as f32,
            in_dark: name == "CIGloom",
        }),
        "CISharpenLuminance" | "CIUnsharpMask" => made(Sharpened {
            input,
            sigma: radius(),
            amount: number(if name == "CIUnsharpMask" {
                "inputIntensity"
            } else {
                "inputSharpness"
            }) as f32,
        }),
        "CITemperatureAndTint" => {
            let kelvin = |key| point(inputs, key);
            let kernel = warmer(kelvin("inputNeutral"), kelvin("inputTargetNeutral"));
            Some(Arc::new(Recipe::Adjusted(input, kernel)))
        }
        "CIColorMap" => {
            let table = inputs.image("inputGradientImage")?;
            made(Mapped { input, table })
        }
        "CILanczosScaleTransform" | "CIBicubicScaleTransform" => {
            let scale = number("inputScale");
            let scale = (scale * number("inputAspectRatio"), scale);
            if !(scale.0 >= LEAST_SCALE && scale.1 >= LEAST_SCALE) {
                return None;
            }
            made(Resized { input, scale })
        }
        _ => turning_named(name, inputs, input),
    }
}

fn turning_named(name: &str, inputs: &dyn Inputs, input: Arc<Recipe>) -> Option<Arc<Recipe>> {
    let time = inputs.number("inputTime").clamp(0.0, 1.0);
    match name {
        "CIDissolveTransition" => made(Turning {
            from: input,
            to: inputs.image("inputTargetImage")?,
            share: Share::Everywhere(time as f32),
        }),
        "CISwipeTransition" => {
            let target = inputs.image("inputTargetImage")?;
            let share = if time <= 0.0 {
                Share::Everywhere(0.0)
            } else if time >= 1.0 {
                Share::Everywhere(1.0)
            } else {
                let (up, across) = inputs.number("inputAngle").sin_cos();
                let extent = rectangle(inputs, "inputExtent");
                let width = inputs.number("inputWidth").max(1.0e-3);
                // The line crosses the rectangle, measured along its own way.
                let ends = [0.0, 1.0].map(|far| (extent.origin.x + far * extent.size.width) * across);
                let sides = [0.0, 1.0].map(|far| (extent.origin.y + far * extent.size.height) * up);
                let start = ends[0].min(ends[1]) + sides[0].min(sides[1]);
                let end = ends[0].max(ends[1]) + sides[0].max(sides[1]);
                Share::Before {
                    across,
                    up,
                    edge: start + (end - start + width) * time,
                    width,
                }
            };
            made(Turning {
                from: input,
                to: target,
                share,
            })
        }
        "CIBlendWithRedMask" | "CIBlendWithBlueMask" => made(Turning {
            from: inputs.image("inputBackgroundImage")?,
            to: input,
            share: Share::Part(
                inputs.image("inputMaskImage")?,
                if name.contains("Red") { 0 } else { 2 },
            ),
        }),
        "CIMaskedVariableBlur" => made(VariableBlur {
            input,
            mask: inputs.image("inputMask")?,
            radius: inputs.number("inputRadius").clamp(0.0, LARGEST),
        }),
        _ => None,
    }
}

fn blend_named(name: &str) -> Option<Blend> {
    Some(match name {
        "CIColorBurnBlendMode" => Blend::ColorBurn,
        "CIColorDodgeBlendMode" => Blend::ColorDodge,
        "CISoftLightBlendMode" => Blend::SoftLight,
        "CIHardLightBlendMode" => Blend::HardLight,
        "CIExclusionBlendMode" => Blend::Exclusion,
        "CIHueBlendMode" => Blend::Whole(Taken::Hue),
        "CISaturationBlendMode" => Blend::Whole(Taken::Saturation),
        "CIColorBlendMode" => Blend::Whole(Taken::Color),
        "CILuminosityBlendMode" => Blend::Whole(Taken::Brightness),
        "CILinearDodgeBlendMode" => Blend::LinearDodge,
        "CILinearBurnBlendMode" => Blend::LinearBurn,
        "CIPinLightBlendMode" => Blend::PinLight,
        "CISubtractBlendMode" => Blend::Subtract,
        "CIDivideBlendMode" => Blend::Divide,
        "CILinearLightBlendMode" => Blend::LinearLight,
        "CIVividLightBlendMode" => Blend::VividLight,
        _ => return None,
    })
}

fn reduction_named(name: &str) -> Option<Boiled> {
    Some(match name {
        "CIAreaAverage" => Boiled::Average,
        "CIAreaMaximum" => Boiled::Most,
        "CIAreaMinimum" => Boiled::Least,
        "CIRowAverage" => Boiled::Rows,
        "CIColumnAverage" => Boiled::Columns,
        _ => return None,
    })
}

fn recolor_named(name: &str, inputs: &dyn Inputs) -> Option<Recolor> {
    let number = |key| inputs.number(key) as f32;
    if let Some(look) = name.strip_prefix("CIPhotoEffect") {
        return photo_look(look);
    }
    const PARTS: [&str; 4] = [
        "inputRedCoefficients",
        "inputGreenCoefficients",
        "inputBlueCoefficients",
        "inputAlphaCoefficients",
    ];
    Some(match name {
        "CIVibrance" => Recolor::Vibrance(number("inputAmount").clamp(-1.0, 1.0)),
        "CIToneCurve" => {
            let keys = [
                "inputPoint0",
                "inputPoint1",
                "inputPoint2",
                "inputPoint3",
                "inputPoint4",
            ];
            smooth_curve(keys.map(|key| point(inputs, key).1 as f32))
        }
        "CIColorPolynomial" => Recolor::Powers(PARTS.map(|key| numbers::<4>(inputs, key).map(|share| share as f32))),
        "CIColorCrossPolynomial" => Recolor::Crossed(
            [PARTS[0], PARTS[1], PARTS[2]].map(|key| numbers::<10>(inputs, key).map(|share| share as f32)),
        ),
        "CIColorThreshold" => Recolor::AtLeast(number("inputThreshold")),
        "CIHighlightShadowAdjust" => Recolor::ShadowAndLight {
            shadow: number("inputShadowAmount").clamp(-1.0, 1.0),
            light: number("inputHighlightAmount").clamp(0.0, 1.0),
        },
        _ => return None,
    })
}

fn warp_named(name: &str, inputs: &dyn Inputs) -> Option<Warp> {
    let number = |key| inputs.number(key);
    let center = || point(inputs, "inputCenter");
    let radius = || number("inputRadius").max(1.0e-3);
    Some(match name {
        "CIPixellate" => Warp::Squares {
            center: center(),
            side: number("inputScale").max(1.0),
        },
        "CITwirlDistortion" => Warp::Twirl {
            center: center(),
            radius: radius(),
            angle: number("inputAngle"),
        },
        "CIBumpDistortion" => Warp::Bump {
            center: center(),
            radius: radius(),
            scale: number("inputScale"),
        },
        "CIBumpDistortionLinear" => Warp::LongBump {
            center: center(),
            radius: radius(),
            angle: number("inputAngle"),
            scale: number("inputScale"),
        },
        "CIPinchDistortion" => Warp::Pinch {
            center: center(),
            radius: radius(),
            scale: number("inputScale"),
        },
        "CIHoleDistortion" => Warp::Hole {
            center: center(),
            radius: radius(),
        },
        "CIStraightenFilter" => Warp::Straightened {
            angle: number("inputAngle"),
        },
        "CIAffineTile" => Warp::Tiles {
            back: geometry::invert(inputs.transform("inputTransform"))?,
        },
        "CIPerspectiveTransform" => onto_corners(
            ["inputTopLeft", "inputTopRight", "inputBottomRight", "inputBottomLeft"].map(|key| point(inputs, key)),
        )?,
        _ => return None,
    })
}

fn pattern_named(name: &str, inputs: &dyn Inputs) -> Option<Pattern> {
    let colors = || [inputs.color("inputColor0"), inputs.color("inputColor1")];
    let bands = || Bands {
        center: point(inputs, "inputCenter"),
        width: inputs.number("inputWidth"),
        sharpness: inputs.number("inputSharpness").clamp(0.0, 1.0),
        colors: colors(),
    };
    Some(match name {
        "CIStripesGenerator" => Pattern::Stripes(bands()),
        "CICheckerboardGenerator" => Pattern::Squares(bands()),
        "CIRandomGenerator" => Pattern::Noise,
        "CIGaussianGradient" => Pattern::Glow {
            center: point(inputs, "inputCenter"),
            radius: inputs.number("inputRadius"),
            colors: colors(),
        },
        "CISmoothLinearGradient" => Pattern::Between {
            from: point(inputs, "inputPoint0"),
            to: point(inputs, "inputPoint1"),
            colors: colors(),
        },
        "CIRoundedRectangleGenerator" => Pattern::RoundBox {
            around: rectangle(inputs, "inputExtent"),
            radius: inputs.number("inputRadius"),
            color: inputs.color("inputColor"),
        },
        _ => return None,
    })
}
