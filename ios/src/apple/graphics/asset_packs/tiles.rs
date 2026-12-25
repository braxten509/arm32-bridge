//! Apple's own picture packing ("deepmap" and "deepmap2"): tiles of rows, predicted then packed.
//!
//! A piece names its mode once and then holds tiles, each an LZ-packed run of bytes with its length in
//! front. The older kind cuts 256 by 256 tiles; the newer one cuts full-width tiles of a height given in
//! the header. Worked out from packs that Apple's tool made of our own pictures, and checked against
//! their loss-free twins: at most one step of difference, which is the packing's own rounding.
//!
//! Used by `super::unpack`. Uses `super::container` number readers and `super::unpack::expand`.
//!
//! Main parts, in order: format constants, `Head`, `unpack`, one function per mode, and the row
//! predictors with the step back to blue, green and red.

use super::container::{small_u16, small_u32};
use super::unpack::{expand, whole_rows};

const OLDER_MAGIC: &[u8] = b"dmap";
const NEWER_MAGIC: &[u8] = b"dmp2";
const MAGIC_OFFSET: usize = 16;
const MODE_OFFSET: usize = 20;
const PIXEL_BYTES_OFFSET: usize = 23;
const HEAD_BYTES: usize = 24;
const OLDER_TILE_SIDE: usize = 256;
const OLDER_ALIGNMENT: usize = 8;
const NEWER_ALIGNMENT: usize = 16;

const MODE_STORED: u8 = 1;
const MODE_PREDICTED: u8 = 2;
const MODE_PACKED: u8 = 3;
const MODE_COLOR_TABLE: u8 = 4;

/// Row predictors: what each value is counted from.
const FROM_NEAREST: u8 = 1;
const FROM_LEFT: u8 = 2;
const FROM_ABOVE: u8 = 3;
const FROM_MIDDLE: u8 = 4;

/// What the start of a piece says about its tiles.
struct Head<'bytes> {
    newer: bool,
    mode: u8,
    tile_width: usize,
    tile_height: usize,
    table: &'bytes [u8],
    /// Channels kept apart from the table, one byte per pixel each, before the places.
    apart: usize,
    /// Where the first tile (or the stored pixels) starts.
    tiles_start: usize,
}

impl<'bytes> Head<'bytes> {
    fn read(bytes: &'bytes [u8], width: usize, bytes_per_pixel: usize) -> Option<Head<'bytes>> {
        let magic = bytes.get(MAGIC_OFFSET..MODE_OFFSET)?;
        let newer = magic == NEWER_MAGIC;
        if !newer && magic != OLDER_MAGIC || *bytes.get(PIXEL_BYTES_OFFSET)? as usize != bytes_per_pixel {
            return None;
        }
        let mode = bytes[MODE_OFFSET];
        let mut at = HEAD_BYTES;
        let (mut tile_width, mut tile_height) = (OLDER_TILE_SIDE, OLDER_TILE_SIDE);
        if newer {
            tile_width = width.max(1);
            tile_height = small_u16(bytes, at + 2)?.max(1) as usize;
            at += 4;
        }
        let mut table: &[u8] = &[];
        let mut apart = 0;
        if mode == MODE_COLOR_TABLE {
            // The older kind always keeps the alpha apart; the newer one says how much of a pixel
            // its table holds.
            let in_table = if newer {
                small_u16(bytes, at + 2)? as usize
            } else {
                bytes_per_pixel - 1
            };
            apart = bytes_per_pixel.checked_sub(in_table)?;
            let count = small_u16(bytes, at)? as usize;
            table = bytes.get(at + 4..at + 4 + count * bytes_per_pixel)?;
            at += 4 + table.len();
        }
        Some(Head {
            newer,
            mode,
            tile_width,
            tile_height,
            table,
            apart,
            tiles_start: at,
        })
    }
}

/// Unpacks one piece of `width` by `height` pixels.
pub fn unpack(bytes: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let head = Head::read(bytes, width, bytes_per_pixel)?;
    if head.mode == MODE_STORED {
        let size = width * height * bytes_per_pixel;
        let stored = bytes.get(head.tiles_start..head.tiles_start + size)?;
        return whole_rows(stored, width, height, bytes_per_pixel);
    }
    let row_bytes = width * bytes_per_pixel;
    let mut data = vec![0u8; row_bytes * height];
    let mut at = head.tiles_start;
    for top in (0..height).step_by(head.tile_height) {
        let tile_height = head.tile_height.min(height - top);
        for left in (0..width).step_by(head.tile_width) {
            let tile_width = head.tile_width.min(width - left);
            let length = small_u32(bytes, at)?;
            let packed = bytes.get(at + 4..(at + 4).checked_add(length)?)?;
            at += 4 + length;
            let tile = one_tile(&head, packed, tile_width, tile_height, bytes_per_pixel)?;
            for (row, pixels) in tile.chunks_exact(tile_width * bytes_per_pixel).enumerate() {
                let start = (top + row) * row_bytes + left * bytes_per_pixel;
                data[start..start + pixels.len()].copy_from_slice(pixels);
            }
        }
    }
    Some(data)
}

fn one_tile(head: &Head, packed: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let pixels = width * height;
    let (used, stored) = match head.mode {
        MODE_PACKED => (pixels * bytes_per_pixel, pixels * bytes_per_pixel),
        MODE_COLOR_TABLE => (pixels * (head.apart + 1), pixels * (head.apart + 1)),
        // Only whole colors and grays are predicted, never half floats.
        MODE_PREDICTED if bytes_per_pixel <= size_of::<[u8; 4]>() => {
            let used = pixels * (1 + 2 * parts_per_pixel(bytes_per_pixel)) + height;
            let alignment = if head.newer { NEWER_ALIGNMENT } else { OLDER_ALIGNMENT };
            (used, used.next_multiple_of(alignment))
        }
        _ => return None,
    };
    let bytes = expand(packed, stored)?;
    let bytes = bytes.get(..used)?;
    match head.mode {
        MODE_PACKED => Some(bytes.to_vec()),
        MODE_COLOR_TABLE => from_table(head, bytes, pixels, bytes_per_pixel),
        _ => Some(from_predictions(bytes, width, height, bytes_per_pixel)),
    }
}

/// Looks every pixel up in the table, then sets the channels that are kept apart.
fn from_table(head: &Head, bytes: &[u8], pixels: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    let (apart, places) = bytes.split_at(pixels * head.apart);
    let mut data = Vec::with_capacity(pixels * bytes_per_pixel);
    for (index, &place) in places.iter().enumerate() {
        let start = place as usize * bytes_per_pixel;
        let color = head.table.get(start..start + bytes_per_pixel)?;
        data.extend_from_slice(&color[..bytes_per_pixel - head.apart]);
        data.extend((0..head.apart).map(|channel| apart[channel * pixels + index]));
    }
    Some(data)
}

/// Predicted values per pixel: brightness and two color differences, or the gray alone.
fn parts_per_pixel(bytes_per_pixel: usize) -> usize {
    bytes_per_pixel - 1
}

/// Undoes the prediction. The bytes hold all alphas, one predictor per row, then the upper and the
/// lower bytes of all differences, whose lowest bit is their sign.
fn from_predictions(bytes: &[u8], width: usize, height: usize, bytes_per_pixel: usize) -> Vec<u8> {
    let parts = parts_per_pixel(bytes_per_pixel);
    let row_parts = width * parts;
    let (alphas, rest) = bytes.split_at(width * height);
    let (predictors, rest) = rest.split_at(height);
    let (uppers, lowers) = rest.split_at(row_parts * height);
    let mut above = vec![0i32; row_parts];
    let mut values = vec![0i32; row_parts];
    let mut data = Vec::with_capacity(width * height * bytes_per_pixel);
    for row in 0..height {
        let place = row * row_parts;
        let differences = uppers[place..place + row_parts]
            .iter()
            .zip(&lowers[place..place + row_parts]);
        for (value, (&upper, &lower)) in values.iter_mut().zip(differences) {
            let size = (upper as i32) << 7 | (lower as i32) >> 1;
            *value = if lower & 1 != 0 { -size } else { size };
        }
        add_predictions(predictors[row], &mut values, &above, parts);
        let alphas = &alphas[row * width..(row + 1) * width];
        for (pixel, &alpha) in values.chunks_exact(parts).zip(alphas) {
            if let &[brightness, across, down] = pixel {
                let middle = brightness.wrapping_sub(down);
                let channel = |value: i32| value.clamp(0, u8::MAX as i32) as u8;
                data.extend_from_slice(&[
                    channel(middle.wrapping_add(across)),
                    channel(brightness.wrapping_add(down)),
                    channel(middle.wrapping_sub(across)),
                    alpha,
                ]);
            } else {
                data.extend_from_slice(&[pixel[0].clamp(0, u8::MAX as i32) as u8, alpha]);
            }
        }
        std::mem::swap(&mut above, &mut values);
    }
    data
}

fn add_predictions(predictor: u8, values: &mut [i32], above: &[i32], parts: usize) {
    if matches!(predictor, FROM_NEAREST | FROM_ABOVE | FROM_MIDDLE) {
        // The first pixel has nothing to its left.
        let count = if predictor == FROM_ABOVE {
            values.len()
        } else {
            parts.min(values.len())
        };
        for (value, up) in values[..count].iter_mut().zip(above) {
            *value = value.wrapping_add(*up);
        }
    }
    match predictor {
        FROM_LEFT => (parts..values.len()).for_each(|index| {
            values[index] = values[index].wrapping_add(values[index - parts]);
        }),
        FROM_NEAREST => {
            for pixel in (parts..values.len()).step_by(parts) {
                // The brightness alone decides, for all parts: whichever neighbor lies nearer to
                // left + above - corner.
                let corner = above[pixel - parts];
                let left_is_nearer = above[pixel].abs_diff(corner) <= values[pixel - parts].abs_diff(corner);
                for index in pixel..pixel + parts {
                    let near = if left_is_nearer {
                        values[index - parts]
                    } else {
                        above[index]
                    };
                    values[index] = values[index].wrapping_add(near);
                }
            }
        }
        FROM_MIDDLE => {
            (parts..values.len()).for_each(|index| {
                let sum = values[index - parts].wrapping_add(above[index]).wrapping_add(1);
                values[index] = values[index].wrapping_add(sum / 2);
            });
        }
        _ => {}
    }
}
