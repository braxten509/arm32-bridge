//! vImage transforms: matrix multiplication across channels and planes.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::channels` and `loader::symbols`.
//!
//! Each result is `sum over sources of (value + bias before) * matrix[source][result]`, then the bias
//! after, and for integers a division by the divisor.
//!
//! Main parts, in order: the number kinds, the shared loop, the planar, chunky and to-planar entry points,
//! and `register`.

use super::{status, Buffer, Sample, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

/// Most planes one call combines.
const MOST_PLANES: usize = 256;

/// A matrix and biases, and how a sum becomes a sample.
struct Matrix {
    /// `sources * targets` values, by source and then target.
    values: Vec<f64>,
    before: Vec<f64>,
    after: Vec<f64>,
    /// Zero for floating matrices; otherwise results divide by it and drop the fraction.
    divisor: i32,
}

/// Reads `count` numbers, or zeros for a null pointer.
unsafe fn numbers<T: Copy + Into<f64>>(values: *const T, count: usize) -> Vec<f64> {
    (0..count)
        .map(|index| {
            if values.is_null() {
                0.0
            } else {
                values.add(index).read_unaligned().into()
            }
        })
        .collect()
}

/// Where one channel of the samples sits: a buffer, a step between pixels and a first place.
#[derive(Clone, Copy)]
struct Lane {
    buffer: Buffer,
    step: usize,
    first: usize,
}

unsafe fn transform<S: Sample>(sources: &[Lane], targets: &[Lane], matrix: &Matrix) -> Result<(), isize> {
    let Some(first) = targets.first() else {
        return Err(INVALID_PARAMETER);
    };
    let (width, height) = (first.buffer.width, first.buffer.height);
    let small = |lane: &Lane| lane.buffer.width < width || lane.buffer.height < height;
    if sources.iter().chain(targets).any(small) {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    let mut values = vec![0.0f64; sources.len()];
    for y in 0..height {
        for x in 0..width {
            // All sources are read before any write, so working in place is sound.
            for (index, (value, lane)) in values.iter_mut().zip(sources).enumerate() {
                let sample: S = lane.buffer.get(x * lane.step + lane.first, y);
                *value = f64::from(sample.value()) + matrix.before[index];
            }
            for (column, lane) in targets.iter().enumerate() {
                let sum: f64 = values
                    .iter()
                    .enumerate()
                    .map(|(row, value)| value * matrix.values[row * targets.len() + column])
                    .sum::<f64>()
                    + matrix.after[column];
                let result = if matrix.divisor == 0 {
                    sum
                } else {
                    (sum as i64 / i64::from(matrix.divisor)) as f64
                };
                lane.buffer
                    .set(x * lane.step + lane.first, y, S::from_value(result as f32));
            }
        }
    }
    Ok(())
}

unsafe fn planes<S: Sample>(buffers: *const *const Buffer, count: u32) -> Result<Vec<Lane>, isize> {
    if buffers.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    if count == 0 || count as usize > MOST_PLANES {
        return Err(INVALID_PARAMETER);
    }
    (0..count as usize)
        .map(|index| {
            let buffer = Buffer::read(buffers.add(index).read_unaligned(), size_of::<S>())?;
            Ok(Lane {
                buffer,
                step: 1,
                first: 0,
            })
        })
        .collect()
}

unsafe fn interleaved<S: Sample>(buffer: *const Buffer) -> Result<[Lane; 4], isize> {
    let buffer = Buffer::read(buffer, size_of::<S>() * 4)?;
    Ok(std::array::from_fn(|first| Lane { buffer, step: 4, first }))
}

unsafe fn integer_matrix(
    values: *const i16,
    (sources, targets): (usize, usize),
    divisor: i32,
    before: *const i16,
    after: *const i32,
) -> Result<Matrix, isize> {
    if values.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    if divisor == 0 {
        return Err(INVALID_PARAMETER);
    }
    Ok(Matrix {
        values: numbers(values, sources * targets),
        before: numbers(before, sources),
        after: numbers(after, targets),
        divisor,
    })
}

unsafe fn float_matrix(
    values: *const f32,
    (sources, targets): (usize, usize),
    before: *const f32,
    after: *const f32,
) -> Result<Matrix, isize> {
    if values.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    Ok(Matrix {
        values: numbers(values, sources * targets),
        before: numbers(before, sources),
        after: numbers(after, targets),
        divisor: 0,
    })
}

unsafe extern "C" fn integer_planes<S: Sample>(
    sources: *const *const Buffer,
    targets: *const *const Buffer,
    source_count: u32,
    target_count: u32,
    values: *const i16,
    divisor: i32,
    before: *const i16,
    after: *const i32,
    flags: u32,
) -> isize {
    status(flags, || {
        let (sources, targets) = (planes::<S>(sources, source_count)?, planes::<S>(targets, target_count)?);
        let matrix = integer_matrix(values, (sources.len(), targets.len()), divisor, before, after)?;
        transform::<S>(&sources, &targets, &matrix)
    })
}

unsafe extern "C" fn float_planes(
    sources: *const *const Buffer,
    targets: *const *const Buffer,
    source_count: u32,
    target_count: u32,
    values: *const f32,
    before: *const f32,
    after: *const f32,
    flags: u32,
) -> isize {
    status(flags, || {
        let (sources, targets) = (
            planes::<f32>(sources, source_count)?,
            planes::<f32>(targets, target_count)?,
        );
        let matrix = float_matrix(values, (sources.len(), targets.len()), before, after)?;
        transform::<f32>(&sources, &targets, &matrix)
    })
}

unsafe extern "C" fn integer_chunky<S: Sample>(
    source: *const Buffer,
    target: *const Buffer,
    values: *const i16,
    divisor: i32,
    before: *const i16,
    after: *const i32,
    flags: u32,
) -> isize {
    status(flags, || {
        let (sources, targets) = (interleaved::<S>(source)?, interleaved::<S>(target)?);
        let matrix = integer_matrix(values, (4, 4), divisor, before, after)?;
        transform::<S>(&sources, &targets, &matrix)
    })
}

unsafe extern "C" fn float_chunky(
    source: *const Buffer,
    target: *const Buffer,
    values: *const f32,
    before: *const f32,
    after: *const f32,
    flags: u32,
) -> isize {
    status(flags, || {
        let (sources, targets) = (interleaved::<f32>(source)?, interleaved::<f32>(target)?);
        let matrix = float_matrix(values, (4, 4), before, after)?;
        transform::<f32>(&sources, &targets, &matrix)
    })
}

unsafe extern "C" fn bytes_to_plane(
    source: *const Buffer,
    target: *const Buffer,
    values: *const i16,
    divisor: i32,
    before: *const i16,
    after: i32,
    flags: u32,
) -> isize {
    status(flags, || {
        let sources = interleaved::<u8>(source)?;
        let target = Buffer::read(target, 1)?;
        let matrix = integer_matrix(values, (4, 1), divisor, before, &after)?;
        transform::<u8>(
            &sources,
            &[Lane {
                buffer: target,
                step: 1,
                first: 0,
            }],
            &matrix,
        )
    })
}

unsafe extern "C" fn floats_to_plane(
    source: *const Buffer,
    target: *const Buffer,
    values: *const f32,
    before: *const f32,
    after: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        let sources = interleaved::<f32>(source)?;
        let target = Buffer::read(target, 4)?;
        let matrix = float_matrix(values, (4, 1), before, &after)?;
        transform::<f32>(
            &sources,
            &[Lane {
                buffer: target,
                step: 1,
                first: 0,
            }],
            &matrix,
        )
    })
}

/// Registers the matrix multiplications.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("Planar8", integer_planes::<u8> as usize),
        ("Planar16S", integer_planes::<i16> as usize),
        ("PlanarF", float_planes as usize),
        ("ARGB8888", integer_chunky::<u8> as usize),
        ("ARGB16S", integer_chunky::<i16> as usize),
        ("ARGBFFFF", float_chunky as usize),
        ("ARGB8888ToPlanar8", bytes_to_plane as usize),
        ("ARGBFFFFToPlanarF", floats_to_plane as usize),
    ] {
        registry.function(&format!("vImageMatrixMultiply_{name}"), function);
    }
}
