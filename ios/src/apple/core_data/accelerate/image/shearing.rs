//! vImage shears, and solving for the perspective transform between two sets of points.
//!
//! Used by `super::geometry`, which registers these. Uses `super` for buffers, `super::geometry` for
//! sampling and `super::resampling` for filters.
//!
//! As in `super::geometry`, positions are measured from the lower left corner.
//!
//! Main parts, in order: `shear`, its entry points, and the perspective solver.

use super::geometry::{add_pixel, back_values, outside};
use super::resampling::Filter;
use super::{early, status, Buffer, Plane, Sample, INVALID_PARAMETER, NULL_POINTER_ARGUMENT};

/// Where a shear reads in the source.
struct Shear {
    offset: (usize, usize),
    translate: f64,
    slope: f64,
    filter: *const Filter,
}

/// Resamples each row (`ACROSS`) or column, shifted in proportion to its position.
unsafe fn shear<S: Sample, const ACROSS: bool>(
    source: *const Buffer,
    target: *const Buffer,
    channels: usize,
    shear: Shear,
    back: &[f32],
    flags: u32,
) -> Result<(), isize> {
    let size = size_of::<S>() * channels;
    let source = Buffer::read(source, size)?;
    let target = Buffer::read(target, size)?;
    if shear.filter.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let fill = outside(flags)?;
    let filter = shear.filter.read_unaligned();
    if source.width == 0 || source.height == 0 || filter.scale == 0.0 {
        return Err(INVALID_PARAMETER);
    }
    let plane = Plane::read::<S>(&source, channels);
    let mut made = Plane::zero(target.width, target.height, channels);
    let (length, lines) = if ACROSS {
        (target.width, target.height)
    } else {
        (target.height, target.width)
    };
    let scale = f64::from(filter.scale);
    let mut weights = Vec::new();
    for line in 0..lines {
        // Rows count from the bottom, columns from the left.
        let position = if ACROSS {
            (lines - line) as f64 - 0.5
        } else {
            line as f64 + 0.5
        };
        let shift = shear.translate + shear.slope * position;
        for place in 0..length {
            let along = if ACROSS {
                place as f64 + 0.5
            } else {
                (length - place) as f64 - 0.5
            };
            let from = (along - shift) / scale;
            let center = if ACROSS {
                from - 0.5 + shear.offset.0 as f64
            } else {
                (length as f64 / scale - from) - 0.5 + shear.offset.1 as f64
            };
            let first = filter.weights(center as f32, &mut weights);
            let (x, y) = if ACROSS { (place, line) } else { (line, place) };
            let fixed = (line + if ACROSS { shear.offset.1 } else { shear.offset.0 }) as isize;
            for (step, &weight) in weights.iter().enumerate() {
                let index = first + step as isize;
                let (from_x, from_y) = if ACROSS { (index, fixed) } else { (fixed, index) };
                add_pixel(
                    made.pixel_mut(x, y),
                    &plane,
                    from_x,
                    from_y,
                    weight,
                    fill.then_some(back),
                );
            }
        }
    }
    made.write::<S>(&target);
    Ok(())
}

pub(super) extern "C" fn shear_planar<S: Sample, T: Copy + Into<f64>, const ACROSS: bool>(
    source: *const Buffer,
    target: *const Buffer,
    offset_x: usize,
    offset_y: usize,
    translate: T,
    slope: T,
    filter: *const Filter,
    back: S,
    flags: u32,
) -> isize {
    let geometry = Shear {
        offset: (offset_x, offset_y),
        translate: translate.into(),
        slope: slope.into(),
        filter,
    };
    status(flags, || unsafe {
        shear::<S, ACROSS>(source, target, 1, geometry, &[back.value()], flags)
    })
}

pub(super) extern "C" fn shear_chunky<S: Sample, const CHANNELS: usize, T: Copy + Into<f64>, const ACROSS: bool>(
    source: *const Buffer,
    target: *const Buffer,
    offset_x: usize,
    offset_y: usize,
    translate: T,
    slope: T,
    filter: *const Filter,
    back: *const [S; CHANNELS],
    flags: u32,
) -> isize {
    let geometry = Shear {
        offset: (offset_x, offset_y),
        translate: translate.into(),
        slope: slope.into(),
        filter,
    };
    status(flags, || unsafe {
        if back.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let back = back_values(back.read_unaligned());
        shear::<S, ACROSS>(source, target, CHANNELS, geometry, &back, flags)
    })
}

/// Solves for the perspective transform that carries four points onto four others.
pub(super) unsafe extern "C" fn perspective_between(
    source: *const [[f32; 2]; 4],
    target: *const [[f32; 2]; 4],
    transform: *mut [f32; 9],
    flags: u32,
) -> isize {
    if let Some(answer) = early(flags) {
        return answer;
    }
    if source.is_null() || target.is_null() || transform.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    let (source, target) = (source.read_unaligned(), target.read_unaligned());
    // Unknowns a, b, c, d, tx, ty, vx, vy with v = 1; two equations per point pair.
    let mut rows = [[0.0f64; 9]; 8];
    for (index, (from, to)) in source.iter().zip(&target).enumerate() {
        let [x, y] = from.map(f64::from);
        let [u, w] = to.map(f64::from);
        rows[2 * index] = [x, 0.0, y, 0.0, 1.0, 0.0, -x * u, -y * u, u];
        rows[2 * index + 1] = [0.0, x, 0.0, y, 0.0, 1.0, -x * w, -y * w, w];
    }
    for column in 0..8 {
        let best =
            (column..8).max_by(|&first, &second| rows[first][column].abs().total_cmp(&rows[second][column].abs()));
        rows.swap(column, best.unwrap_or(column));
        if rows[column][column].abs() < 1.0e-12 {
            return INVALID_PARAMETER;
        }
        let pivot = rows[column];
        for (index, row) in rows.iter_mut().enumerate() {
            if index != column {
                let factor = row[column] / pivot[column];
                for (value, &from) in row.iter_mut().zip(&pivot) {
                    *value -= factor * from;
                }
            }
        }
    }
    let mut solved = [1.0f32; 9];
    for (index, value) in solved.iter_mut().take(8).enumerate() {
        *value = (rows[index][8] / rows[index][index]) as f32;
    }
    transform.write_unaligned(solved);
    0
}
