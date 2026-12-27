//! vImage's conversions that lose depth with dithering, and the 1, 2 and 4-bit and indexed formats.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::Plane` and `loader::symbols`.
//!
//! Low bit and indexed rows pack their first pixel into the highest bits of the first byte.
//!
//! Main parts, in order: the dither modes, `quantize`, the narrowing conversions, low bit formats,
//! indexed color, and `register`.

use super::{status, Buffer, Half, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

const ORDERED: u32 = 1;
const ORDERED_REPRODUCIBLE: u32 = 2;
const FLOYD_STEINBERG: u32 = 3;
const ATKINSON: u32 = 4;
/// The bits of a dither argument that pick the mode; the rest choose its noise shape.
const MODE_MASK: u32 = 0x0FFF_FFFF;

/// The 4 x 4 Bayer pattern, in sixteenths.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Reduces values already scaled to `[0, most]` to whole levels, `channels` per pixel.
fn quantize(values: &[f32], width: usize, channels: usize, most: f32, dither: u32) -> Vec<u16> {
    let line = width * channels;
    let mut levels = Vec::with_capacity(values.len());
    let mode = dither & MODE_MASK;
    if line == 0 {
        return levels;
    }
    if mode == FLOYD_STEINBERG || mode == ATKINSON {
        let mut pending = values.to_vec();
        let height = pending.len() / line;
        for y in 0..height {
            for x in 0..width {
                for channel in 0..channels {
                    let value = pending[y * line + x * channels + channel];
                    let level = value.round().clamp(0.0, most);
                    levels.push(level as u16);
                    let error = value - level;
                    let mut spread = |across: isize, down: usize, part: f32| {
                        let column = x as isize + across;
                        if column >= 0 && (column as usize) < width && y + down < height {
                            pending[(y + down) * line + column as usize * channels + channel] += error * part;
                        }
                    };
                    if mode == FLOYD_STEINBERG {
                        spread(1, 0, 7.0 / 16.0);
                        spread(-1, 1, 3.0 / 16.0);
                        spread(0, 1, 5.0 / 16.0);
                        spread(1, 1, 1.0 / 16.0);
                    } else {
                        for (across, down) in [(1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                            spread(across, down, 1.0 / 8.0);
                        }
                    }
                }
            }
        }
        return levels;
    }
    for (index, &value) in values.iter().enumerate() {
        let (x, y) = ((index % line) / channels, index / line);
        let threshold = match mode {
            ORDERED | ORDERED_REPRODUCIBLE => (f32::from(BAYER[y % 4][x % 4]) + 0.5) / 16.0,
            _ => 0.5,
        };
        levels.push((value + threshold).floor().clamp(0.0, most) as u16);
    }
    levels
}

/// Reads `channels` samples of each target-sized pixel as floats.
unsafe fn read_scaled<S: Copy>(
    source: &Buffer,
    (width, height): (usize, usize),
    channels: usize,
    scaled: impl Fn(S) -> f32,
) -> Vec<f32> {
    let line = width * channels;
    let mut values = Vec::with_capacity(line * height);
    for y in 0..height {
        let row = source.row(y).cast::<S>();
        values.extend((0..line).map(|index| scaled(row.add(index).read_unaligned())));
    }
    values
}

/// Narrows `channels` samples per pixel from `S` to levels of `T`.
unsafe fn narrowing<S: Copy, T: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    channels: usize,
    dither: u32,
    most: f32,
    scaled: impl Fn(S) -> f32,
    make: impl Fn(u16) -> T,
) -> Result<(), isize> {
    let target = Buffer::read(target, size_of::<T>() * channels)?;
    let source = Buffer::read(source, size_of::<S>() * channels)?;
    if source.width < target.width || source.height < target.height {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    let size = (target.width, target.height);
    let values = read_scaled(&source, size, channels, scaled);
    let levels = quantize(&values, target.width, channels, most, dither);
    for y in 0..target.height {
        let row = target.row(y).cast::<T>();
        for index in 0..target.width * channels {
            row.add(index)
                .write_unaligned(make(levels[y * target.width * channels + index]));
        }
    }
    Ok(())
}

extern "C" fn words_to_bytes<const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    dither: i32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let scaled = |value: u16| f32::from(value) * 255.0 / 65535.0;
        narrowing(source, target, CHANNELS, dither as u32, 255.0, scaled, |level| {
            level as u8
        })
    })
}

extern "C" fn floats_to_bytes<const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    maximum: *const f32,
    minimum: *const f32,
    dither: i32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if maximum.is_null() || minimum.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        // One range for planar data, one per channel for interleaved data.
        let ranges: [(f32, f32); CHANNELS] = std::array::from_fn(|channel| {
            (
                maximum.add(channel).read_unaligned(),
                minimum.add(channel).read_unaligned(),
            )
        });
        let column = std::cell::Cell::new(0);
        let scaled = |value: f32| {
            let (high, low) = ranges[column.get() % CHANNELS];
            column.set(column.get() + 1);
            (value - low) * 255.0 / (high - low)
        };
        narrowing(source, target, CHANNELS, dither as u32, 255.0, scaled, |level| {
            level as u8
        })
    })
}

extern "C" fn planar_floats_to_bytes(
    source: *const Buffer,
    target: *const Buffer,
    maximum: f32,
    minimum: f32,
    dither: i32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let scaled = |value: f32| (value - minimum) * 255.0 / (maximum - minimum);
        narrowing(source, target, 1, dither as u32, 255.0, scaled, |level| level as u8)
    })
}

/// Samples of `BITS` bits packed several to a byte.
unsafe fn pack_low<const BITS: usize, S: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    dither: u32,
    scaled: impl Fn(S) -> f32,
) -> Result<(), isize> {
    let target = Buffer::read(target, 0)?;
    let source = Buffer::read(source, size_of::<S>())?;
    let per_byte = 8 / BITS;
    if source.width < target.width || source.height < target.height || target.row_bytes * per_byte < target.width {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    let size = (target.width, target.height);
    let most = ((1 << BITS) - 1) as f32;
    let values = read_scaled(&source, size, 1, scaled);
    let levels = quantize(&values, target.width, 1, most, dither);
    for y in 0..target.height {
        let row = target.row(y);
        for x in 0..target.width {
            let shift = 8 - BITS * (x % per_byte + 1);
            let kept = *row.add(x / per_byte) & !((((1 << BITS) - 1) << shift) as u8);
            *row.add(x / per_byte) = kept | (levels[y * target.width + x] << shift) as u8;
        }
    }
    Ok(())
}

/// The packed sample at column `x` of a row.
unsafe fn low_sample(row: *const u8, x: usize, bits: usize) -> u8 {
    let per_byte = 8 / bits;
    let shift = 8 - bits * (x % per_byte + 1);
    (*row.add(x / per_byte) >> shift) & ((1u16 << bits) - 1) as u8
}

unsafe fn unpack_low(
    source: *const Buffer,
    target: *const Buffer,
    bits: usize,
    mut put: impl FnMut(&Buffer, usize, usize, u8),
    target_size: usize,
) -> Result<(), isize> {
    let target = Buffer::read(target, target_size)?;
    let source = Buffer::read(source, 0)?;
    if source.width < target.width || source.height < target.height || source.row_bytes * (8 / bits) < target.width {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    for y in 0..target.height {
        for x in 0..target.width {
            put(&target, x, y, low_sample(source.row(y), x, bits));
        }
    }
    Ok(())
}

extern "C" fn low_to_bytes<const BITS: usize>(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    let step = (255 / ((1u32 << BITS) - 1)) as u8;
    status(flags, || unsafe {
        unpack_low(
            source,
            target,
            BITS,
            |target, x, y, level| target.set(x, y, level * step),
            1,
        )
    })
}

extern "C" fn bytes_to_low<const BITS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    dither: i32,
    flags: u32,
) -> isize {
    let most = ((1u32 << BITS) - 1) as f32;
    status(flags, || unsafe {
        pack_low::<BITS, u8>(source, target, dither as u32, |value| f32::from(value) * most / 255.0)
    })
}

extern "C" fn indexed_to_bytes<const BITS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    colors: *const u8,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if colors.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let look_up = |target: &Buffer, x, y, index: u8| target.set(x, y, *colors.add(index.into()));
        unpack_low(source, target, BITS, look_up, 1)
    })
}

/// Picks each pixel's nearest palette entry.
extern "C" fn bytes_to_indexed<const BITS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    colors: *const u8,
    dither: i32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if colors.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let palette: &[u8] = std::slice::from_raw_parts(colors, 1 << BITS);
        let mut order: Vec<(u8, u8)> = palette
            .iter()
            .enumerate()
            .map(|(index, &gray)| (gray, index as u8))
            .collect();
        order.sort_unstable();
        // The value as a fractional rank among the sorted grays, so dithering mixes neighbors.
        let rank = |value: u8| {
            let above = order.partition_point(|&(gray, _)| gray < value);
            if above == 0 || above == order.len() {
                return above.min(order.len() - 1) as f32;
            }
            let (low, high) = (f32::from(order[above - 1].0), f32::from(order[above].0));
            (above - 1) as f32 + (f32::from(value) - low) / (high - low).max(1.0)
        };
        pack_low::<BITS, u8>(source, target, dither as u32, rank)?;
        let target = Buffer::read(target, 0)?;
        let per_byte = 8 / BITS;
        for y in 0..target.height {
            let row = target.row(y);
            for x in 0..target.width {
                let shift = 8 - BITS * (x % per_byte + 1);
                let index = order[usize::from(low_sample(row, x, BITS))].1;
                let kept = *row.add(x / per_byte) & !((((1 << BITS) - 1) << shift) as u8);
                *row.add(x / per_byte) = kept | index << shift;
            }
        }
        Ok(())
    })
}

/// 8888 pixels to 565 with dithering.
extern "C" fn to_565<const ORDER: u8>(source: *const Buffer, target: *const Buffer, dither: i32, flags: u32) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, 2)?;
        let size = if ORDER == 3 { 3 } else { 4 };
        let source = Buffer::read(source, size)?;
        if source.width < target.width || source.height < target.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        // Where red, green and blue sit: ARGB, BGRA, RGBA and RGB.
        let places: [usize; 3] = match ORDER {
            0 => [1, 2, 3],
            1 => [2, 1, 0],
            2 | 3 => [0, 1, 2],
            _ => return Err(INVALID_PARAMETER),
        };
        let mut channels = [Vec::new(), Vec::new(), Vec::new()];
        for (channel, (&place, most)) in channels.iter_mut().zip(places.iter().zip([31.0, 63.0, 31.0])) {
            let mut values = Vec::with_capacity(target.width * target.height);
            for y in 0..target.height {
                let row = source.row(y);
                values.extend((0..target.width).map(|x| f32::from(*row.add(x * size + place)) * most / 255.0));
            }
            *channel = quantize(&values, target.width, 1, most, dither as u32);
        }
        let [red, green, blue] = channels;
        for y in 0..target.height {
            for x in 0..target.width {
                let at = y * target.width + x;
                target.set::<u16>(x, y, red[at] << 11 | green[at] << 5 | blue[at]);
            }
        }
        Ok(())
    })
}

extern "C" fn halves_to_bytes_dithered(source: *const Buffer, target: *const Buffer, dither: i32, flags: u32) -> isize {
    status(flags, || unsafe {
        let scaled = |value: Half| value.single() * 255.0;
        narrowing(source, target, 1, dither as u32, 255.0, scaled, |level| level as u8)
    })
}

/// Registers the dithered and low bit conversions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImageConvert_", $name), $function as usize);
        )*};
    }
    named!(
        "Planar16UtoPlanar8_dithered" => words_to_bytes::<1>, "RGB16UtoRGB888_dithered" => words_to_bytes::<3>,
        "ARGB16UtoARGB8888_dithered" => words_to_bytes::<4>,
        "PlanarFtoPlanar8_dithered" => planar_floats_to_bytes,
        "RGBFFFtoRGB888_dithered" => floats_to_bytes::<3>, "ARGBFFFFtoARGB8888_dithered" => floats_to_bytes::<4>,
        "Planar16FtoPlanar8_dithered" => halves_to_bytes_dithered,
        "ARGB8888toRGB565_dithered" => to_565::<0>, "BGRA8888toRGB565_dithered" => to_565::<1>,
        "RGBA8888toRGB565_dithered" => to_565::<2>, "RGB888toRGB565_dithered" => to_565::<3>,
        "Planar1toPlanar8" => low_to_bytes::<1>, "Planar2toPlanar8" => low_to_bytes::<2>,
        "Planar4toPlanar8" => low_to_bytes::<4>,
        "Planar8toPlanar1" => bytes_to_low::<1>, "Planar8toPlanar2" => bytes_to_low::<2>,
        "Planar8toPlanar4" => bytes_to_low::<4>,
        "Indexed1toPlanar8" => indexed_to_bytes::<1>, "Indexed2toPlanar8" => indexed_to_bytes::<2>,
        "Indexed4toPlanar8" => indexed_to_bytes::<4>,
        "Planar8toIndexed1" => bytes_to_indexed::<1>, "Planar8toIndexed2" => bytes_to_indexed::<2>,
        "Planar8toIndexed4" => bytes_to_indexed::<4>,
    );
}
