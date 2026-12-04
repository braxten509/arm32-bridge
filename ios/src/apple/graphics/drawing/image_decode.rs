//! Decodes PNG (including Apple CgBI crushed and indexed PNGs) and JPEG images plus EXIF tags.
//!
//! Used by `picture_files`, `ui_image`, `shapes`, `compose`, and `crate::apple::screens::views` to turn
//! encoded image bytes into `Bitmap` buffers matching ImageIO's iOS pixel formats and orientation.
//!
//! Uses `super::pixel_format` (`Bitmap`, `Space`, `palette_ref`, format constants), `image`,
//! and `miniz_oxide`.
//!
//! Main parts, in order: maximum pixel-byte limit constant, public orientation and decode entry
//! points, shared row unfiltering (`unfilter_rows`), and private PNG chunk/interlace decoders.

use image::ImageDecoder;

use super::pixel_format::{
    palette_ref, Bitmap, Space, ALPHA_LAST, ALPHA_NONE, NONE_SKIP_FIRST, NONE_SKIP_LAST, ORDER_32_LITTLE,
    PREMULTIPLIED_FIRST,
};

/// Largest image pixel buffer allowed when decoding, matching ImageIO's safety limit.
pub(super) const MOST_PIXEL_BYTES: usize = 1 << 30;

/// Maps an EXIF orientation tag (1..=8) to Apple's `UIImageOrientation` enum value.
pub fn orientation_from_exif(exif: u8) -> i64 {
    match exif {
        2 => 4, // up, mirrored
        3 => 1, // down
        4 => 5, // down, mirrored
        5 => 6, // left, mirrored
        6 => 3, // right
        7 => 7, // right, mirrored
        8 => 2, // left
        _ => 0, // up
    }
}

/// Decodes PNG (standard, CgBI crushed, or indexed palette) or JPEG bytes into a `Bitmap`.
///
/// Matches ImageIO formats on iOS: straight RGBA, RGB with skipped fourth byte, plain gray,
/// or 8-bit palette indices for opaque palette PNGs.
///
/// Also returns the EXIF `UIImageOrientation` while leaving the stored pixels unrotated,
/// just as `CGImage` holds raw orientation on iOS.
pub fn decode(bytes: &[u8]) -> Option<(Bitmap, i64)> {
    if bytes.len() > 16 && &bytes[1..4] == b"PNG" && &bytes[12..16] == b"CgBI" {
        return decode_cgbi(bytes).map(|bitmap| (bitmap, 0));
    }
    // Byte 25 in IHDR is the PNG color type (3 = indexed palette).
    if bytes.len() > 26 && &bytes[1..4] == b"PNG" && bytes[25] == 3 {
        if let Some(bitmap) = decode_palette(bytes) {
            return Some((bitmap, 0));
        }
    }
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder
        .orientation()
        .map_or(0, |orient| orientation_from_exif(orient.to_exif()));
    let (w, h) = decoder.dimensions();
    if (w as usize)
        .checked_mul(h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .is_none_or(|total| total > MOST_PIXEL_BYTES)
    {
        return None;
    }
    let picture = image::DynamicImage::from_decoder(decoder).ok()?;
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let color = picture.color();
    if !color.has_color() && !color.has_alpha() {
        let data = picture.into_luma8().into_raw();
        let bitmap = Bitmap {
            width,
            height,
            bits_per_pixel: 8,
            bytes_per_row: width,
            info: ALPHA_NONE,
            space: Space::Gray,
            data,
        };
        return Some((bitmap, orientation));
    }
    let (info, data) = if color.has_alpha() {
        (ALPHA_LAST, picture.into_rgba8().into_raw())
    } else {
        let rgb = picture.into_rgb8().into_raw();
        (
            NONE_SKIP_LAST,
            rgb.chunks(3)
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
                .collect(),
        )
    };
    Some((
        Bitmap {
            width,
            height,
            bits_per_pixel: 32,
            bytes_per_row: width * 4,
            info,
            space: Space::Rgb,
            data,
        },
        orientation,
    ))
}

/// Reads a picture's `UIImageOrientation` from its EXIF metadata without decoding pixels.
pub fn file_orientation(bytes: &[u8]) -> i64 {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .and_then(|mut decoder| decoder.orientation().ok())
        .map_or(0, |orient| orientation_from_exif(orient.to_exif()))
}

/// Reverses PNG per-row filters over `height` rows of `stride` bytes (`distance` bytes per pixel).
pub(super) fn unfilter_rows(raw: &[u8], stride: usize, height: usize, distance: usize) -> Option<Vec<u8>> {
    if stride == 0 || height == 0 || raw.len() < height.checked_mul(stride + 1)? {
        return None;
    }
    let mut out = vec![0u8; stride * height];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let left = if x >= distance {
                out[y * stride + x - distance]
            } else {
                0
            };
            let above = if y > 0 { out[(y - 1) * stride + x] } else { 0 };
            let upper_left = if x >= distance && y > 0 {
                out[(y - 1) * stride + x - distance]
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => left,
                2 => above,
                3 => ((left as u16 + above as u16) / 2) as u8,
                4 => {
                    let estimate = left as i16 + above as i16 - upper_left as i16;
                    let (diff_left, diff_above, diff_upper) = (
                        (estimate - left as i16).abs(),
                        (estimate - above as i16).abs(),
                        (estimate - upper_left as i16).abs(),
                    );
                    if diff_left <= diff_above && diff_left <= diff_upper {
                        left
                    } else if diff_above <= diff_upper {
                        above
                    } else {
                        upper_left
                    }
                }
                _ => return None,
            };
            out[y * stride + x] = line[x].wrapping_add(predictor);
        }
    }
    Some(out)
}

/// Splits PNG chunks `(kind, body)` prior to `IEND`, returning `None` if truncated.
fn png_chunks(bytes: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut at = 8usize;
    let mut chunks = Vec::new();
    while at.checked_add(12)? <= bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let kind = &bytes[at + 4..at + 8];
        let body = bytes.get(at + 8..at.checked_add(8 + length)?)?;
        if kind == b"IEND" {
            break;
        }
        chunks.push((kind, body));
        at += 12 + length;
    }
    Some(chunks)
}

/// Parses `IHDR` into `(width, height, bit_depth, color_type, interlaced)`.
fn png_header(chunks: &[(&[u8], &[u8])]) -> Option<(usize, usize, u8, u8, bool)> {
    let body = chunks.iter().find(|(kind, _)| *kind == b"IHDR")?.1;
    if body.len() < 13 {
        return None;
    }
    let width = u32::from_be_bytes(body[0..4].try_into().ok()?) as usize;
    let height = u32::from_be_bytes(body[4..8].try_into().ok()?) as usize;
    let pixels = width.checked_mul(height)?.checked_mul(4)?;
    (width > 0 && height > 0 && pixels <= MOST_PIXEL_BYTES).then_some((width, height, body[8], body[9], body[12] != 0))
}

fn png_data(chunks: &[(&[u8], &[u8])]) -> Vec<u8> {
    chunks
        .iter()
        .filter(|(kind, _)| *kind == b"IDAT")
        .flat_map(|(_, body)| body.iter().copied())
        .collect()
}

/// Decodes an Apple `pngcrush` (`CgBI`) PNG directly into premultiplied BGRA or BGRX.
fn decode_cgbi(bytes: &[u8]) -> Option<Bitmap> {
    let chunks = png_chunks(bytes)?;
    let (width, height, depth, kind, interlaced) = png_header(&chunks)?;
    let channels = match (depth, kind) {
        (8, 6) => 4,
        (8, 2) => 3,
        _ => {
            crate::log!("crushed PNG: bit depth {depth} colour type {kind} not read");
            return None;
        }
    };
    let stride = width * channels;
    let raw =
        miniz_oxide::inflate::decompress_to_vec_with_limit(&png_data(&chunks), (stride + 8) * height + 64).ok()?;
    let rows = png_rows(&raw, width, height, channels * 8, interlaced)?;
    let (data, info) = match channels {
        4 => (rows, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
        _ => (
            rows.chunks(3)
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
                .collect(),
            NONE_SKIP_FIRST | ORDER_32_LITTLE,
        ),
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

/// Decodes an opaque palette PNG into an 8-bit indexed `Bitmap`, matching ImageIO.
fn decode_palette(bytes: &[u8]) -> Option<Bitmap> {
    let chunks = png_chunks(bytes)?;
    let (width, height, depth, kind, interlaced) = png_header(&chunks)?;
    if kind != 3 || !matches!(depth, 1 | 2 | 4 | 8) || chunks.iter().any(|(kind, _)| *kind == b"tRNS") {
        return None;
    }
    let colours: Vec<[u8; 3]> = chunks
        .iter()
        .find(|(kind, _)| *kind == b"PLTE")?
        .1
        .chunks_exact(3)
        .map(|entry| [entry[0], entry[1], entry[2]])
        .collect();
    let bits = depth as usize;
    let stride = (width * bits).div_ceil(8);
    let raw =
        miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&png_data(&chunks), (stride + 8) * height + 64).ok()?;
    let rows = png_rows(&raw, width, height, bits, interlaced)?;
    let data = match bits {
        8 => rows,
        _ => (0..height)
            .flat_map(|y| (0..width).map(move |x| (y, x)))
            .map(|(y, x)| (rows[y * stride + x * bits / 8] >> (8 - bits - x * bits % 8)) & ((1u8 << bits) - 1))
            .collect(),
    };
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: 8,
        bytes_per_row: width,
        info: ALPHA_NONE,
        space: Space::Indexed(palette_ref(&colours)),
        data,
    })
}

/// Unfilters PNG scanlines and reassembles Adam7 interlaced passes when `interlaced` is true.
fn png_rows(raw: &[u8], width: usize, height: usize, bits: usize, interlaced: bool) -> Option<Vec<u8>> {
    let distance = (bits / 8).max(1);
    let stride = width.checked_mul(bits)?.div_ceil(8);
    if !interlaced {
        return unfilter_rows(raw, stride, height, distance);
    }
    let mut out = vec![0u8; stride.checked_mul(height)?];
    let mut at = 0;
    // Adam7: each pass's starting offset and horizontal/vertical stride.
    for (x0, y0, step_x, step_y) in [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ] {
        let (w, h) = (
            width.saturating_sub(x0).div_ceil(step_x),
            height.saturating_sub(y0).div_ceil(step_y),
        );
        if w == 0 || h == 0 {
            continue;
        }
        let pass_stride = (w * bits).div_ceil(8);
        let size = (pass_stride + 1) * h;
        let pass = unfilter_rows(raw.get(at..at + size)?, pass_stride, h, distance)?;
        at += size;
        for pass_y in 0..h {
            for pass_x in 0..w {
                copy_pixel(
                    &pass[pass_y * pass_stride..],
                    pass_x,
                    &mut out[(y0 + pass_y * step_y) * stride..],
                    x0 + pass_x * step_x,
                    bits,
                );
            }
        }
    }
    Some(out)
}

/// Copies pixel `from_x` of one packed row into pixel `to_x` of another (`bits` per pixel).
fn copy_pixel(from: &[u8], from_x: usize, to: &mut [u8], to_x: usize, bits: usize) {
    if bits >= 8 {
        let byte_count = bits / 8;
        to[to_x * byte_count..to_x * byte_count + byte_count]
            .copy_from_slice(&from[from_x * byte_count..from_x * byte_count + byte_count]);
        return;
    }
    let mask = (1u8 << bits) - 1;
    let value = (from[from_x * bits / 8] >> (8 - bits - from_x * bits % 8)) & mask;
    let shift = 8 - bits - to_x * bits % 8;
    let byte = &mut to[to_x * bits / 8];
    *byte = (*byte & !(mask << shift)) | (value << shift);
}
