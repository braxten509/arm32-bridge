//! Apple `Accelerate` matrix, complex packing, radix-2 real FFT, and `cblas` single-precision math.
//!
//! Companion module to `accelerate` used by `accelerate::register`. Provides `vDSP_ctoz`,
//! `vDSP_ztoc`, `vDSP_mmul`, `vDSP_mtrans`, `vDSP_create_fftsetup`, `vDSP_destroy_fftsetup`,
//! `vDSP_fft_zrip`, and `cblas_s*` linear algebra routines.
//!
//! Uses `super::accelerate::{read_strided, write_strided, Complex, SplitComplex}`,
//! `crate::loader::symbols::Registry`, and `std::f32::consts::TAU`.
//!
//! Main parts, in order: `CBLAS` and radix-2 constants, `FftSetup` state, `register_matrix_and_fft`,
//! complex/matrix/FFT functions, and `cblas` functions.

use std::f32::consts::TAU;

use super::accelerate::{read_strided, write_strided, Complex, SplitComplex};
use crate::loader::symbols::Registry;

const CBLAS_ROW_MAJOR: i32 = 101;
const CBLAS_TRANSPOSE: i32 = 112;
const CBLAS_CONJ_TRANSPOSE: i32 = 113;
const FFT_FORWARD: i32 = 1;
const MAX_RADIX_TWO_STAGES: usize = 24;

/// Opaque `FFTSetup` allocation storing the maximum supported radix-2 transform stage count.
struct FftSetup {
    max_stages: usize,
}

/// Registers complex packing, matrix multiply/transpose, real FFT, and `cblas` symbols.
pub(super) fn register_matrix_and_fft(registry: &mut Registry) {
    for (name, function) in [
        ("vDSP_ctoz", vdsp_ctoz as usize),
        ("vDSP_ztoc", vdsp_ztoc as usize),
        ("vDSP_mmul", vdsp_mmul as usize),
        ("vDSP_mtrans", vdsp_mtrans as usize),
        ("vDSP_create_fftsetup", vdsp_create_fftsetup as usize),
        ("vDSP_destroy_fftsetup", vdsp_destroy_fftsetup as usize),
        ("vDSP_fft_zrip", vdsp_fft_zrip as usize),
        ("cblas_sgemm", cblas_sgemm as usize),
        ("cblas_sgemv", cblas_sgemv as usize),
        ("cblas_sdot", cblas_sdot as usize),
        ("cblas_saxpy", cblas_saxpy as usize),
        ("cblas_sscal", cblas_sscal as usize),
        ("cblas_snrm2", cblas_snrm2 as usize),
        ("cblas_scopy", cblas_scopy as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn vdsp_ctoz(
    interleaved: *const Complex,
    interleaved_stride: isize,
    split: *const SplitComplex,
    split_stride: isize,
    count: usize,
) {
    if interleaved.is_null() || split.is_null() {
        return;
    }
    let split = unsafe { *split };
    let float_base = interleaved as *const f32;
    for index in 0..count {
        unsafe {
            let offset = index as isize * interleaved_stride;
            write_strided(split.real, split_stride, index, *float_base.offset(offset));
            write_strided(split.imaginary, split_stride, index, *float_base.offset(offset + 1));
        }
    }
}

extern "C" fn vdsp_ztoc(
    split: *const SplitComplex,
    split_stride: isize,
    interleaved: *mut Complex,
    interleaved_stride: isize,
    count: usize,
) {
    if interleaved.is_null() || split.is_null() {
        return;
    }
    let split = unsafe { *split };
    let float_base = interleaved as *mut f32;
    for index in 0..count {
        unsafe {
            let offset = index as isize * interleaved_stride;
            *float_base.offset(offset) = read_strided(split.real, split_stride, index);
            *float_base.offset(offset + 1) = read_strided(split.imaginary, split_stride, index);
        }
    }
}

extern "C" fn vdsp_mmul(
    left: *const f32,
    left_stride: isize,
    right: *const f32,
    right_stride: isize,
    output: *mut f32,
    output_stride: isize,
    rows: usize,
    columns: usize,
    inner: usize,
) {
    let mut results = vec![0.0f32; rows.saturating_mul(columns)];
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0f32;
            for step in 0..inner {
                unsafe {
                    let left_value = read_strided(left, left_stride, row * inner + step);
                    let right_value = read_strided(right, right_stride, step * columns + column);
                    sum += left_value * right_value;
                }
            }
            results[row * columns + column] = sum;
        }
    }
    for (index, value) in results.into_iter().enumerate() {
        unsafe { write_strided(output, output_stride, index, value) };
    }
}

extern "C" fn vdsp_mtrans(
    input: *const f32,
    input_stride: isize,
    output: *mut f32,
    output_stride: isize,
    rows: usize,
    columns: usize,
) {
    let mut transposed = vec![0.0f32; rows.saturating_mul(columns)];
    for row in 0..rows {
        for column in 0..columns {
            transposed[row * columns + column] = unsafe { read_strided(input, input_stride, column * rows + row) };
        }
    }
    for (index, value) in transposed.into_iter().enumerate() {
        unsafe { write_strided(output, output_stride, index, value) };
    }
}

extern "C" fn vdsp_create_fftsetup(stages: usize, _radix: i32) -> *mut FftSetup {
    Box::into_raw(Box::new(FftSetup {
        max_stages: stages.min(MAX_RADIX_TWO_STAGES),
    }))
}

extern "C" fn vdsp_destroy_fftsetup(setup: *mut FftSetup) {
    if !setup.is_null() {
        unsafe { drop(Box::from_raw(setup)) };
    }
}

/// Real in-place radix-2 FFT (`vDSP_fft_zrip`) using Apple's packed DC/Nyquist convention.
///
/// Forward transform scales by `2.0` (matching Apple's `vDSP_fft_zrip` where `real[0] = 2 * DC`
/// and `imag[0] = 2 * Nyquist`); inverse recovers `N * x` so `forward` then `inverse` scales by `2N`.
extern "C" fn vdsp_fft_zrip(
    setup: *const FftSetup,
    buffer: *const SplitComplex,
    stride: isize,
    stages: usize,
    direction: i32,
) {
    if setup.is_null() || buffer.is_null() || stages == 0 || stages > unsafe { (*setup).max_stages } {
        return;
    }
    let total = 1usize << stages;
    let half = total / 2;
    let split = unsafe { *buffer };

    if direction == FFT_FORWARD {
        let mut samples = vec![0.0f32; total];
        for index in 0..half {
            unsafe {
                samples[2 * index] = read_strided(split.real, stride, index);
                samples[2 * index + 1] = read_strided(split.imaginary, stride, index);
            }
        }
        let mut complex: Vec<(f32, f32)> = samples.into_iter().map(|sample| (sample, 0.0)).collect();
        radix_two_fft(&mut complex, false);
        unsafe {
            write_strided(split.real, stride, 0, complex[0].0 * 2.0);
            write_strided(split.imaginary, stride, 0, complex[half].0 * 2.0);
            for (index, &(real, imaginary)) in complex.iter().enumerate().take(half).skip(1) {
                write_strided(split.real, stride, index, real * 2.0);
                write_strided(split.imaginary, stride, index, imaginary * 2.0);
            }
        }
    } else {
        let mut spectrum = vec![(0.0f32, 0.0f32); total];
        unsafe {
            spectrum[0] = (read_strided(split.real, stride, 0), 0.0);
            spectrum[half] = (read_strided(split.imaginary, stride, 0), 0.0);
            for index in 1..half {
                let real = read_strided(split.real, stride, index);
                let imaginary = read_strided(split.imaginary, stride, index);
                spectrum[index] = (real, imaginary);
                spectrum[total - index] = (real, -imaginary);
            }
        }
        radix_two_fft(&mut spectrum, true);
        for index in 0..half {
            unsafe {
                write_strided(split.real, stride, index, spectrum[2 * index].0);
                write_strided(split.imaginary, stride, index, spectrum[2 * index + 1].0);
            }
        }
    }
}

fn radix_two_fft(values: &mut [(f32, f32)], inverse: bool) {
    let count = values.len();
    let mut reversed = 0usize;
    for index in 1..count {
        let mut bit = count >> 1;
        while reversed & bit != 0 {
            reversed ^= bit;
            bit >>= 1;
        }
        reversed ^= bit;
        if index < reversed {
            values.swap(index, reversed);
        }
    }
    let sign = if inverse { 1.0f32 } else { -1.0f32 };
    let mut size = 2usize;
    while size <= count {
        let half = size / 2;
        let step_angle = sign * TAU / size as f32;
        for start in (0..count).step_by(size) {
            for offset in 0..half {
                let angle = step_angle * offset as f32;
                let (twiddle_sin, twiddle_cos) = angle.sin_cos();
                let even = values[start + offset];
                let odd = values[start + offset + half];
                let rotated_real = odd.0 * twiddle_cos - odd.1 * twiddle_sin;
                let rotated_imaginary = odd.0 * twiddle_sin + odd.1 * twiddle_cos;
                values[start + offset] = (even.0 + rotated_real, even.1 + rotated_imaginary);
                values[start + offset + half] = (even.0 - rotated_real, even.1 - rotated_imaginary);
            }
        }
        size <<= 1;
    }
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cblas_sgemm(
    order: i32,
    first_transpose: i32,
    second_transpose: i32,
    rows: i32,
    columns: i32,
    inner: i32,
    alpha: f32,
    first_matrix: *const f32,
    first_leading: i32,
    second_matrix: *const f32,
    second_leading: i32,
    beta: f32,
    output_matrix: *mut f32,
    output_leading: i32,
) {
    let (rows, columns, inner) = (rows.max(0) as usize, columns.max(0) as usize, inner.max(0) as usize);
    let (first_leading, second_leading, output_leading) =
        (first_leading as usize, second_leading as usize, output_leading as usize);
    let row_major = order == CBLAS_ROW_MAJOR;
    let first_is_transposed = matches!(first_transpose, CBLAS_TRANSPOSE | CBLAS_CONJ_TRANSPOSE);
    let second_is_transposed = matches!(second_transpose, CBLAS_TRANSPOSE | CBLAS_CONJ_TRANSPOSE);

    let read_matrix = |base: *const f32, leading: usize, row: usize, column: usize, transposed: bool| -> f32 {
        let (effective_row, effective_column) = if transposed { (column, row) } else { (row, column) };
        let index = if row_major {
            effective_row * leading + effective_column
        } else {
            effective_column * leading + effective_row
        };
        unsafe { *base.add(index) }
    };

    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0f32;
            for step in 0..inner {
                sum += read_matrix(first_matrix, first_leading, row, step, first_is_transposed)
                    * read_matrix(second_matrix, second_leading, step, column, second_is_transposed);
            }
            let output_index = if row_major {
                row * output_leading + column
            } else {
                column * output_leading + row
            };
            unsafe {
                let slot = output_matrix.add(output_index);
                *slot = if beta == 0.0 {
                    alpha * sum
                } else {
                    alpha * sum + beta * *slot
                };
            }
        }
    }
}

/// Computes the starting offset for a BLAS strided vector, honoring negative increments.
fn blas_offset(length: usize, step: isize, index: usize) -> isize {
    let start = if step < 0 {
        length.saturating_sub(1) as isize * -step
    } else {
        0
    };
    start + index as isize * step
}

unsafe fn read_blas(base: *const f32, length: usize, step: isize, index: usize) -> f32 {
    *base.offset(blas_offset(length, step, index))
}

unsafe fn write_blas(base: *mut f32, length: usize, step: isize, index: usize, value: f32) {
    *base.offset(blas_offset(length, step, index)) = value;
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cblas_sgemv(
    order: i32,
    transpose: i32,
    rows: i32,
    columns: i32,
    alpha: f32,
    matrix: *const f32,
    leading: i32,
    input_vector: *const f32,
    input_step: i32,
    beta: f32,
    output_vector: *mut f32,
    output_step: i32,
) {
    let (rows, columns, leading) = (rows.max(0) as usize, columns.max(0) as usize, leading as usize);
    let row_major = order == CBLAS_ROW_MAJOR;
    let transposed = matches!(transpose, CBLAS_TRANSPOSE | CBLAS_CONJ_TRANSPOSE);
    let (output_length, input_length) = if transposed { (columns, rows) } else { (rows, columns) };
    let (input_step, output_step) = (input_step as isize, output_step as isize);

    for output_index in 0..output_length {
        let mut sum = 0.0f32;
        for input_index in 0..input_length {
            let (row, column) = if transposed {
                (input_index, output_index)
            } else {
                (output_index, input_index)
            };
            let matrix_index = if row_major {
                row * leading + column
            } else {
                column * leading + row
            };
            unsafe {
                sum += *matrix.add(matrix_index) * read_blas(input_vector, input_length, input_step, input_index);
            }
        }
        unsafe {
            let previous = if beta == 0.0 {
                0.0
            } else {
                beta * read_blas(output_vector, output_length, output_step, output_index)
            };
            write_blas(
                output_vector,
                output_length,
                output_step,
                output_index,
                alpha * sum + previous,
            );
        }
    }
}

extern "C" fn cblas_sdot(count: i32, first: *const f32, step_first: i32, second: *const f32, step_second: i32) -> f32 {
    let length = count.max(0) as usize;
    let mut sum = 0.0f32;
    for index in 0..length {
        unsafe {
            sum += read_blas(first, length, step_first as isize, index)
                * read_blas(second, length, step_second as isize, index);
        }
    }
    sum
}

extern "C" fn cblas_saxpy(
    count: i32,
    alpha: f32,
    source: *const f32,
    step_source: i32,
    target: *mut f32,
    step_target: i32,
) {
    let length = count.max(0) as usize;
    for index in 0..length {
        unsafe {
            let value = alpha * read_blas(source, length, step_source as isize, index)
                + read_blas(target, length, step_target as isize, index);
            write_blas(target, length, step_target as isize, index, value);
        }
    }
}

extern "C" fn cblas_sscal(count: i32, alpha: f32, target: *mut f32, step_target: i32) {
    if step_target <= 0 {
        return;
    }
    let length = count.max(0) as usize;
    for index in 0..length {
        unsafe {
            let value = alpha * read_strided(target, step_target as isize, index);
            write_strided(target, step_target as isize, index, value);
        }
    }
}

extern "C" fn cblas_snrm2(count: i32, input: *const f32, step: i32) -> f32 {
    if step <= 0 {
        return 0.0;
    }
    let length = count.max(0) as usize;
    let mut sum = 0.0f32;
    for index in 0..length {
        let value = unsafe { read_strided(input, step as isize, index) };
        sum += value * value;
    }
    sum.sqrt()
}

extern "C" fn cblas_scopy(count: i32, source: *const f32, step_source: i32, target: *mut f32, step_target: i32) {
    let length = count.max(0) as usize;
    for index in 0..length {
        unsafe {
            let value = read_blas(source, length, step_source as isize, index);
            write_blas(target, length, step_target as isize, index, value);
        }
    }
}
