//! vImage lookup tables: per-channel tables, interpolation, and multidimensional color tables.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::handles` and `loader::symbols`.
//!
//! Main parts, in order: byte and word tables, interpolated lookup, `MultidimensionalTable`, and
//! `register`.

use super::{
    handles, status, Buffer, INVALID_IMAGE_OBJECT, INVALID_PARAMETER, NO_ERROR, NULL_POINTER_ARGUMENT,
    ROI_LARGER_THAN_INPUT,
};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::sync::Arc;

const CLASS: &str = "vImageMultidimensionalTable";
/// Most dimensions a table may have.
const MOST_CHANNELS: usize = 8;
/// The most grid points times results a table may hold.
const MOST_VALUES: usize = 1 << 26;

/// Runs `work` on each destination pixel after checking the source covers it.
unsafe fn each(
    source: *const Buffer,
    source_size: usize,
    target: *const Buffer,
    target_size: usize,
    mut work: impl FnMut(&Buffer, &Buffer, usize, usize),
) -> Result<(), isize> {
    let source = Buffer::read(source, source_size)?;
    let target = Buffer::read(target, target_size)?;
    if target.width > source.width || target.height > source.height {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    for y in 0..target.height {
        for x in 0..target.width {
            work(&source, &target, x, y);
        }
    }
    Ok(())
}

/// One table per channel of `ARGB8888`; a null table leaves its channel alone.
unsafe extern "C" fn chunky_tables(
    source: *const Buffer,
    target: *const Buffer,
    alpha: *const u8,
    red: *const u8,
    green: *const u8,
    blue: *const u8,
    flags: u32,
) -> isize {
    let tables = [alpha, red, green, blue];
    status(flags, || {
        each(source, 4, target, 4, |source, target, x, y| {
            let mut pixel: [u8; 4] = source.get(x, y);
            for (value, table) in pixel.iter_mut().zip(tables) {
                if !table.is_null() {
                    *value = *table.add(usize::from(*value));
                }
            }
            target.set(x, y, pixel);
        })
    })
}

/// A table of `T` indexed by the source sample of type `S`.
unsafe extern "C" fn indexed<S: Copy + Into<usize>, T: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    table: *const T,
    flags: u32,
) -> isize {
    status(flags, || {
        if table.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        each(
            source,
            size_of::<S>(),
            target,
            size_of::<T>(),
            |source, target, x, y| {
                let place: usize = source.get::<S>(x, y).into();
                target.set(x, y, table.add(place).read_unaligned());
            },
        )
    })
}

/// Writes the first `BYTES` of a wider table entry for each 8-bit sample.
unsafe extern "C" fn widening<const ENTRY: usize, const BYTES: usize>(
    source: *const Buffer,
    target: *const Buffer,
    table: *const [u8; ENTRY],
    flags: u32,
) -> isize {
    status(flags, || {
        if table.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        each(source, 1, target, BYTES, |source, target, x, y| {
            let entry = table.add(usize::from(source.get::<u8>(x, y))).read_unaligned();
            std::ptr::copy_nonoverlapping(entry.as_ptr(), target.row(y).add(x * BYTES), BYTES);
        })
    })
}

/// Floats from 0 to 1 pick one of 4096 bytes.
unsafe extern "C" fn floats_to_bytes(
    source: *const Buffer,
    target: *const Buffer,
    table: *const u8,
    flags: u32,
) -> isize {
    status(flags, || {
        if table.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        each(source, 4, target, 1, |source, target, x, y| {
            let place = (source.get::<f32>(x, y).clamp(0.0, 1.0) * 4095.0 + 0.5) as usize;
            target.set(x, y, *table.add(place));
        })
    })
}

unsafe extern "C" fn interpolated(
    source: *const Buffer,
    target: *const Buffer,
    table: *const f32,
    entries: usize,
    maximum: f32,
    minimum: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        if table.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        if entries == 0 || maximum <= minimum {
            return Err(INVALID_PARAMETER);
        }
        let last = entries - 1;
        let step = last as f32 / (maximum - minimum);
        each(source, 4, target, 4, |source, target, x, y| {
            let place = ((source.get::<f32>(x, y) - minimum) * step).clamp(0.0, last as f32);
            let low = place as usize;
            let part = place - low as f32;
            let first = table.add(low).read_unaligned();
            let second = table.add((low + 1).min(last)).read_unaligned();
            target.set(x, y, first + (second - first) * part);
        })
    })
}

/// A grid of 16-bit results over `sources` dimensions, the first varying slowest.
struct Grid {
    values: Vec<u16>,
    sizes: Vec<usize>,
    results: usize,
}

impl Grid {
    /// The result at `position` (each input from 0 to 1), between grid points unless `nearest`.
    fn look_up(&self, position: &[f32], nearest: bool, results: &mut [f32]) {
        let mut base = 0;
        let mut parts = [0.0f32; MOST_CHANNELS];
        let mut strides = [0usize; MOST_CHANNELS];
        let mut stride = self.results;
        for dimension in (0..self.sizes.len()).rev() {
            let last = self.sizes[dimension] - 1;
            let mut place = position[dimension].clamp(0.0, 1.0) * last as f32;
            if nearest {
                place = place.round();
            }
            let low = (place as usize).min(last.saturating_sub(1));
            parts[dimension] = place - low as f32;
            strides[dimension] = if last == 0 { 0 } else { stride };
            base += low * stride;
            stride *= self.sizes[dimension];
        }
        results.fill(0.0);
        // Every corner of the cell around the point, weighted by closeness.
        for corner in 0..1usize << self.sizes.len() {
            let (mut weight, mut offset) = (1.0, base);
            for dimension in 0..self.sizes.len() {
                if corner >> dimension & 1 == 1 {
                    weight *= parts[dimension];
                    offset += strides[dimension];
                } else {
                    weight *= 1.0 - parts[dimension];
                }
            }
            if weight == 0.0 {
                continue;
            }
            for (channel, result) in results.iter_mut().enumerate() {
                *result += f32::from(self.values[offset + channel]) / 65535.0 * weight;
            }
        }
    }
}

unsafe fn grid(values: *const u16, sources: u32, results: u32, sizes: *const u8) -> Result<Grid, isize> {
    if values.is_null() || sizes.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let (sources, results) = (sources as usize, results as usize);
    if !(1..=MOST_CHANNELS).contains(&sources) || !(1..=MOST_CHANNELS).contains(&results) {
        return Err(INVALID_PARAMETER);
    }
    let sizes: Vec<usize> = (0..sources).map(|index| usize::from(*sizes.add(index))).collect();
    let count = sizes.iter().try_fold(results, |count, &size| count.checked_mul(size));
    let count = count
        .filter(|&count| count > 0 && count <= MOST_VALUES)
        .ok_or(INVALID_PARAMETER)?;
    Ok(Grid {
        values: (0..count).map(|index| values.add(index).read_unaligned()).collect(),
        sizes,
        results,
    })
}

/// How many source and result planes a multidimensional table takes.
pub fn table_channels(table: usize) -> Option<(usize, usize)> {
    handles::state::<Grid>(table as Id).map(|grid| (grid.sizes.len(), grid.results))
}

unsafe extern "C" fn create_table(
    values: *const u16,
    sources: u32,
    results: u32,
    sizes: *const u8,
    _hint: u32,
    _flags: u32,
    error: *mut isize,
) -> Id {
    let (code, table) = match grid(values, sources, results, sizes) {
        Ok(grid) => (NO_ERROR, handles::make(CLASS, grid)),
        Err(code) => (code, 0),
    };
    if !error.is_null() {
        *error = code;
    }
    table
}

/// Looks planar inputs up in a table, writing one plane per result.
unsafe fn apply_table<S: Copy>(
    sources: *const Buffer,
    targets: *const Buffer,
    grid: &Arc<Grid>,
    nearest: bool,
    read: impl Fn(S) -> f32,
    make: impl Fn(f32) -> S,
) -> Result<(), isize> {
    if sources.is_null() || targets.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let planes = |first: *const Buffer, count: usize| {
        (0..count)
            .map(|index| Buffer::read(first.add(index), size_of::<S>()))
            .collect::<Result<Vec<_>, _>>()
    };
    let sources = planes(sources, grid.sizes.len())?;
    let targets = planes(targets, grid.results)?;
    let (width, height) = (targets[0].width, targets[0].height);
    if sources
        .iter()
        .chain(&targets)
        .any(|plane| plane.width < width || plane.height < height)
    {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    let mut position = vec![0.0; sources.len()];
    let mut results = vec![0.0; targets.len()];
    for y in 0..height {
        for x in 0..width {
            for (value, plane) in position.iter_mut().zip(&sources) {
                *value = read(plane.get(x, y));
            }
            grid.look_up(&position, nearest, &mut results);
            for (plane, &value) in targets.iter().zip(&results) {
                plane.set(x, y, make(value));
            }
        }
    }
    Ok(())
}

unsafe extern "C" fn table_floats(
    sources: *const Buffer,
    targets: *const Buffer,
    _temporary: usize,
    table: Id,
    interpolation: u32,
    flags: u32,
) -> isize {
    status(flags, || {
        let grid = handles::state::<Grid>(table).ok_or(INVALID_IMAGE_OBJECT)?;
        apply_table::<f32>(
            sources,
            targets,
            &grid,
            interpolation == 0,
            |value| value,
            |value| value,
        )
    })
}

unsafe extern "C" fn table_fixed(
    sources: *const Buffer,
    targets: *const Buffer,
    _temporary: usize,
    table: Id,
    interpolation: u32,
    flags: u32,
) -> isize {
    status(flags, || {
        let grid = handles::state::<Grid>(table).ok_or(INVALID_IMAGE_OBJECT)?;
        let read = |value: i16| f32::from(value) / 4096.0;
        let make = |value: f32| (value * 4096.0).round() as i16;
        apply_table::<i16>(sources, targets, &grid, interpolation == 0, read, make)
    })
}

/// Registers the lookup tables.
pub(super) fn register(registry: &mut Registry) {
    handles::add_class(CLASS);
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImage", $name), $function as usize);
        )*};
    }
    named!(
        "TableLookUp_ARGB8888" => chunky_tables,
        "TableLookUp_Planar8" => indexed::<u8, u8>,
        "LookupTable_Planar8toPlanar16" => indexed::<u8, u16>,
        "LookupTable_Planar8toPlanarF" => indexed::<u8, f32>,
        "LookupTable_Planar16" => indexed::<u16, u16>,
        "LookupTable_Planar8toPlanar24" => widening::<4, 3>,
        "LookupTable_Planar8toPlanar48" => widening::<8, 6>,
        "LookupTable_Planar8toPlanar96" => widening::<16, 12>,
        "LookupTable_Planar8toPlanar128" => widening::<16, 16>,
        "LookupTable_PlanarFtoPlanar8" => floats_to_bytes,
        "InterpolatedLookupTable_PlanarF" => interpolated,
        "MultidimensionalTable_Create" => create_table,
        "MultidimensionalTable_Retain" => handles::retain,
        "MultidimensionalTable_Release" => handles::release,
        "MultiDimensionalInterpolatedLookupTable_PlanarF" => table_floats,
        "MultiDimensionalInterpolatedLookupTable_Planar16Q12" => table_fixed,
    );
}
