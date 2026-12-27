//! Core Graphics pixel formats of any depth: decoding a pixel to colors and encoding it back.
//!
//! Used by `super::core_graphics`, `super::converter` and `super::core_video`. Uses
//! `apple::graphics::drawing` for color space objects and `super::Half`.
//!
//! Colors are straight (not premultiplied) red, green, blue and alpha, floats from 0 to 1.
//!
//! Main parts, in order: `CgImageFormat` as programs write it, the parsed `PixelFormat`, decoding,
//! encoding and the color model conversions.

use super::color_management::{matched, Meaning, Profile};
use super::Half;
use crate::apple::graphics::drawing::{space_of, Space, ALPHA_FIRST, ALPHA_LAST, ALPHA_MASK, ALPHA_ONLY};
use crate::apple_objects::runtime::Id;

/// The most components one pixel has: cyan, magenta, yellow, black and alpha.
const MOST_COMPONENTS: usize = 5;
/// The most bytes one pixel has: five 32-bit components.
pub(super) const MOST_BYTES: usize = 20;
const FLOAT_COMPONENTS: u32 = 1 << 8;
const ORDER_MASK: u32 = 0x7000;
const ORDER_16_LITTLE: u32 = 1 << 12;
const ORDER_32_LITTLE: u32 = 2 << 12;
const PREMULTIPLIED_LAST: u32 = 1;
const PREMULTIPLIED_FIRST: u32 = 2;
const NONE_SKIP_LAST: u32 = 5;
const NONE_SKIP_FIRST: u32 = 6;
/// Marks the 5-6-5 layout in `PixelFormat::bits`.
const SIX_GREEN_BITS: u32 = 6;

/// Apple's `vImage_CGImageFormat`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct CgImageFormat {
    pub(super) bits_per_component: u32,
    pub(super) bits_per_pixel: u32,
    pub(super) color_space: Id,
    pub(super) bitmap_info: u32,
    pub(super) version: u32,
    pub(super) decode: *const f64,
    pub(super) rendering_intent: i32,
}

/// The color families a format's components can describe.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Model {
    Gray,
    Rgb,
    Cmyk,
    /// Alpha only.
    Mask,
}

/// A format that has been checked and can be read and written.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PixelFormat {
    pub(super) model: Model,
    /// What the color values mean in the format's color space.
    profile: Profile,
    bits: u32,
    float: bool,
    /// The alpha part of the bitmap info.
    alpha: u32,
    order: u32,
    pub(super) bytes: usize,
}

/// A pixel as colors: up to four color components and alpha.
#[derive(Clone, Copy, Default)]
pub(super) struct Color {
    pub(super) parts: [f32; 4],
    pub(super) alpha: f32,
}

impl PixelFormat {
    /// Reads a program's format; `model` overrides the guess from the color space and size.
    pub(super) fn new(format: &CgImageFormat) -> Option<PixelFormat> {
        let (bits, info) = (format.bits_per_component, format.bitmap_info);
        let (alpha, float) = (info & ALPHA_MASK, info & FLOAT_COMPONENTS != 0);
        if !matches!((bits, float), (5 | 8 | 16, false) | (16 | 32, true)) {
            return None;
        }
        let pixel_bits = format.bits_per_pixel;
        if pixel_bits == 0 || !pixel_bits.is_multiple_of(8) || pixel_bits as usize / 8 > MOST_BYTES {
            return None;
        }
        let components = if bits == 5 { 3 } else { (pixel_bits / bits) as usize };
        let with_alpha = alpha != 0 && alpha != ALPHA_ONLY;
        let colors = if alpha == ALPHA_ONLY {
            0
        } else {
            components.checked_sub(usize::from(with_alpha && bits != 5))?
        };
        let space = (format.color_space != 0).then(|| space_of(format.color_space));
        let model = match (colors, space) {
            (0, _) => Model::Mask,
            (1, Some(Space::Gray) | None) => Model::Gray,
            (3, Some(Space::Rgb) | None) => Model::Rgb,
            (4, _) => Model::Cmyk,
            // A space of a kind this layer does not tell apart: go by the component count.
            (1, _) => Model::Gray,
            (3, _) => Model::Rgb,
            _ => return None,
        };
        Some(PixelFormat {
            model,
            profile: Profile::of(format.color_space, model, !format.decode.is_null()),
            bits,
            float,
            alpha,
            order: info & ORDER_MASK,
            bytes: pixel_bits as usize / 8,
        })
    }

    /// Core Video's 16-bit `L565`, which no `CGImage` format describes.
    pub(super) fn five_six_five() -> PixelFormat {
        PixelFormat {
            model: Model::Rgb,
            profile: Profile::STANDARD,
            bits: SIX_GREEN_BITS,
            float: false,
            alpha: 0,
            order: ORDER_16_LITTLE,
            bytes: 2,
        }
    }

    /// Reads the values as colors of `space`.
    pub(super) fn put_in_space(&mut self, space: Id) {
        self.profile = Profile::of(space, self.model, false);
    }

    /// The color layout and space, what converting needs to know.
    pub(super) fn meaning(&self) -> Meaning {
        (self.model, self.profile)
    }

    /// Whether the values are already what drawing takes them for.
    pub(super) fn is_plain(&self) -> bool {
        self.profile == Profile::STANDARD || (self.model == Model::Gray && self.profile == Profile::GRAY)
    }

    pub(super) fn has_alpha(&self) -> bool {
        matches!(
            self.alpha,
            PREMULTIPLIED_LAST | PREMULTIPLIED_FIRST | ALPHA_LAST | ALPHA_FIRST | ALPHA_ONLY
        )
    }

    fn premultiplied(&self) -> bool {
        matches!(self.alpha, PREMULTIPLIED_LAST | PREMULTIPLIED_FIRST)
    }

    pub(super) fn color_count(&self) -> usize {
        match self.model {
            Model::Gray => 1,
            Model::Rgb => 3,
            Model::Cmyk => 4,
            Model::Mask => 0,
        }
    }

    fn alpha_first(&self) -> bool {
        matches!(self.alpha, PREMULTIPLIED_FIRST | ALPHA_FIRST | NONE_SKIP_FIRST)
    }

    /// Turns little-endian units around, so components read from the front, the most significant byte first.
    fn reorder(&self, bytes: &mut [u8]) {
        let unit = match self.order {
            ORDER_16_LITTLE => 2,
            ORDER_32_LITTLE => 4,
            _ => return,
        };
        for chunk in bytes.chunks_exact_mut(unit) {
            chunk.reverse();
        }
    }

    /// The stored components in order: whether each is a color, alpha or skipped.
    fn roles(&self) -> ([Option<usize>; MOST_COMPONENTS], usize) {
        let colors = self.color_count();
        let mut roles = [None; MOST_COMPONENTS];
        let extra = self.alpha != 0;
        let start = usize::from(extra && self.alpha_first());
        for index in 0..colors {
            roles[start + index] = Some(index);
        }
        // Alpha is role 4; a skipped component stays `None`.
        let skipped = matches!(self.alpha, NONE_SKIP_LAST | NONE_SKIP_FIRST);
        if extra && !skipped {
            roles[if self.alpha_first() { 0 } else { colors }] = Some(4);
        }
        (roles, colors + usize::from(extra))
    }

    /// Reads one pixel from `source` (`self.bytes` long).
    pub(super) fn decode(&self, source: &[u8]) -> Color {
        let mut bytes = [0u8; MOST_BYTES];
        let bytes = &mut bytes[..self.bytes];
        bytes.copy_from_slice(source);
        self.reorder(bytes);
        let mut color = Color {
            parts: [0.0; 4],
            alpha: 1.0,
        };
        if self.bits == SIX_GREEN_BITS {
            let word = u16::from_be_bytes([bytes[0], bytes[1]]);
            color.parts = [(word >> 11, 31), ((word >> 5) & 63, 63), (word & 31, 31), (0, 1)]
                .map(|(value, most): (u16, u16)| f32::from(value) / f32::from(most));
            return color;
        }
        if self.bits == 5 {
            let word = u16::from_be_bytes([bytes[0], bytes[1]]);
            // The one unused bit leads unless the format skips the last.
            let shift = if self.alpha == NONE_SKIP_LAST { 1 } else { 0 };
            for (index, part) in color.parts.iter_mut().take(3).enumerate() {
                *part = f32::from((word >> (shift + 5 * (2 - index))) & 31) / 31.0;
            }
            return color;
        }
        let (roles, count) = self.roles();
        let size = self.bits as usize / 8;
        for (role, chunk) in roles[..count].iter().zip(bytes.chunks_exact(size)) {
            let Some(role) = *role else { continue };
            let value = match (self.bits, self.float) {
                (8, _) => f32::from(chunk[0]) / 255.0,
                (16, false) => f32::from(u16::from_be_bytes([chunk[0], chunk[1]])) / 65535.0,
                (16, true) => Half(u16::from_be_bytes([chunk[0], chunk[1]])).single(),
                _ => f32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
            };
            if role == 4 {
                color.alpha = value;
            } else {
                color.parts[role] = value;
            }
        }
        if self.premultiplied() && color.alpha > 0.0 {
            for part in &mut color.parts {
                *part /= color.alpha;
            }
        }
        color
    }

    /// Writes one straight color into `target` (`self.bytes` long).
    pub(super) fn encode(&self, color: Color, target: &mut [u8]) {
        let mut color = color;
        if self.premultiplied() {
            for part in &mut color.parts {
                *part *= color.alpha;
            }
        }
        let mut bytes = [0u8; MOST_BYTES];
        let bytes = &mut bytes[..self.bytes];
        if self.bits == SIX_GREEN_BITS {
            let [red, green, blue] = [(0, 31.0), (1, 63.0), (2, 31.0)]
                .map(|(index, most): (usize, f32)| (color.parts[index].clamp(0.0, 1.0) * most + 0.5) as u16);
            bytes.copy_from_slice(&(red << 11 | green << 5 | blue).to_be_bytes());
        } else if self.bits == 5 {
            let shift = if self.alpha == NONE_SKIP_LAST { 1 } else { 0 };
            let word = color
                .parts
                .iter()
                .take(3)
                .enumerate()
                .fold(0u16, |word, (index, &part)| {
                    word | ((part.clamp(0.0, 1.0) * 31.0 + 0.5) as u16) << (shift + 5 * (2 - index))
                });
            bytes.copy_from_slice(&word.to_be_bytes());
        } else {
            let (roles, count) = self.roles();
            let size = self.bits as usize / 8;
            for (role, chunk) in roles[..count].iter().zip(bytes.chunks_exact_mut(size)) {
                let value = match *role {
                    Some(4) => color.alpha,
                    Some(index) => color.parts[index],
                    None => 1.0,
                };
                match (self.bits, self.float) {
                    (8, _) => chunk[0] = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (16, false) => {
                        chunk.copy_from_slice(&((value.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16).to_be_bytes());
                    }
                    (16, true) => chunk.copy_from_slice(&Half::from_single(value).0.to_be_bytes()),
                    _ => chunk.copy_from_slice(&value.to_be_bytes()),
                }
            }
        }
        self.reorder(bytes);
        target.copy_from_slice(bytes);
    }

    /// Converts a color of this format into `target`'s model and space, over `background` where alpha
    /// is lost.
    pub(super) fn convert(&self, color: Color, target: &PixelFormat, background: [f32; 4]) -> Color {
        adapt(
            color,
            (self.meaning(), target.meaning()),
            target.has_alpha(),
            background,
        )
    }
}

/// A color moved between spaces, flattened onto `background` when the destination keeps no alpha.
pub(super) fn adapt(color: Color, (from, to): (Meaning, Meaning), keeps_alpha: bool, background: [f32; 4]) -> Color {
    let mut result = Color {
        parts: matched(color.parts, from, to),
        alpha: color.alpha,
    };
    if !keeps_alpha && color.alpha < 1.0 {
        for (part, &behind) in result.parts.iter_mut().zip(&background) {
            *part = *part * color.alpha + behind * (1.0 - color.alpha);
        }
        result.alpha = 1.0;
    }
    result
}

/// The device formulas between gray, RGB and CMYK.
pub(super) fn change_model(parts: [f32; 4], from: Model, to: Model) -> [f32; 4] {
    if from == to || from == Model::Mask || to == Model::Mask {
        return parts;
    }
    let [red, green, blue] = match from {
        Model::Gray => [parts[0]; 3],
        Model::Cmyk => [0, 1, 2].map(|i| (1.0 - parts[i]) * (1.0 - parts[3])),
        _ => [parts[0], parts[1], parts[2]],
    };
    match to {
        Model::Gray => [0.299 * red + 0.587 * green + 0.114 * blue, 0.0, 0.0, 0.0],
        Model::Cmyk => {
            let black = 1.0 - red.max(green).max(blue);
            let ink = |value: f32| {
                if black < 1.0 {
                    (1.0 - value - black) / (1.0 - black)
                } else {
                    0.0
                }
            };
            [ink(red), ink(green), ink(blue), black]
        }
        _ => [red, green, blue, 0.0],
    }
}
