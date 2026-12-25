//! The two simplest ways a pack stores pixels: repeated runs, and a table of colors.
//!
//! Used by `super::unpack`. Uses `super::container` number readers and `super::unpack::expand`.
//!
//! Main parts, in order: `runs`, `color_table`, `byte_from_half`.

use super::container::{small_u16, small_u32};
use super::unpack::expand;

const ROW_PLACES_OFFSET: usize = 12;
const REPEATED: usize = 0x8000_0000;
const COUNT_MASK: usize = 0x00FF_FFFF;

const TABLE_MAGIC: usize = 0xCAFE_F00D;
const TABLE_HEADER_BYTES: usize = 10;
const WORD_BITS: usize = 16;

/// Rows of runs: a count, then one pixel to repeat or that many different pixels.
pub fn runs(bytes: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(width * height * bytes_per_pixel);
    for row in 0..height {
        let mut at = small_u32(bytes, ROW_PLACES_OFFSET + row * 4)?;
        let row_end = data.len() + width * bytes_per_pixel;
        while data.len() < row_end {
            let count = small_u32(bytes, at)?;
            at += 4;
            let length = (count & COUNT_MASK) * bytes_per_pixel;
            if length == 0 {
                return None;
            }
            if count & REPEATED != 0 {
                let pixel = bytes.get(at..at + bytes_per_pixel)?;
                data.extend(pixel.iter().copied().cycle().take(length.min(row_end - data.len())));
                at += bytes_per_pixel;
            } else {
                data.extend_from_slice(bytes.get(at..at + length.min(row_end - data.len()))?);
                at += length;
            }
        }
    }
    Some(data)
}

/// A table of colors (alpha first) and then, for each pixel, its place in the table.
///
/// The places take 1, 2, 4, 8 or 16 bits, as few as the table needs, and are gathered in 16-bit
/// words with the leftmost pixel in the highest bits. Every row starts with a new word.
pub fn color_table(bytes: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    if bytes_per_pixel != 4 {
        return None;
    }
    // Short pieces need their size: at most a full table and 16 bits for every pixel.
    let most = TABLE_HEADER_BYTES + u16::MAX as usize * bytes_per_pixel + (width + 1) * height * 2;
    let whole = expand(bytes, most)?;
    if small_u32(&whole, 0)? != TABLE_MAGIC {
        return None;
    }
    let count = small_u16(&whole, TABLE_HEADER_BYTES - 2)? as usize;
    let places_start = TABLE_HEADER_BYTES + count * bytes_per_pixel;
    let table = whole.get(TABLE_HEADER_BYTES..places_start)?;
    let bits = [1, 2, 4, 8]
        .into_iter()
        .find(|&bits| count <= 1 << bits)
        .unwrap_or(WORD_BITS);
    let words_per_row = (width * bits).div_ceil(WORD_BITS);
    let mask = ((1u32 << bits) - 1) as usize;
    let mut data = Vec::with_capacity(width * height * bytes_per_pixel);
    for row in 0..height {
        for column in 0..width {
            let bit = column * bits;
            let word = small_u16(&whole, places_start + (row * words_per_row + bit / WORD_BITS) * 2)? as usize;
            let place = word >> (WORD_BITS - bits - bit % WORD_BITS) & mask;
            let color = table.get(place * bytes_per_pixel..(place + 1) * bytes_per_pixel)?;
            data.extend(color.iter().rev());
        }
    }
    Some(data)
}

/// A 16-bit floating point channel as a byte; brighter than full stays full.
pub fn byte_from_half(half: u16) -> u8 {
    const FRACTION_BITS: u32 = 10;
    const HIDDEN_BIT: u32 = 1 << FRACTION_BITS;
    const EXPONENT_BIAS: i32 = 15;
    let exponent = (half >> FRACTION_BITS & 0x1F) as i32;
    let fraction = (half as u32 & (HIDDEN_BIT - 1)) as f32;
    let value = match exponent {
        0 => fraction / HIDDEN_BIT as f32 * 2f32.powi(1 - EXPONENT_BIAS),
        _ => (1.0 + fraction / HIDDEN_BIT as f32) * 2f32.powi(exponent - EXPONENT_BIAS),
    };
    let negative = half >> 15 != 0;
    if negative {
        0
    } else {
        (value * 255.0).round().min(255.0) as u8
    }
}
