//! BLAS level 3: matrix products, symmetric products and updates, triangular products and solves.
//!
//! Used by `super::register`; `super::linear_solve` uses the packed product. Uses
//! `super::blas_numbers` and `super::blas_matrix_vector`.
//!
//! Main parts, in order: the packed product, general and symmetric products, rank k updates,
//! triangular products and solves, and `register`.

use super::blas_matrix_vector::{substitute, swaps, update_triangle};
use super::blas_numbers::{checked, Number, Stored, LEFT_SIDE, UNIT_DIAGONAL, UPPER};
use super::samples::Complex;
use crate::loader::symbols::Registry;

const ORDERS: std::ops::RangeInclusive<i32> = 101..=102;
const TRANSPOSES: std::ops::RangeInclusive<i32> = 111..=114;
const TRIANGLES: std::ops::RangeInclusive<i32> = 121..=122;
const DIAGONALS: std::ops::RangeInclusive<i32> = 131..=132;
const SIDES: std::ops::RangeInclusive<i32> = 141..=142;

fn count_of(value: i32) -> usize {
    value.max(0) as usize
}

/// A `rows` by `columns` matrix packed row after row.
fn packed<T: Number>(rows: usize, columns: usize, element: impl Fn(usize, usize) -> T) -> Vec<T> {
    let mut values = Vec::with_capacity(rows * columns);
    for row in 0..rows {
        for column in 0..columns {
            values.push(element(row, column));
        }
    }
    values
}

/// The product of two packed matrices, `rows` by `inner` and `inner` by `columns`.
pub(super) fn packed_product<T: Number>(left: &[T], right: &[T], rows: usize, inner: usize, columns: usize) -> Vec<T> {
    let mut product = vec![T::ZERO; rows * columns];
    if columns == 0 || inner == 0 {
        return product;
    }
    for (sums, factors) in product.chunks_exact_mut(columns).zip(left.chunks_exact(inner)) {
        for (&factor, line) in factors.iter().zip(right.chunks_exact(columns)) {
            for (sum, &value) in sums.iter_mut().zip(line) {
                *sum = *sum + factor * value;
            }
        }
    }
    product
}

/// `C = alpha product + beta C`.
unsafe fn store<T: Number>(target: Stored<T>, product: &[T], columns: usize, alpha: T, beta: T) {
    for (index, &value) in product.iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let kept = if beta == T::ZERO {
            T::ZERO
        } else {
            beta * target.get(row, column)
        };
        target.set(row, column, alpha * value + kept);
    }
}

extern "C" fn general<T: Number>(
    order: i32,
    first_transpose: i32,
    second_transpose: i32,
    rows: i32,
    columns: i32,
    inner: i32,
    alpha: T::Argument,
    first: *const T,
    first_leading: i32,
    second: *const T,
    second_leading: i32,
    beta: T::Argument,
    output: *mut T,
    output_leading: i32,
) {
    let codes = [
        (order, ORDERS),
        (first_transpose, TRANSPOSES),
        (second_transpose, TRANSPOSES),
    ];
    if !checked(c"cblas_gemm", &codes) {
        return;
    }
    let (rows, columns, inner) = (count_of(rows), count_of(columns), count_of(inner));
    let first = Stored::full(first, first_leading, order);
    let second = Stored::full(second, second_leading, order);
    let output = Stored::full(output, output_leading, order);
    unsafe {
        let left = packed(rows, inner, |row, column| {
            Stored::transposed(first_transpose, row, column, |i, j| first.get(i, j))
        });
        let right = packed(inner, columns, |row, column| {
            Stored::transposed(second_transpose, row, column, |i, j| second.get(i, j))
        });
        let product = packed_product(&left, &right, rows, inner, columns);
        store(output, &product, columns, T::argument(alpha), T::argument(beta));
    }
}

/// `symm` and `hemm`.
extern "C" fn symmetric<T: Number, const HERMITIAN: bool>(
    order: i32,
    side: i32,
    triangle: i32,
    rows: i32,
    columns: i32,
    alpha: T::Argument,
    matrix: *const T,
    matrix_leading: i32,
    other: *const T,
    other_leading: i32,
    beta: T::Argument,
    output: *mut T,
    output_leading: i32,
) {
    if !checked(c"cblas_symm", &[(order, ORDERS), (side, SIDES), (triangle, TRIANGLES)]) {
        return;
    }
    let (rows, columns, upper) = (count_of(rows), count_of(columns), triangle == UPPER);
    let matrix = Stored::full(matrix, matrix_leading, order);
    let other = Stored::full(other, other_leading, order);
    let output = Stored::full(output, output_leading, order);
    unsafe {
        let size = if side == LEFT_SIDE { rows } else { columns };
        let square = packed(size, size, |row, column| matrix.mirrored(row, column, upper, HERMITIAN));
        let dense = packed(rows, columns, |row, column| other.get(row, column));
        let product = if side == LEFT_SIDE {
            packed_product(&square, &dense, rows, rows, columns)
        } else {
            packed_product(&dense, &square, rows, columns, columns)
        };
        store(output, &product, columns, T::argument(alpha), T::argument(beta));
    }
}

/// The `size` by `count` matrix `op(A)` of a rank k update.
unsafe fn factor<T: Number>(matrix: Stored<T>, transpose: i32, size: usize, count: usize) -> Vec<T> {
    packed(size, count, |row, column| {
        Stored::transposed(transpose, row, column, |i, j| matrix.get(i, j))
    })
}

/// `op(A) op(B)^T`, or `^H` when `hermitian`, for two `size` by `count` factors.
fn outer<T: Number>(left: &[T], right: &[T], size: usize, count: usize, hermitian: bool) -> Vec<T> {
    let turned = packed(count, size, |row, column| {
        let value = right[column * count + row];
        if hermitian {
            value.conjugate()
        } else {
            value
        }
    });
    packed_product(left, &turned, size, count, size)
}

/// `syrk` and `herk`: `C = alpha A A^T + beta C`.
unsafe fn rank_update<T: Number>(
    codes: (i32, i32, i32),
    size: usize,
    count: usize,
    alpha: T,
    matrix: *const T,
    leading: i32,
    beta: T,
    output: (*mut T, i32),
    hermitian: bool,
) {
    let (order, triangle, transpose) = codes;
    if !checked(
        c"cblas_syrk",
        &[(order, ORDERS), (triangle, TRIANGLES), (transpose, TRANSPOSES)],
    ) {
        return;
    }
    let values = factor(Stored::full(matrix, leading, order), transpose, size, count);
    let product = outer(&values, &values, size, count, hermitian);
    let output = Stored::full(output.0, output.1, order);
    update_triangle(output, size, triangle == UPPER, hermitian, beta, |row, column| {
        alpha * product[row * size + column]
    });
}

extern "C" fn symmetric_rank<T: Number>(
    order: i32,
    triangle: i32,
    transpose: i32,
    size: i32,
    count: i32,
    alpha: T::Argument,
    matrix: *const T,
    leading: i32,
    beta: T::Argument,
    output: *mut T,
    output_leading: i32,
) {
    unsafe {
        let (alpha, beta) = (T::argument(alpha), T::argument(beta));
        let codes = (order, triangle, transpose);
        let target = (output, output_leading);
        rank_update(
            codes,
            count_of(size),
            count_of(count),
            alpha,
            matrix,
            leading,
            beta,
            target,
            false,
        );
    }
}

/// `herk`, whose `alpha` and `beta` are real.
extern "C" fn hermitian_rank<T: super::samples::Real>(
    order: i32,
    triangle: i32,
    transpose: i32,
    size: i32,
    count: i32,
    alpha: T,
    matrix: *const Complex<T>,
    leading: i32,
    beta: T,
    output: *mut Complex<T>,
    output_leading: i32,
) {
    unsafe {
        let codes = (order, triangle, transpose);
        let target = (output, output_leading);
        let (alpha, beta) = (Complex::new(alpha, T::ZERO), Complex::new(beta, T::ZERO));
        rank_update(
            codes,
            count_of(size),
            count_of(count),
            alpha,
            matrix,
            leading,
            beta,
            target,
            true,
        );
    }
}

/// `syr2k` and `her2k`: `C = alpha A B^T + conj(alpha) B A^T + beta C`.
unsafe fn rank_update_pair<T: Number>(
    codes: (i32, i32, i32),
    size: usize,
    count: usize,
    alpha: T,
    first: (*const T, i32),
    second: (*const T, i32),
    beta: T,
    output: (*mut T, i32),
    hermitian: bool,
) {
    let (order, triangle, transpose) = codes;
    if !checked(
        c"cblas_syr2k",
        &[(order, ORDERS), (triangle, TRIANGLES), (transpose, TRANSPOSES)],
    ) {
        return;
    }
    let one = factor(Stored::full(first.0, first.1, order), transpose, size, count);
    let two = factor(Stored::full(second.0, second.1, order), transpose, size, count);
    let (forward, backward) = (
        outer(&one, &two, size, count, hermitian),
        outer(&two, &one, size, count, hermitian),
    );
    let other = if hermitian { alpha.conjugate() } else { alpha };
    let output = Stored::full(output.0, output.1, order);
    update_triangle(output, size, triangle == UPPER, hermitian, beta, |row, column| {
        alpha * forward[row * size + column] + other * backward[row * size + column]
    });
}

extern "C" fn symmetric_rank_pair<T: Number>(
    order: i32,
    triangle: i32,
    transpose: i32,
    size: i32,
    count: i32,
    alpha: T::Argument,
    first: *const T,
    first_leading: i32,
    second: *const T,
    second_leading: i32,
    beta: T::Argument,
    output: *mut T,
    output_leading: i32,
) {
    unsafe {
        let codes = (order, triangle, transpose);
        let (alpha, beta) = (T::argument(alpha), T::argument(beta));
        let (first, second) = ((first, first_leading), (second, second_leading));
        let target = (output, output_leading);
        rank_update_pair(
            codes,
            count_of(size),
            count_of(count),
            alpha,
            first,
            second,
            beta,
            target,
            false,
        );
    }
}

/// `her2k`, whose `beta` is real.
extern "C" fn hermitian_rank_pair<T: super::samples::Real>(
    order: i32,
    triangle: i32,
    transpose: i32,
    size: i32,
    count: i32,
    alpha: *const Complex<T>,
    first: *const Complex<T>,
    first_leading: i32,
    second: *const Complex<T>,
    second_leading: i32,
    beta: T,
    output: *mut Complex<T>,
    output_leading: i32,
) {
    unsafe {
        let codes = (order, triangle, transpose);
        let (alpha, beta) = (alpha.read_unaligned(), Complex::new(beta, T::ZERO));
        let (first, second) = ((first, first_leading), (second, second_leading));
        let target = (output, output_leading);
        rank_update_pair(
            codes,
            count_of(size),
            count_of(count),
            alpha,
            first,
            second,
            beta,
            target,
            true,
        );
    }
}

/// `trmm` and `trsm` (with `SOLVE`): `B = alpha op(A) B`, or the `X` with `op(A) X = alpha B`.
extern "C" fn triangular<T: Number, const SOLVE: bool>(
    order: i32,
    side: i32,
    triangle: i32,
    transpose: i32,
    diagonal: i32,
    rows: i32,
    columns: i32,
    alpha: T::Argument,
    matrix: *const T,
    matrix_leading: i32,
    values: *mut T,
    values_leading: i32,
) {
    let codes = [
        (order, ORDERS),
        (side, SIDES),
        (triangle, TRIANGLES),
        (transpose, TRANSPOSES),
        (diagonal, DIAGONALS),
    ];
    if !checked(c"cblas_trmm", &codes) {
        return;
    }
    let (rows, columns) = (count_of(rows), count_of(columns));
    let (upper, unit, left) = (triangle == UPPER, diagonal == UNIT_DIAGONAL, side == LEFT_SIDE);
    let matrix = Stored::full(matrix, matrix_leading, order);
    let target = Stored::full(values, values_leading, order);
    unsafe {
        let alpha = T::argument(alpha);
        let size = if left { rows } else { columns };
        let square = packed(size, size, |row, column| {
            Stored::transposed(transpose, row, column, |i, j| matrix.triangular(i, j, upper, unit))
        });
        let dense = packed(rows, columns, |row, column| alpha * target.get(row, column));
        let result = if !SOLVE {
            if left {
                packed_product(&square, &dense, rows, rows, columns)
            } else {
                packed_product(&dense, &square, rows, columns, columns)
            }
        } else {
            // Whether op(A) is lower triangular.
            let lower = upper == swaps(transpose);
            let mut result = dense;
            if left {
                for column in 0..columns {
                    let mut line: Vec<T> = (0..rows).map(|row| result[row * columns + column]).collect();
                    substitute(lower, |i, j| square[i * size + j], &mut line);
                    for (row, value) in line.into_iter().enumerate() {
                        result[row * columns + column] = value;
                    }
                }
            } else if columns > 0 {
                // X op(A) = B is op(A)^T X^T = B^T, one row of B at a time.
                for line in result.chunks_exact_mut(columns) {
                    substitute(!lower, |i, j| square[j * size + i], line);
                }
            }
            result
        };
        store(target, &result, columns, T::ONE, T::ZERO);
    }
}

/// Registers the level 3 routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! every_kind {
        ($($letter:literal => $kind:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "gemm"), general::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "symm"), symmetric::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "syrk"), symmetric_rank::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "syr2k"), symmetric_rank_pair::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "trmm"), triangular::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "trsm"), triangular::<$kind, true> as usize);
        )*};
    }
    every_kind!("s" => f32, "d" => f64, "c" => Complex<f32>, "z" => Complex<f64>);
    macro_rules! complex_kinds {
        ($($letter:literal => $part:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "hemm"), symmetric::<Complex<$part>, true> as usize);
            registry.function(concat!("cblas_", $letter, "herk"), hermitian_rank::<$part> as usize);
            registry.function(concat!("cblas_", $letter, "her2k"), hermitian_rank_pair::<$part> as usize);
        )*};
    }
    complex_kinds!("c" => f32, "z" => f64);
    registry.function("SetBLASParamErrorProc", super::blas_numbers::set_error_hook as usize);
}
