//! CoreVideo pixel buffers and `IOSurface` objects as Core Image reads and writes them.
//!
//! Used by `super::{image, image_extras, context}` and `graphics::sprite_kit`. Uses `media::core_video`
//! for pixel buffers, `graphics::io_surface` for surfaces, and `drawing` for bitmap layouts.
//! Color buffers hold premultiplied pixels; YUV is read as BT.601.
//!
//! Main parts, in order: `bitmap_of_buffer`, `bitmap_of_surface`, `bitmap_of_surface_plane`,
//! `write_buffer`, and the YUV conversion.

use crate::apple::graphics::drawing::{
    Bitmap, Space, ALPHA_NONE, NONE_SKIP_LAST, ORDER_32_LITTLE, PREMULTIPLIED_FIRST, PREMULTIPLIED_LAST,
};
use crate::apple::graphics::io_surface;
use crate::apple::media::core_video::{
    with_locked_pixels, PixelBuffer, FORMAT_420F, FORMAT_420V, FORMAT_ARGB, FORMAT_BGRA, FORMAT_L8, FORMAT_RGBA,
};
use crate::apple_objects::runtime::Id;

const FORMAT_RGB24: u32 = 0x18;
const CI_FORMAT_ALPHA8: i32 = 257;
const CI_FORMAT_LUMA8: i32 = 259;
const CI_FORMAT_LA8: i32 = 260;
const CI_FORMAT_RED8: i32 = 261;
const CI_FORMAT_RG8: i32 = 262;
const CI_FORMAT_RGBA8: i32 = 264;
const CI_FORMAT_ARGB8: i32 = 265;
const CI_FORMAT_BGRA8: i32 = 266;
const CI_FORMAT_ABGR8: i32 = 267;
const CI_FORMAT_RGBX8: i32 = 268;
const CI_FORMAT_RGBAH: i32 = 2056;
const CI_FORMAT_RGBAF: i32 = 2312;

/// A copy of a pixel buffer's picture, or `None` for a format that can't be read.
pub(crate) fn bitmap_of_buffer(object: Id) -> Option<Bitmap> {
    with_locked_pixels(object, true, |buffer| {
        let (space, bytes_per_pixel, info) = match buffer.format {
            FORMAT_BGRA => (Space::Rgb, 4, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
            FORMAT_RGBA => (Space::Rgb, 4, PREMULTIPLIED_LAST),
            FORMAT_ARGB => (Space::Rgb, 4, PREMULTIPLIED_FIRST),
            FORMAT_L8 => (Space::Gray, 1, ALPHA_NONE),
            FORMAT_420V | FORMAT_420F => return Some(from_yuv(buffer)),
            _ => return None,
        };
        let plane = buffer.planes[0];
        let packed = buffer.width * bytes_per_pixel;
        let mut data = Vec::with_capacity(packed * buffer.height);
        for row in 0..buffer.height {
            let start = plane.offset + row * plane.stride;
            data.extend_from_slice(&buffer.bytes()[start..start + packed]);
        }
        Some(Bitmap {
            width: buffer.width,
            height: buffer.height,
            bits_per_pixel: bytes_per_pixel * 8,
            bytes_per_row: packed,
            info,
            space,
            data,
        })
    })
    .flatten()
}

/// A copy of an `IOSurface`'s picture, or `None` for an invalid surface or unsupported format.
pub(super) fn bitmap_of_surface(surface: Id) -> Option<Bitmap> {
    let (width, height, format, _, _, _) = io_surface::inspect(surface)?;
    if width == 0 || height == 0 {
        return None;
    }
    if matches!(format, FORMAT_420V | FORMAT_420F) {
        let (luma, luma_width, luma_height, luma_stride) = io_surface::read_plane(surface, 0)?;
        let (chroma, _, _, chroma_stride) = io_surface::read_plane(surface, 1)?;
        return Some(from_yuv_planes(
            luma_width.min(width),
            luma_height.min(height),
            format == FORMAT_420V,
            &luma,
            luma_stride,
            &chroma,
            chroma_stride,
        ));
    }
    let (bytes, plane_width, plane_height, stride) = io_surface::read_plane(surface, 0)?;
    let width = plane_width.min(width);
    let height = plane_height.min(height);
    if format == FORMAT_RGB24 {
        return unpack_rgb24(&bytes, width, height, stride);
    }
    let (space, bytes_per_pixel, info) = match format {
        FORMAT_BGRA => (Space::Rgb, 4, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
        FORMAT_RGBA => (Space::Rgb, 4, PREMULTIPLIED_LAST),
        FORMAT_ARGB => (Space::Rgb, 4, PREMULTIPLIED_FIRST),
        FORMAT_L8 => (Space::Gray, 1, ALPHA_NONE),
        _ => return None,
    };
    pack_plane_rows(&bytes, width, height, stride, bytes_per_pixel, info, space)
}

/// A copy of one plane of an `IOSurface` interpreted with Core Image `format`.
pub(super) fn bitmap_of_surface_plane(surface: Id, plane: usize, format: i32) -> Option<Bitmap> {
    let (bytes, width, height, stride) = io_surface::read_plane(surface, plane)?;
    if width == 0 || height == 0 {
        return None;
    }
    match format {
        CI_FORMAT_BGRA8 => pack_plane_rows(
            &bytes,
            width,
            height,
            stride,
            4,
            PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
            Space::Rgb,
        ),
        CI_FORMAT_RGBA8 => pack_plane_rows(&bytes, width, height, stride, 4, PREMULTIPLIED_LAST, Space::Rgb),
        CI_FORMAT_ARGB8 => pack_plane_rows(&bytes, width, height, stride, 4, PREMULTIPLIED_FIRST, Space::Rgb),
        CI_FORMAT_RGBX8 => pack_plane_rows(&bytes, width, height, stride, 4, NONE_SKIP_LAST, Space::Rgb),
        CI_FORMAT_ABGR8 => unpack_swizzled_rgba(&bytes, width, height, stride, [3, 2, 1, 0]),
        CI_FORMAT_ALPHA8 | CI_FORMAT_LUMA8 | CI_FORMAT_RED8 => {
            pack_plane_rows(&bytes, width, height, stride, 1, ALPHA_NONE, Space::Gray)
        }
        CI_FORMAT_LA8 | CI_FORMAT_RG8 => unpack_two_channel(&bytes, width, height, stride),
        CI_FORMAT_RGBAF => unpack_rgba_f32(&bytes, width, height, stride),
        CI_FORMAT_RGBAH => unpack_rgba_half(&bytes, width, height, stride),
        _ => {
            if plane == 0 {
                bitmap_of_surface(surface)
            } else {
                None
            }
        }
    }
}

fn pack_plane_rows(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    bytes_per_pixel: usize,
    info: u32,
    space: Space,
) -> Option<Bitmap> {
    let packed = width.checked_mul(bytes_per_pixel)?;
    if stride < packed || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(packed.checked_mul(height)?);
    for row in 0..height {
        let start = row * stride;
        data.extend_from_slice(&bytes[start..start + packed]);
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: bytes_per_pixel * 8,
        bytes_per_row: packed,
        info,
        space,
        data,
    })
}

fn unpack_rgb24(bytes: &[u8], width: usize, height: usize, stride: usize) -> Option<Bitmap> {
    let source_row = width.checked_mul(3)?;
    if stride < source_row || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(width.checked_mul(height)?.checked_mul(4)?);
    for row in 0..height {
        let start = row * stride;
        for pixel in bytes[start..start + source_row].chunks_exact(3) {
            data.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: NONE_SKIP_LAST,
        space: Space::Rgb,
        data,
    })
}

fn unpack_swizzled_rgba(bytes: &[u8], width: usize, height: usize, stride: usize, order: [usize; 4]) -> Option<Bitmap> {
    let source_row = width.checked_mul(4)?;
    if stride < source_row || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(source_row.checked_mul(height)?);
    for row in 0..height {
        let start = row * stride;
        for pixel in bytes[start..start + source_row].chunks_exact(4) {
            data.extend_from_slice(&[pixel[order[0]], pixel[order[1]], pixel[order[2]], pixel[order[3]]]);
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: source_row,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

fn unpack_two_channel(bytes: &[u8], width: usize, height: usize, stride: usize) -> Option<Bitmap> {
    let source_row = width.checked_mul(2)?;
    if stride < source_row || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(width.checked_mul(height)?.checked_mul(4)?);
    for row in 0..height {
        let start = row * stride;
        for pair in bytes[start..start + source_row].chunks_exact(2) {
            data.extend_from_slice(&[pair[0], pair[1], 0, 255]);
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

fn unpack_rgba_f32(bytes: &[u8], width: usize, height: usize, stride: usize) -> Option<Bitmap> {
    let source_row = width.checked_mul(16)?;
    if stride < source_row || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(width.checked_mul(height)?.checked_mul(4)?);
    for row in 0..height {
        let start = row * stride;
        for pixel in bytes[start..start + source_row].chunks_exact(16) {
            for channel in pixel.chunks_exact(4) {
                let value = f32::from_le_bytes([channel[0], channel[1], channel[2], channel[3]]);
                data.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

fn unpack_rgba_half(bytes: &[u8], width: usize, height: usize, stride: usize) -> Option<Bitmap> {
    let source_row = width.checked_mul(8)?;
    if stride < source_row || bytes.len() < stride.checked_mul(height)? {
        return None;
    }
    let mut data = Vec::with_capacity(width.checked_mul(height)?.checked_mul(4)?);
    for row in 0..height {
        let start = row * stride;
        for pixel in bytes[start..start + source_row].chunks_exact(8) {
            for channel in pixel.chunks_exact(2) {
                let value = half_to_float(u16::from_le_bytes([channel[0], channel[1]]));
                data.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

fn half_to_float(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = u32::from((bits >> 10) & 0x1F);
    let mantissa = u32::from(bits & 0x03FF);
    if exponent == 0 {
        if mantissa == 0 {
            return f32::from_bits(sign);
        }
        let scaled = (mantissa as f32) * (2.0_f32).powi(-24);
        return if sign != 0 { -scaled } else { scaled };
    }
    if exponent == 31 {
        return f32::from_bits(sign | 0x7F80_0000 | (mantissa << 13));
    }
    f32::from_bits(sign | ((exponent + 112) << 23) | (mantissa << 13))
}

/// Writes premultiplied RGBA rows (top row first) into the top-left of a color buffer.
pub(super) fn write_buffer(object: Id, rgba: &[u8], width: usize, height: usize) -> bool {
    write_buffer_at(object, rgba, width, height, 0, 0)
}

/// Writes premultiplied RGBA rows (top row first) into a color buffer at `(target_x, target_y)`.
pub(super) fn write_buffer_at(
    object: Id,
    rgba: &[u8],
    width: usize,
    height: usize,
    target_x: isize,
    target_y: isize,
) -> bool {
    with_locked_pixels(object, false, |buffer| {
        // Which source channel each of the four stored bytes takes.
        let order: [usize; 4] = match buffer.format {
            FORMAT_BGRA => [2, 1, 0, 3],
            FORMAT_RGBA => [0, 1, 2, 3],
            FORMAT_ARGB => [3, 0, 1, 2],
            _ => return false,
        };
        let Some(&plane) = buffer.planes.first() else {
            return false;
        };
        let Some(min_stride) = buffer.width.checked_mul(4) else {
            return false;
        };
        if plane.stride < min_stride {
            return false;
        }
        let source_start_x = (-target_x).max(0) as usize;
        let source_start_y = (-target_y).max(0) as usize;
        let output_start_x = target_x.max(0) as usize;
        let output_start_y = target_y.max(0) as usize;
        let across = width
            .saturating_sub(source_start_x)
            .min(buffer.width.saturating_sub(output_start_x));
        let rows = height
            .saturating_sub(source_start_y)
            .min(buffer.height.saturating_sub(output_start_y));
        if across == 0 || rows == 0 {
            return true;
        }
        let Some(source_row_bytes) = width.checked_mul(4) else {
            return false;
        };
        for row in 0..rows {
            let Some(row_offset) = (output_start_y + row).checked_mul(plane.stride) else {
                return false;
            };
            let Some(column_offset) = output_start_x.checked_mul(4) else {
                return false;
            };
            let Some(start) = plane
                .offset
                .checked_add(row_offset)
                .and_then(|offset| offset.checked_add(column_offset))
            else {
                return false;
            };
            let Some(copy_bytes) = across.checked_mul(4) else {
                return false;
            };
            let Some(end) = start.checked_add(copy_bytes) else {
                return false;
            };
            let Some(source_column_offset) = source_start_x.checked_mul(4) else {
                return false;
            };
            let Some(source_start) = (source_start_y + row)
                .checked_mul(source_row_bytes)
                .and_then(|offset| offset.checked_add(source_column_offset))
            else {
                return false;
            };
            let Some(from) = rgba.get(source_start..source_start + copy_bytes) else {
                return false;
            };
            let Some(line) = buffer.bytes_mut().get_mut(start..end) else {
                return false;
            };
            for (stored, pixel) in line.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                for (byte, &channel) in stored.iter_mut().zip(&order) {
                    *byte = pixel[channel];
                }
            }
        }
        true
    })
    .unwrap_or(false)
}

/// Zeroes a pixel buffer's backing bytes when it uses a supported color format.
pub(super) fn clear_buffer(object: Id) -> bool {
    with_locked_pixels(object, false, |buffer| {
        if !matches!(buffer.format, FORMAT_BGRA | FORMAT_RGBA | FORMAT_ARGB) {
            return false;
        }
        buffer.bytes_mut().fill(0);
        true
    })
    .unwrap_or(false)
}

/// Both planes of a bi-planar 4:2:0 buffer as opaque RGB.
fn from_yuv(buffer: &PixelBuffer) -> Bitmap {
    let (luma, chroma) = (buffer.planes[0], buffer.planes[1]);
    let bytes = buffer.bytes();
    from_yuv_planes(
        buffer.width,
        buffer.height,
        buffer.format == FORMAT_420V,
        &bytes[luma.offset..],
        luma.stride,
        &bytes[chroma.offset..],
        chroma.stride,
    )
}

fn from_yuv_planes(
    width: usize,
    height: usize,
    video_range: bool,
    luma_bytes: &[u8],
    luma_stride: usize,
    chroma_bytes: &[u8],
    chroma_stride: usize,
) -> Bitmap {
    let mut data = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        for x in 0..width {
            let brightness = *luma_bytes.get(row * luma_stride + x).unwrap_or(&0) as f32;
            let at = (row / 2) * chroma_stride + (x / 2) * 2;
            let blue_difference = *chroma_bytes.get(at).unwrap_or(&128) as f32 - 128.0;
            let red_difference = *chroma_bytes.get(at + 1).unwrap_or(&128) as f32 - 128.0;
            let color = if video_range {
                let scaled = 1.164 * (brightness - 16.0);
                [
                    scaled + 1.596 * red_difference,
                    scaled - 0.813 * red_difference - 0.391 * blue_difference,
                    scaled + 2.018 * blue_difference,
                ]
            } else {
                [
                    brightness + 1.402 * red_difference,
                    brightness - 0.714 * red_difference - 0.344 * blue_difference,
                    brightness + 1.772 * blue_difference,
                ]
            };
            data.extend(color.map(|channel| channel.round().clamp(0.0, 255.0) as u8));
            data.push(255);
        }
    }
    Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: NONE_SKIP_LAST,
        space: Space::Rgb,
        data,
    }
}
