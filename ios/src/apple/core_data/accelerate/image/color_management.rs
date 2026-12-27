//! What a pixel's numbers mean in its color space, and moving a color from one space to another.
//!
//! Used by `super::converter_formats` and `super::sides`. Uses `apple::graphics::drawing` for color space
//! objects and their names, and `apple::graphics::core_image` for the sRGB transfer curves.
//!
//! Colors travel through linear light with sRGB's primaries and white.
//!
//! Main parts, in order: `Curve`, `Primaries`, `Profile` and reading it from a space, Lab, and moving
//! a color between two profiles.

use super::converter_formats::{change_model, Model};
use crate::apple::graphics::core_image::{to_encoded, to_linear};
use crate::apple::graphics::drawing::{is_lab_space, space_name_of, space_of, Palette, Space};
use crate::apple_objects::runtime::Id;

type Matrix = [[f32; 3]; 3];

const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// The luminance of sRGB's primaries.
const LUMINANCE: [f32; 3] = [0.212_672_9, 0.715_152_2, 0.072_175];

/// How stored values relate to linear light.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Curve {
    Srgb,
    Linear,
    /// A plain power, with the exponent in thousandths.
    Power(u16),
    /// The camera curve of BT.709 and BT.2020.
    Video,
    /// SMPTE ST 2084; a linear 1 is 100 candelas per square meter.
    Quantizer,
    /// The hybrid log-gamma curve of BT.2100; a linear 1 is a signal of one half.
    HybridLog,
}

impl Curve {
    /// Stored value to linear light; negative values mirror, for the extended ranges.
    fn linear(self, value: f32) -> f32 {
        let size = value.abs();
        let light = match self {
            Curve::Srgb => to_linear(size),
            Curve::Linear => size,
            Curve::Power(thousandths) => size.powf(f32::from(thousandths) / 1000.0),
            Curve::Video if size < 0.081 => size / 4.5,
            Curve::Video => ((size + 0.099) / 1.099).powf(1.0 / 0.45),
            Curve::Quantizer => {
                let root = size.powf(32.0 / 2523.0);
                let top = (root - 107.0 / 128.0).max(0.0);
                100.0 * (top / (2413.0 / 128.0 - 2392.0 / 128.0 * root)).powf(16384.0 / 2610.0)
            }
            Curve::HybridLog if size <= 0.5 => 12.0 * size * size / 3.0,
            Curve::HybridLog => ((size - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92,
        };
        light.copysign(value)
    }

    /// Linear light to the stored value.
    fn encoded(self, light: f32) -> f32 {
        let size = light.abs();
        let value = match self {
            Curve::Srgb => to_encoded(size),
            Curve::Linear => size,
            Curve::Power(thousandths) => size.powf(1000.0 / f32::from(thousandths)),
            Curve::Video if size < 0.018 => size * 4.5,
            Curve::Video => 1.099 * size.powf(0.45) - 0.099,
            Curve::Quantizer => {
                let root = (size / 100.0).powf(2610.0 / 16384.0);
                ((107.0 / 128.0 + 2413.0 / 128.0 * root) / (1.0 + 2392.0 / 128.0 * root)).powf(2523.0 / 32.0)
            }
            Curve::HybridLog if size <= 1.0 => (size / 4.0).sqrt(),
            Curve::HybridLog => 0.178_832_77 * (size - 0.284_668_92).ln() + 0.559_910_7,
        };
        value.copysign(light)
    }
}

/// The red, green and blue a space mixes its colors from.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Primaries {
    Srgb,
    DisplayP3,
    AdobeRgb,
    Bt2020,
    ProPhoto,
    AcesCg,
}

impl Primaries {
    /// Linear colors of these primaries to linear sRGB, and back; white points adapted to D65.
    fn matrices(self) -> (Matrix, Matrix) {
        match self {
            Primaries::Srgb => (IDENTITY, IDENTITY),
            Primaries::DisplayP3 => (
                [
                    [1.224_940_1, -0.224_940_4, 0.0],
                    [-0.042_056_9, 1.042_057_1, 0.0],
                    [-0.019_637_6, -0.078_636_1, 1.098_273_5],
                ],
                [
                    [0.822_462_1, 0.177_538, 0.0],
                    [0.033_194_1, 0.966_805_8, 0.0],
                    [0.017_082_7, 0.072_397_4, 0.910_519_9],
                ],
            ),
            Primaries::AdobeRgb => (
                [
                    [1.398_355_7, -0.398_355_7, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, -0.042_928_9, 1.042_928_9],
                ],
                [
                    [0.715_125_6, 0.284_874_4, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.041_161_9, 0.958_838_1],
                ],
            ),
            Primaries::Bt2020 => (
                [
                    [1.660_491, -0.587_641_1, -0.072_849_9],
                    [-0.124_550_5, 1.132_899_9, -0.008_349_4],
                    [-0.018_150_8, -0.100_578_9, 1.118_729_7],
                ],
                [
                    [0.627_403_9, 0.329_283, 0.043_313_1],
                    [0.069_097_3, 0.919_540_4, 0.011_362_3],
                    [0.016_391_4, 0.088_013_3, 0.895_595_3],
                ],
            ),
            Primaries::ProPhoto => (
                [
                    [2.034_11, -0.727_61, -0.306_5],
                    [-0.228_81, 1.231_73, -0.002_92],
                    [-0.008_57, -0.153_29, 1.161_85],
                ],
                [
                    [0.529_31, 0.330_14, 0.140_55],
                    [0.098_38, 0.873_48, 0.028_14],
                    [0.016_88, 0.117_64, 0.865_48],
                ],
            ),
            Primaries::AcesCg => (
                [
                    [1.705_05, -0.621_79, -0.083_26],
                    [-0.130_26, 1.140_8, -0.010_55],
                    [-0.024, -0.128_97, 1.152_97],
                ],
                [
                    [0.613_09, 0.339_52, 0.047_37],
                    [0.070_19, 0.916_35, 0.013_45],
                    [0.020_62, 0.109_57, 0.869_81],
                ],
            ),
        }
    }
}

/// What a format's color values mean.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Profile {
    /// Red, green and blue; device RGB is sRGB.
    Rgb(Primaries, Curve),
    Gray(Curve),
    /// Lightness and two color axes; `ramped` says a decode ramp already gave them their ranges.
    Lab {
        ramped: bool,
    },
    /// Numbers into a palette of sRGB colors.
    Indexed(&'static Palette),
}

impl Profile {
    /// Device RGB, or a format without a color space.
    pub(super) const STANDARD: Profile = Profile::Rgb(Primaries::Srgb, Curve::Srgb);
    /// Device gray.
    pub(super) const GRAY: Profile = Profile::Gray(Curve::Srgb);

    /// The profile of a `CGColorSpace` object (null means device values).
    pub(super) fn of(space: Id, model: Model, ramped: bool) -> Profile {
        let gray = model == Model::Gray;
        let plain = if gray { Profile::GRAY } else { Profile::STANDARD };
        if space == 0 {
            return plain;
        }
        if let Space::Indexed(palette) = space_of(space) {
            return Profile::Indexed(palette);
        }
        if is_lab_space(space) {
            return Profile::Lab { ramped };
        }
        let Some(name) = space_name_of(space) else {
            return plain;
        };
        let has = |word: &str| name.contains(word);
        let (primaries, curve) = if has("DisplayP3") {
            (Primaries::DisplayP3, Curve::Srgb)
        } else if has("DCIP3") {
            (Primaries::DisplayP3, Curve::Power(2600))
        } else if has("AdobeRGB") {
            (Primaries::AdobeRgb, Curve::Power(2199))
        } else if has("2020") || has("2100") {
            (Primaries::Bt2020, Curve::Video)
        } else if has("709") {
            (Primaries::Srgb, Curve::Video)
        } else if has("ROMM") {
            (Primaries::ProPhoto, Curve::Power(1800))
        } else if has("ACESCG") {
            (Primaries::AcesCg, Curve::Linear)
        } else if has("Gamma2_2") {
            (Primaries::Srgb, Curve::Power(2200))
        } else {
            (Primaries::Srgb, Curve::Srgb)
        };
        let curve = if has("Linear") {
            Curve::Linear
        } else if has("_PQ") {
            Curve::Quantizer
        } else if has("_HLG") {
            Curve::HybridLog
        } else {
            curve
        };
        if gray {
            Profile::Gray(curve)
        } else {
            Profile::Rgb(primaries, curve)
        }
    }

    /// The linear sRGB light of a color stored in this profile as `model` says.
    fn light(self, parts: [f32; 4], model: Model) -> [f32; 3] {
        // CMYK has no profile of its own: the device formula gives its sRGB values.
        if model == Model::Cmyk {
            let [red, green, blue, _] = change_model(parts, Model::Cmyk, Model::Rgb);
            return [red, green, blue].map(|value| Curve::Srgb.linear(value));
        }
        match self {
            Profile::Rgb(primaries, curve) => {
                let linear = [parts[0], parts[1], parts[2]].map(|value| curve.linear(value));
                multiply(primaries.matrices().0, linear)
            }
            Profile::Gray(curve) => [curve.linear(parts[0]); 3],
            Profile::Lab { ramped } => from_lab(parts, ramped),
            Profile::Indexed(palette) => {
                let entry = palette[(parts[0] * 255.0).round().clamp(0.0, 255.0) as usize];
                entry.map(|value| Curve::Srgb.linear(f32::from(value) / 255.0))
            }
        }
    }

    /// The stored values of linear sRGB `light` in this profile, laid out as `model` says.
    fn stored(self, light: [f32; 3], model: Model) -> [f32; 4] {
        if model == Model::Cmyk {
            let [red, green, blue] = light.map(|value| Curve::Srgb.encoded(value));
            return change_model([red, green, blue, 0.0], Model::Rgb, Model::Cmyk);
        }
        match self {
            Profile::Rgb(primaries, curve) => {
                let [red, green, blue] = multiply(primaries.matrices().1, light).map(|value| curve.encoded(value));
                [red, green, blue, 0.0]
            }
            Profile::Gray(curve) => {
                let luminance = light.iter().zip(LUMINANCE).map(|(value, share)| value * share).sum();
                [curve.encoded(luminance), 0.0, 0.0, 0.0]
            }
            Profile::Lab { ramped } => to_lab(light, ramped),
            Profile::Indexed(palette) => {
                let wanted = light.map(|value| Curve::Srgb.encoded(value).clamp(0.0, 1.0) * 255.0);
                let distance = |entry: &[u8; 3]| -> f32 {
                    entry
                        .iter()
                        .zip(wanted)
                        .map(|(&value, wanted)| (f32::from(value) - wanted).powi(2))
                        .sum()
                };
                let nearest = (0..palette.len())
                    .min_by(|&one, &other| distance(&palette[one]).total_cmp(&distance(&palette[other])))
                    .unwrap_or(0);
                [nearest as f32 / 255.0, 0.0, 0.0, 0.0]
            }
        }
    }
}

fn multiply(matrix: Matrix, values: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * values[0] + row[1] * values[1] + row[2] * values[2])
}

/// D50 white in XYZ, the white of Lab.
const LAB_WHITE: [f32; 3] = [0.964_22, 1.0, 0.825_21];
/// XYZ with D50 white to linear sRGB, and back (Bradford adapted).
const XYZ_TO_RGB: Matrix = [
    [3.133_856, -1.616_866_7, -0.490_614_6],
    [-0.978_768_4, 1.916_141_5, 0.033_454],
    [0.071_945_3, -0.228_991_4, 1.405_242_7],
];
const RGB_TO_XYZ: Matrix = [
    [0.436_074_7, 0.385_064_9, 0.143_080_4],
    [0.222_504_5, 0.716_878_6, 0.060_616_9],
    [0.013_932_2, 0.097_104_5, 0.714_173_3],
];
const LAB_STEP: f32 = 6.0 / 29.0;

/// Without a decode ramp, the stored 0 to 1 cover a lightness of 0 to 100 and axes of -128 to 127.
fn from_lab(parts: [f32; 4], ramped: bool) -> [f32; 3] {
    let [lightness, first, second] = if ramped {
        [parts[0], parts[1], parts[2]]
    } else {
        [parts[0] * 100.0, parts[1] * 255.0 - 128.0, parts[2] * 255.0 - 128.0]
    };
    let middle = (lightness + 16.0) / 116.0;
    let shares = [middle + first / 500.0, middle, middle - second / 200.0].map(|value| {
        if value > LAB_STEP {
            value * value * value
        } else {
            3.0 * LAB_STEP * LAB_STEP * (value - 4.0 / 29.0)
        }
    });
    let xyz = [0, 1, 2].map(|axis| shares[axis] * LAB_WHITE[axis]);
    multiply(XYZ_TO_RGB, xyz)
}

fn to_lab(light: [f32; 3], ramped: bool) -> [f32; 4] {
    let xyz = multiply(RGB_TO_XYZ, light);
    let [first, second, third] = [0, 1, 2].map(|axis| {
        let share = xyz[axis] / LAB_WHITE[axis];
        if share > LAB_STEP * LAB_STEP * LAB_STEP {
            share.cbrt()
        } else {
            share / (3.0 * LAB_STEP * LAB_STEP) + 4.0 / 29.0
        }
    });
    let lab = [
        116.0 * second - 16.0,
        500.0 * (first - second),
        200.0 * (second - third),
    ];
    if ramped {
        [lab[0], lab[1], lab[2], 0.0]
    } else {
        [lab[0] / 100.0, (lab[1] + 128.0) / 255.0, (lab[2] + 128.0) / 255.0, 0.0]
    }
}

/// How a side's numbers are laid out and what they mean.
pub(super) type Meaning = (Model, Profile);

/// Moves a color's parts between two meanings; equal ones keep the numbers exactly.
pub(super) fn matched(parts: [f32; 4], (from_model, from): Meaning, (to_model, to): Meaning) -> [f32; 4] {
    let same = from_model == to_model && from == to;
    if same || from_model == Model::Mask || to_model == Model::Mask {
        return parts;
    }
    to.stored(from.light(parts, from_model), to_model)
}
