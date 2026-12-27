//! What a color space's numbers mean: each space's way to sRGB and back, and its ICC profile.
//!
//! Used by `named_colors.rs`, `color_extras.rs`, `color_data.rs` and `pixel_format.rs`. Drawing works
//! in extended sRGB, so every other space converts at its edges. Uses the `moxcms` crate for ICC
//! profiles.
//!
//! Main parts, in order: `ColorModel` and its conversions, the transfer curves, the primaries and
//! their matrices, spaces by name, then ICC, calibrated and Lab spaces and ICC bytes out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use moxcms::{ColorProfile, DataColorSpace, Layout as PixelShape, ToneReprCurve, TransformExecutor, TransformOptions};

type Matrix = [[f64; 3]; 3];
type Lanes = [f64; 3];

const WHITE_DAYLIGHT_6500: (f64, f64) = (0.3127, 0.3290);
const WHITE_DAYLIGHT_5000: (f64, f64) = (0.3457, 0.3585);
const WHITE_DAYLIGHT_6000: (f64, f64) = (0.32168, 0.33767);
const WHITE_DCI: (f64, f64) = (0.314, 0.351);
/// The brightness, in nits, that 1.0 stands for in a PQ space.
const REFERENCE_NITS: f64 = 203.0;
/// The HLG signal that 1.0 stands for.
const REFERENCE_HLG: f64 = 0.75;
const PREFIX: &str = "kCGColorSpace";

/// How a stored number relates to light.
#[derive(Clone, Copy)]
pub(super) enum Curve {
    Linear,
    Srgb,
    Gamma(f64),
    Broadcast,
    Romm,
    Quantized,
    HybridLog,
}

/// What kind of numbers a space holds.
pub(super) enum Kind {
    Rgb {
        curves: [Curve; 3],
        to_shared: Matrix,
        from_shared: Matrix,
    },
    Gray {
        curve: Curve,
    },
    Lab {
        white: Lanes,
        range: [f64; 4],
    },
    Xyz,
    Cmyk,
    Profile {
        to_shared: Arc<dyn TransformExecutor<f64> + Send + Sync>,
        from_shared: Option<Arc<dyn TransformExecutor<f64> + Send + Sync>>,
        shape: DataColorSpace,
    },
}

/// One color space whose numbers are not simply sRGB.
pub struct ColorModel {
    pub(super) kind: Kind,
    /// Whether numbers may lie outside 0 to 1.
    pub(super) extended: bool,
    /// The profile the space was made from, or the one written for it.
    icc: OnceLock<Vec<u8>>,
}

impl PartialEq for ColorModel {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl std::fmt::Debug for ColorModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ColorModel with {} numbers", self.components())
    }
}

impl ColorModel {
    fn kept(kind: Kind, extended: bool) -> &'static Self {
        Box::leak(Box::new(Self {
            kind,
            extended,
            icc: OnceLock::new(),
        }))
    }

    /// How many numbers a color has, its alpha not counted.
    pub(crate) fn components(&self) -> usize {
        match &self.kind {
            Kind::Gray { .. } => 1,
            Kind::Cmyk => 4,
            Kind::Profile { shape, .. } => match shape {
                DataColorSpace::Gray => 1,
                DataColorSpace::Cmyk => 4,
                _ => 3,
            },
            _ => 3,
        }
    }

    /// `CGColorSpaceModel`: 0 gray, 1 RGB, 2 CMYK, 3 Lab, 8 XYZ.
    pub(super) fn model_number(&self) -> i32 {
        match &self.kind {
            Kind::Lab { .. } => 3,
            Kind::Xyz => 8,
            Kind::Profile {
                shape: DataColorSpace::Lab,
                ..
            } => 3,
            _ => match self.components() {
                1 => 0,
                4 => 2,
                _ => 1,
            },
        }
    }

    /// The sRGB color, possibly outside 0 to 1, that `numbers` stand for.
    pub(super) fn to_srgb(&self, numbers: &[f64]) -> Lanes {
        let number = |index: usize| {
            let value = numbers.get(index).copied().unwrap_or(0.0);
            match self.extended || matches!(self.kind, Kind::Lab { .. }) {
                true => value,
                false => value.clamp(0.0, 1.0),
            }
        };
        match &self.kind {
            Kind::Rgb { curves, to_shared, .. } => {
                let light = [0, 1, 2].map(|lane| curves[lane].light(number(lane)));
                times(to_shared, light).map(|value| Curve::Srgb.signal(value))
            }
            Kind::Gray { curve } => {
                let value = Curve::Srgb.signal(curve.light(number(0)));
                [value; 3]
            }
            Kind::Lab { white, range } => {
                // The two color numbers stay inside the space's range.
                let held = |lane: usize| {
                    let (low, high) = (range[2 * lane], range[2 * lane + 1]);
                    number(lane + 1).max(low).min(high.max(low))
                };
                shared_from_xyz(lab_to_xyz([number(0), held(0), held(1)], *white), *white)
            }
            Kind::Xyz => shared_from_xyz([number(0), number(1), number(2)], white_point(WHITE_DAYLIGHT_5000)),
            Kind::Cmyk => {
                let black = 1.0 - number(3);
                [0, 1, 2].map(|lane| (1.0 - number(lane)) * black)
            }
            Kind::Profile { to_shared, .. } => {
                let source: Vec<f64> = (0..self.components()).map(number).collect();
                let mut result = [0.0; 3];
                match to_shared.transform(&source, &mut result) {
                    Ok(()) => result,
                    Err(_) => [number(0); 3],
                }
            }
        }
    }

    /// The numbers in this space for an sRGB color; unused places are 0.
    pub(super) fn encode_srgb(&self, color: Lanes) -> [f64; 4] {
        let held = |value: f64| match self.extended {
            true => value,
            false => value.clamp(0.0, 1.0),
        };
        let light = color.map(|value| Curve::Srgb.light(value));
        match &self.kind {
            Kind::Rgb {
                curves, from_shared, ..
            } => {
                let own = times(from_shared, light);
                let [one, two, three] = [0, 1, 2].map(|lane| held(curves[lane].signal(own[lane])));
                [one, two, three, 0.0]
            }
            Kind::Gray { curve } => {
                // D50-adapted sRGB luminance weights (the Y row of the ICC sRGB-to-XYZ D50 matrix).
                let brightness = 0.2225045 * light[0] + 0.7168786 * light[1] + 0.0606169 * light[2];
                [held(curve.signal(brightness)), 0.0, 0.0, 0.0]
            }
            Kind::Lab { white, .. } => {
                let [one, two, three] = xyz_to_lab(xyz_from_shared(light, *white), *white);
                [one, two, three, 0.0]
            }
            Kind::Xyz => {
                let [one, two, three] = xyz_from_shared(light, white_point(WHITE_DAYLIGHT_5000));
                [one, two, three, 0.0]
            }
            Kind::Cmyk => {
                let clamped = color.map(|value| value.clamp(0.0, 1.0));
                let white = clamped[0].max(clamped[1]).max(clamped[2]);
                if white <= 0.0 {
                    return [0.0, 0.0, 0.0, 1.0];
                }
                let [cyan, magenta, yellow] = clamped.map(|value| 1.0 - value / white);
                [cyan, magenta, yellow, 1.0 - white]
            }
            Kind::Profile { from_shared, .. } => {
                let mut result = [0.0; 4];
                let source = color.map(|value| value.clamp(0.0, 1.0));
                let made = from_shared
                    .as_ref()
                    .map(|transform| transform.transform(&source, &mut result[..self.components()]));
                if !matches!(made, Some(Ok(()))) {
                    result = [color[0], color[1], color[2], 0.0];
                }
                result
            }
        }
    }

    /// The ICC profile that describes the space, where one can be written.
    pub(super) fn icc_data(&self) -> Option<Vec<u8>> {
        if let Some(known) = self.icc.get() {
            return Some(known.clone());
        }
        let written = self.written_profile()?.encode().ok()?;
        Some(self.icc.get_or_init(|| written).clone())
    }

    fn written_profile(&self) -> Option<ColorProfile> {
        match &self.kind {
            Kind::Rgb { curves, to_shared, .. } => {
                let mut profile = ColorProfile::new_srgb();
                // The profile's colorants are this space's primaries as seen from D50.
                let srgb_to_xyz = rgb_to_xyz(SRGB, WHITE_DAYLIGHT_6500);
                let adapted = multiply(
                    &adaptation(white_point(WHITE_DAYLIGHT_6500), white_point(WHITE_DAYLIGHT_5000)),
                    &srgb_to_xyz,
                );
                let colorants = multiply(&adapted, to_shared);
                for (lane, colorant) in [
                    &mut profile.red_colorant,
                    &mut profile.green_colorant,
                    &mut profile.blue_colorant,
                ]
                .into_iter()
                .enumerate()
                {
                    colorant.x = colorants[0][lane];
                    colorant.y = colorants[1][lane];
                    colorant.z = colorants[2][lane];
                }
                profile.red_trc = Some(tone_curve(curves[0]));
                profile.green_trc = Some(tone_curve(curves[1]));
                profile.blue_trc = Some(tone_curve(curves[2]));
                profile.cicp = None;
                Some(profile)
            }
            Kind::Gray { curve } => {
                let mut profile = ColorProfile::new_gray_with_gamma(2.2);
                profile.gray_trc = Some(tone_curve(*curve));
                Some(profile)
            }
            Kind::Lab { .. } => Some(ColorProfile::new_lab()),
            _ => None,
        }
    }
}

/// A tone curve as ICC writes one: a table of the light each signal stands for.
fn tone_curve(curve: Curve) -> ToneReprCurve {
    const STEPS: usize = 1024;
    if matches!(curve, Curve::Linear) {
        return ToneReprCurve::Lut(Vec::new());
    }
    let table = (0..STEPS).map(|step| {
        let light = curve.light(step as f64 / (STEPS - 1) as f64);
        (light.clamp(0.0, 1.0) * 65535.0).round() as u16
    });
    ToneReprCurve::Lut(table.collect())
}

impl Curve {
    /// The light a stored number stands for; negative numbers mirror the positive ones.
    fn light(self, value: f64) -> f64 {
        let size = value.abs();
        let light = match self {
            Curve::Linear => size,
            Curve::Srgb if size <= 0.04045 => size / 12.92,
            Curve::Srgb => ((size + 0.055) / 1.055).powf(2.4),
            Curve::Gamma(gamma) => size.powf(gamma),
            Curve::Broadcast if size < 0.081 => size / 4.5,
            Curve::Broadcast => ((size + 0.099) / 1.099).powf(1.0 / 0.45),
            Curve::Romm if size < 0.03125 => size / 16.0,
            Curve::Romm => size.powf(1.8),
            Curve::Quantized => {
                let root = size.powf(1.0 / 78.84375);
                let top = (root - 0.8359375).max(0.0);
                (top / (18.8515625 - 18.6875 * root)).powf(1.0 / 0.1593017578125) * 10000.0 / REFERENCE_NITS
            }
            Curve::HybridLog => hybrid_log_light(size) / hybrid_log_light(REFERENCE_HLG),
        };
        light.copysign(value)
    }

    /// The number stored for an amount of light.
    fn signal(self, light: f64) -> f64 {
        let size = light.abs();
        let value = match self {
            Curve::Linear => size,
            Curve::Srgb if size <= 0.003_130_8 => size * 12.92,
            Curve::Srgb => 1.055 * size.powf(1.0 / 2.4) - 0.055,
            Curve::Gamma(gamma) => size.powf(1.0 / gamma),
            Curve::Broadcast if size < 0.018 => size * 4.5,
            Curve::Broadcast => 1.099 * size.powf(0.45) - 0.099,
            Curve::Romm if size < 0.001_953_125 => size * 16.0,
            Curve::Romm => size.powf(1.0 / 1.8),
            Curve::Quantized => {
                let part = (size * REFERENCE_NITS / 10000.0).powf(0.1593017578125);
                ((0.8359375 + 18.8515625 * part) / (1.0 + 18.6875 * part)).powf(78.84375)
            }
            Curve::HybridLog => {
                let scene = size * hybrid_log_light(REFERENCE_HLG);
                match scene <= 1.0 / 12.0 {
                    true => (3.0 * scene).sqrt(),
                    false => 0.17883277 * (12.0 * scene - 0.28466892).ln() + 0.55991073,
                }
            }
        };
        value.copysign(light)
    }
}

fn hybrid_log_light(signal: f64) -> f64 {
    match signal <= 0.5 {
        true => signal * signal / 3.0,
        false => (((signal - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.0,
    }
}

/// The red, green and blue of a space, as places on the chromaticity chart.
type Primaries = [(f64, f64); 3];

const SRGB: Primaries = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];
const DISPLAY_WIDE: Primaries = [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)];
const ADOBE: Primaries = [(0.64, 0.33), (0.21, 0.71), (0.15, 0.06)];
const WIDE_2020: Primaries = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)];
const ROMM: Primaries = [(0.7347, 0.2653), (0.1596, 0.8404), (0.0366, 0.0001)];
const ACES: Primaries = [(0.713, 0.293), (0.165, 0.830), (0.128, 0.044)];

fn white_point((x, y): (f64, f64)) -> Lanes {
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn times(matrix: &Matrix, value: Lanes) -> Lanes {
    matrix.map(|row| row[0] * value[0] + row[1] * value[1] + row[2] * value[2])
}

fn multiply(left: &Matrix, right: &Matrix) -> Matrix {
    let mut result = [[0.0; 3]; 3];
    for (row, line) in result.iter_mut().enumerate() {
        for (column, cell) in line.iter_mut().enumerate() {
            *cell = (0..3).map(|step| left[row][step] * right[step][column]).sum();
        }
    }
    result
}

/// The matrix that undoes `matrix`; one of zeros for a matrix that squashes colors flat.
fn inverted(matrix: &Matrix) -> Matrix {
    let [[a, b, c], [d, e, f], [g, h, i]] = *matrix;
    let determinant = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if determinant.abs() < 1e-12 {
        return [[0.0; 3]; 3];
    }
    let scaled = |value: f64| value / determinant;
    [
        [scaled(e * i - f * h), scaled(c * h - b * i), scaled(b * f - c * e)],
        [scaled(f * g - d * i), scaled(a * i - c * g), scaled(c * d - a * f)],
        [scaled(d * h - e * g), scaled(b * g - a * h), scaled(a * e - b * d)],
    ]
}

fn rgb_to_xyz(primaries: Primaries, white: (f64, f64)) -> Matrix {
    let columns = primaries.map(white_point);
    let plain: Matrix = [0, 1, 2].map(|row| [columns[0][row], columns[1][row], columns[2][row]]);
    let weights = times(&inverted(&plain), white_point(white));
    plain.map(|row| [row[0] * weights[0], row[1] * weights[1], row[2] * weights[2]])
}

/// Bradford's way of seeing colors under one white as they would look under another.
fn adaptation(from: Lanes, to: Lanes) -> Matrix {
    let cones: Matrix = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let (before, after) = (times(&cones, from), times(&cones, to));
    let scale: Matrix = [
        [after[0] / before[0], 0.0, 0.0],
        [0.0, after[1] / before[1], 0.0],
        [0.0, 0.0, after[2] / before[2]],
    ];
    multiply(&inverted(&cones), &multiply(&scale, &cones))
}

/// Linear sRGB from XYZ measured under `white`.
fn linear_from_xyz(white: Lanes) -> Matrix {
    let to_srgb = inverted(&rgb_to_xyz(SRGB, WHITE_DAYLIGHT_6500));
    multiply(&to_srgb, &adaptation(white, white_point(WHITE_DAYLIGHT_6500)))
}

fn shared_from_xyz(xyz: Lanes, white: Lanes) -> Lanes {
    times(&linear_from_xyz(white), xyz).map(|value| Curve::Srgb.signal(value))
}

fn xyz_from_shared(light: Lanes, white: Lanes) -> Lanes {
    times(&inverted(&linear_from_xyz(white)), light)
}

fn lab_to_xyz([lightness, a, b]: Lanes, white: Lanes) -> Lanes {
    let middle = (lightness + 16.0) / 116.0;
    let parts = [middle + a / 500.0, middle, middle - b / 200.0];
    let opened = parts.map(|part| match part > 6.0 / 29.0 {
        true => part.powi(3),
        false => 3.0 * (6.0f64 / 29.0).powi(2) * (part - 4.0 / 29.0),
    });
    [opened[0] * white[0], opened[1] * white[1], opened[2] * white[2]]
}

fn xyz_to_lab(xyz: Lanes, white: Lanes) -> Lanes {
    let part = |lane: usize| {
        let share = xyz[lane] / white[lane];
        match share > (6.0f64 / 29.0).powi(3) {
            true => share.cbrt(),
            false => share / (3.0 * (6.0f64 / 29.0).powi(2)) + 4.0 / 29.0,
        }
    };
    [
        116.0 * part(1) - 16.0,
        500.0 * (part(0) - part(1)),
        200.0 * (part(1) - part(2)),
    ]
}

fn rgb_kind(curve: Curve, primaries: Primaries, white: (f64, f64)) -> Kind {
    let to_xyz = rgb_to_xyz(primaries, white);
    let to_shared = multiply(&linear_from_xyz(white_point(white)), &to_xyz);
    Kind::Rgb {
        curves: [curve; 3],
        to_shared,
        from_shared: inverted(&to_shared),
    }
}

/// The model behind a named space; `None` for the ones whose numbers are plain sRGB or sRGB gray.
pub(super) fn named_model(name: &str) -> Option<&'static ColorModel> {
    static MADE: Mutex<Option<HashMap<String, &'static ColorModel>>> = Mutex::new(None);
    let word = name.strip_prefix(PREFIX)?;
    let plain = [
        "DeviceRGB",
        "DeviceGray",
        "SRGB",
        "GenericRGB",
        "GenericGray",
        "GenericGrayGamma2_2",
    ];
    if plain.contains(&word) {
        return None;
    }
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = made.get_or_insert_with(HashMap::new);
    if let Some(&model) = known.get(word) {
        return Some(model);
    }
    let extended = word.starts_with("Extended");
    let linear = word.contains("Linear");
    let curve = |usual: Curve| match () {
        _ if linear => Curve::Linear,
        _ if word.ends_with("PQ") => Curve::Quantized,
        _ if word.ends_with("HLG") => Curve::HybridLog,
        _ if word.ends_with("sRGBGamma") => Curve::Srgb,
        _ => usual,
    };
    let kind = match () {
        _ if word.contains("Gray") => Kind::Gray {
            curve: curve(Curve::Srgb),
        },
        _ if word == "GenericLab" => Kind::Lab {
            white: white_point(WHITE_DAYLIGHT_5000),
            range: [-128.0, 127.0, -128.0, 127.0],
        },
        _ if word == "GenericXYZ" => Kind::Xyz,
        _ if word.ends_with("CMYK") => Kind::Cmyk,
        _ if word == "DCIP3" => rgb_kind(curve(Curve::Gamma(2.6)), DISPLAY_WIDE, WHITE_DCI),
        _ if word.contains("P3") => rgb_kind(curve(Curve::Srgb), DISPLAY_WIDE, WHITE_DAYLIGHT_6500),
        _ if word.contains("2020") || word.contains("2100") => {
            rgb_kind(curve(Curve::Broadcast), WIDE_2020, WHITE_DAYLIGHT_6500)
        }
        _ if word.contains("709") => rgb_kind(curve(Curve::Broadcast), SRGB, WHITE_DAYLIGHT_6500),
        _ if word.contains("AdobeRGB") => rgb_kind(curve(Curve::Gamma(563.0 / 256.0)), ADOBE, WHITE_DAYLIGHT_6500),
        _ if word.contains("ROMM") => rgb_kind(curve(Curve::Romm), ROMM, WHITE_DAYLIGHT_5000),
        _ if word.contains("ACES") => rgb_kind(Curve::Linear, ACES, WHITE_DAYLIGHT_6000),
        _ if word.contains("SRGB") || word.contains("RGB") => rgb_kind(curve(Curve::Srgb), SRGB, WHITE_DAYLIGHT_6500),
        _ => return None,
    };
    let model = ColorModel::kept(kind, extended);
    known.insert(word.to_string(), model);
    Some(model)
}

/// The space an ICC profile describes; `None` for bytes that are no usable profile.
pub(super) fn profile_model(bytes: &[u8]) -> Option<&'static ColorModel> {
    /// Unusable profiles are kept too, for a page may name one again and again.
    type Known = Vec<(Vec<u8>, Option<&'static ColorModel>)>;
    static MADE: Mutex<Known> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, model)) = made.iter().find(|(known, _)| known == bytes) {
        return *model;
    }
    let model = model_of_profile(bytes);
    /// How many unusable ones are kept; the oldest makes room.
    const MOST_UNUSABLE: usize = 8;
    let mut unusable = made.iter().enumerate().filter(|(_, (_, model))| model.is_none());
    let oldest = unusable.next().map(|(place, _)| place);
    if let Some(oldest) = oldest.filter(|_| model.is_none() && unusable.count() + 1 >= MOST_UNUSABLE) {
        made.remove(oldest);
    }
    made.push((bytes.to_vec(), model));
    model
}

fn model_of_profile(bytes: &[u8]) -> Option<&'static ColorModel> {
    let profile = ColorProfile::new_from_slice(bytes).ok()?;
    let shared = ColorProfile::new_srgb();
    let shape = match profile.color_space {
        DataColorSpace::Gray => PixelShape::Gray,
        DataColorSpace::Cmyk => PixelShape::Rgba,
        DataColorSpace::Rgb | DataColorSpace::Lab => PixelShape::Rgb,
        _ => return None,
    };
    let options = TransformOptions::default();
    let to_shared = profile
        .create_transform_f64(shape, &shared, PixelShape::Rgb, options)
        .ok()?;
    let from_shared = shared
        .create_transform_f64(PixelShape::Rgb, &profile, shape, options)
        .ok();
    let kind = Kind::Profile {
        to_shared,
        from_shared,
        shape: profile.color_space,
    };
    let model = ColorModel::kept(kind, false);
    let _ = model.icc.set(bytes.to_vec());
    Some(model)
}

/// An RGB space given by its white point, a gamma for each channel and its matrix to XYZ.
pub(super) fn calibrated_rgb(white: Lanes, gamma: Lanes, matrix: [f64; 9]) -> &'static ColorModel {
    // The matrix is given column by column: where red, green and blue land.
    let to_xyz: Matrix = [0, 1, 2].map(|row| [matrix[row], matrix[3 + row], matrix[6 + row]]);
    let to_shared = multiply(&linear_from_xyz(white), &to_xyz);
    let kind = Kind::Rgb {
        curves: gamma.map(Curve::Gamma),
        to_shared,
        from_shared: inverted(&to_shared),
    };
    ColorModel::kept(kind, false)
}

pub(super) fn calibrated_gray(gamma: f64) -> &'static ColorModel {
    let kind = Kind::Gray {
        curve: Curve::Gamma(gamma),
    };
    ColorModel::kept(kind, false)
}

pub(super) fn lab(white: Lanes, range: [f64; 4]) -> &'static ColorModel {
    ColorModel::kept(Kind::Lab { white, range }, false)
}
