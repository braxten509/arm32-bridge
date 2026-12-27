//! PDF color spaces, and the sRGB color their numbers stand for.
//!
//! Used by `painter`, `images` and `shadings`. Uses `values`, `functions` and the color models of
//! Core Graphics (`color_models`).
//!
//! Main parts, in order: `ColorSpace`, reading one, converting numbers, and the kept models of
//! calibrated spaces.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::functions::Function;
use super::values::{Book, Dictionary};
use crate::apple::graphics::drawing::color_extras::cmyk_to_rgba;
use crate::apple::graphics::drawing::color_models::{calibrated_gray, calibrated_rgb, lab, profile_model, ColorModel};
use crate::apple::graphics::drawing::pdf::parser::PdfValue;

/// Spaces defined through other spaces go no deeper than this.
const MOST_NESTING: usize = 8;

#[derive(Clone)]
pub(super) enum ColorSpace {
    Gray,
    Rgb,
    Cmyk,
    Model(&'static ColorModel),
    Indexed {
        base: Box<ColorSpace>,
        palette: Arc<Vec<u8>>,
    },
    /// `Separation` and `DeviceN`: tints that a function turns into the alternate space.
    Tint {
        parts: usize,
        alternate: Box<ColorSpace>,
        function: Arc<Function>,
    },
    /// The space of the color an uncolored pattern takes, when there is one.
    Pattern(Option<Box<ColorSpace>>),
}

/// The model made before for `key`, or the one `make` gives now.
fn kept(key: Vec<u64>, make: impl FnOnce() -> &'static ColorModel) -> &'static ColorModel {
    static MODELS: Mutex<Option<HashMap<Vec<u64>, &'static ColorModel>>> = Mutex::new(None);
    let mut models = MODELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    models.get_or_insert_with(HashMap::new).entry(key).or_insert_with(make)
}

fn key_of(kind: u64, numbers: &[f64]) -> Vec<u64> {
    std::iter::once(kind)
        .chain(numbers.iter().map(|number| number.to_bits()))
        .collect()
}

impl ColorSpace {
    /// The space `value` names; `resources` holds the ones given names of their own.
    pub(super) fn read<'a>(book: Book<'a>, value: &'a PdfValue, resources: &'a Dictionary) -> Self {
        Self::read_nested(book, value, resources, 0)
    }

    fn read_nested<'a>(book: Book<'a>, value: &'a PdfValue, resources: &'a Dictionary, depth: usize) -> Self {
        if depth > MOST_NESTING {
            return Self::Gray;
        }
        let deeper = |value: &'a PdfValue| Self::read_nested(book, value, resources, depth + 1);
        let named = book.dictionary(book.get(resources, "ColorSpace"));
        let value = book.follow(value);
        if let PdfValue::Name(name) = value {
            let own = |default: &str, plain: Self| {
                let given = book.get(named, default);
                match given {
                    PdfValue::Null => plain,
                    given => deeper(given),
                }
            };
            return match name.as_str() {
                "DeviceGray" | "G" => own("DefaultGray", Self::Gray),
                "DeviceRGB" | "RGB" => own("DefaultRGB", Self::Rgb),
                "DeviceCMYK" | "CMYK" => own("DefaultCMYK", Self::Cmyk),
                "CalGray" => Self::Gray,
                "CalRGB" => Self::Rgb,
                "Pattern" => Self::Pattern(None),
                other => match book.get(named, other) {
                    PdfValue::Null => Self::Gray,
                    given => deeper(given),
                },
            };
        }
        let items = book.array(value);
        let Some(family) = items.first() else { return Self::Gray };
        let item = |place: usize| items.get(place).unwrap_or(&PdfValue::Null);
        let settings = || book.dictionary(item(1));
        match book.name(family) {
            "CalGray" => {
                let gamma = book.number(book.get(settings(), "Gamma")).unwrap_or(1.0);
                Self::Model(kept(key_of(1, &[gamma]), || calibrated_gray(gamma)))
            }
            "CalRGB" => {
                let white = book.exactly(book.get(settings(), "WhitePoint"), [0.9505, 1.0, 1.089]);
                let gamma = book.exactly(book.get(settings(), "Gamma"), [1.0; 3]);
                let unit = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
                let matrix = book.exactly(book.get(settings(), "Matrix"), unit);
                let numbers = [&white[..], &gamma, &matrix].concat();
                Self::Model(kept(key_of(2, &numbers), || calibrated_rgb(white, gamma, matrix)))
            }
            "Lab" => {
                let white = book.exactly(book.get(settings(), "WhitePoint"), [0.9505, 1.0, 1.089]);
                let range = book.exactly(book.get(settings(), "Range"), [-100.0, 100.0, -100.0, 100.0]);
                let numbers = [&white[..], &range].concat();
                Self::Model(kept(key_of(3, &numbers), || lab(white, range)))
            }
            "ICCBased" => {
                let profile = book.stream(item(1));
                let model = profile.as_ref().and_then(|(_, data)| profile_model(&data.bytes));
                match (model, profile) {
                    (Some(model), _) => Self::Model(model),
                    (None, Some((entries, _))) => match book.get(entries, "Alternate") {
                        PdfValue::Null => match book.number(book.get(entries, "N")) {
                            Some(3.0) => Self::Rgb,
                            Some(4.0) => Self::Cmyk,
                            _ => Self::Gray,
                        },
                        alternate => deeper(alternate),
                    },
                    _ => Self::Gray,
                }
            }
            "Indexed" | "I" => {
                let palette = match book.follow(item(3)) {
                    PdfValue::String(bytes) => bytes.clone(),
                    table => book.stream(table).map(|(_, data)| data.bytes).unwrap_or_default(),
                };
                Self::Indexed {
                    base: Box::new(deeper(item(1))),
                    palette: Arc::new(palette),
                }
            }
            "Separation" | "DeviceN" => {
                let parts = match book.follow(item(1)) {
                    PdfValue::Array(names) => names.len(),
                    _ => 1,
                };
                match Function::read(book, item(3)) {
                    Some(function) => Self::Tint {
                        parts,
                        alternate: Box::new(deeper(item(2))),
                        function: Arc::new(function),
                    },
                    None => Self::Gray,
                }
            }
            "Pattern" => Self::Pattern(items.get(1).map(|base| Box::new(deeper(base)))),
            _ => deeper(family),
        }
    }

    /// How many numbers one color takes.
    pub(super) fn parts(&self) -> usize {
        match self {
            Self::Gray | Self::Indexed { .. } => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
            Self::Model(model) => model.components(),
            Self::Tint { parts, .. } => *parts,
            Self::Pattern(base) => base.as_ref().map_or(0, |base| base.parts()),
        }
    }

    /// The color selected when the space is chosen: black, or no tint taken away.
    pub(super) fn first_color(&self) -> Vec<f64> {
        match self {
            Self::Cmyk => vec![0.0, 0.0, 0.0, 1.0],
            Self::Tint { parts, .. } => vec![1.0; *parts],
            other => vec![0.0; other.parts()],
        }
    }

    /// Straight red, green and blue of `numbers`.
    pub(super) fn rgb(&self, numbers: &[f64]) -> [f64; 3] {
        let at = |place: usize| numbers.get(place).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        match self {
            Self::Gray => [at(0); 3],
            Self::Rgb => [at(0), at(1), at(2)],
            Self::Cmyk => {
                let [red, green, blue, _] = cmyk_to_rgba(at(0), at(1), at(2), at(3), 1.0);
                [red, green, blue]
            }
            Self::Model(model) => model.to_srgb(numbers).map(|channel| channel.clamp(0.0, 1.0)),
            Self::Indexed { base, palette } => {
                let width = base.parts();
                let last = (palette.len() / width.max(1)).saturating_sub(1);
                let index = (numbers.first().copied().unwrap_or(0.0).max(0.0) as usize).min(last);
                let entry = palette.get(index * width..(index + 1) * width).unwrap_or(&[]);
                let values: Vec<f64> = entry
                    .iter()
                    .enumerate()
                    .map(|(n, &byte)| base.spread(n, byte))
                    .collect();
                base.rgb(&values)
            }
            Self::Tint {
                alternate, function, ..
            } => alternate.rgb(&function.apply(numbers)),
            Self::Pattern(base) => base.as_ref().map_or([0.0; 3], |base| base.rgb(numbers)),
        }
    }

    /// A palette byte as the number of this space's part `place`.
    fn spread(&self, place: usize, byte: u8) -> f64 {
        let part = f64::from(byte) / 255.0;
        // Lab counts lightness to 100 and the other two on either side of zero.
        match self {
            Self::Model(model) if model.model_number() == LAB_MODEL => match place {
                0 => part * 100.0,
                _ => part * 255.0 - 128.0,
            },
            _ => part,
        }
    }
}

/// `kCGColorSpaceModelLab`.
const LAB_MODEL: i32 = 3;
