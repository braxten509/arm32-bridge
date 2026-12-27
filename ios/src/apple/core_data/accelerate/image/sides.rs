//! One side of an image conversion, chunky pixels or video planes, and converting between two sides.
//!
//! Used by `super::{converter, core_video}`. Uses `super::{converter_formats, core_graphics, ycbcr}`.
//!
//! A side is read and written one color at a time, so any side converts to any other.
//!
//! Main parts, in order: `Side` and the Core Video formats, its buffers, reading a color, and `convert`.

use super::color_management::{Meaning, Profile};
use super::converter_formats::{adapt, CgImageFormat, Color, Model, PixelFormat};
use super::core_graphics::apply_decode;
use super::ycbcr::{sample, write_frame, Conversion, FromRgbMatrix, Packing, ToRgbMatrix, FULL_RANGE, VIDEO_RANGE};
use super::{Buffer, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::apple::graphics::drawing::{ALPHA_FIRST, ALPHA_LAST};
use crate::apple::media::core_video::{FORMAT_565, FORMAT_ARGB, FORMAT_BGRA, FORMAT_LUMA8, FORMAT_RGB24, FORMAT_RGBA};
use crate::apple_objects::runtime::Id;

const PREMULTIPLIED_LAST: u32 = 1;
const PREMULTIPLIED_FIRST: u32 = 2;
const LITTLE_WORDS: u32 = 2 << 12;

pub(super) enum Side {
    Chunky {
        format: PixelFormat,
        /// The format's decode ramp, empty when it has none.
        decode: Vec<f64>,
    },
    Video {
        packing: Packing,
        reading: Conversion,
        writing: Conversion,
        /// What the red, green and blue of the video's matrix mean.
        profile: Profile,
    },
}

/// The video packing and range a Core Video format code names.
fn video_of(code: u32) -> Option<(Packing, bool)> {
    use Packing::*;
    Some(match &code.to_be_bytes() {
        b"420v" => (Biplanar420, false),
        b"420f" => (Biplanar420, true),
        b"y420" => (Planar420, false),
        b"f420" => (Planar420, true),
        b"2vuy" => (ChromaFirst422, false),
        b"yuvs" => (LumaFirst422, false),
        b"yuvf" => (LumaFirst422, true),
        b"a2vy" => (ChromaFirstAlpha422, false),
        b"y408" => (AlphaFirst444, false),
        b"v308" => (RedChromaFirst444, false),
        b"v408" => (AlphaLast444, false),
        b"v410" => (Ten444, false),
        b"v210" => (Ten422, false),
        b"v216" => (Sixteen422, false),
        b"y416" => (Sixteen444, false),
        _ => return None,
    })
}

impl Side {
    /// A side holding pixels a `vImage_CGImageFormat` describes.
    pub(super) unsafe fn chunky(format: &CgImageFormat) -> Option<Side> {
        let pixel = PixelFormat::new(format)?;
        let decode = if format.decode.is_null() {
            Vec::new()
        } else {
            (0..pixel.color_count() * 2)
                .map(|index| format.decode.add(index).read_unaligned())
                .collect()
        };
        Some(Side::Chunky { format: pixel, decode })
    }

    /// A side holding a Core Video format; `opaque` says its alpha is not to be read.
    pub(super) fn core_video(code: u32, to_rgb: ToRgbMatrix, from_rgb: FromRgbMatrix, opaque: bool) -> Option<Side> {
        if let Some((packing, full)) = video_of(code) {
            let range = if full { FULL_RANGE } else { VIDEO_RANGE }.scaled(1 << (packing.depth() - 8));
            return Some(Side::Video {
                packing,
                reading: Conversion::to_rgb_of(to_rgb, range),
                writing: Conversion::from_rgb_of(from_rgb, range),
                profile: Profile::STANDARD,
            });
        }
        let first = if opaque { 6 } else { PREMULTIPLIED_FIRST };
        let last = if opaque { 5 } else { PREMULTIPLIED_LAST };
        let (bits, info) = match code {
            FORMAT_BGRA => (32, first | LITTLE_WORDS),
            FORMAT_ARGB => (32, first),
            FORMAT_RGBA => (32, last),
            FORMAT_RGB24 => (24, 0),
            FORMAT_LUMA8 => (8, 0),
            FORMAT_565 => {
                return Some(Side::Chunky {
                    format: PixelFormat::five_six_five(),
                    decode: Vec::new(),
                })
            }
            code if code.to_be_bytes() == *b"ABGR" => (32, last | LITTLE_WORDS),
            code if code.to_be_bytes() == *b"b64a" => {
                return Side::sixteen_bits(64, ALPHA_FIRST);
            }
            code if code.to_be_bytes() == *b"l64r" => {
                return Side::sixteen_bits(64, ALPHA_LAST | 1 << 12);
            }
            _ => return None,
        };
        let format = PixelFormat::new(&CgImageFormat {
            bits_per_component: 8,
            bits_per_pixel: bits,
            color_space: 0,
            bitmap_info: info,
            version: 0,
            decode: std::ptr::null(),
            rendering_intent: 0,
        })?;
        Some(Side::Chunky {
            format,
            decode: Vec::new(),
        })
    }

    fn sixteen_bits(bits: u32, info: u32) -> Option<Side> {
        let format = PixelFormat::new(&CgImageFormat {
            bits_per_component: 16,
            bits_per_pixel: bits,
            color_space: 0,
            bitmap_info: info,
            version: 0,
            decode: std::ptr::null(),
            rendering_intent: 0,
        })?;
        Some(Side::Chunky {
            format,
            decode: Vec::new(),
        })
    }

    pub(super) fn buffer_count(&self) -> usize {
        match self {
            Side::Chunky { .. } => 1,
            Side::Video { packing, .. } => packing.plane_count(),
        }
    }

    /// The same side with its colors meant in the video format's color space.
    pub(super) fn in_space(mut self, space: Id) -> Side {
        match &mut self {
            Side::Chunky { format, .. } => format.put_in_space(space),
            Side::Video { profile, .. } => *profile = Profile::of(space, Model::Rgb, false),
        }
        self
    }

    fn meaning(&self) -> Meaning {
        match self {
            Side::Chunky { format, .. } => format.meaning(),
            Side::Video { profile, .. } => (Model::Rgb, *profile),
        }
    }

    fn keeps_alpha(&self) -> bool {
        match self {
            Side::Chunky { format, .. } => format.has_alpha(),
            Side::Video { packing, .. } => packing.has_alpha(),
        }
    }

    /// Pixels across one buffer and bytes a row of `width` pixels takes there.
    fn extent(&self, plane: usize, width: usize, height: usize) -> (usize, usize) {
        match self {
            Side::Chunky { format, .. } => (width * format.bytes, height),
            Side::Video { packing, .. } => {
                let shares_rows = plane == 0 || *packing == Packing::ChromaFirstAlpha422;
                let rows = if shares_rows {
                    height
                } else {
                    height.div_ceil(packing.subsampling().1)
                };
                (packing.row_length(plane, width), rows)
            }
        }
    }

    /// The side's buffers from a program's array, checked to hold `width` x `height` pixels.
    pub(super) unsafe fn buffers(
        &self,
        buffers: *const Buffer,
        (width, height): (usize, usize),
    ) -> Result<[Buffer; 3], isize> {
        if buffers.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let mut read = [Buffer::read(buffers, 0)?; 3];
        for (plane, slot) in read.iter_mut().enumerate().take(self.buffer_count()) {
            *slot = Buffer::read(buffers.add(plane), 0)?;
            let (length, rows) = self.extent(plane, width, height);
            if slot.row_bytes < length || slot.height < rows {
                return Err(ROI_LARGER_THAN_INPUT);
            }
        }
        Ok(read)
    }

    /// The straight color of one pixel.
    pub(super) unsafe fn color_at(&self, planes: &[Buffer; 3], x: usize, y: usize) -> Color {
        match self {
            Side::Chunky { format, decode } => {
                let start = planes[0].row(y).add(x * format.bytes);
                let mut color = format.decode(std::slice::from_raw_parts(start, format.bytes));
                if !decode.is_empty() {
                    apply_decode(&mut color, decode.as_ptr(), format.color_count(), true);
                }
                color
            }
            Side::Video { packing, reading, .. } => {
                let ([red, green, blue], alpha) = sample(*packing, reading, planes, x, y);
                Color {
                    parts: [red, green, blue, 0.0],
                    alpha: alpha.unwrap_or(1.0),
                }
            }
        }
    }
}

/// Converts `size` pixels of one side into the other.
pub(super) unsafe fn convert(
    (source, from): (&Side, &[Buffer; 3]),
    (target, to): (&Side, &[Buffer; 3]),
    (width, height): (usize, usize),
    background: [f32; 4],
) {
    let meanings = (source.meaning(), target.meaning());
    let keeps_alpha = target.keeps_alpha();
    let color = |x: usize, y: usize| adapt(source.color_at(from, x, y), meanings, keeps_alpha, background);
    match target {
        Side::Chunky { format, decode } => {
            for y in 0..height {
                for x in 0..width {
                    let mut made = color(x, y);
                    if !decode.is_empty() {
                        apply_decode(&mut made, decode.as_ptr(), format.color_count(), false);
                    }
                    let start = to[0].row(y).add(x * format.bytes);
                    format.encode(made, std::slice::from_raw_parts_mut(start, format.bytes));
                }
            }
        }
        Side::Video { packing, writing, .. } => write_frame(*packing, writing, to, (width, height), |x, y| {
            let made = color(x, y);
            ([made.parts[0], made.parts[1], made.parts[2]], made.alpha)
        }),
    }
}
