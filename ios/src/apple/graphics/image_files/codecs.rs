//! Header probing, thumbnail scaling, and uncompressed BMP/TIFF codecs for `ImageIO`.
//!
//! Used by `super::source` for fast header inspection (`CGImageSourceCopyPropertiesAtIndex`),
//! thumbnail resizing (`CGImageSourceCreateThumbnailAtIndex`), and BMP/TIFF decoding alongside
//! `drawing::decode`. Uses `super::{detect_uti, UTI_BMP, UTI_PNG, UTI_TIFF}`, `image`, and
//! `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: constants and `HeaderInfo`, format probing (`probe_header`,
//! `exif_orientation_of`), thumbnail builder (`build_thumbnail`), and BMP/TIFF decoders.

use std::io::Cursor;

use image::ImageDecoder;

use super::{detect_uti, UTI_BMP, UTI_PNG, UTI_TIFF};
use crate::apple::graphics::drawing::{
    decode, orient, orientation_from_exif, Bitmap, Space, ALPHA_LAST, NONE_SKIP_LAST,
};

/// Meters per inch for converting PNG `pHYs` pixels-per-meter values to DPI.
const METERS_PER_INCH: f64 = 0.0254;

/// Basic image dimensions and color metadata extracted from file headers.
pub(super) struct HeaderInfo {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) depth: usize,
    pub(super) has_alpha: bool,
    pub(super) is_indexed: bool,
    pub(super) color_model: &'static str,
    pub(super) exif_orientation: u8,
    pub(super) dpi: Option<(f64, f64)>,
}

/// Decodes PNG/JPEG via `drawing::decode`, falling back to uncompressed BMP or baseline TIFF.
pub(super) fn decode_any(bytes: &[u8]) -> Option<(Bitmap, i64)> {
    if let Some(decoded) = decode(bytes) {
        return Some(decoded);
    }
    if detect_uti(bytes) == Some(UTI_BMP) {
        return decode_bmp(bytes).map(|bitmap| (bitmap, 0));
    }
    if detect_uti(bytes) == Some(UTI_TIFF) {
        return decode_uncompressed_tiff(bytes).map(|bitmap| (bitmap, 0));
    }
    None
}

/// Reads the TIFF/EXIF orientation tag (`1..=8`) from encoded bytes without decoding pixels.
pub(super) fn exif_orientation_of(bytes: &[u8]) -> Option<u8> {
    let mut decoder = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    decoder.orientation().ok().map(|value| value.to_exif().clamp(1, 8))
}

/// Maps Apple's `UIImageOrientation` (`0..=7`) back to the EXIF orientation code (`1..=8`).
pub(super) fn ui_to_exif(ui_orientation: i64) -> u8 {
    match ui_orientation {
        1 => 3,
        2 => 8,
        3 => 6,
        4 => 2,
        5 => 4,
        6 => 5,
        7 => 7,
        _ => 1,
    }
}

/// Quickly extracts image dimensions and metadata from PNG/JPEG/BMP headers without full decode.
pub(super) fn probe_header(bytes: &[u8]) -> Option<HeaderInfo> {
    if detect_uti(bytes) == Some(UTI_PNG) {
        return probe_png_header(bytes);
    }
    if detect_uti(bytes) == Some(UTI_BMP) && bytes.len() >= 30 {
        let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?).unsigned_abs() as usize;
        let height = i32::from_le_bytes(bytes[22..26].try_into().ok()?).unsigned_abs() as usize;
        let bits = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
        if width > 0 && height > 0 {
            return Some(HeaderInfo {
                width,
                height,
                depth: 8,
                has_alpha: bits == 32,
                is_indexed: bits <= 8,
                color_model: "RGB",
                exif_orientation: 1,
                dpi: None,
            });
        }
    }
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let color = decoder.color_type();
    let exif = decoder.orientation().map_or(1, |value| value.to_exif().clamp(1, 8));
    Some(HeaderInfo {
        width: width as usize,
        height: height as usize,
        depth: usize::from(color.bits_per_pixel() / u16::from(color.channel_count().max(1))),
        has_alpha: color.has_alpha(),
        is_indexed: false,
        color_model: if color.has_color() { "RGB" } else { "Gray" },
        exif_orientation: exif,
        dpi: None,
    })
}

/// Scales and optionally EXIF-rotates `bitmap` into a thumbnail RGBA bitmap.
pub(super) fn build_thumbnail(
    bitmap: &Bitmap,
    exif_orientation: u8,
    max_pixel_size: Option<usize>,
    with_transform: bool,
) -> Option<Bitmap> {
    let has_alpha = bitmap.layout()?.has_alpha();
    let rgba = bitmap.straight_rgba()?;
    let ui_orientation = if with_transform {
        orientation_from_exif(exif_orientation)
    } else {
        0
    };
    let turned = matches!(ui_orientation, 2 | 3 | 6 | 7);
    let (upright_width, upright_height) = if turned {
        (bitmap.height, bitmap.width)
    } else {
        (bitmap.width, bitmap.height)
    };
    if upright_width == 0 || upright_height == 0 {
        return None;
    }
    let (target_width, target_height) = match max_pixel_size {
        Some(limit) if upright_width > limit || upright_height > limit => {
            let scale = (limit as f64) / (upright_width.max(upright_height) as f64);
            (
                ((upright_width as f64) * scale).round().max(1.0) as usize,
                ((upright_height as f64) * scale).round().max(1.0) as usize,
            )
        }
        _ => (upright_width, upright_height),
    };
    let mut output = vec![0u8; target_width * target_height * 4];
    for y in 0..target_height {
        for x in 0..target_width {
            let across = (x as f64 + 0.5) / (target_width as f64);
            let down = (y as f64 + 0.5) / (target_height as f64);
            let (sample_x, sample_y) = orient(ui_orientation, across, down);
            let pixel = sample_bilinear(&rgba, bitmap.width, bitmap.height, sample_x, sample_y);
            let offset = (y * target_width + x) * 4;
            output[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    Some(Bitmap {
        width: target_width,
        height: target_height,
        bits_per_pixel: 32,
        bytes_per_row: target_width * 4,
        info: if has_alpha { ALPHA_LAST } else { NONE_SKIP_LAST },
        space: Space::Rgb,
        data: output,
    })
}

fn probe_png_header(bytes: &[u8]) -> Option<HeaderInfo> {
    let mut at = 8usize;
    let mut header = None;
    let mut dpi = None;
    let mut has_transparency = false;
    while at.checked_add(12)? <= bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let kind = &bytes[at + 4..at + 8];
        let Some(body) = bytes.get(at + 8..at.checked_add(8 + length)?) else {
            break;
        };
        if kind == b"IHDR" && body.len() >= 13 {
            let width = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
            let height = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
            if width > 0 && height > 0 {
                header = Some((width, height, usize::from(body[8]), body[9]));
            }
        } else if kind == b"tRNS" {
            has_transparency = true;
        } else if kind == b"pHYs" && body.len() >= 9 && body[8] == 1 {
            let pixels_x = u32::from_be_bytes(body[0..4].try_into().ok()?);
            let pixels_y = u32::from_be_bytes(body[4..8].try_into().ok()?);
            if pixels_x > 0 && pixels_y > 0 {
                dpi = Some((
                    f64::from(pixels_x) * METERS_PER_INCH,
                    f64::from(pixels_y) * METERS_PER_INCH,
                ));
            }
        } else if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        at = at.checked_add(12 + length)?;
    }
    let (width, height, depth, color_type) = header?;
    let (color_model, has_alpha, is_indexed) = match color_type {
        0 => ("Gray", has_transparency, false),
        2 => ("RGB", has_transparency, false),
        3 => ("RGB", has_transparency, true),
        4 => ("Gray", true, false),
        6 => ("RGB", true, false),
        _ => ("RGB", false, false),
    };
    Some(HeaderInfo {
        width,
        height,
        depth,
        has_alpha,
        is_indexed,
        color_model,
        exif_orientation: 1,
        dpi,
    })
}

fn sample_bilinear(rgba: &[u8], width: usize, height: usize, across: f64, down: f64) -> [u8; 4] {
    let pixel_x = (across * width as f64 - 0.5).clamp(0.0, (width - 1) as f64);
    let pixel_y = (down * height as f64 - 0.5).clamp(0.0, (height - 1) as f64);
    let x0 = pixel_x.floor() as usize;
    let y0 = pixel_y.floor() as usize;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fraction_x = pixel_x - x0 as f64;
    let fraction_y = pixel_y - y0 as f64;
    let at = |column: usize, row: usize| -> [f64; 4] {
        let index = (row * width + column) * 4;
        [
            f64::from(rgba[index]),
            f64::from(rgba[index + 1]),
            f64::from(rgba[index + 2]),
            f64::from(rgba[index + 3]),
        ]
    };
    let top_left = at(x0, y0);
    let top_right = at(x1, y0);
    let bottom_left = at(x0, y1);
    let bottom_right = at(x1, y1);
    let mut result = [0u8; 4];
    for channel in 0..4 {
        let top = top_left[channel] + (top_right[channel] - top_left[channel]) * fraction_x;
        let bottom = bottom_left[channel] + (bottom_right[channel] - bottom_left[channel]) * fraction_x;
        result[channel] = (top + (bottom - top) * fraction_y).round().clamp(0.0, 255.0) as u8;
    }
    result
}

fn decode_bmp(bytes: &[u8]) -> Option<Bitmap> {
    if bytes.len() < 54 || &bytes[..2] != b"BM" {
        return None;
    }
    let pixel_offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
    let raw_width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
    let raw_height = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
    let bits = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(bytes[30..34].try_into().ok()?);
    if raw_width <= 0 || raw_height == 0 || compression != 0 || !matches!(bits, 24 | 32) {
        return None;
    }
    let width = raw_width as usize;
    let height = raw_height.unsigned_abs() as usize;
    let top_down = raw_height < 0;
    let bytes_per_pixel = usize::from(bits / 8);
    let row_stride = (width * bytes_per_pixel).div_ceil(4) * 4;
    if pixel_offset.checked_add(row_stride.checked_mul(height)?)? > bytes.len() {
        return None;
    }
    let mut data = vec![0u8; width * height * 4];
    let mut has_nonzero_alpha = false;
    for y in 0..height {
        let source_row = if top_down { y } else { height - 1 - y };
        let row_start = pixel_offset + source_row * row_stride;
        for x in 0..width {
            let source = row_start + x * bytes_per_pixel;
            let destination = (y * width + x) * 4;
            data[destination] = bytes[source + 2];
            data[destination + 1] = bytes[source + 1];
            data[destination + 2] = bytes[source];
            let alpha = if bits == 32 { bytes[source + 3] } else { 255 };
            if bits == 32 && alpha != 0 {
                has_nonzero_alpha = true;
            }
            data[destination + 3] = alpha;
        }
    }
    // Standard 32-bit BI_RGB BMPs leave the reserved fourth byte at zero; treat as opaque RGBX.
    let info = if bits == 32 && has_nonzero_alpha {
        ALPHA_LAST
    } else {
        if bits == 32 {
            for pixel in data.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        NONE_SKIP_LAST
    };
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info,
        space: Space::Rgb,
        data,
    })
}

fn decode_uncompressed_tiff(bytes: &[u8]) -> Option<Bitmap> {
    if bytes.len() < 16 || &bytes[..4] != b"II\x2a\x00" {
        return None;
    }
    let directory_offset = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    if directory_offset + 2 > bytes.len() {
        return None;
    }
    let entry_count = usize::from(u16::from_le_bytes(
        bytes[directory_offset..directory_offset + 2].try_into().ok()?,
    ));
    let mut width = 0usize;
    let mut height = 0usize;
    let mut samples = 0usize;
    let mut compression = 1u32;
    let mut strip_offsets: Vec<usize> = Vec::new();
    let mut strip_byte_counts: Vec<usize> = Vec::new();
    let mut bits_valid = true;
    for i in 0..entry_count {
        let entry = directory_offset + 2 + i * 12;
        if entry + 12 > bytes.len() {
            return None;
        }
        let tag = u16::from_le_bytes(bytes[entry..entry + 2].try_into().ok()?);
        let field_type = u16::from_le_bytes(bytes[entry + 2..entry + 4].try_into().ok()?);
        let count = u32::from_le_bytes(bytes[entry + 4..entry + 8].try_into().ok()?) as usize;
        let inline_value = if field_type == 3 {
            u32::from(u16::from_le_bytes(bytes[entry + 8..entry + 10].try_into().ok()?))
        } else {
            u32::from_le_bytes(bytes[entry + 8..entry + 12].try_into().ok()?)
        };
        match tag {
            256 => width = inline_value as usize,
            257 => height = inline_value as usize,
            258 => {
                let values = read_tiff_u32_array(bytes, field_type, count, &bytes[entry + 8..entry + 12])?;
                bits_valid = !values.is_empty() && values.iter().all(|&bits| bits == 8);
            }
            259 => compression = inline_value,
            273 => {
                strip_offsets = read_tiff_u32_array(bytes, field_type, count, &bytes[entry + 8..entry + 12])?
                    .into_iter()
                    .map(|value| value as usize)
                    .collect();
            }
            277 => samples = inline_value as usize,
            279 => {
                strip_byte_counts = read_tiff_u32_array(bytes, field_type, count, &bytes[entry + 8..entry + 12])?
                    .into_iter()
                    .map(|value| value as usize)
                    .collect();
            }
            _ => {}
        }
    }
    if !bits_valid || width == 0 || height == 0 || compression != 1 || !matches!(samples, 3 | 4) {
        return None;
    }
    let expected_bytes = width.checked_mul(height)?.checked_mul(samples)?;
    let mut raw_pixels = Vec::with_capacity(expected_bytes);
    if strip_offsets.len() == 1 && strip_byte_counts.is_empty() {
        let start = strip_offsets[0];
        let strip = bytes.get(start..start.checked_add(expected_bytes)?)?;
        raw_pixels.extend_from_slice(strip);
    } else if !strip_offsets.is_empty() && strip_offsets.len() == strip_byte_counts.len() {
        for (&offset, &length) in strip_offsets.iter().zip(&strip_byte_counts) {
            let strip = bytes.get(offset..offset.checked_add(length)?)?;
            raw_pixels.extend_from_slice(strip);
        }
    } else {
        return None;
    }
    if raw_pixels.len() < expected_bytes {
        return None;
    }
    let mut data = vec![0u8; width * height * 4];
    if samples == 4 {
        data.copy_from_slice(&raw_pixels[..expected_bytes]);
    } else {
        for (i, pixel) in raw_pixels[..expected_bytes].chunks_exact(3).enumerate() {
            data[i * 4..i * 4 + 4].copy_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: if samples == 4 { ALPHA_LAST } else { NONE_SKIP_LAST },
        space: Space::Rgb,
        data,
    })
}

fn read_tiff_u32_array(bytes: &[u8], field_type: u16, count: usize, value_bytes: &[u8]) -> Option<Vec<u32>> {
    let element_size = match field_type {
        3 => 2usize,
        4 => 4usize,
        _ => return None,
    };
    let total_bytes = count.checked_mul(element_size)?;
    let source = if total_bytes <= 4 {
        &value_bytes[..total_bytes]
    } else {
        let offset = u32::from_le_bytes(value_bytes.try_into().ok()?) as usize;
        bytes.get(offset..offset.checked_add(total_bytes)?)?
    };
    let mut values = Vec::with_capacity(count);
    for chunk in source.chunks_exact(element_size) {
        let value = if element_size == 2 {
            u32::from(u16::from_le_bytes(chunk.try_into().ok()?))
        } else {
            u32::from_le_bytes(chunk.try_into().ok()?)
        };
        values.push(value);
    }
    Some(values)
}
