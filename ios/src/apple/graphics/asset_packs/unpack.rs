//! Turns a packed picture's body into pixels.
//!
//! A body starts with a small header ("MLEC") naming one of about a dozen ways of storing pixels.
//! Large pictures are cut into bands of rows ("KCBC"), each stored on its own.
//!
//! Used by `super` (`mod.rs`). Uses `super::{container, entry, photos, plain_pixels, tiles}`,
//! `crate::apple::graphics::drawing` bitmaps, and the `lzfse_rust` and `miniz_oxide` crates.
//!
//! Main parts, in order: format constants, `whole_rows`, `picture`, bands and methods, `expand` for
//! Apple's LZ packing, and the step from stored pixels to a `Bitmap`.

use std::io::Read;

use super::container::small_u32;
use super::entry::Entry;
use super::{photos, plain_pixels, tiles};
use crate::apple::graphics::drawing::{self, Bitmap, Space, NONE_SKIP_LAST, PREMULTIPLIED_LAST};

const HEADER_MAGIC: &[u8] = b"MLEC";
const FILE_MAGIC: &[u8] = b"DWAR";
const BAND_MAGIC: &[u8] = b"KCBC";
const HEADER_BYTES: usize = 16;
const FILE_HEADER_BYTES: usize = 12;
const BAND_HEADER_BYTES: usize = 20;
const IN_BANDS: usize = 1;
const NO_ALPHA: usize = 2;

const METHOD_STORED: usize = 0;
const METHOD_RUNS: usize = 1;
const METHOD_GZIP: usize = 2;
const METHOD_LZVN: usize = 3;
const METHOD_LZFSE: usize = 4;
const METHOD_JPEG: usize = 5;
const METHOD_ASTC: usize = 7;
const METHOD_COLOR_TABLE: usize = 8;
const METHOD_HEVC: usize = 9;
const METHOD_TILES: usize = 10;
const METHOD_NEWER_TILES: usize = 11;

const COLOR_PIXEL_BYTES: usize = 4;
const GRAY_PIXEL_BYTES: usize = 2;
const HALF_FLOAT_PIXEL_BYTES: usize = 8;
/// Larger pictures than this are damaged numbers, not pictures.
pub const MOST_PIXELS: usize = 1 << 28;
/// Rows may end in unused bytes, but never so many that a picture grows this many times.
const MOST_PADDING: usize = 16;
/// The largest file kept packed.
const MOST_FILE_BYTES: usize = 1 << 30;

const GZIP_HEADER_BYTES: usize = 10;
const LZ_BLOCK_MAGIC: &[u8] = b"bvx";
const LZVN_BLOCK_MAGIC: &[u8] = b"bvxn";
const LZ_END_MAGIC: &[u8] = b"bvx$";

/// Takes rows that may each end in unused bytes, and gives them without gaps.
///
/// Every way of unpacking ends in such rows: blue, green, red, alpha, or gray, alpha, with colors
/// already multiplied by alpha.
pub fn whole_rows(data: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let used = width * bytes_per_pixel;
    let stored = data.len() / height.max(1);
    if stored < used {
        return None;
    }
    if stored == used {
        return Some(data[..used * height].to_vec());
    }
    let rows = data.chunks_exact(stored).take(height);
    Some(rows.flat_map(|row| &row[..used]).copied().collect())
}

/// The picture inside `entry`'s own body, or `None` for a way of storing it that can't be read here.
pub fn picture(entry: &Entry) -> Option<Bitmap> {
    let body = entry.body;
    if body.starts_with(FILE_MAGIC) {
        return drawing::decode(&file(entry)?).map(|(bitmap, _)| bitmap);
    }
    let pixels = entry.width.checked_mul(entry.height)?;
    if !body.starts_with(HEADER_MAGIC) || pixels == 0 || pixels > MOST_PIXELS {
        return None;
    }
    let (flags, method) = (small_u32(body, 4)?, small_u32(body, 8)?);
    let bytes_per_pixel = match &entry.pixels {
        b"ARGB" => COLOR_PIXEL_BYTES,
        b"GA8 " => GRAY_PIXEL_BYTES,
        b"RGBW" => HALF_FLOAT_PIXEL_BYTES,
        _ => return None,
    };
    let rest = body.get(HEADER_BYTES..)?;
    let mut data = Vec::new();
    if flags & IN_BANDS != 0 && rest.starts_with(BAND_MAGIC) {
        let (mut rows_left, mut at) = (entry.height, 0);
        while rows_left > 0 {
            let header = rest.get(at..)?;
            if !header.starts_with(BAND_MAGIC) {
                return None;
            }
            let rows = small_u32(header, 12)?.clamp(1, rows_left);
            let length = small_u32(header, 16)?;
            let band = header.get(BAND_HEADER_BYTES..BAND_HEADER_BYTES.checked_add(length)?)?;
            data.extend(unpack(method, band, entry.width, rows, bytes_per_pixel)?);
            rows_left -= rows;
            at += BAND_HEADER_BYTES + length;
        }
    } else {
        data = unpack(method, rest, entry.width, entry.height, bytes_per_pixel)?;
    }
    Some(to_bitmap(
        entry.width,
        entry.height,
        bytes_per_pixel,
        data,
        flags & NO_ALPHA == 0,
    ))
}

/// A whole file kept in the pack: a data asset, or a photo in its own format.
pub fn file(entry: &Entry) -> Option<Vec<u8>> {
    let body = entry.body;
    if !body.starts_with(FILE_MAGIC) {
        return None;
    }
    let length = small_u32(body, 8)?;
    let bytes = body.get(FILE_HEADER_BYTES..FILE_HEADER_BYTES.checked_add(length)?)?;
    match small_u32(body, 4)? {
        0 => Some(bytes.to_vec()),
        _ => expand(bytes, 0),
    }
}

fn unpack(method: usize, bytes: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let size = width.checked_mul(height)?.checked_mul(bytes_per_pixel)?;
    if matches!(method, METHOD_JPEG | METHOD_HEVC | METHOD_ASTC) && bytes_per_pixel != COLOR_PIXEL_BYTES {
        return None;
    }
    match method {
        METHOD_STORED => whole_rows(bytes, width, height, bytes_per_pixel),
        METHOD_GZIP => {
            let packed = bytes.get(GZIP_HEADER_BYTES..)?;
            let rows =
                miniz_oxide::inflate::decompress_to_vec_with_limit(packed, size.checked_mul(MOST_PADDING)?).ok()?;
            whole_rows(&rows, width, height, bytes_per_pixel)
        }
        METHOD_LZVN | METHOD_LZFSE => whole_rows(&expand(bytes, size)?, width, height, bytes_per_pixel),
        METHOD_RUNS => plain_pixels::runs(bytes, width, height, bytes_per_pixel),
        METHOD_COLOR_TABLE => plain_pixels::color_table(bytes, width, height, bytes_per_pixel),
        METHOD_TILES | METHOD_NEWER_TILES => tiles::unpack(bytes, width, height, bytes_per_pixel),
        METHOD_JPEG => photos::jpeg_with_alpha(bytes, width, height),
        METHOD_HEVC => photos::hevc(bytes, width, height),
        METHOD_ASTC => photos::astc(bytes, width, height),
        _ => None,
    }
}

/// Undoes Apple's LZ packing, or gives `None` if more comes out than belongs there.
///
/// Short pieces are kept without a header and need their exact `size`; for others it is the size
/// without padding, or 0 when nobody knows it.
pub fn expand(bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let most = match size {
        0 => MOST_FILE_BYTES,
        _ => size.checked_mul(MOST_PADDING)?.min(MOST_FILE_BYTES),
    };
    let whole;
    let packed = if bytes.starts_with(LZ_BLOCK_MAGIC) {
        bytes
    } else {
        let mut headed = Vec::with_capacity(bytes.len() + HEADER_BYTES);
        headed.extend_from_slice(LZVN_BLOCK_MAGIC);
        headed.extend_from_slice(&u32::try_from(size).ok()?.to_le_bytes());
        headed.extend_from_slice(&u32::try_from(bytes.len()).ok()?.to_le_bytes());
        headed.extend_from_slice(bytes);
        headed.extend_from_slice(LZ_END_MAGIC);
        whole = headed;
        &whole
    };
    let mut out = Vec::new();
    let mut decoder = lzfse_rust::LzfseRingDecoder::default();
    decoder
        .reader_bytes(packed)
        .take(most as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= most).then_some(out)
}

/// Makes the red, green, blue, alpha bitmap the rest of the program draws fastest.
fn to_bitmap(width: usize, height: usize, bytes_per_pixel: usize, stored: Vec<u8>, alpha: bool) -> Bitmap {
    let mut data = stored;
    match bytes_per_pixel {
        GRAY_PIXEL_BYTES => {
            data = data
                .chunks_exact(2)
                .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
                .collect();
        }
        HALF_FLOAT_PIXEL_BYTES => {
            // Already red first, in half floats where 1.0 is full.
            data = data
                .chunks_exact(2)
                .map(|half| plain_pixels::byte_from_half(u16::from_le_bytes([half[0], half[1]])))
                .collect();
        }
        _ => data
            .chunks_exact_mut(COLOR_PIXEL_BYTES)
            .for_each(|pixel| pixel.swap(0, 2)),
    }
    if !alpha {
        data.chunks_exact_mut(COLOR_PIXEL_BYTES)
            .for_each(|pixel| pixel[3] = u8::MAX);
    }
    Bitmap {
        width,
        height,
        bits_per_pixel: COLOR_PIXEL_BYTES * 8,
        bytes_per_row: width * COLOR_PIXEL_BYTES,
        info: if alpha { PREMULTIPLIED_LAST } else { NONE_SKIP_LAST },
        space: Space::Rgb,
        data,
    }
}
