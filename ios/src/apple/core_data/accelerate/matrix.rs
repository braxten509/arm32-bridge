//! vDSP's matrix products, transposes and submatrix moves, real and split complex.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! All matrices are packed row after row; the stride spreads the elements of the whole matrix.
//!
//! Main parts, in order: real products, transposes and moves, the complex products, and `register`.

use super::samples::{gather, put, scatter, Complex, Real, Split};
use crate::loader::symbols::Registry;

/// `output` (rows by columns) = `left` (rows by inner) times `right` (inner by columns).
extern "C" fn multiply<T: Real>(
    left: *const T,
    left_stride: isize,
    right: *const T,
    right_stride: isize,
    output: *mut T,
    output_stride: isize,
    rows: usize,
    columns: usize,
    inner: usize,
) {
    unsafe {
        let left = gather(left, left_stride, rows * inner);
        let right = gather(right, right_stride, inner * columns);
        let mut product = vec![T::ZERO; rows * columns];
        if columns > 0 {
            for (row, sums) in product.chunks_exact_mut(columns).enumerate() {
                for step in 0..inner {
                    let factor = left[row * inner + step];
                    for (sum, &value) in sums.iter_mut().zip(&right[step * columns..][..columns]) {
                        *sum += factor * value;
                    }
                }
            }
        }
        scatter(&product, output, output_stride);
    }
}

extern "C" fn transpose<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    rows: usize,
    columns: usize,
) {
    unsafe {
        let values = gather(input, input_stride, rows * columns);
        for row in 0..rows {
            for column in 0..columns {
                put(
                    output,
                    output_stride,
                    row * columns + column,
                    values[column * rows + row],
                );
            }
        }
    }
}

/// Copies a `width` by `height` block between matrices whose rows are `from_row` and `to_row` long.
extern "C" fn move_block<T: Real>(
    input: *const T,
    output: *mut T,
    width: usize,
    height: usize,
    from_row: usize,
    to_row: usize,
) {
    for row in 0..height {
        unsafe { std::ptr::copy(input.add(row * from_row), output.add(row * to_row), width) };
    }
}

unsafe fn gather_split<T: Real>(input: *const Split<T>, stride: isize, count: usize) -> Vec<Complex<T>> {
    let input = *input;
    (0..count).map(|index| input.get(stride, index)).collect()
}

unsafe fn product<T: Real>(
    left: (*const Split<T>, isize),
    right: (*const Split<T>, isize),
    rows: usize,
    columns: usize,
    inner: usize,
) -> Vec<Complex<T>> {
    let first = gather_split(left.0, left.1, rows * inner);
    let second = gather_split(right.0, right.1, inner * columns);
    let mut result = vec![Complex::ZERO; rows * columns];
    for row in 0..rows {
        for column in 0..columns {
            result[row * columns + column] = (0..inner).fold(Complex::ZERO, |sum, step| {
                sum + first[row * inner + step] * second[step * columns + column]
            });
        }
    }
    result
}

extern "C" fn multiply_complex<T: Real>(
    left: *const Split<T>,
    left_stride: isize,
    right: *const Split<T>,
    right_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    rows: usize,
    columns: usize,
    inner: usize,
) {
    unsafe {
        let result = product((left, left_stride), (right, right_stride), rows, columns, inner);
        let output = *output;
        for (index, value) in result.into_iter().enumerate() {
            output.set(output_stride, index, value);
        }
    }
}

/// `output = PRODUCT * (left right) + OTHER * added`: `zmma`, `zmms` and `zmsm`.
extern "C" fn multiply_combine<T: Real, const PRODUCT: i8, const OTHER: i8>(
    left: *const Split<T>,
    left_stride: isize,
    right: *const Split<T>,
    right_stride: isize,
    added: *const Split<T>,
    added_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    rows: usize,
    columns: usize,
    inner: usize,
) {
    let sign = |value: Complex<T>, sign: i8| if sign < 0 { -value } else { value };
    unsafe {
        let result = product((left, left_stride), (right, right_stride), rows, columns, inner);
        let added = gather_split(added, added_stride, rows * columns);
        let output = *output;
        for (index, (value, other)) in result.into_iter().zip(added).enumerate() {
            output.set(output_stride, index, sign(value, PRODUCT) + sign(other, OTHER));
        }
    }
}

/// Registers the matrix functions.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_mmul" => multiply, "vDSP_mtrans" => transpose, "vDSP_mmov" => move_block,
        "vDSP_zmmul" => multiply_complex,
    );
    macro_rules! combined {
        ($($name:literal => $product:literal, $other:literal;)*) => {$(
            registry.function($name, multiply_combine::<f32, $product, $other> as usize);
            registry.function(concat!($name, "D"), multiply_combine::<f64, $product, $other> as usize);
        )*};
    }
    combined! {
        "vDSP_zmma" => 1, 1;
        "vDSP_zmms" => 1, -1;
        "vDSP_zmsm" => -1, 1;
    }
}
