//! Which built-in Core Image filters exist, their inputs and defaults, and what each makes.
//!
//! Used by `super::filter`. Uses `super::{recipe, kernels}` and `graphics::geometry`. A name not
//! listed here or in `super::more_kinds` is unknown to `+filterWithName:`, which then answers nil.
//!
//! Main parts, in order: categories, `Start` (an input's default), `FilterKind`, the table of
//! filters, the `Inputs` a filter is built from, and `build`.

use std::sync::Arc;

use super::extra_filters::build_extra;
use super::extra_kinds::EXTRA;
use super::kernels::{Blend, Kernel};
use super::more_filters::build_more;
use super::more_kinds::MORE;
use super::recipe::{is_endless, Recipe};
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple_objects::runtime::Id;

pub(super) const COLOR_ADJUSTMENT: &str = "CICategoryColorAdjustment";
pub(super) const COLOR_EFFECT: &str = "CICategoryColorEffect";
const BLUR: &str = "CICategoryBlur";
const GEOMETRY: &str = "CICategoryGeometryAdjustment";
const TILE: &str = "CICategoryTileEffect";
const COMPOSITE: &str = "CICategoryCompositeOperation";
const STYLIZE: &str = "CICategoryStylize";
const GENERATOR: &str = "CICategoryGenerator";
const GRADIENT: &str = "CICategoryGradient";

/// The largest Gaussian sigma or box radius rendered.
const LARGEST_BLUR: f64 = 500.0;
/// The largest color cube side (Core Image's own limit on iOS).
const LARGEST_CUBE: usize = 64;

/// The value an input has before the game sets it.
#[derive(Clone, Copy)]
pub(super) enum Start {
    /// A `CIImage`, nil until set.
    Image,
    Number(f64),
    Bool(bool),
    /// An `NSNumber`, nil until set.
    OptionalNumber,
    /// An `NSString` with a default value.
    Text(&'static str),
    Vector(&'static [f64]),
    Color([f64; 4]),
    /// A `CGAffineTransform` in an `NSValue`, the identity.
    Transform,
    /// `NSData`, nil until set.
    Data,
    /// A `CGColorSpace`, nil until set.
    Space,
    /// An Objective-C object of the named class, nil until set.
    Object(&'static str),
}

pub(super) struct FilterKind {
    pub(super) name: &'static str,
    pub(super) display: &'static str,
    pub(super) category: &'static str,
    pub(super) inputs: &'static [(&'static str, Start)],
}

pub(super) const IMAGE: (&str, Start) = ("inputImage", Start::Image);
const BACKGROUND: (&str, Start) = ("inputBackgroundImage", Start::Image);
const MASK: (&str, Start) = ("inputMaskImage", Start::Image);
pub(super) const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
pub(super) const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const CUBE_INPUTS: [(&str, Start); 3] = [
    IMAGE,
    ("inputCubeDimension", Start::Number(2.0)),
    ("inputCubeData", Start::Data),
];

macro_rules! kind {
    ($name:literal, $display:literal, $category:expr, [$($input:expr),*]) => {
        FilterKind { name: $name, display: $display, category: $category, inputs: &[$($input),*] }
    };
}

macro_rules! over {
    ($name:literal, $display:literal) => {
        kind!($name, $display, COMPOSITE, [IMAGE, BACKGROUND])
    };
}

static FILTERS: &[FilterKind] = &[
    kind!(
        "CIColorControls",
        "Color Controls",
        COLOR_ADJUSTMENT,
        [
            IMAGE,
            ("inputSaturation", Start::Number(1.0)),
            ("inputBrightness", Start::Number(0.0)),
            ("inputContrast", Start::Number(1.0))
        ]
    ),
    kind!(
        "CIExposureAdjust",
        "Exposure Adjust",
        COLOR_ADJUSTMENT,
        [IMAGE, ("inputEV", Start::Number(0.0))]
    ),
    kind!(
        "CIGammaAdjust",
        "Gamma Adjust",
        COLOR_ADJUSTMENT,
        [IMAGE, ("inputPower", Start::Number(1.0))]
    ),
    kind!(
        "CIHueAdjust",
        "Hue Adjust",
        COLOR_ADJUSTMENT,
        [IMAGE, ("inputAngle", Start::Number(0.0))]
    ),
    kind!(
        "CIColorMatrix",
        "Color Matrix",
        COLOR_ADJUSTMENT,
        [
            IMAGE,
            ("inputRVector", Start::Vector(&[1.0, 0.0, 0.0, 0.0])),
            ("inputGVector", Start::Vector(&[0.0, 1.0, 0.0, 0.0])),
            ("inputBVector", Start::Vector(&[0.0, 0.0, 1.0, 0.0])),
            ("inputAVector", Start::Vector(&[0.0, 0.0, 0.0, 1.0])),
            ("inputBiasVector", Start::Vector(&[0.0, 0.0, 0.0, 0.0]))
        ]
    ),
    kind!(
        "CIColorClamp",
        "Color Clamp",
        COLOR_ADJUSTMENT,
        [
            IMAGE,
            ("inputMinComponents", Start::Vector(&[0.0, 0.0, 0.0, 0.0])),
            ("inputMaxComponents", Start::Vector(&[1.0, 1.0, 1.0, 1.0]))
        ]
    ),
    kind!(
        "CIWhitePointAdjust",
        "White Point Adjust",
        COLOR_ADJUSTMENT,
        [IMAGE, ("inputColor", Start::Color(WHITE))]
    ),
    kind!(
        "CILinearToSRGBToneCurve",
        "Linear to sRGB Tone Curve",
        COLOR_ADJUSTMENT,
        [IMAGE]
    ),
    kind!(
        "CISRGBToneCurveToLinear",
        "sRGB Tone Curve to Linear",
        COLOR_ADJUSTMENT,
        [IMAGE]
    ),
    kind!("CIColorInvert", "Color Invert", COLOR_EFFECT, [IMAGE]),
    kind!(
        "CIColorMonochrome",
        "Color Monochrome",
        COLOR_EFFECT,
        [
            IMAGE,
            ("inputColor", Start::Color([0.6, 0.45, 0.3, 1.0])),
            ("inputIntensity", Start::Number(1.0))
        ]
    ),
    kind!(
        "CISepiaTone",
        "Sepia Tone",
        COLOR_EFFECT,
        [IMAGE, ("inputIntensity", Start::Number(1.0))]
    ),
    kind!(
        "CIFalseColor",
        "False Color",
        COLOR_EFFECT,
        [
            IMAGE,
            ("inputColor0", Start::Color([0.3, 0.0, 0.0, 1.0])),
            ("inputColor1", Start::Color([1.0, 0.9, 0.8, 1.0]))
        ]
    ),
    kind!(
        "CIColorPosterize",
        "Color Posterize",
        COLOR_EFFECT,
        [IMAGE, ("inputLevels", Start::Number(6.0))]
    ),
    kind!("CIMaskToAlpha", "Mask to Alpha", COLOR_EFFECT, [IMAGE]),
    kind!("CIMaximumComponent", "Maximum Component", COLOR_EFFECT, [IMAGE]),
    kind!("CIMinimumComponent", "Minimum Component", COLOR_EFFECT, [IMAGE]),
    FilterKind {
        name: "CIColorCube",
        display: "Color Cube",
        category: COLOR_EFFECT,
        inputs: &CUBE_INPUTS,
    },
    kind!(
        "CIColorCubeWithColorSpace",
        "Color Cube with ColorSpace",
        COLOR_EFFECT,
        [
            IMAGE,
            ("inputCubeDimension", Start::Number(2.0)),
            ("inputCubeData", Start::Data),
            ("inputColorSpace", Start::Space)
        ]
    ),
    kind!(
        "CIGaussianBlur",
        "Gaussian Blur",
        BLUR,
        [IMAGE, ("inputRadius", Start::Number(10.0))]
    ),
    kind!(
        "CIBoxBlur",
        "Box Blur",
        BLUR,
        [IMAGE, ("inputRadius", Start::Number(10.0))]
    ),
    kind!(
        "CIAffineTransform",
        "Affine Transform",
        GEOMETRY,
        [IMAGE, ("inputTransform", Start::Transform)]
    ),
    kind!(
        "CICrop",
        "Crop",
        GEOMETRY,
        [
            IMAGE,
            (
                "inputRectangle",
                Start::Vector(&[-f64::MAX / 2.0, -f64::MAX / 2.0, f64::MAX, f64::MAX])
            )
        ]
    ),
    kind!(
        "CIAffineClamp",
        "Affine Clamp",
        TILE,
        [IMAGE, ("inputTransform", Start::Transform)]
    ),
    over!("CISourceOverCompositing", "Source Over"),
    over!("CISourceAtopCompositing", "Source Atop"),
    over!("CISourceInCompositing", "Source In"),
    over!("CISourceOutCompositing", "Source Out"),
    over!("CIMultiplyCompositing", "Multiply"),
    over!("CIAdditionCompositing", "Addition"),
    over!("CIMaximumCompositing", "Maximum"),
    over!("CIMinimumCompositing", "Minimum"),
    over!("CIMultiplyBlendMode", "Multiply Blend Mode"),
    over!("CIScreenBlendMode", "Screen Blend Mode"),
    over!("CIOverlayBlendMode", "Overlay Blend Mode"),
    over!("CIDarkenBlendMode", "Darken Blend Mode"),
    over!("CILightenBlendMode", "Lighten Blend Mode"),
    over!("CIDifferenceBlendMode", "Difference Blend Mode"),
    kind!("CIBlendWithMask", "Blend With Mask", STYLIZE, [IMAGE, BACKGROUND, MASK]),
    kind!(
        "CIBlendWithAlphaMask",
        "Blend With Alpha Mask",
        STYLIZE,
        [IMAGE, BACKGROUND, MASK]
    ),
    kind!(
        "CIConstantColorGenerator",
        "Constant Color",
        GENERATOR,
        [("inputColor", Start::Color([1.0, 0.0, 0.0, 1.0]))]
    ),
    kind!(
        "CILinearGradient",
        "Linear Gradient",
        GRADIENT,
        [
            ("inputPoint0", Start::Vector(&[0.0, 0.0])),
            ("inputPoint1", Start::Vector(&[200.0, 200.0])),
            ("inputColor0", Start::Color(WHITE)),
            ("inputColor1", Start::Color(BLACK))
        ]
    ),
    kind!(
        "CIRadialGradient",
        "Radial Gradient",
        GRADIENT,
        [
            ("inputCenter", Start::Vector(&[150.0, 150.0])),
            ("inputRadius0", Start::Number(5.0)),
            ("inputRadius1", Start::Number(100.0)),
            ("inputColor0", Start::Color(WHITE)),
            ("inputColor1", Start::Color(BLACK))
        ]
    ),
];

/// Every filter there is.
pub(super) fn all_kinds() -> impl Iterator<Item = &'static FilterKind> {
    FILTERS.iter().chain(MORE).chain(EXTRA)
}

pub(super) fn kind_named(name: &str) -> Option<usize> {
    all_kinds().position(|kind| kind.name == name)
}

/// The filter `kind_named` gave this number.
pub(super) fn kind_at(index: usize) -> Option<&'static FilterKind> {
    all_kinds().nth(index)
}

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
    /// Whether a color space input names one (a color cube then looks up in sRGB).
    fn has_space(&self, key: &'static str) -> bool;
}

/// What `outputImage` is; `None` (nil) when a needed input is missing or unusable.
pub(super) fn build(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let number = |key| inputs.number(key) as f32;
    let color = |key| inputs.color(key).map(|channel| channel as f32);
    let rgb = |key| {
        let [red, green, blue, _] = color(key);
        [red, green, blue]
    };
    // A vector input padded with zeros to four values.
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
    if MORE.iter().any(|kind| kind.name == name) {
        return build_more(name, inputs);
    }
    if EXTRA.iter().any(|kind| kind.name == name) {
        return build_extra(name, inputs);
    }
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
        _ => {
            let image = inputs.image("inputImage")?;
            let adjusted = |kernel| Recipe::Adjusted(image.clone(), kernel);
            let composite = |blend| {
                Some(Recipe::Composite {
                    front: image.clone(),
                    back: inputs.image("inputBackgroundImage")?,
                    blend,
                })
            };
            let masked = |by_alpha| {
                Some(Recipe::Masked {
                    front: image.clone(),
                    back: inputs.image("inputBackgroundImage")?,
                    mask: inputs.image("inputMaskImage")?,
                    by_alpha,
                })
            };
            let blur_amount = || inputs.number("inputRadius").clamp(0.0, LARGEST_BLUR);
            match name {
                "CIColorControls" => adjusted(Kernel::Controls {
                    saturation: number("inputSaturation"),
                    brightness: number("inputBrightness"),
                    contrast: number("inputContrast"),
                }),
                "CIExposureAdjust" => adjusted(Kernel::Exposure(number("inputEV"))),
                "CIGammaAdjust" => adjusted(Kernel::Gamma(number("inputPower"))),
                "CIHueAdjust" => adjusted(Kernel::Hue(number("inputAngle"))),
                "CIColorMatrix" => adjusted(Kernel::Matrix([
                    four("inputRVector"),
                    four("inputGVector"),
                    four("inputBVector"),
                    four("inputAVector"),
                    four("inputBiasVector"),
                ])),
                "CIColorClamp" => adjusted(Kernel::Clamp(four("inputMinComponents"), four("inputMaxComponents"))),
                "CIWhitePointAdjust" => {
                    let [red, green, blue] = rgb("inputColor");
                    adjusted(Kernel::Matrix([
                        [red, 0.0, 0.0, 0.0],
                        [0.0, green, 0.0, 0.0],
                        [0.0, 0.0, blue, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                        [0.0; 4],
                    ]))
                }
                "CILinearToSRGBToneCurve" => adjusted(Kernel::Encode),
                "CISRGBToneCurveToLinear" => adjusted(Kernel::Decode),
                "CIColorInvert" => adjusted(Kernel::Invert),
                "CIColorMonochrome" => adjusted(Kernel::Monochrome {
                    color: rgb("inputColor"),
                    intensity: number("inputIntensity"),
                }),
                "CISepiaTone" => adjusted(Kernel::Sepia(number("inputIntensity"))),
                "CIFalseColor" => adjusted(Kernel::FalseColor(color("inputColor0"), color("inputColor1"))),
                "CIColorPosterize" => adjusted(Kernel::Posterize(number("inputLevels"))),
                "CIMaskToAlpha" => adjusted(Kernel::MaskToAlpha),
                "CIMaximumComponent" => adjusted(Kernel::MaximumComponent),
                "CIMinimumComponent" => adjusted(Kernel::MinimumComponent),
                "CIColorCube" => adjusted(cube(inputs, false)?),
                "CIColorCubeWithColorSpace" => adjusted(cube(inputs, inputs.has_space("inputColorSpace"))?),
                "CIGaussianBlur" => Recipe::Gaussian(image.clone(), blur_amount()),
                "CIBoxBlur" => Recipe::Box(image.clone(), ((blur_amount() - 1.0) / 2.0).floor().max(0.0) as i64),
                "CIAffineTransform" => Recipe::Transformed(image.clone(), inputs.transform("inputTransform")),
                "CICrop" => {
                    let [x, y, width, height] = {
                        let values = inputs.vector("inputRectangle");
                        std::array::from_fn(|i| values.get(i).copied().unwrap_or(0.0))
                    };
                    let rect = Rect::new(x, y, width, height);
                    if is_endless(rect) {
                        return Some(image);
                    }
                    Recipe::Cropped(image.clone(), rect)
                }
                "CIAffineClamp" => {
                    let transform = inputs.transform("inputTransform");
                    let clamped = Recipe::Clamped(image.clone());
                    if transform == IDENTITY {
                        clamped
                    } else {
                        Recipe::Transformed(Arc::new(clamped), transform)
                    }
                }
                "CISourceOverCompositing" => composite(Blend::SourceOver)?,
                "CISourceAtopCompositing" => composite(Blend::SourceAtop)?,
                "CISourceInCompositing" => composite(Blend::SourceIn)?,
                "CISourceOutCompositing" => composite(Blend::SourceOut)?,
                "CIMultiplyCompositing" => composite(Blend::MultiplyParts)?,
                "CIAdditionCompositing" => composite(Blend::Addition)?,
                "CIMaximumCompositing" => composite(Blend::Maximum)?,
                "CIMinimumCompositing" => composite(Blend::Minimum)?,
                "CIMultiplyBlendMode" => composite(Blend::Multiply)?,
                "CIScreenBlendMode" => composite(Blend::Screen)?,
                "CIOverlayBlendMode" => composite(Blend::Overlay)?,
                "CIDarkenBlendMode" => composite(Blend::Darken)?,
                "CILightenBlendMode" => composite(Blend::Lighten)?,
                "CIDifferenceBlendMode" => composite(Blend::Difference)?,
                "CIBlendWithMask" => masked(false)?,
                "CIBlendWithAlphaMask" => masked(true)?,
                _ => return None,
            }
        }
    };
    Some(Arc::new(recipe))
}

/// The color cube kernel from `side` cubed RGBA floats.
fn cube(inputs: &dyn Inputs, in_encoded: bool) -> Option<Kernel> {
    let side = inputs.number("inputCubeDimension") as usize;
    let bytes = inputs.data("inputCubeData");
    if !(2..=LARGEST_CUBE).contains(&side) || bytes.len() != side * side * side * 4 * std::mem::size_of::<f32>() {
        return None;
    }
    let table = bytes
        .chunks_exact(4)
        .map(|word| f32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    Some(Kernel::Cube {
        side,
        table: Arc::new(table),
        in_encoded,
    })
}
