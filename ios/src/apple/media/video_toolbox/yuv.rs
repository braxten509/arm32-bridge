//! YUV 4:2:0 to CoreVideo `CVPixelBuffer` conversion for decoded H.264 and HEVC frames.
//!
//! Used by `super::{session, video_reader}` and `crate::apple::media::media::video_output` to
//! turn decoded planar (I420) or semi-planar (NV12) frames into BGRA, RGBA, ARGB, or NV12 pixel
//! buffers. Uses `crate::apple::media::core_video` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: color-matrix constants, `ColorMatrix` and `DecodedFrame` types, public
//! `pixel_buffer_from_frame` and `requested_pixel_format`, and private RGB and NV12 writers.

use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{
    self, PixelBuffer, FORMAT_ARGB, FORMAT_BGRA, FORMAT_RGBA, FORMAT_YUV420_FULL_RANGE, FORMAT_YUV420_VIDEO_RANGE,
};
use crate::apple_objects::runtime::{self, Id};
use std::sync::OnceLock;

/// High-definition width threshold used when picking BT.709 over BT.601 without explicit metadata.
const HD_WIDTH_THRESHOLD: usize = 1280;
/// High-definition height threshold used when picking BT.709 over BT.601 without explicit metadata.
const HD_HEIGHT_THRESHOLD: usize = 720;

const LUMA_LIMITED_MIN: i32 = 16;
const LUMA_LIMITED_SPAN: i32 = 219;
const CHROMA_LIMITED_MIN: i32 = 16;
const CHROMA_LIMITED_SPAN: i32 = 224;
const CHROMA_CENTER: i32 = 128;
const FULL_RANGE_MAX: i32 = 255;

/// Fixed-point 8-bit color-matrix coefficients: `(luma_scale, v_to_red, u_to_green, v_to_green, u_to_blue)`.
const BT601_LIMITED: (i32, i32, i32, i32, i32) = (298, 409, 100, 208, 516);
const BT601_FULL: (i32, i32, i32, i32, i32) = (256, 359, 88, 183, 454);
const BT709_LIMITED: (i32, i32, i32, i32, i32) = (298, 459, 55, 136, 541);
const BT709_FULL: (i32, i32, i32, i32, i32) = (256, 403, 48, 120, 475);

/// Color conversion matrix for YUV to RGB conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMatrix {
    Bt601,
    Bt709,
}

/// Owned YUV 4:2:0 plane storage produced by a software or hardware video decoder.
#[derive(Clone, Debug)]
pub enum DecodedPlanes {
    /// Planar 4:2:0 (I420): separate luma, blue-difference chroma, and red-difference chroma planes.
    Planar420 {
        luma: Vec<u8>,
        luma_stride: usize,
        chroma_blue: Vec<u8>,
        chroma_blue_stride: usize,
        chroma_red: Vec<u8>,
        chroma_red_stride: usize,
    },
    /// Semi-planar 4:2:0 (NV12): luma plane plus interleaved blue/red chroma pairs.
    SemiPlanar420 {
        luma: Vec<u8>,
        luma_stride: usize,
        chroma: Vec<u8>,
        chroma_stride: usize,
    },
}

/// Decoded YUV 4:2:0 video frame ready for conversion into a CoreVideo pixel buffer.
#[derive(Clone, Debug)]
pub struct DecodedFrame {
    pub width: usize,
    pub height: usize,
    pub full_range: bool,
    pub color_matrix: ColorMatrix,
    pub presentation_time_us: i64,
    pub planes: DecodedPlanes,
}

impl DecodedFrame {
    /// Picks BT.709 for HD dimensions and BT.601 for SD dimensions.
    pub fn default_matrix(width: usize, height: usize) -> ColorMatrix {
        if width >= HD_WIDTH_THRESHOLD || height >= HD_HEIGHT_THRESHOLD {
            ColorMatrix::Bt709
        } else {
            ColorMatrix::Bt601
        }
    }
}

/// Reads `kCVPixelBufferPixelFormatTypeKey` from an attributes dictionary.
///
/// With no dictionary or no such key the answer is video-range `420v`, what iOS decoders give
/// natively; a format that can't be produced here is answered with BGRA.
pub fn requested_pixel_format(attributes: Id) -> u32 {
    // Made once: players ask for every frame, and host strings are never freed.
    static FORMAT_KEY: OnceLock<Id> = OnceLock::new();
    if attributes == 0 {
        return FORMAT_YUV420_VIDEO_RANGE;
    }
    let key = *FORMAT_KEY.get_or_init(|| string::make("PixelFormatType"));
    let value = runtime::send(attributes, "objectForKey:", &[key]);
    if value == 0 {
        return FORMAT_YUV420_VIDEO_RANGE;
    }
    let requested = if collections::is_number(value) {
        collections::number_as_i64(value) as u32
    } else if collections::is_array(value) {
        collections::array_items(value)
            .into_iter()
            .filter(|&item| collections::is_number(item))
            .map(|item| collections::number_as_i64(item) as u32)
            .find(|&format| is_supported_output_format(format))
            .unwrap_or(FORMAT_BGRA)
    } else {
        FORMAT_BGRA
    };
    if is_supported_output_format(requested) {
        requested
    } else {
        FORMAT_BGRA
    }
}

/// Reports whether `format` can be produced directly from a decoded YUV 4:2:0 frame.
pub fn is_supported_output_format(format: u32) -> bool {
    matches!(
        format,
        FORMAT_BGRA | FORMAT_RGBA | FORMAT_ARGB | FORMAT_YUV420_VIDEO_RANGE | FORMAT_YUV420_FULL_RANGE
    )
}

/// Allocates a `+1` retained `CVPixelBuffer` in `target_format` filled from `frame`.
pub fn pixel_buffer_from_frame(frame: &DecodedFrame, target_format: u32) -> Option<Id> {
    if frame.width == 0 || frame.height == 0 {
        return None;
    }
    let format = if target_format == 0 || !is_supported_output_format(target_format) {
        FORMAT_BGRA
    } else {
        target_format
    };
    let mut pixel_buffer = PixelBuffer::new(format, frame.width, frame.height)?;
    match format {
        FORMAT_BGRA => write_packed_rgb(frame, &mut pixel_buffer, PixelOrder::Bgra),
        FORMAT_RGBA => write_packed_rgb(frame, &mut pixel_buffer, PixelOrder::Rgba),
        FORMAT_ARGB => write_packed_rgb(frame, &mut pixel_buffer, PixelOrder::Argb),
        FORMAT_YUV420_VIDEO_RANGE => write_nv12(frame, &mut pixel_buffer, false),
        FORMAT_YUV420_FULL_RANGE => write_nv12(frame, &mut pixel_buffer, true),
        _ => return None,
    }
    Some(core_video::make_buffer(pixel_buffer))
}

#[derive(Clone, Copy)]
enum PixelOrder {
    Bgra,
    Rgba,
    Argb,
}

fn write_packed_rgb(frame: &DecodedFrame, pixel_buffer: &mut PixelBuffer, order: PixelOrder) {
    let stride = pixel_buffer.planes[0].stride;
    let target = pixel_buffer.bytes_mut();
    let (luma_scale, red_chroma_factor, green_blue_factor, green_red_factor, blue_chroma_factor) =
        match (frame.color_matrix, frame.full_range) {
            (ColorMatrix::Bt601, false) => BT601_LIMITED,
            (ColorMatrix::Bt601, true) => BT601_FULL,
            (ColorMatrix::Bt709, false) => BT709_LIMITED,
            (ColorMatrix::Bt709, true) => BT709_FULL,
        };
    let luma_bias = if frame.full_range { 0 } else { LUMA_LIMITED_MIN };
    let width = frame.width;
    let height = frame.height;

    match &frame.planes {
        DecodedPlanes::Planar420 {
            luma,
            luma_stride,
            chroma_blue,
            chroma_blue_stride,
            chroma_red,
            chroma_red_stride,
        } => {
            for y in 0..height {
                let luma_row = y * *luma_stride;
                let chroma_row = y / 2;
                let blue_row = chroma_row * *chroma_blue_stride;
                let red_row = chroma_row * *chroma_red_stride;
                let target_row = y * stride;
                for x in 0..width {
                    let luma_sample = *luma.get(luma_row + x).unwrap_or(&0) as i32;
                    let chroma_column = x / 2;
                    let blue_diff = *chroma_blue.get(blue_row + chroma_column).unwrap_or(&128) as i32 - CHROMA_CENTER;
                    let red_diff = *chroma_red.get(red_row + chroma_column).unwrap_or(&128) as i32 - CHROMA_CENTER;
                    let base = luma_scale * (luma_sample - luma_bias) + 128;
                    let red = clamp_byte((base + red_chroma_factor * red_diff) >> 8);
                    let green = clamp_byte((base - green_blue_factor * blue_diff - green_red_factor * red_diff) >> 8);
                    let blue = clamp_byte((base + blue_chroma_factor * blue_diff) >> 8);
                    store_pixel(target, target_row + x * 4, red, green, blue, order);
                }
            }
        }
        DecodedPlanes::SemiPlanar420 {
            luma,
            luma_stride,
            chroma,
            chroma_stride,
        } => {
            for y in 0..height {
                let luma_row = y * *luma_stride;
                let chroma_row = (y / 2) * *chroma_stride;
                let target_row = y * stride;
                for x in 0..width {
                    let luma_sample = *luma.get(luma_row + x).unwrap_or(&0) as i32;
                    let pair_offset = chroma_row + (x / 2) * 2;
                    let blue_diff = *chroma.get(pair_offset).unwrap_or(&128) as i32 - CHROMA_CENTER;
                    let red_diff = *chroma.get(pair_offset + 1).unwrap_or(&128) as i32 - CHROMA_CENTER;
                    let base = luma_scale * (luma_sample - luma_bias) + 128;
                    let red = clamp_byte((base + red_chroma_factor * red_diff) >> 8);
                    let green = clamp_byte((base - green_blue_factor * blue_diff - green_red_factor * red_diff) >> 8);
                    let blue = clamp_byte((base + blue_chroma_factor * blue_diff) >> 8);
                    store_pixel(target, target_row + x * 4, red, green, blue, order);
                }
            }
        }
    }
}

fn write_nv12(frame: &DecodedFrame, pixel_buffer: &mut PixelBuffer, target_full_range: bool) {
    let luma_plane = pixel_buffer.planes[0];
    let chroma_plane = pixel_buffer.planes[1];
    let convert_range = frame.full_range != target_full_range;
    let target = pixel_buffer.bytes_mut();
    let width = frame.width;
    let height = frame.height;
    let chroma_width = width.div_ceil(2);
    let chroma_height = height.div_ceil(2);

    match &frame.planes {
        DecodedPlanes::Planar420 {
            luma,
            luma_stride,
            chroma_blue,
            chroma_blue_stride,
            chroma_red,
            chroma_red_stride,
        } => {
            for y in 0..height {
                let source_row = y * *luma_stride;
                let target_row = luma_plane.offset + y * luma_plane.stride;
                copy_luma_row(
                    luma,
                    source_row,
                    target,
                    target_row,
                    width,
                    convert_range,
                    target_full_range,
                );
            }
            for y in 0..chroma_height {
                let blue_row = y * *chroma_blue_stride;
                let red_row = y * *chroma_red_stride;
                let target_row = chroma_plane.offset + y * chroma_plane.stride;
                for x in 0..chroma_width {
                    let blue_sample = *chroma_blue.get(blue_row + x).unwrap_or(&128);
                    let red_sample = *chroma_red.get(red_row + x).unwrap_or(&128);
                    target[target_row + x * 2] = map_chroma(blue_sample, convert_range, target_full_range);
                    target[target_row + x * 2 + 1] = map_chroma(red_sample, convert_range, target_full_range);
                }
            }
        }
        DecodedPlanes::SemiPlanar420 {
            luma,
            luma_stride,
            chroma,
            chroma_stride,
        } => {
            for y in 0..height {
                let source_row = y * *luma_stride;
                let target_row = luma_plane.offset + y * luma_plane.stride;
                copy_luma_row(
                    luma,
                    source_row,
                    target,
                    target_row,
                    width,
                    convert_range,
                    target_full_range,
                );
            }
            for y in 0..chroma_height {
                let source_row = y * *chroma_stride;
                let target_row = chroma_plane.offset + y * chroma_plane.stride;
                let row_bytes = chroma_width * 2;
                if !convert_range && source_row + row_bytes <= chroma.len() {
                    target[target_row..target_row + row_bytes]
                        .copy_from_slice(&chroma[source_row..source_row + row_bytes]);
                } else {
                    for x in 0..row_bytes {
                        let sample = *chroma.get(source_row + x).unwrap_or(&128);
                        target[target_row + x] = map_chroma(sample, convert_range, target_full_range);
                    }
                }
            }
        }
    }
}

fn copy_luma_row(
    source: &[u8],
    source_row: usize,
    target: &mut [u8],
    target_row: usize,
    width: usize,
    convert_range: bool,
    target_full_range: bool,
) {
    if !convert_range && source_row + width <= source.len() {
        target[target_row..target_row + width].copy_from_slice(&source[source_row..source_row + width]);
        return;
    }
    for x in 0..width {
        let sample = *source.get(source_row + x).unwrap_or(&0);
        target[target_row + x] = if !convert_range {
            sample
        } else if target_full_range {
            clamp_byte(
                ((sample as i32 - LUMA_LIMITED_MIN) * FULL_RANGE_MAX + LUMA_LIMITED_SPAN / 2) / LUMA_LIMITED_SPAN,
            )
        } else {
            clamp_byte((sample as i32 * LUMA_LIMITED_SPAN + FULL_RANGE_MAX / 2) / FULL_RANGE_MAX + LUMA_LIMITED_MIN)
        };
    }
}

#[inline]
fn map_chroma(sample: u8, convert_range: bool, target_full_range: bool) -> u8 {
    if !convert_range {
        return sample;
    }
    if target_full_range {
        clamp_byte(
            ((sample as i32 - CHROMA_LIMITED_MIN) * FULL_RANGE_MAX + CHROMA_LIMITED_SPAN / 2) / CHROMA_LIMITED_SPAN,
        )
    } else {
        clamp_byte((sample as i32 * CHROMA_LIMITED_SPAN + FULL_RANGE_MAX / 2) / FULL_RANGE_MAX + CHROMA_LIMITED_MIN)
    }
}

#[inline]
fn store_pixel(target: &mut [u8], offset: usize, red: u8, green: u8, blue: u8, order: PixelOrder) {
    match order {
        PixelOrder::Bgra => {
            target[offset] = blue;
            target[offset + 1] = green;
            target[offset + 2] = red;
            target[offset + 3] = 255;
        }
        PixelOrder::Rgba => {
            target[offset] = red;
            target[offset + 1] = green;
            target[offset + 2] = blue;
            target[offset + 3] = 255;
        }
        PixelOrder::Argb => {
            target[offset] = 255;
            target[offset + 1] = red;
            target[offset + 2] = green;
            target[offset + 3] = blue;
        }
    }
}

#[inline]
fn clamp_byte(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}
