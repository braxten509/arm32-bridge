//! CoreVideo pixel buffers as Core Image reads and writes them.
//!
//! Used by `super::{image, context}` and `graphics::sprite_kit`. Uses `media::core_video` for the buffers and `drawing`
//! for bitmap layouts. Color buffers hold premultiplied pixels; YUV is read as BT.601.
//!
//! Main parts, in order: `bitmap_of_buffer`, `write_buffer`, and the YUV conversion.

use crate::apple::graphics::drawing::{
    Bitmap, Space, ALPHA_NONE, NONE_SKIP_LAST, ORDER_32_LITTLE, PREMULTIPLIED_FIRST, PREMULTIPLIED_LAST,
};
use crate::apple::media::core_video::{
    with_locked_pixels, PixelBuffer, FORMAT_420F, FORMAT_420V, FORMAT_ARGB, FORMAT_BGRA, FORMAT_L8, FORMAT_RGBA,
};
use crate::apple_objects::runtime::Id;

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
    let video_range = buffer.format == FORMAT_420V;
    let (luma, chroma) = (buffer.planes[0], buffer.planes[1]);
    let bytes = buffer.bytes();
    let mut data = Vec::with_capacity(buffer.width * buffer.height * 4);
    for row in 0..buffer.height {
        for x in 0..buffer.width {
            let brightness = bytes[luma.offset + row * luma.stride + x] as f32;
            let at = chroma.offset + (row / 2) * chroma.stride + (x / 2) * 2;
            let (blue_difference, red_difference) = (bytes[at] as f32 - 128.0, bytes[at + 1] as f32 - 128.0);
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
        width: buffer.width,
        height: buffer.height,
        bits_per_pixel: 32,
        bytes_per_row: buffer.width * 4,
        info: NONE_SKIP_LAST,
        space: Space::Rgb,
        data,
    }
}
