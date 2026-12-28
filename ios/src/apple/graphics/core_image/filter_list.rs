//! Dispatch from Core Image filter names and inputs to their lazy `Recipe` graphs.
//!
//! Used by `super::filter` when `outputImage` is requested. Uses `super::{extra_filters,
//! kernels, more_filters, recipe}` and `graphics::geometry`.
//!
//! Main parts, in order: limits, the `Inputs` trait, `build`, and the color-cube parser.

use std::sync::Arc;

use super::color_additions::build_color_addition;
use super::convolutions_extra::build_convolution_extra;
use super::edges_and_heights::build_edge_or_height;
use super::extra_filters::build_extra;
use super::generators_and_halftones::build_generator_or_halftone;
use super::geometry_extra::build_geometry_or_transition;
use super::kernels::{Blend, Kernel};
use super::lab_and_depth::build_lab_or_depth;
use super::lens_distortions::build_lens_distortion;
use super::more_filters::build_more;
use super::palette_and_kmeans::build_palette_or_kmeans;
use super::recipe::{is_endless, Recipe};
use super::reductions_extra::build_reduction_extra;
use super::tiles_extra::build_tile_extra;
use crate::apple::graphics::drawing::Space;
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple_objects::runtime::Id;

/// The largest Gaussian sigma or box radius rendered.
const LARGEST_BLUR: f64 = 500.0;
/// The largest color cube side (Core Image's own limit on iOS).
const LARGEST_CUBE: usize = 64;

/// The values a filter is built from, read off the filter object.
pub(super) trait Inputs {
    fn image(&self, key: &'static str) -> Option<Arc<Recipe>>;
    fn number(&self, key: &'static str) -> f64;
    fn optional_number(&self, key: &'static str) -> Option<f64>;
    fn text(&self, key: &'static str) -> Option<String>;
    fn vector(&self, key: &'static str) -> Vec<f64>;
    fn color(&self, key: &'static str) -> [f64; 4];
    fn transform(&self, key: &'static str) -> Transform;
    fn data(&self, key: &'static str) -> Vec<u8>;
    fn optional_data(&self, key: &'static str) -> Option<Vec<u8>>;
    fn optional_data_bounded(&self, key: &'static str, max_bytes: usize) -> Option<Vec<u8>>;
    fn object(&self, key: &'static str) -> Id;
    /// The `CGColorSpace` stored at `key`, or `None` when nil.
    fn color_space(&self, key: &'static str) -> Option<Space>;
}

/// What `outputImage` is; `None` (nil) when a needed input is missing or unusable.
pub(super) fn build(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let number = |key| inputs.number(key) as f32;
    let color = |key| inputs.color(key).map(|channel| channel as f32);
    let rgb = |key| {
        let [red, green, blue, _] = color(key);
        [red, green, blue]
    };
    let four = |key| {
        let values = inputs.vector(key);
        std::array::from_fn::<f32, 4, _>(|i| values.get(i).copied().unwrap_or(0.0) as f32)
    };
    let pair = |key| {
        let values = inputs.vector(key);
        (
            values.first().copied().unwrap_or(0.0),
            values.get(1).copied().unwrap_or(0.0),
        )
    };
    let recipe = match name {
        "CIConstantColorGenerator" => Recipe::Solid(inputs.color("inputColor")),
        "CILinearGradient" => Recipe::LinearGradient {
            from: pair("inputPoint0"),
            to: pair("inputPoint1"),
            colors: [inputs.color("inputColor0"), inputs.color("inputColor1")],
        },
        "CIRadialGradient" => Recipe::RadialGradient {
            center: pair("inputCenter"),
            radii: (inputs.number("inputRadius0"), inputs.number("inputRadius1")),
            colors: [inputs.color("inputColor0"), inputs.color("inputColor1")],
        },
        "CIColorControls" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            Kernel::Controls {
                saturation: number("inputSaturation"),
                brightness: number("inputBrightness"),
                contrast: number("inputContrast"),
            },
        ),
        "CIExposureAdjust" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Exposure(number("inputEV"))),
        "CIGammaAdjust" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Gamma(number("inputPower"))),
        "CIHueAdjust" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Hue(number("inputAngle"))),
        "CIColorMatrix" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            Kernel::Matrix([
                four("inputRVector"),
                four("inputGVector"),
                four("inputBVector"),
                four("inputAVector"),
                four("inputBiasVector"),
            ]),
        ),
        "CIColorClamp" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            Kernel::Clamp(four("inputMinComponents"), four("inputMaxComponents")),
        ),
        "CIWhitePointAdjust" => {
            let [red, green, blue] = rgb("inputColor");
            Recipe::Adjusted(
                inputs.image("inputImage")?,
                Kernel::Matrix([
                    [red, 0.0, 0.0, 0.0],
                    [0.0, green, 0.0, 0.0],
                    [0.0, 0.0, blue, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                    [0.0; 4],
                ]),
            )
        }
        "CILinearToSRGBToneCurve" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Encode),
        "CISRGBToneCurveToLinear" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Decode),
        "CIColorInvert" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Invert),
        "CIColorMonochrome" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            Kernel::Monochrome {
                color: rgb("inputColor"),
                intensity: number("inputIntensity"),
            },
        ),
        "CISepiaTone" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Sepia(number("inputIntensity"))),
        "CIFalseColor" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            Kernel::FalseColor(color("inputColor0"), color("inputColor1")),
        ),
        "CIColorPosterize" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::Posterize(number("inputLevels"))),
        "CIMaskToAlpha" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::MaskToAlpha),
        "CIMaximumComponent" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::MaximumComponent),
        "CIMinimumComponent" => Recipe::Adjusted(inputs.image("inputImage")?, Kernel::MinimumComponent),
        "CIColorCube" => Recipe::Adjusted(inputs.image("inputImage")?, cube(inputs, "inputCubeData", None)?),
        "CIColorCubeWithColorSpace" => Recipe::Adjusted(
            inputs.image("inputImage")?,
            cube(inputs, "inputCubeData", inputs.color_space("inputColorSpace"))?,
        ),
        "CIGaussianBlur" => Recipe::Gaussian(
            inputs.image("inputImage")?,
            inputs.number("inputRadius").clamp(0.0, LARGEST_BLUR),
        ),
        "CIBoxBlur" => {
            let blur_amount = inputs.number("inputRadius").clamp(0.0, LARGEST_BLUR);
            Recipe::Box(
                inputs.image("inputImage")?,
                ((blur_amount - 1.0) / 2.0).floor().max(0.0) as i64,
            )
        }
        "CIAffineTransform" => Recipe::Transformed(inputs.image("inputImage")?, inputs.transform("inputTransform")),
        "CICrop" => {
            let image = inputs.image("inputImage")?;
            let [x, y, width, height] = {
                let values = inputs.vector("inputRectangle");
                std::array::from_fn(|i| values.get(i).copied().unwrap_or(0.0))
            };
            let rect = Rect::new(x, y, width, height);
            if is_endless(rect) {
                return Some(image);
            }
            Recipe::Cropped(image, rect)
        }
        "CIAffineClamp" => {
            let image = inputs.image("inputImage")?;
            let transform = inputs.transform("inputTransform");
            let clamped = Recipe::Clamped(image);
            if transform == IDENTITY {
                clamped
            } else {
                Recipe::Transformed(Arc::new(clamped), transform)
            }
        }
        "CISourceOverCompositing" => composite(inputs, Blend::SourceOver)?,
        "CISourceAtopCompositing" => composite(inputs, Blend::SourceAtop)?,
        "CISourceInCompositing" => composite(inputs, Blend::SourceIn)?,
        "CISourceOutCompositing" => composite(inputs, Blend::SourceOut)?,
        "CIMultiplyCompositing" => composite(inputs, Blend::MultiplyParts)?,
        "CIAdditionCompositing" => composite(inputs, Blend::Addition)?,
        "CIMaximumCompositing" => composite(inputs, Blend::Maximum)?,
        "CIMinimumCompositing" => composite(inputs, Blend::Minimum)?,
        "CIMultiplyBlendMode" => composite(inputs, Blend::Multiply)?,
        "CIScreenBlendMode" => composite(inputs, Blend::Screen)?,
        "CIOverlayBlendMode" => composite(inputs, Blend::Overlay)?,
        "CIDarkenBlendMode" => composite(inputs, Blend::Darken)?,
        "CILightenBlendMode" => composite(inputs, Blend::Lighten)?,
        "CIDifferenceBlendMode" => composite(inputs, Blend::Difference)?,
        "CIBlendWithMask" => masked(inputs, false)?,
        "CIBlendWithAlphaMask" => masked(inputs, true)?,
        _ => {
            return build_more(name, inputs)
                .or_else(|| build_extra(name, inputs))
                .or_else(|| build_color_addition(name, inputs))
                .or_else(|| build_lab_or_depth(name, inputs))
                .or_else(|| build_reduction_extra(name, inputs))
                .or_else(|| build_palette_or_kmeans(name, inputs))
                .or_else(|| build_convolution_extra(name, inputs))
                .or_else(|| build_edge_or_height(name, inputs))
                .or_else(|| build_generator_or_halftone(name, inputs))
                .or_else(|| build_tile_extra(name, inputs))
                .or_else(|| build_lens_distortion(name, inputs))
                .or_else(|| build_geometry_or_transition(name, inputs));
        }
    };
    Some(Arc::new(recipe))
}

fn composite(inputs: &dyn Inputs, blend: Blend) -> Option<Recipe> {
    Some(Recipe::Composite {
        front: inputs.image("inputImage")?,
        back: inputs.image("inputBackgroundImage")?,
        blend,
    })
}

fn masked(inputs: &dyn Inputs, by_alpha: bool) -> Option<Recipe> {
    Some(Recipe::Masked {
        front: inputs.image("inputImage")?,
        back: inputs.image("inputBackgroundImage")?,
        mask: inputs.image("inputMaskImage")?,
        by_alpha,
    })
}

/// The color cube kernel from `side` cubed RGBA floats stored in `data_key`.
pub(super) fn cube(inputs: &dyn Inputs, data_key: &'static str, space: Option<Space>) -> Option<Kernel> {
    let side = inputs.number("inputCubeDimension") as usize;
    let bytes = inputs.data(data_key);
    if !(2..=LARGEST_CUBE).contains(&side) || bytes.len() != side * side * side * 4 * std::mem::size_of::<f32>() {
        return None;
    }
    let table = bytes
        .chunks_exact(4)
        .map(|word| f32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    let extrapolate = inputs.optional_number("inputExtrapolate").unwrap_or(0.0) != 0.0;
    Some(Kernel::Cube {
        side,
        table: Arc::new(table),
        space,
        extrapolate,
    })
}
