//! Reads ready-made texture files: KTX, PVR (version 3 and the older one) and ASTC.
//!
//! Their layouts are published by Khronos, Imagination and Arm. Used by `super::texture_loader`. Uses
//! `super::constants` for Metal's pixel formats and `crate::apple::graphics::pvrtc` for the size of PVRTC pictures.
//!
//! Main parts, in order: `TextureFile` and `read`, one reader per kind of file, and the tables of pixel formats.

use super::constants::{
    pixel_format_info, PIXEL_FORMAT_ASTC_12X12_LDR, PIXEL_FORMAT_ASTC_4X4_LDR, PIXEL_FORMAT_ASTC_4X4_SRGB,
    PIXEL_FORMAT_BGR565_UNORM, PIXEL_FORMAT_BGRA8_UNORM, PIXEL_FORMAT_EAC_RED11_UNORM, PIXEL_FORMAT_EAC_RG11_UNORM,
    PIXEL_FORMAT_EAC_RGBA8, PIXEL_FORMAT_ETC2_RGB8, PIXEL_FORMAT_ETC2_RGB8_ALPHA1, PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP,
    PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP, PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP, PIXEL_FORMAT_PVRTC_RGB_TWO_BPP,
    PIXEL_FORMAT_RED8_UNORM, PIXEL_FORMAT_RG8_UNORM, PIXEL_FORMAT_RGBA16_FLOAT, PIXEL_FORMAT_RGBA32_FLOAT,
    PIXEL_FORMAT_RGBA8_UNORM,
};
use crate::apple::graphics::pvrtc;

const KTX_START: [u8; 12] = [
    0xAB, b'K', b'T', b'X', b' ', b'1', b'1', 0xBB, b'\r', b'\n', 0x1A, b'\n',
];
const KTX_HEADER: usize = 64;
const PVR_HEADER: usize = 52;
const PVR_START: u32 = 0x0352_5650;
/// Where the older PVR file has its `PVR!`.
const OLD_PVR_TAG: usize = 44;
const ASTC_START: u32 = 0x5CA1_AB13;
const ASTC_HEADER: usize = 16;
/// The bits of a texture's size that are kept: no file for a phone comes near it.
const LARGEST_SIDE: usize = 16384;
/// The highest number of any Metal pixel format.
const LAST_FORMAT: usize = 300;

/// A texture as its file has it.
pub(super) struct TextureFile<'a> {
    /// An `MTLPixelFormat`.
    pub(super) format: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    /// 1, or 6 for a cube.
    pub(super) faces: usize,
    pub(super) layers: usize,
    /// Every picture: its size step, its slice (layer × faces + face), and its bytes.
    pub(super) pictures: Vec<(usize, usize, &'a [u8])>,
}

impl TextureFile<'_> {
    pub(super) fn levels(&self) -> usize {
        self.pictures.iter().map(|(level, _, _)| level + 1).max().unwrap_or(1)
    }
}

/// Reads `bytes` when they are one of these files.
pub(super) fn read(bytes: &[u8]) -> Option<TextureFile<'_>> {
    if bytes.starts_with(&KTX_START) {
        read_ktx(bytes)
    } else if number(bytes, 0)? == PVR_START {
        read_pvr(bytes)
    } else if bytes.get(OLD_PVR_TAG..OLD_PVR_TAG + 4) == Some(b"PVR!") {
        read_old_pvr(bytes)
    } else if number(bytes, 0)? == ASTC_START {
        read_astc(bytes)
    } else {
        None
    }
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A size of 0 in a file means 1.
fn count(bytes: &[u8], at: usize) -> Option<usize> {
    let value = number(bytes, at)? as usize;
    (value <= LARGEST_SIDE).then_some(value.max(1))
}

/// How many bytes a picture of this size takes.
fn picture_size(format: usize, width: usize, height: usize) -> usize {
    let info = pixel_format_info(format);
    match info.pvrtc_two_bits {
        Some(two_bits) => pvrtc::size(width as u32, height as u32, two_bits),
        None => width.div_ceil(info.block_width) * height.div_ceil(info.block_height) * info.bytes_per_block,
    }
}

fn read_ktx(bytes: &[u8]) -> Option<TextureFile<'_>> {
    // The other byte order was never written by a tool for phones.
    if number(bytes, 12)? != 0x0403_0201 {
        return None;
    }
    let (kind, internal) = (number(bytes, 16)?, number(bytes, 28)?);
    let format = ktx_format(kind, number(bytes, 24)?, internal)?;
    let (width, height) = (count(bytes, 36)?, count(bytes, 40)?);
    let (layers, faces, levels) = (count(bytes, 48)?, count(bytes, 52)?, count(bytes, 56)?);
    if number(bytes, 44)? > 1 || !matches!(faces, 1 | 6) || levels > 15 {
        return None;
    }
    let mut at = KTX_HEADER + number(bytes, 60)? as usize;
    let mut pictures = Vec::new();
    for level in 0..levels {
        let size = picture_size(format, (width >> level).max(1), (height >> level).max(1));
        at += 4;
        for slice in 0..layers * faces {
            pictures.push((level, slice, bytes.get(at..at + size)?));
            // Only the sides of a single cube are filled up one by one.
            at += if layers == 1 { size.next_multiple_of(4) } else { size };
        }
        at = at.next_multiple_of(4);
    }
    Some(TextureFile {
        format,
        width,
        height,
        faces,
        layers,
        pictures,
    })
}

/// The Metal format for a KTX file's OpenGL names.
fn ktx_format(kind: u32, layout: u32, internal: u32) -> Option<usize> {
    match internal {
        0x8C00 => return Some(PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP),
        0x8C01 => return Some(PIXEL_FORMAT_PVRTC_RGB_TWO_BPP),
        0x8C02 => return Some(PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP),
        0x8C03 => return Some(PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP),
        0x8A54 => return Some(PIXEL_FORMAT_PVRTC_RGB_TWO_BPP + 1),
        0x8A55 => return Some(PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP + 1),
        0x8A56 => return Some(PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP + 1),
        0x8A57 => return Some(PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP + 1),
        // ETC1 is a part of ETC2.
        0x8D64 => return Some(PIXEL_FORMAT_ETC2_RGB8),
        _ => {}
    }
    // Colors in bytes; files before OpenGL ES 3 name the layout and not the exact format.
    match (kind, layout, internal) {
        (0x1401, 0x80E1, _) => return Some(PIXEL_FORMAT_BGRA8_UNORM),
        (0x1401, 0x1908, 0x1908) => return Some(PIXEL_FORMAT_RGBA8_UNORM),
        (0x1401, 0x1909, _) => return Some(PIXEL_FORMAT_RED8_UNORM),
        _ => {}
    }
    (1..LAST_FORMAT).find(|&format| {
        let info = pixel_format_info(format);
        // Formats we lack look like RGBA8 in the table, so that one is only taken by its own number.
        info.gl_internal == internal
            && info.pvrtc_two_bits.is_none()
            && !info.is_bgra
            && info.is_compressed == (kind == 0)
            && (internal != 0x8058 || format == PIXEL_FORMAT_RGBA8_UNORM)
    })
}

fn read_pvr(bytes: &[u8]) -> Option<TextureFile<'_>> {
    let (low, high) = (number(bytes, 8)?, number(bytes, 12)?);
    let linear = pvr_format(low, high, number(bytes, 20)?)?;
    let format = if number(bytes, 16)? == 1 {
        in_srgb(linear)
    } else {
        linear
    };
    let (height, width) = (count(bytes, 24)?, count(bytes, 28)?);
    let (layers, faces, levels) = (count(bytes, 36)?, count(bytes, 40)?, count(bytes, 44)?);
    if number(bytes, 32)? > 1 || !matches!(faces, 1 | 6) || levels > 15 {
        return None;
    }
    let start = PVR_HEADER + number(bytes, 48)? as usize;
    let pictures = one_after_the_other(bytes, start, format, (width, height), layers * faces, levels)?;
    Some(TextureFile {
        format,
        width,
        height,
        faces,
        layers,
        pictures,
    })
}

/// Pictures lying without gaps: the largest size of every slice first, then the next size.
fn one_after_the_other(
    bytes: &[u8],
    mut at: usize,
    format: usize,
    (width, height): (usize, usize),
    slices: usize,
    levels: usize,
) -> Option<Vec<(usize, usize, &[u8])>> {
    let mut pictures = Vec::new();
    for level in 0..levels {
        let size = picture_size(format, (width >> level).max(1), (height >> level).max(1));
        for slice in 0..slices {
            pictures.push((level, slice, bytes.get(at..at + size)?));
            at += size;
        }
    }
    Some(pictures)
}

/// A PVR file's format: a number, or the letters of the channels with their bits.
fn pvr_format(low: u32, high: u32, channel_type: u32) -> Option<usize> {
    if high != 0 {
        return match (&low.to_le_bytes(), high.to_le_bytes()) {
            (b"rgba", [8, 8, 8, 8]) => Some(PIXEL_FORMAT_RGBA8_UNORM),
            (b"bgra", [8, 8, 8, 8]) => Some(PIXEL_FORMAT_BGRA8_UNORM),
            (b"rgb\0", [5, 6, 5, 0]) => Some(PIXEL_FORMAT_BGR565_UNORM),
            (b"rgba", [16, 16, 16, 16]) if channel_type == 12 => Some(PIXEL_FORMAT_RGBA16_FLOAT),
            (b"rgba", [32, 32, 32, 32]) if channel_type == 12 => Some(PIXEL_FORMAT_RGBA32_FLOAT),
            (b"rg\0\0", [8, 8, 0, 0]) => Some(PIXEL_FORMAT_RG8_UNORM),
            (b"r\0\0\0" | b"l\0\0\0", [8, 0, 0, 0]) => Some(PIXEL_FORMAT_RED8_UNORM),
            _ => None,
        };
    }
    Some(match low {
        0 => PIXEL_FORMAT_PVRTC_RGB_TWO_BPP,
        1 => PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP,
        2 => PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP,
        3 => PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP,
        6 | 22 => PIXEL_FORMAT_ETC2_RGB8,
        23 => PIXEL_FORMAT_EAC_RGBA8,
        24 => PIXEL_FORMAT_ETC2_RGB8_ALPHA1,
        25 => PIXEL_FORMAT_EAC_RED11_UNORM,
        26 => PIXEL_FORMAT_EAC_RG11_UNORM,
        27..=40 => astc_formats().nth(low as usize - 27)?,
        _ => return None,
    })
}

/// Metal's ASTC formats for plain colors, from the smallest blocks to the largest (it leaves one number out).
fn astc_formats() -> impl Iterator<Item = usize> {
    (0..15)
        .filter(|&step| step != 5)
        .map(|step| PIXEL_FORMAT_ASTC_4X4_LDR + step)
}

/// The PVR files from before version 3: PVRTC and a few plain formats.
fn read_old_pvr(bytes: &[u8]) -> Option<TextureFile<'_>> {
    let start = number(bytes, 0)? as usize;
    let (height, width) = (count(bytes, 4)?, count(bytes, 8)?);
    // It counts the smaller sizes only.
    let levels = number(bytes, 12)? as usize + 1;
    let has_alpha = number(bytes, 40)? != 0;
    let format = match (number(bytes, 16)? & 0xFF, has_alpha) {
        (0x0C | 0x18, true) => PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP,
        (0x0C | 0x18, false) => PIXEL_FORMAT_PVRTC_RGB_TWO_BPP,
        (0x0D | 0x19, true) => PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP,
        (0x0D | 0x19, false) => PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP,
        (0x12, _) => PIXEL_FORMAT_RGBA8_UNORM,
        (0x1A, _) => PIXEL_FORMAT_BGRA8_UNORM,
        (0x13, _) => PIXEL_FORMAT_BGR565_UNORM,
        _ => return None,
    };
    if levels > 15 {
        return None;
    }
    let pictures = one_after_the_other(bytes, start, format, (width, height), 1, levels)?;
    Some(TextureFile {
        format,
        width,
        height,
        faces: 1,
        layers: 1,
        pictures,
    })
}

fn read_astc(bytes: &[u8]) -> Option<TextureFile<'_>> {
    let (wide, tall) = (usize::from(*bytes.get(4)?), usize::from(*bytes.get(5)?));
    let side = |at: usize| Some(number(bytes, at)? as usize & 0xFF_FFFF).filter(|&side| side <= LARGEST_SIDE);
    let (width, height) = (side(7)?.max(1), side(10)?.max(1));
    let format = astc_formats().find(|&format| {
        let info = pixel_format_info(format);
        (info.block_width, info.block_height) == (wide, tall)
    })?;
    let pictures = one_after_the_other(bytes, ASTC_HEADER, format, (width, height), 1, 1)?;
    Some(TextureFile {
        format,
        width,
        height,
        faces: 1,
        layers: 1,
        pictures,
    })
}

/// The same format with its colors in sRGB, if there is one.
pub(super) fn in_srgb(format: usize) -> usize {
    match format {
        PIXEL_FORMAT_ASTC_4X4_LDR..=PIXEL_FORMAT_ASTC_12X12_LDR => {
            format - (PIXEL_FORMAT_ASTC_4X4_LDR - PIXEL_FORMAT_ASTC_4X4_SRGB)
        }
        _ if has_srgb_twin(format) => format + 1,
        _ => format,
    }
}

/// The same format with its colors as plain numbers.
pub(super) fn in_linear(format: usize) -> usize {
    match format {
        PIXEL_FORMAT_ASTC_4X4_SRGB..PIXEL_FORMAT_ASTC_4X4_LDR => {
            format + (PIXEL_FORMAT_ASTC_4X4_LDR - PIXEL_FORMAT_ASTC_4X4_SRGB)
        }
        1.. if has_srgb_twin(format - 1) => format - 1,
        _ => format,
    }
}

/// Whether the next number is the same format in sRGB.
fn has_srgb_twin(format: usize) -> bool {
    matches!(
        format,
        PIXEL_FORMAT_RED8_UNORM
            | PIXEL_FORMAT_RG8_UNORM
            | PIXEL_FORMAT_RGBA8_UNORM
            | PIXEL_FORMAT_BGRA8_UNORM
            | PIXEL_FORMAT_PVRTC_RGB_TWO_BPP
            | PIXEL_FORMAT_PVRTC_RGB_FOUR_BPP
            | PIXEL_FORMAT_PVRTC_RGBA_TWO_BPP
            | PIXEL_FORMAT_PVRTC_RGBA_FOUR_BPP
            | PIXEL_FORMAT_EAC_RGBA8
            | PIXEL_FORMAT_ETC2_RGB8
            | PIXEL_FORMAT_ETC2_RGB8_ALPHA1
    )
}
