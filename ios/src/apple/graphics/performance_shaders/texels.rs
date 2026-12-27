//! Turns the bytes of Metal's pixel formats into numbers and back.
//!
//! Used by `super::picture` and `super::arrays` to read and write textures, images and buffers on the
//! processor. Uses `graphics::model_io::buffers` for half floats.
//!
//! Main parts, in order: `Part` (how one number is stored), `Layout` (how a pixel format is laid out),
//! reading and writing one number, and reading and writing rows of pixels.

use crate::apple::graphics::model_io::buffers::{f32_to_half, half_to_f32};

/// How one number is stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    Unorm8,
    Srgb8,
    Snorm8,
    Uint8,
    Sint8,
    Unorm16,
    Snorm16,
    Uint16,
    Sint16,
    Half,
    Uint32,
    Sint32,
    Float,
}

impl Part {
    pub(super) fn bytes(self) -> usize {
        match self {
            Part::Unorm8 | Part::Srgb8 | Part::Snorm8 | Part::Uint8 | Part::Sint8 => 1,
            Part::Unorm16 | Part::Snorm16 | Part::Uint16 | Part::Sint16 | Part::Half => 2,
            Part::Uint32 | Part::Sint32 | Part::Float => 4,
        }
    }
}

/// How one pixel of a format is laid out.
#[derive(Clone, Copy, Debug)]
pub(super) enum Layout {
    /// This many numbers in a row, red first.
    Plain(Part, usize),
    /// Four 8-bit numbers, blue first.
    BlueFirst(Part),
    /// Alpha alone.
    Alpha,
    /// Ten bits each of red, green and blue, and two of alpha; `true` when blue is lowest.
    TenBit { blue_first: bool, whole: bool },
    /// Eleven, eleven and ten bit floating point numbers.
    SmallFloats,
    /// Three nine-bit numbers sharing one exponent.
    SharedExponent,
}

impl Layout {
    /// The layout of an `MTLPixelFormat`, if this file knows it.
    pub(super) fn of(format: usize) -> Option<Layout> {
        use Layout::Plain;
        Some(match format {
            1 => Layout::Alpha,
            10 => Plain(Part::Unorm8, 1),
            11 => Plain(Part::Srgb8, 1),
            12 => Plain(Part::Snorm8, 1),
            13 => Plain(Part::Uint8, 1),
            14 => Plain(Part::Sint8, 1),
            20 | 250 => Plain(Part::Unorm16, 1),
            22 => Plain(Part::Snorm16, 1),
            23 => Plain(Part::Uint16, 1),
            24 => Plain(Part::Sint16, 1),
            25 => Plain(Part::Half, 1),
            30 => Plain(Part::Unorm8, 2),
            31 => Plain(Part::Srgb8, 2),
            32 => Plain(Part::Snorm8, 2),
            33 => Plain(Part::Uint8, 2),
            34 => Plain(Part::Sint8, 2),
            53 => Plain(Part::Uint32, 1),
            54 => Plain(Part::Sint32, 1),
            55 | 252 => Plain(Part::Float, 1),
            60 => Plain(Part::Unorm16, 2),
            62 => Plain(Part::Snorm16, 2),
            63 => Plain(Part::Uint16, 2),
            64 => Plain(Part::Sint16, 2),
            65 => Plain(Part::Half, 2),
            70 => Plain(Part::Unorm8, 4),
            71 => Plain(Part::Srgb8, 4),
            72 => Plain(Part::Snorm8, 4),
            73 => Plain(Part::Uint8, 4),
            74 => Plain(Part::Sint8, 4),
            80 => Layout::BlueFirst(Part::Unorm8),
            81 => Layout::BlueFirst(Part::Srgb8),
            90 => Layout::TenBit {
                blue_first: false,
                whole: false,
            },
            91 => Layout::TenBit {
                blue_first: false,
                whole: true,
            },
            92 => Layout::SmallFloats,
            93 => Layout::SharedExponent,
            94 => Layout::TenBit {
                blue_first: true,
                whole: false,
            },
            103 => Plain(Part::Uint32, 2),
            104 => Plain(Part::Sint32, 2),
            105 => Plain(Part::Float, 2),
            110 => Plain(Part::Unorm16, 4),
            112 => Plain(Part::Snorm16, 4),
            113 => Plain(Part::Uint16, 4),
            114 => Plain(Part::Sint16, 4),
            115 => Plain(Part::Half, 4),
            123 => Plain(Part::Uint32, 4),
            124 => Plain(Part::Sint32, 4),
            125 => Plain(Part::Float, 4),
            _ => return None,
        })
    }

    pub(super) fn channels(self) -> usize {
        match self {
            Layout::Plain(_, count) => count,
            Layout::Alpha => 1,
            Layout::SmallFloats | Layout::SharedExponent => 3,
            Layout::BlueFirst(_) | Layout::TenBit { .. } => 4,
        }
    }

    pub(super) fn bytes(self) -> usize {
        match self {
            Layout::Plain(part, count) => part.bytes() * count,
            Layout::BlueFirst(_) | Layout::TenBit { .. } | Layout::SmallFloats | Layout::SharedExponent => 4,
            Layout::Alpha => 1,
        }
    }

    /// Reads one pixel as red, green, blue and alpha; numbers a format lacks read as 0, 0, 0 and 1.
    pub(super) fn read(self, bytes: &[u8]) -> [f32; 4] {
        let mut pixel = [0.0, 0.0, 0.0, 1.0];
        match self {
            Layout::Plain(part, count) => {
                let size = part.bytes();
                for (channel, value) in pixel.iter_mut().take(count).enumerate() {
                    *value = read_part(part, &bytes[channel * size..]);
                }
            }
            Layout::BlueFirst(part) => {
                let alpha = if part == Part::Srgb8 { Part::Unorm8 } else { part };
                pixel = [
                    read_part(part, &bytes[2..]),
                    read_part(part, &bytes[1..]),
                    read_part(part, bytes),
                    read_part(alpha, &bytes[3..]),
                ];
            }
            Layout::Alpha => pixel = [0.0, 0.0, 0.0, read_part(Part::Unorm8, bytes)],
            Layout::TenBit { blue_first, whole } => {
                let packed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                let scale = if whole { [1.0, 1.0] } else { [1.0 / 1023.0, 1.0 / 3.0] };
                let ten = |shift: u32| ((packed >> shift) & 1023) as f32 * scale[0];
                pixel = [ten(0), ten(10), ten(20), (packed >> 30) as f32 * scale[1]];
                if blue_first {
                    pixel.swap(0, 2);
                }
            }
            Layout::SmallFloats => {
                let packed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                pixel = [
                    half_to_f32(((packed & 0x7FF) << 4) as u16),
                    half_to_f32((((packed >> 11) & 0x7FF) << 4) as u16),
                    half_to_f32((((packed >> 22) & 0x3FF) << 5) as u16),
                    1.0,
                ];
            }
            Layout::SharedExponent => {
                let packed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                let scale = 2f32.powi((packed >> 27) as i32 - 24);
                let nine = |shift: u32| ((packed >> shift) & 511) as f32 * scale;
                pixel = [nine(0), nine(9), nine(18), 1.0];
            }
        }
        pixel
    }

    /// Writes red, green, blue and alpha as one pixel, leaving out what the format lacks.
    pub(super) fn write(self, pixel: [f32; 4], bytes: &mut [u8]) {
        match self {
            Layout::Plain(part, count) => {
                let size = part.bytes();
                for (channel, value) in pixel.iter().take(count).enumerate() {
                    write_part(part, *value, &mut bytes[channel * size..]);
                }
            }
            Layout::BlueFirst(part) => {
                let alpha = if part == Part::Srgb8 { Part::Unorm8 } else { part };
                write_part(part, pixel[2], bytes);
                write_part(part, pixel[1], &mut bytes[1..]);
                write_part(part, pixel[0], &mut bytes[2..]);
                write_part(alpha, pixel[3], &mut bytes[3..]);
            }
            Layout::Alpha => write_part(Part::Unorm8, pixel[3], bytes),
            Layout::TenBit { blue_first, whole } => {
                let [mut red, green, mut blue, alpha] = pixel;
                if blue_first {
                    std::mem::swap(&mut red, &mut blue);
                }
                let scale = if whole { [1.0, 1.0] } else { [1023.0, 3.0] };
                let ten = |value: f32| (value * scale[0]).round().clamp(0.0, 1023.0) as u32;
                let two = (alpha * scale[1]).round().clamp(0.0, 3.0) as u32;
                let packed = ten(red) | (ten(green) << 10) | (ten(blue) << 20) | (two << 30);
                bytes[..4].copy_from_slice(&packed.to_le_bytes());
            }
            Layout::SmallFloats => {
                let eleven = |value: f32| u32::from(f32_to_half(value.max(0.0)) >> 4);
                let ten = u32::from(f32_to_half(pixel[2].max(0.0)) >> 5);
                let packed = eleven(pixel[0]) | (eleven(pixel[1]) << 11) | (ten << 22);
                bytes[..4].copy_from_slice(&packed.to_le_bytes());
            }
            Layout::SharedExponent => {
                let largest = pixel[0].max(pixel[1]).max(pixel[2]).clamp(0.0, 65408.0);
                let exponent = if largest > 0.0 {
                    (largest.log2().floor() as i32 + 16).clamp(0, 31)
                } else {
                    0
                };
                let scale = 2f32.powi(exponent - 24);
                let nine = |value: f32| (value.max(0.0) / scale).round().min(511.0) as u32;
                let packed =
                    nine(pixel[0]) | (nine(pixel[1]) << 9) | (nine(pixel[2]) << 18) | ((exponent as u32) << 27);
                bytes[..4].copy_from_slice(&packed.to_le_bytes());
            }
        }
    }
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// Reads one stored number; `bytes` starts with it.
pub(super) fn read_part(part: Part, bytes: &[u8]) -> f32 {
    let two = || [bytes[0], bytes[1]];
    let four = || [bytes[0], bytes[1], bytes[2], bytes[3]];
    match part {
        Part::Unorm8 => f32::from(bytes[0]) / 255.0,
        Part::Srgb8 => srgb_to_linear(f32::from(bytes[0]) / 255.0),
        Part::Snorm8 => (f32::from(bytes[0] as i8) / 127.0).max(-1.0),
        Part::Uint8 => f32::from(bytes[0]),
        Part::Sint8 => f32::from(bytes[0] as i8),
        Part::Unorm16 => f32::from(u16::from_le_bytes(two())) / 65535.0,
        Part::Snorm16 => (f32::from(i16::from_le_bytes(two())) / 32767.0).max(-1.0),
        Part::Uint16 => f32::from(u16::from_le_bytes(two())),
        Part::Sint16 => f32::from(i16::from_le_bytes(two())),
        Part::Half => half_to_f32(u16::from_le_bytes(two())),
        Part::Uint32 => u32::from_le_bytes(four()) as f32,
        Part::Sint32 => i32::from_le_bytes(four()) as f32,
        Part::Float => f32::from_le_bytes(four()),
    }
}

/// Stores one number at the start of `bytes`, rounding and limiting it to what fits.
pub(super) fn write_part(part: Part, value: f32, bytes: &mut [u8]) {
    let mut put = |stored: &[u8]| bytes[..stored.len()].copy_from_slice(stored);
    let unit = |most: f32| (value.clamp(0.0, 1.0) * most).round();
    let signed = |most: f32| (value.clamp(-1.0, 1.0) * most).round();
    match part {
        Part::Unorm8 => put(&[unit(255.0) as u8]),
        Part::Srgb8 => put(&[(linear_to_srgb(value.clamp(0.0, 1.0)) * 255.0).round() as u8]),
        Part::Snorm8 => put(&(signed(127.0) as i8).to_le_bytes()),
        Part::Uint8 => put(&[value.round() as u8]),
        Part::Sint8 => put(&(value.round() as i8).to_le_bytes()),
        Part::Unorm16 => put(&(unit(65535.0) as u16).to_le_bytes()),
        Part::Snorm16 => put(&(signed(32767.0) as i16).to_le_bytes()),
        Part::Uint16 => put(&(value.round() as u16).to_le_bytes()),
        Part::Sint16 => put(&(value.round() as i16).to_le_bytes()),
        Part::Half => put(&f32_to_half(value).to_le_bytes()),
        Part::Uint32 => put(&(value.round() as u32).to_le_bytes()),
        Part::Sint32 => put(&(value.round() as i32).to_le_bytes()),
        Part::Float => put(&value.to_le_bytes()),
    }
}
