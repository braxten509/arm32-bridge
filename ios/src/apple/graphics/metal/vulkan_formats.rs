//! What each Metal pixel format and vertex format is in Vulkan, and how a game's bytes become the chip's.
//!
//! Used by `super::vulkan_textures`, `super::vulkan_transfer` and `super::vulkan_pipelines`. Uses
//! `super::constants`, `crate::apple::graphics::pvrtc`, `texture2ddecoder` and `ash`.
//!
//! Packed formats the chip cannot sample (PVRTC everywhere, ASTC and ETC2 where it lacks them) are
//! opened here and kept as RGBA8. Plain formats it lacks are kept wider by `super::vulkan_widening`.
//!
//! Main parts, in order: `Stored` and `stored`, `open_packed` for the formats that are opened, and the
//! vertex formats.

use ash::vk;

use super::constants::{pixel_format_info, PIXEL_FORMAT_BGRG422, PIXEL_FORMAT_GBGR422};
use super::vulkan_widening::Wider;
use crate::apple::graphics::pvrtc;
use crate::apple::graphics::vulkan::device::Device;

/// `MTLPixelFormatBGR10A2Unorm` and the two views of a depth picture's stencil.
const BGR10_ALPHA2: usize = 94;
const X32_STENCIL8: usize = 261;
const X24_STENCIL8: usize = 262;

/// How a game's bytes become what the picture holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Opening {
    /// They are the same.
    None,
    /// PVRTC; `true` for two bits a pixel.
    Pvrtc(bool),
    Astc,
    Etc2Rgb,
    Etc2Alpha1,
    Etc2Rgba,
    /// Two pixels sharing their colour differences (422); `true` when the shared values come first.
    Paired(bool),
    /// `A8Unorm` that is drawn into or written by shaders: kept as RGBA8 with the value in alpha.
    Alpha,
    /// EAC, one channel or two, signed or not.
    Eac {
        two: bool,
        signed: bool,
    },
    /// A plain format the chip lacks for this texture's uses, kept as four wider channels.
    Widened(Wider),
}

impl Opening {
    /// Whether the picture's pixels cannot be turned back, so that the game's blocks are kept.
    pub(super) fn keeps_blocks(self) -> bool {
        !matches!(self, Self::None | Self::Alpha | Self::Widened(_))
    }
}

/// The picture format that keeps a Metal pixel format.
#[derive(Clone, Copy)]
pub(super) struct Stored {
    pub(super) format: vk::Format,
    pub(super) aspect: vk::ImageAspectFlags,
    pub(super) opening: Opening,
    /// Bytes of one block as the picture holds it.
    pub(super) bytes: usize,
    pub(super) block: (usize, usize),
    /// `A8Unorm`: the picture's red is the alpha a shader sees.
    pub(super) red_is_alpha: bool,
}

/// How `A8Unorm` is kept when the chip writes into it: a picture of one red channel would take the
/// written red, not the alpha.
pub(super) fn alpha_in_four() -> Stored {
    Stored {
        format: vk::Format::R8G8B8A8_UNORM,
        aspect: vk::ImageAspectFlags::COLOR,
        opening: Opening::Alpha,
        bytes: 4,
        block: (1, 1),
        red_is_alpha: false,
    }
}

/// The picture format for a Metal one, or `None` when this chip can keep it in no way.
pub(super) fn stored(device: &Device, pixel_format: usize) -> Option<Stored> {
    use vk::Format as F;
    let known = pixel_format_info(pixel_format);
    let color = |format| Stored {
        format,
        aspect: vk::ImageAspectFlags::COLOR,
        opening: Opening::None,
        bytes: known.bytes_per_block,
        block: (known.block_width, known.block_height),
        red_is_alpha: false,
    };
    let deep = |format, aspect| Stored {
        aspect,
        ..color(format)
    };
    let opened = |opening, srgb: bool| Stored {
        opening,
        bytes: 4,
        block: (1, 1),
        ..color(if srgb { F::R8G8B8A8_SRGB } else { F::R8G8B8A8_UNORM })
    };
    let packed = |format: vk::Format, supported: bool, opening, srgb| {
        if supported {
            color(format)
        } else {
            opened(opening, srgb)
        }
    };
    let attachable = |format| {
        device
            .format_uses(format)
            .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
    };
    let both = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
    let etc2 = device.features.etc2_textures;
    Some(match pixel_format {
        1 => Stored {
            red_is_alpha: true,
            ..color(F::R8_UNORM)
        },
        10 => color(F::R8_UNORM),
        11 => color(F::R8_SRGB),
        12 => color(F::R8_SNORM),
        13 => color(F::R8_UINT),
        14 => color(F::R8_SINT),
        20 => color(F::R16_UNORM),
        22 => color(F::R16_SNORM),
        23 => color(F::R16_UINT),
        24 => color(F::R16_SINT),
        25 => color(F::R16_SFLOAT),
        30 => color(F::R8G8_UNORM),
        31 => color(F::R8G8_SRGB),
        32 => color(F::R8G8_SNORM),
        33 => color(F::R8G8_UINT),
        34 => color(F::R8G8_SINT),
        // Metal names packed formats from the lowest bit up, Vulkan from the highest down.
        40 => color(F::R5G6B5_UNORM_PACK16),
        41 => color(F::R5G5B5A1_UNORM_PACK16),
        42 => color(F::R4G4B4A4_UNORM_PACK16),
        43 => color(F::A1R5G5B5_UNORM_PACK16),
        53 => color(F::R32_UINT),
        54 => color(F::R32_SINT),
        55 => color(F::R32_SFLOAT),
        60 => color(F::R16G16_UNORM),
        62 => color(F::R16G16_SNORM),
        63 => color(F::R16G16_UINT),
        64 => color(F::R16G16_SINT),
        65 => color(F::R16G16_SFLOAT),
        70 => color(F::R8G8B8A8_UNORM),
        71 => color(F::R8G8B8A8_SRGB),
        72 => color(F::R8G8B8A8_SNORM),
        73 => color(F::R8G8B8A8_UINT),
        74 => color(F::R8G8B8A8_SINT),
        80 => color(F::B8G8R8A8_UNORM),
        81 => color(F::B8G8R8A8_SRGB),
        90 => color(F::A2B10G10R10_UNORM_PACK32),
        91 => color(F::A2B10G10R10_UINT_PACK32),
        92 => color(F::B10G11R11_UFLOAT_PACK32),
        93 => color(F::E5B9G9R9_UFLOAT_PACK32),
        BGR10_ALPHA2 => color(F::A2R10G10B10_UNORM_PACK32),
        103 => color(F::R32G32_UINT),
        104 => color(F::R32G32_SINT),
        105 => color(F::R32G32_SFLOAT),
        110 => color(F::R16G16B16A16_UNORM),
        112 => color(F::R16G16B16A16_SNORM),
        113 => color(F::R16G16B16A16_UINT),
        114 => color(F::R16G16B16A16_SINT),
        115 => color(F::R16G16B16A16_SFLOAT),
        123 => color(F::R32G32B32A32_UINT),
        124 => color(F::R32G32B32A32_SINT),
        125 => color(F::R32G32B32A32_SFLOAT),
        130..=153 if device.features.bc_textures => color(block_compressed(pixel_format)?),
        160 | 164 => opened(Opening::Pvrtc(true), false),
        161 | 165 => opened(Opening::Pvrtc(true), true),
        162 | 166 => opened(Opening::Pvrtc(false), false),
        163 | 167 => opened(Opening::Pvrtc(false), true),
        170 | 172 => {
            let signed = pixel_format == 172;
            let format = if signed {
                F::EAC_R11_SNORM_BLOCK
            } else {
                F::EAC_R11_UNORM_BLOCK
            };
            packed(format, etc2, Opening::Eac { two: false, signed }, false)
        }
        174 | 176 => {
            let signed = pixel_format == 176;
            let format = if signed {
                F::EAC_R11G11_SNORM_BLOCK
            } else {
                F::EAC_R11G11_UNORM_BLOCK
            };
            packed(format, etc2, Opening::Eac { two: true, signed }, false)
        }
        178 => packed(F::ETC2_R8G8B8A8_UNORM_BLOCK, etc2, Opening::Etc2Rgba, false),
        179 => packed(F::ETC2_R8G8B8A8_SRGB_BLOCK, etc2, Opening::Etc2Rgba, true),
        180 => packed(F::ETC2_R8G8B8_UNORM_BLOCK, etc2, Opening::Etc2Rgb, false),
        181 => packed(F::ETC2_R8G8B8_SRGB_BLOCK, etc2, Opening::Etc2Rgb, true),
        182 => packed(F::ETC2_R8G8B8A1_UNORM_BLOCK, etc2, Opening::Etc2Alpha1, false),
        183 => packed(F::ETC2_R8G8B8A1_SRGB_BLOCK, etc2, Opening::Etc2Alpha1, true),
        186..=218 => {
            let srgb = pixel_format <= 200;
            let format = astc_format(known.block_width, known.block_height, srgb)?;
            packed(format, device.features.astc_textures, Opening::Astc, srgb)
        }
        222..=236 if device.features.astc_hdr_textures => {
            // Vulkan numbers the float sizes in the same order, without sRGB twins.
            let linear = astc_format(known.block_width, known.block_height, false)?;
            let place = (linear.as_raw() - F::ASTC_4X4_UNORM_BLOCK.as_raw()) / 2;
            color(F::from_raw(F::ASTC_4X4_SFLOAT_BLOCK.as_raw() + place))
        }
        PIXEL_FORMAT_GBGR422 => opened(Opening::Paired(false), false),
        PIXEL_FORMAT_BGRG422 => opened(Opening::Paired(true), false),
        250 => deep(F::D16_UNORM, vk::ImageAspectFlags::DEPTH),
        252 => deep(F::D32_SFLOAT, vk::ImageAspectFlags::DEPTH),
        253 => {
            let format = [F::S8_UINT, F::D24_UNORM_S8_UINT, F::D32_SFLOAT_S8_UINT]
                .into_iter()
                .find(|&format| attachable(format))?;
            deep(format, vk::ImageAspectFlags::STENCIL)
        }
        255 | X24_STENCIL8 => {
            let format = [F::D24_UNORM_S8_UINT, F::D32_SFLOAT_S8_UINT]
                .into_iter()
                .find(|&format| attachable(format))?;
            let aspect = if pixel_format == X24_STENCIL8 {
                vk::ImageAspectFlags::STENCIL
            } else {
                both
            };
            deep(format, aspect)
        }
        260 => deep(F::D32_SFLOAT_S8_UINT, both),
        X32_STENCIL8 => deep(F::D32_SFLOAT_S8_UINT, vk::ImageAspectFlags::STENCIL),
        _ => return None,
    })
}

fn block_compressed(pixel_format: usize) -> Option<vk::Format> {
    use vk::Format as F;
    Some(match pixel_format {
        130 => F::BC1_RGBA_UNORM_BLOCK,
        131 => F::BC1_RGBA_SRGB_BLOCK,
        132 => F::BC2_UNORM_BLOCK,
        133 => F::BC2_SRGB_BLOCK,
        134 => F::BC3_UNORM_BLOCK,
        135 => F::BC3_SRGB_BLOCK,
        140 => F::BC4_UNORM_BLOCK,
        141 => F::BC4_SNORM_BLOCK,
        142 => F::BC5_UNORM_BLOCK,
        143 => F::BC5_SNORM_BLOCK,
        150 => F::BC6H_SFLOAT_BLOCK,
        151 => F::BC6H_UFLOAT_BLOCK,
        152 => F::BC7_UNORM_BLOCK,
        153 => F::BC7_SRGB_BLOCK,
        _ => return None,
    })
}

fn astc_format(width: usize, height: usize, srgb: bool) -> Option<vk::Format> {
    const SIZES: [(usize, usize); 14] = [
        (4, 4),
        (5, 4),
        (5, 5),
        (6, 5),
        (6, 6),
        (8, 5),
        (8, 6),
        (8, 8),
        (10, 5),
        (10, 6),
        (10, 8),
        (10, 10),
        (12, 10),
        (12, 12),
    ];
    let place = SIZES.iter().position(|&size| size == (width, height))?;
    // Vulkan numbers them in this order, a linear one and then its sRGB twin.
    let first = vk::Format::ASTC_4X4_UNORM_BLOCK.as_raw();
    Some(vk::Format::from_raw(first + place as i32 * 2 + i32::from(srgb)))
}

/// Opens one layer of a packed picture to RGBA8; `None` when the bytes do not make one.
pub(super) fn open_packed(
    opening: Opening,
    bytes: &[u8],
    width: usize,
    height: usize,
    block: (usize, usize),
) -> Option<Vec<u8>> {
    if let Opening::Pvrtc(two_bits) = opening {
        return pvrtc::decode(bytes, width as u32, height as u32, two_bits);
    }
    if opening == Opening::Alpha {
        return Some(bytes.iter().flat_map(|&alpha| [0, 0, 0, alpha]).collect());
    }
    if let Opening::Paired(shared_first) = opening {
        return open_pairs(bytes, width, height, shared_first);
    }
    let mut pixels = vec![0u32; width.checked_mul(height)?];
    let decoded = match opening {
        Opening::Astc => texture2ddecoder::decode_astc(bytes, width, height, block.0, block.1, &mut pixels),
        Opening::Etc2Rgb => texture2ddecoder::decode_etc2_rgb(bytes, width, height, &mut pixels),
        Opening::Etc2Alpha1 => texture2ddecoder::decode_etc2_rgba1(bytes, width, height, &mut pixels),
        Opening::Etc2Rgba => texture2ddecoder::decode_etc2_rgba8(bytes, width, height, &mut pixels),
        Opening::Eac {
            two: false,
            signed: false,
        } => texture2ddecoder::decode_eacr(bytes, width, height, &mut pixels),
        Opening::Eac {
            two: false,
            signed: true,
        } => texture2ddecoder::decode_eacr_signed(bytes, width, height, &mut pixels),
        Opening::Eac {
            two: true,
            signed: false,
        } => texture2ddecoder::decode_eacrg(bytes, width, height, &mut pixels),
        Opening::Eac {
            two: true,
            signed: true,
        } => texture2ddecoder::decode_eacrg_signed(bytes, width, height, &mut pixels),
        Opening::None | Opening::Pvrtc(_) | Opening::Alpha | Opening::Paired(_) | Opening::Widened(_) => return None,
    };
    decoded.ok()?;
    // The decoder writes blue, green, red, alpha.
    Some(
        pixels
            .into_iter()
            .flat_map(|pixel| {
                let [blue, green, red, alpha] = pixel.to_le_bytes();
                [red, green, blue, alpha]
            })
            .collect(),
    )
}

/// Opens rows of 422 pairs: a shader reads red difference, brightness and blue difference as red,
/// green and blue, as Metal gives them.
fn open_pairs(bytes: &[u8], width: usize, height: usize, shared_first: bool) -> Option<Vec<u8>> {
    let row = width.div_ceil(2) * 4;
    if row == 0 || bytes.len() < row.checked_mul(height)? {
        return None;
    }
    let mut pixels = Vec::with_capacity(width * height * 4);
    for line in bytes.chunks_exact(row).take(height) {
        for x in 0..width {
            let pair = &line[x / 2 * 4..x / 2 * 4 + 4];
            let second = x % 2 * 2;
            let (own, blue, red) = if shared_first {
                (pair[1 + second], pair[0], pair[2])
            } else {
                (pair[second], pair[1], pair[3])
            };
            pixels.extend_from_slice(&[red, own, blue, u8::MAX]);
        }
    }
    Some(pixels)
}

/// The Vulkan format of an `MTLVertexFormat`, with its size; `integer` says the shader reads whole numbers.
pub(super) fn vertex_format(format: usize, integer: bool) -> (vk::Format, usize) {
    use vk::Format as F;
    // A whole number read as a fraction is taken as it is, which Vulkan calls scaled.
    let pick = |whole: vk::Format, scaled: vk::Format| if integer { whole } else { scaled };
    match format {
        1 => (pick(F::R8G8_UINT, F::R8G8_USCALED), 2),
        2 => (pick(F::R8G8B8_UINT, F::R8G8B8_USCALED), 3),
        3 => (pick(F::R8G8B8A8_UINT, F::R8G8B8A8_USCALED), 4),
        4 => (pick(F::R8G8_SINT, F::R8G8_SSCALED), 2),
        5 => (pick(F::R8G8B8_SINT, F::R8G8B8_SSCALED), 3),
        6 => (pick(F::R8G8B8A8_SINT, F::R8G8B8A8_SSCALED), 4),
        7 => (F::R8G8_UNORM, 2),
        8 => (F::R8G8B8_UNORM, 3),
        9 => (F::R8G8B8A8_UNORM, 4),
        10 => (F::R8G8_SNORM, 2),
        11 => (F::R8G8B8_SNORM, 3),
        12 => (F::R8G8B8A8_SNORM, 4),
        13 => (pick(F::R16G16_UINT, F::R16G16_USCALED), 4),
        14 => (pick(F::R16G16B16_UINT, F::R16G16B16_USCALED), 6),
        15 => (pick(F::R16G16B16A16_UINT, F::R16G16B16A16_USCALED), 8),
        16 => (pick(F::R16G16_SINT, F::R16G16_SSCALED), 4),
        17 => (pick(F::R16G16B16_SINT, F::R16G16B16_SSCALED), 6),
        18 => (pick(F::R16G16B16A16_SINT, F::R16G16B16A16_SSCALED), 8),
        19 => (F::R16G16_UNORM, 4),
        20 => (F::R16G16B16_UNORM, 6),
        21 => (F::R16G16B16A16_UNORM, 8),
        22 => (F::R16G16_SNORM, 4),
        23 => (F::R16G16B16_SNORM, 6),
        24 => (F::R16G16B16A16_SNORM, 8),
        25 => (F::R16G16_SFLOAT, 4),
        26 => (F::R16G16B16_SFLOAT, 6),
        27 => (F::R16G16B16A16_SFLOAT, 8),
        28 => (F::R32_SFLOAT, 4),
        29 => (F::R32G32_SFLOAT, 8),
        30 => (F::R32G32B32_SFLOAT, 12),
        32 => (F::R32_SINT, 4),
        33 => (F::R32G32_SINT, 8),
        34 => (F::R32G32B32_SINT, 12),
        35 => (F::R32G32B32A32_SINT, 16),
        36 => (F::R32_UINT, 4),
        37 => (F::R32G32_UINT, 8),
        38 => (F::R32G32B32_UINT, 12),
        39 => (F::R32G32B32A32_UINT, 16),
        40 => (F::A2B10G10R10_SNORM_PACK32, 4),
        41 => (F::A2B10G10R10_UNORM_PACK32, 4),
        42 => (F::B8G8R8A8_UNORM, 4),
        45 => (pick(F::R8_UINT, F::R8_USCALED), 1),
        46 => (pick(F::R8_SINT, F::R8_SSCALED), 1),
        47 => (F::R8_UNORM, 1),
        48 => (F::R8_SNORM, 1),
        49 => (pick(F::R16_UINT, F::R16_USCALED), 2),
        50 => (pick(F::R16_SINT, F::R16_SSCALED), 2),
        51 => (F::R16_UNORM, 2),
        52 => (F::R16_SNORM, 2),
        53 => (F::R16_SFLOAT, 2),
        _ => (F::R32G32B32A32_SFLOAT, 16),
    }
}

/// The same format with a fourth component, for chips that take no three in a vertex buffer.
pub(super) fn with_four(format: vk::Format) -> vk::Format {
    use vk::Format as F;
    match format {
        F::R8G8B8_UINT => F::R8G8B8A8_UINT,
        F::R8G8B8_USCALED => F::R8G8B8A8_USCALED,
        F::R8G8B8_SINT => F::R8G8B8A8_SINT,
        F::R8G8B8_SSCALED => F::R8G8B8A8_SSCALED,
        F::R8G8B8_UNORM => F::R8G8B8A8_UNORM,
        F::R8G8B8_SNORM => F::R8G8B8A8_SNORM,
        F::R16G16B16_UINT => F::R16G16B16A16_UINT,
        F::R16G16B16_USCALED => F::R16G16B16A16_USCALED,
        F::R16G16B16_SINT => F::R16G16B16A16_SINT,
        F::R16G16B16_SSCALED => F::R16G16B16A16_SSCALED,
        F::R16G16B16_UNORM => F::R16G16B16A16_UNORM,
        F::R16G16B16_SNORM => F::R16G16B16A16_SNORM,
        F::R16G16B16_SFLOAT => F::R16G16B16A16_SFLOAT,
        other => other,
    }
}
