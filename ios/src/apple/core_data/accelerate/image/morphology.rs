//! vImage morphology: dilate, erode, maximum and minimum filters, and flood fill.
//!
//! Used by `super::register`. Uses `super` for buffers and planes, and `loader::symbols`.
//!
//! Only pixels inside the source take part, so no edge style is needed.
//!
//! Main parts, in order: shaped dilation and erosion, box maximum and minimum, flood fill, and `register`.

use super::channels::pixel;
use super::{
    status, Buffer, Plane, Sample, INVALID_KERNEL_SIZE, INVALID_OFFSET_X, INVALID_OFFSET_Y, INVALID_PARAMETER,
    NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT,
};
use crate::loader::symbols::Registry;

/// The source, the destination and the kernel's half sizes, checked.
struct Region {
    source: Plane,
    target: Buffer,
    offset: (usize, usize),
    radius: (usize, usize),
}

unsafe fn region<S: Sample>(
    source: *const Buffer,
    target: *const Buffer,
    offset: (usize, usize),
    (height, width): (usize, usize),
    channels: usize,
) -> Result<Region, isize> {
    if height % 2 == 0 || width % 2 == 0 {
        return Err(INVALID_KERNEL_SIZE);
    }
    let size = size_of::<S>() * channels;
    let source = Buffer::read(source, size)?;
    let target = Buffer::read(target, size)?;
    if offset.0 >= source.width {
        return Err(INVALID_OFFSET_X);
    }
    if offset.1 >= source.height {
        return Err(INVALID_OFFSET_Y);
    }
    if target.width > source.width - offset.0 || target.height > source.height - offset.1 {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    Ok(Region {
        source: Plane::read::<S>(&source, channels),
        target,
        offset,
        radius: (width / 2, height / 2),
    })
}

/// Dilation is the largest `source - kernel` around the reflected kernel, plus the kernel's center;
/// erosion the smallest `source + kernel`, less the center.
fn shaped<const DILATE: bool>(region: &Region, kernel: &[f32]) -> Plane {
    let (radius_x, radius_y) = (region.radius.0 as isize, region.radius.1 as isize);
    let width = region.radius.0 * 2 + 1;
    let center = kernel[region.radius.1 * width + region.radius.0];
    let source = &region.source;
    let mut result = Plane::zero(region.target.width, region.target.height, source.channels);
    for y in 0..result.height {
        for x in 0..result.width {
            let (column, row) = ((x + region.offset.0) as isize, (y + region.offset.1) as isize);
            for channel in 0..source.channels {
                let mut best = if DILATE { f32::NEG_INFINITY } else { f32::INFINITY };
                for (index, &height) in kernel.iter().enumerate() {
                    let across = (index % width) as isize - radius_x;
                    let down = (index / width) as isize - radius_y;
                    let (from_x, from_y) = if DILATE {
                        (column - across, row - down)
                    } else {
                        (column + across, row + down)
                    };
                    if from_x < 0 || from_y < 0 || from_x >= source.width as isize || from_y >= source.height as isize {
                        continue;
                    }
                    let value = source.pixel(from_x as usize, from_y as usize)[channel];
                    best = if DILATE {
                        best.max(value - height)
                    } else {
                        best.min(value + height)
                    };
                }
                result.pixel_mut(x, y)[channel] = if DILATE { best + center } else { best - center };
            }
        }
    }
    result
}

unsafe extern "C" fn morph<S: Sample, const CHANNELS: usize, const DILATE: bool>(
    source: *const Buffer,
    target: *const Buffer,
    offset_x: usize,
    offset_y: usize,
    kernel: *const S,
    height: usize,
    width: usize,
    flags: u32,
) -> isize {
    status(flags, || {
        if kernel.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let region = region::<S>(source, target, (offset_x, offset_y), (height, width), CHANNELS)?;
        let weights: Vec<f32> = (0..height * width)
            .map(|index| kernel.add(index).read_unaligned().value())
            .collect();
        shaped::<DILATE>(&region, &weights).write::<S>(&region.target);
        Ok(())
    })
}

/// The largest or smallest value in a box, rows first and then columns.
fn extreme<const LARGEST: bool>(region: &Region) -> Plane {
    let source = &region.source;
    let pick = |first: f32, second: f32| if LARGEST { first.max(second) } else { first.min(second) };
    let mut rows = Plane::zero(region.target.width, source.height, source.channels);
    for y in 0..source.height {
        for x in 0..rows.width {
            let column = x + region.offset.0;
            let span = column.saturating_sub(region.radius.0)..=(column + region.radius.0).min(source.width - 1);
            for channel in 0..source.channels {
                let mut best = source.pixel(column, y)[channel];
                for from in span.clone() {
                    best = pick(best, source.pixel(from, y)[channel]);
                }
                rows.pixel_mut(x, y)[channel] = best;
            }
        }
    }
    let mut result = Plane::zero(region.target.width, region.target.height, source.channels);
    for y in 0..result.height {
        let row = y + region.offset.1;
        let span = row.saturating_sub(region.radius.1)..=(row + region.radius.1).min(source.height - 1);
        for x in 0..result.width {
            for channel in 0..source.channels {
                let mut best = rows.pixel(x, row)[channel];
                for from in span.clone() {
                    best = pick(best, rows.pixel(x, from)[channel]);
                }
                result.pixel_mut(x, y)[channel] = best;
            }
        }
    }
    result
}

unsafe extern "C" fn box_extreme<S: Sample, const CHANNELS: usize, const LARGEST: bool>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    height: usize,
    width: usize,
    flags: u32,
) -> isize {
    status(flags, || {
        let region = region::<S>(source, target, (offset_x, offset_y), (height, width), CHANNELS)?;
        extreme::<LARGEST>(&region).write::<S>(&region.target);
        Ok(())
    })
}

/// Recolors the pixels equal to the seed's and joined to it through sides, and corners when `eight`.
unsafe fn flood<P: Copy + PartialEq>(
    image: *const Buffer,
    seed: (usize, usize),
    value: P,
    connectivity: i32,
    flags: u32,
) -> isize {
    status(flags, || {
        let image = Buffer::read(image, size_of::<P>())?;
        if seed.0 >= image.width || seed.1 >= image.height || !matches!(connectivity, 4 | 8) {
            return Err(INVALID_PARAMETER);
        }
        let old: P = image.get(seed.0, seed.1);
        if old == value {
            return Ok(());
        }
        image.set(seed.0, seed.1, value);
        let mut waiting = vec![seed];
        while let Some((x, y)) = waiting.pop() {
            for (across, down) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)]
                .into_iter()
                .take(connectivity as usize)
            {
                let (column, row) = (x as isize + across, y as isize + down);
                if column < 0 || row < 0 || column as usize >= image.width || row as usize >= image.height {
                    continue;
                }
                let next = (column as usize, row as usize);
                if image.get::<P>(next.0, next.1) == old {
                    image.set(next.0, next.1, value);
                    waiting.push(next);
                }
            }
        }
        Ok(())
    })
}

unsafe extern "C" fn flood_planar<P: Copy + PartialEq>(
    image: *const Buffer,
    _temporary: usize,
    seed_x: usize,
    seed_y: usize,
    value: P,
    connectivity: i32,
    flags: u32,
) -> isize {
    flood(image, (seed_x, seed_y), value, connectivity, flags)
}

unsafe extern "C" fn flood_chunky<P: Copy + PartialEq>(
    image: *const Buffer,
    _temporary: usize,
    seed_x: usize,
    seed_y: usize,
    value: *const P,
    connectivity: i32,
    flags: u32,
) -> isize {
    match pixel(value) {
        Ok(value) => flood(image, (seed_x, seed_y), value, connectivity, flags),
        Err(error) => error,
    }
}

/// Registers the morphology functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! formats {
        ($($ending:literal => $sample:ty, $channels:literal);*) => {$(
            registry.function(concat!("vImageDilate_", $ending), morph::<$sample, $channels, true> as usize);
            registry.function(concat!("vImageErode_", $ending), morph::<$sample, $channels, false> as usize);
            registry.function(concat!("vImageMax_", $ending), box_extreme::<$sample, $channels, true> as usize);
            registry.function(concat!("vImageMin_", $ending), box_extreme::<$sample, $channels, false> as usize);
        )*};
    }
    formats!("Planar8" => u8, 1; "PlanarF" => f32, 1; "ARGB8888" => u8, 4; "ARGBFFFF" => f32, 4);
    registry.function("vImageFloodFill_Planar8", flood_planar::<u8> as usize);
    registry.function("vImageFloodFill_Planar16U", flood_planar::<u16> as usize);
    registry.function("vImageFloodFill_ARGB8888", flood_chunky::<[u8; 4]> as usize);
    registry.function("vImageFloodFill_ARGB16U", flood_chunky::<[u16; 4]> as usize);
}
