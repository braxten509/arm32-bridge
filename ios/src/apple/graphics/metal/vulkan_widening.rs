//! Pixel formats the chip lacks for what a texture is to do, kept in a wider format that it has.
//!
//! Used by `super::vulkan_textures` (which format a picture is made in) and `super::vulkan_transfer`
//! (bytes in and out). Uses `super::{vulkan_formats, constants}` and `crate::apple::graphics::vulkan`.
//!
//! A chip need not draw into every format, or keep some at all: `R8Unorm_sRGB` is often missing, and
//! `RGB9E5Float` can seldom be drawn into. Such a texture becomes four channels of a kind the chip
//! does take. The game still gives and gets its own bytes.
//!
//! Main parts, in order: `held`, which format a picture takes; the wider formats of each Metal one;
//! then the bytes, widened and narrowed.

use ash::vk;

use super::vulkan_formats::{stored, Opening, Stored};
use crate::apple::graphics::vulkan::device::Device;

/// Where a packed pixel holds red, green, blue and alpha: the lowest bit and how many; none for 0.
type Fields = [(u8, u8); 4];

const BGR565: Fields = [(11, 5), (5, 6), (0, 5), (0, 0)];
const ABGR1555: Fields = [(11, 5), (6, 5), (1, 5), (0, 1)];
const ABGR4: Fields = [(12, 4), (8, 4), (4, 4), (0, 4)];
const BGRA5551: Fields = [(10, 5), (5, 5), (0, 5), (15, 1)];
const RGB10_ALPHA2: Fields = [(0, 10), (10, 10), (20, 10), (30, 2)];
const BGR10_ALPHA2: Fields = [(20, 10), (10, 10), (0, 10), (30, 2)];

/// How the channels of a pixel are written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Code {
    Unorm8,
    Snorm8,
    Unorm16,
    Snorm16,
    Half,
    Float,
    /// Whole numbers of this many bytes.
    Whole(u8),
    /// Fractions packed into one word of this many bytes.
    Packed(u8, Fields),
    /// `RGB9E5Float`.
    SharedExponent,
    /// `RG11B10Float`.
    SmallFloats,
}

/// A game's pixels kept as four channels of another code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Wider {
    game: Code,
    /// How many channels the game's format has.
    channels: u8,
    chip: Code,
}

impl Wider {
    /// How many channels the game's format has; a shader reads 0 for the others and 1 for alpha.
    pub(super) fn channels(self) -> u8 {
        self.channels
    }
}

/// What a texture is to do with its picture.
#[derive(Clone, Copy)]
pub(super) struct Wanted {
    pub(super) drawn_into: bool,
    pub(super) written: bool,
}

/// The format a picture is made in: the Metal one's own where the chip does all that is wanted with
/// it, else a wider one that does. What no format offers is given up, writing first.
pub(super) fn held(device: &Device, pixel_format: usize, wanted: Wanted) -> Option<Stored> {
    let own = stored(device, pixel_format)?;
    if own.opening != Opening::None || own.aspect != vk::ImageAspectFlags::COLOR || own.block != (1, 1) {
        return Some(own);
    }
    let sampled = vk::FormatFeatureFlags::SAMPLED_IMAGE;
    let mut drawn = sampled;
    if wanted.drawn_into {
        drawn |= vk::FormatFeatureFlags::COLOR_ATTACHMENT;
    }
    let mut all = drawn;
    if wanted.written {
        all |= vk::FormatFeatureFlags::STORAGE_IMAGE;
    }
    let wider = wider_formats(pixel_format);
    for needs in [all, drawn, sampled] {
        if offers(device, own.format, needs) {
            return Some(own);
        }
        if let Some(&(format, kept)) = wider.iter().find(|(format, _)| offers(device, *format, needs)) {
            return Some(Stored {
                format,
                opening: Opening::Widened(kept),
                bytes: size_of_pixel(kept.chip, 4),
                red_is_alpha: false,
                ..own
            });
        }
    }
    Some(own)
}

/// Whether a picture of this format can be made for these uses.
fn offers(device: &Device, format: vk::Format, needs: vk::FormatFeatureFlags) -> bool {
    if !device.format_uses(format).contains(needs) {
        return false;
    }
    let mut usage = vk::ImageUsageFlags::SAMPLED;
    usage |= vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
    if needs.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
        usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::INPUT_ATTACHMENT;
    }
    if needs.contains(vk::FormatFeatureFlags::STORAGE_IMAGE) {
        usage |= vk::ImageUsageFlags::STORAGE;
    }
    let flags = vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE;
    let found = unsafe {
        device.instance.get_physical_device_image_format_properties(
            device.physical,
            format,
            vk::ImageType::TYPE_2D,
            vk::ImageTiling::OPTIMAL,
            usage,
            flags,
        )
    };
    found.is_ok()
}

/// The wider formats that can keep a Metal one, the nearest first.
pub(super) fn wider_formats(pixel_format: usize) -> Vec<(vk::Format, Wider)> {
    use vk::Format as F;
    let same = |format, code, channels| {
        let kept = Wider {
            game: code,
            channels,
            chip: code,
        };
        (format, kept)
    };
    let turned = |format, game, channels, chip| (format, Wider { game, channels, chip });
    let halves = |game, channels| turned(F::R16G16B16A16_SFLOAT, game, channels, Code::Half);
    let floats = |game, channels| turned(F::R32G32B32A32_SFLOAT, game, channels, Code::Float);
    let packed = |fields, channels| turned(F::R8G8B8A8_UNORM, Code::Packed(2, fields), channels, Code::Unorm8);
    // Formats of one channel and of two are numbered alike, ten apart.
    let bytes = |place, channels| match place {
        0 => vec![same(F::R8G8B8A8_UNORM, Code::Unorm8, channels)],
        1 => vec![same(F::R8G8B8A8_SRGB, Code::Unorm8, channels)],
        2 => vec![
            same(F::R8G8B8A8_SNORM, Code::Snorm8, channels),
            halves(Code::Snorm8, channels),
        ],
        3 => vec![same(F::R8G8B8A8_UINT, Code::Whole(1), channels)],
        _ => vec![same(F::R8G8B8A8_SINT, Code::Whole(1), channels)],
    };
    let shorts = |place, channels| match place {
        0 => vec![
            same(F::R16G16B16A16_UNORM, Code::Unorm16, channels),
            floats(Code::Unorm16, channels),
        ],
        2 => vec![
            same(F::R16G16B16A16_SNORM, Code::Snorm16, channels),
            floats(Code::Snorm16, channels),
        ],
        3 => vec![same(F::R16G16B16A16_UINT, Code::Whole(2), channels)],
        4 => vec![same(F::R16G16B16A16_SINT, Code::Whole(2), channels)],
        _ => vec![same(F::R16G16B16A16_SFLOAT, Code::Half, channels)],
    };
    match pixel_format {
        10..=14 => bytes(pixel_format - 10, 1),
        20 | 22..=25 => shorts(pixel_format - 20, 1),
        30..=34 => bytes(pixel_format - 30, 2),
        60 | 62..=65 => shorts(pixel_format - 60, 2),
        40 => vec![packed(BGR565, 3)],
        41 => vec![packed(ABGR1555, 4)],
        42 => vec![packed(ABGR4, 4)],
        43 => vec![packed(BGRA5551, 4)],
        72 => vec![halves(Code::Snorm8, 4)],
        90 => vec![halves(Code::Packed(4, RGB10_ALPHA2), 4)],
        92 => vec![halves(Code::SmallFloats, 3)],
        93 => vec![halves(Code::SharedExponent, 3)],
        94 => vec![halves(Code::Packed(4, BGR10_ALPHA2), 4)],
        110 => vec![floats(Code::Unorm16, 4)],
        112 => vec![floats(Code::Snorm16, 4)],
        _ => Vec::new(),
    }
}

fn size_of_channel(code: Code) -> usize {
    match code {
        Code::Unorm8 | Code::Snorm8 => 1,
        Code::Unorm16 | Code::Snorm16 | Code::Half => 2,
        Code::Float => 4,
        Code::Whole(size) => usize::from(size),
        Code::Packed(..) | Code::SharedExponent | Code::SmallFloats => 0,
    }
}

fn size_of_pixel(code: Code, channels: u8) -> usize {
    match code {
        Code::Packed(size, _) => usize::from(size),
        Code::SharedExponent | Code::SmallFloats => 4,
        _ => size_of_channel(code) * usize::from(channels),
    }
}

/// The game's pixels, one right after another, as the picture holds them.
pub(super) fn widen(wider: Wider, bytes: &[u8]) -> Vec<u8> {
    let from = size_of_pixel(wider.game, wider.channels).max(1);
    let to = size_of_pixel(wider.chip, 4);
    let mut widened = vec![0; bytes.len() / from * to];
    for (pixel, into) in bytes.chunks_exact(from).zip(widened.chunks_exact_mut(to)) {
        if wider.game == wider.chip {
            // The same numbers, so their bytes move as they are; alpha, if not the game's, is one.
            into[to - to / 4..].copy_from_slice(&one(wider.chip)[..to / 4]);
            into[..from].copy_from_slice(pixel);
        } else {
            write(wider.chip, 4, read(wider.game, wider.channels, pixel), into);
        }
    }
    widened
}

/// The picture's pixels as the game holds them.
pub(super) fn narrow(wider: Wider, bytes: &[u8]) -> Vec<u8> {
    let from = size_of_pixel(wider.chip, 4);
    let to = size_of_pixel(wider.game, wider.channels).max(1);
    let mut narrowed = vec![0; bytes.len() / from * to];
    for (pixel, into) in bytes.chunks_exact(from).zip(narrowed.chunks_exact_mut(to)) {
        if wider.game == wider.chip {
            into.copy_from_slice(&pixel[..to]);
        } else {
            write(wider.game, wider.channels, read(wider.chip, 4, pixel), into);
        }
    }
    narrowed
}

/// The bytes of 1 in a channel.
fn one(code: Code) -> [u8; 4] {
    match code {
        Code::Unorm8 | Code::Unorm16 => [0xFF; 4],
        Code::Snorm8 => [0x7F; 4],
        Code::Snorm16 => [0xFF, 0x7F, 0, 0],
        Code::Half => [0x00, 0x3C, 0, 0],
        Code::Float => 1.0f32.to_le_bytes(),
        _ => [1, 0, 0, 0],
    }
}

/// A pixel's four values; channels it lacks are 0, and alpha 1.
fn read(code: Code, channels: u8, pixel: &[u8]) -> [f32; 4] {
    let word = || {
        let mut word = [0; 4];
        let length = pixel.len().min(4);
        word[..length].copy_from_slice(&pixel[..length]);
        u32::from_le_bytes(word)
    };
    let mut values = [0.0, 0.0, 0.0, 1.0];
    match code {
        Code::Packed(_, fields) => {
            let word = word();
            for (value, (shift, bits)) in values.iter_mut().zip(fields) {
                if bits > 0 {
                    let most = (1u32 << bits) - 1;
                    *value = ((word >> shift) & most) as f32 / most as f32;
                }
            }
        }
        Code::SharedExponent => {
            let word = word();
            let unit = 2f32.powi((word >> 27) as i32 - 24);
            for (place, value) in values.iter_mut().take(3).enumerate() {
                *value = ((word >> (9 * place)) & 0x1FF) as f32 * unit;
            }
        }
        Code::SmallFloats => {
            let word = word();
            values[0] = from_small(word & 0x7FF, 6);
            values[1] = from_small((word >> 11) & 0x7FF, 6);
            values[2] = from_small(word >> 22, 5);
        }
        _ => {
            let size = size_of_channel(code).max(1);
            for (value, bytes) in values.iter_mut().zip(pixel.chunks_exact(size)).take(channels.into()) {
                let short = || u16::from_le_bytes([bytes[0], bytes[1]]);
                *value = match code {
                    Code::Unorm8 => f32::from(bytes[0]) / 255.0,
                    Code::Snorm8 => (f32::from(bytes[0] as i8) / 127.0).max(-1.0),
                    Code::Unorm16 => f32::from(short()) / 65535.0,
                    Code::Snorm16 => (f32::from(short() as i16) / 32767.0).max(-1.0),
                    Code::Half => from_half(short()),
                    _ => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                };
            }
        }
    }
    values
}

/// Writes a pixel of the first `channels` values.
fn write(code: Code, channels: u8, values: [f32; 4], into: &mut [u8]) {
    let part = |value: f32, most: f32| (value.clamp(0.0, 1.0) * most).round() as u32;
    let signed = |value: f32, most: f32| (value.clamp(-1.0, 1.0) * most).round() as i32;
    let word = match code {
        Code::Packed(_, fields) => values
            .into_iter()
            .zip(fields)
            .filter(|&(_, (_, bits))| bits > 0)
            .fold(0, |word, (value, (shift, bits))| {
                word | part(value, ((1u32 << bits) - 1) as f32) << shift
            }),
        Code::SharedExponent => shared_exponent(values),
        Code::SmallFloats => to_small(values[0], 6) | to_small(values[1], 6) << 11 | to_small(values[2], 5) << 22,
        _ => {
            let size = size_of_channel(code).max(1);
            for (value, bytes) in values
                .into_iter()
                .zip(into.chunks_exact_mut(size))
                .take(channels.into())
            {
                let word = match code {
                    Code::Unorm8 => part(value, 255.0),
                    Code::Snorm8 => signed(value, 127.0) as u32,
                    Code::Unorm16 => part(value, 65535.0),
                    Code::Snorm16 => signed(value, 32767.0) as u32,
                    Code::Half => u32::from(to_half(value)),
                    _ => value.to_bits(),
                };
                bytes.copy_from_slice(&word.to_le_bytes()[..size]);
            }
            return;
        }
    };
    let length = into.len().min(4);
    into[..length].copy_from_slice(&word.to_le_bytes()[..length]);
}

fn from_half(half: u16) -> f32 {
    let magnitude = from_small(u32::from(half & 0x7FFF), 10);
    if half & 0x8000 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

fn to_half(value: f32) -> u16 {
    let magnitude = to_small(value.abs(), 10) as u16;
    if value.is_sign_negative() {
        magnitude | 0x8000
    } else {
        magnitude
    }
}

/// A float without sign, of 5 exponent bits and `fraction` bits.
fn from_small(word: u32, fraction: u32) -> f32 {
    let exponent = (word >> fraction) as i32;
    let part = (word & ((1 << fraction) - 1)) as f32 / (1u32 << fraction) as f32;
    match exponent {
        0 => part * 2f32.powi(-14),
        31 if part == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + part) * 2f32.powi(exponent - 15),
    }
}

fn to_small(value: f32, fraction: u32) -> u32 {
    let infinite = 31 << fraction;
    if value.is_nan() {
        return infinite | 1 << (fraction - 1);
    }
    let value = value.max(0.0);
    if value == f32::INFINITY {
        return infinite;
    }
    if value < 2f32.powi(-14) {
        return (value * 2f32.powi(14 + fraction as i32)).round() as u32;
    }
    // Rounded to the nearest kept bit; the float's exponent counts from 127, this one from 15.
    let rounded = value.to_bits() + (1 << (22 - fraction));
    ((rounded >> (23 - fraction)) - (112 << fraction)).min(infinite - 1)
}

/// Three values with the exponent of the largest, nine bits each.
pub(super) fn shared_exponent(values: [f32; 4]) -> u32 {
    const MOST: f32 = 65408.0;
    let [red, green, blue, _] = values.map(|value| if value > 0.0 { value.min(MOST) } else { 0.0 });
    let largest = red.max(green).max(blue);
    let mut exponent = if largest > 0.0 {
        (largest.log2().floor() as i32 + 16).clamp(0, 31)
    } else {
        0
    };
    if (largest / 2f32.powi(exponent - 24)).round() >= 512.0 {
        exponent += 1;
    }
    let unit = 2f32.powi(exponent - 24);
    let part = |value: f32| ((value / unit).round() as u32).min(511);
    part(red) | part(green) << 9 | part(blue) << 18 | (exponent as u32) << 27
}
