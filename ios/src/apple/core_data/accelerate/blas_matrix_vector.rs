//! BLAS level 2: matrix times vector, triangular solves and rank one and two updates, in every storage.
//!
//! Used by `super::register`; `super::blas_matrices` shares the substitution. Uses
//! `super::blas_numbers` and `super::samples`.
//!
//! Main parts, in order: the shared loops, general and symmetric products, triangular products and
//! solves, rank updates, and `register`.

use super::blas_numbers::{
    checked, Layout, Number, Stored, Vector, CONJUGATE_TRANSPOSE, TRANSPOSE, UNIT_DIAGONAL, UPPER,
};
use super::samples::{Complex, Real};
use crate::loader::symbols::Registry;

const ORDERS: std::ops::RangeInclusive<i32> = 101..=102;
const TRANSPOSES: std::ops::RangeInclusive<i32> = 111..=114;
const TRIANGLES: std::ops::RangeInclusive<i32> = 121..=122;
const DIAGONALS: std::ops::RangeInclusive<i32> = 131..=132;

/// Whether the transpose code swaps rows and columns.
pub(super) fn swaps(transpose: i32) -> bool {
    transpose == TRANSPOSE || transpose == CONJUGATE_TRANSPOSE
}

fn count_of(value: i32) -> usize {
    value.max(0) as usize
}

/// `y = alpha M x + beta y` for a `rows` by `columns` matrix given element by element.
unsafe fn product<T: Number>(
    rows: usize,
    columns: usize,
    element: impl Fn(usize, usize) -> T,
    alpha: T,
    input: (*const T, i32),
    beta: T,
    output: (*mut T, i32),
) {
    let input = Vector::new(input.0, input.1, columns).gather(columns);
    let output = Vector::new(output.0, output.1, rows);
    let sums: Vec<T> = (0..rows)
        .map(|row| {
            input
                .iter()
                .enumerate()
                .fold(T::ZERO, |sum, (column, &value)| sum + element(row, column) * value)
        })
        .collect();
    for (row, sum) in sums.into_iter().enumerate() {
        let kept = if beta == T::ZERO {
            T::ZERO
        } else {
            beta * output.get(row)
        };
        output.set(row, alpha * sum + kept);
    }
}

extern "C" fn general<T: Number>(
    order: i32,
    transpose: i32,
    rows: i32,
    columns: i32,
    alpha: T::Argument,
    matrix: *const T,
    leading: i32,
    input: *const T,
    input_step: i32,
    beta: T::Argument,
    output: *mut T,
    output_step: i32,
) {
    if !checked(c"cblas_gemv", &[(order, ORDERS), (transpose, TRANSPOSES)]) {
        return;
    }
    let matrix = Stored::full(matrix, leading, order);
    let (rows, columns) = (count_of(rows), count_of(columns));
    let (height, width) = if swaps(transpose) {
        (columns, rows)
    } else {
        (rows, columns)
    };
    unsafe {
        let element = |row, column| Stored::transposed(transpose, row, column, |i, j| matrix.get(i, j));
        product(
            height,
            width,
            element,
            T::argument(alpha),
            (input, input_step),
            T::argument(beta),
            (output, output_step),
        );
    }
}

extern "C" fn general_band<T: Number>(
    order: i32,
    transpose: i32,
    rows: i32,
    columns: i32,
    below: i32,
    above: i32,
    alpha: T::Argument,
    matrix: *const T,
    leading: i32,
    input: *const T,
    input_step: i32,
    beta: T::Argument,
    output: *mut T,
    output_step: i32,
) {
    if !checked(c"cblas_gbmv", &[(order, ORDERS), (transpose, TRANSPOSES)]) {
        return;
    }
    let layout = Layout::Band {
        below: count_of(below),
        above: count_of(above),
        leading: count_of(leading),
    };
    let matrix = Stored::new(matrix, layout, order);
    let (rows, columns) = (count_of(rows), count_of(columns));
    let (height, width) = if swaps(transpose) {
        (columns, rows)
    } else {
        (rows, columns)
    };
    unsafe {
        let element = |row, column| Stored::transposed(transpose, row, column, |i, j| matrix.get(i, j));
        product(
            height,
            width,
            element,
            T::argument(alpha),
            (input, input_step),
            T::argument(beta),
            (output, output_step),
        );
    }
}

/// The layout of one triangle's band of `width` diagonals beside the main one.
fn triangle_band(upper: bool, width: i32, leading: i32) -> Layout {
    let width = count_of(width);
    Layout::Band {
        below: if upper { 0 } else { width },
        above: if upper { width } else { 0 },
        leading: count_of(leading),
    }
}

/// `symv` and `hemv`.
extern "C" fn symmetric<T: Number, const HERMITIAN: bool>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T::Argument,
    matrix: *const T,
    leading: i32,
    input: *const T,
    input_step: i32,
    beta: T::Argument,
    output: *mut T,
    output_step: i32,
) {
    if !checked(c"cblas_symv", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        return;
    }
    let matrix = Stored::full(matrix, leading, order);
    let (size, upper) = (count_of(size), triangle == UPPER);
    unsafe {
        let element = |row, column| matrix.mirrored(row, column, upper, HERMITIAN);
        product(
            size,
            size,
            element,
            T::argument(alpha),
            (input, input_step),
            T::argument(beta),
            (output, output_step),
        );
    }
}

/// `sbmv` and `hbmv`.
extern "C" fn symmetric_band<T: Number, const HERMITIAN: bool>(
    order: i32,
    triangle: i32,
    size: i32,
    width: i32,
    alpha: T::Argument,
    matrix: *const T,
    leading: i32,
    input: *const T,
    input_step: i32,
    beta: T::Argument,
    output: *mut T,
    output_step: i32,
) {
    if !checked(c"cblas_sbmv", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        return;
    }
    let (size, upper) = (count_of(size), triangle == UPPER);
    let matrix = Stored::new(matrix, triangle_band(upper, width, leading), order);
    unsafe {
        let element = |row, column| matrix.mirrored(row, column, upper, HERMITIAN);
        product(
            size,
            size,
            element,
            T::argument(alpha),
            (input, input_step),
            T::argument(beta),
            (output, output_step),
        );
    }
}

/// `spmv` and `hpmv`.
extern "C" fn symmetric_packed<T: Number, const HERMITIAN: bool>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T::Argument,
    matrix: *const T,
    input: *const T,
    input_step: i32,
    beta: T::Argument,
    output: *mut T,
    output_step: i32,
) {
    if !checked(c"cblas_spmv", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        return;
    }
    let (size, upper) = (count_of(size), triangle == UPPER);
    let matrix = Stored::new(matrix, Layout::Packed { upper, size }, order);
    unsafe {
        let element = |row, column| matrix.mirrored(row, column, upper, HERMITIAN);
        product(
            size,
            size,
            element,
            T::argument(alpha),
            (input, input_step),
            T::argument(beta),
            (output, output_step),
        );
    }
}

/// Solves `M x = values` in place for a triangular `M`.
pub(super) fn substitute<T: Number>(lower: bool, element: impl Fn(usize, usize) -> T, values: &mut [T]) {
    let size = values.len();
    for step in 0..size {
        let row = if lower { step } else { size - 1 - step };
        let solved = if lower { 0..row } else { row + 1..size };
        let sum = solved.fold(values[row], |sum, column| sum - element(row, column) * values[column]);
        values[row] = sum / element(row, row);
    }
}

/// The triangular routines: `SOLVE` solves, otherwise multiplies.
unsafe fn triangular<T: Number, const SOLVE: bool>(
    matrix: Stored<T>,
    triangle: i32,
    transpose: i32,
    diagonal: i32,
    size: usize,
    values: *mut T,
    step: i32,
) {
    let (upper, unit) = (triangle == UPPER, diagonal == UNIT_DIAGONAL);
    let element = |row, column| Stored::transposed(transpose, row, column, |i, j| matrix.triangular(i, j, upper, unit));
    let lower = upper == swaps(transpose);
    let vector = Vector::new(values, step, size);
    let mut read = vector.gather(size);
    if SOLVE {
        substitute(lower, element, &mut read);
    } else {
        read = (0..size)
            .map(|row| (0..size).fold(T::ZERO, |sum, column| sum + element(row, column) * read[column]))
            .collect();
    }
    for (index, value) in read.into_iter().enumerate() {
        vector.set(index, value);
    }
}

fn triangular_codes(order: i32, triangle: i32, transpose: i32, diagonal: i32) -> bool {
    checked(
        c"cblas_trmv",
        &[
            (order, ORDERS),
            (triangle, TRIANGLES),
            (transpose, TRANSPOSES),
            (diagonal, DIAGONALS),
        ],
    )
}

extern "C" fn triangular_full<T: Number, const SOLVE: bool>(
    order: i32,
    triangle: i32,
    transpose: i32,
    diagonal: i32,
    size: i32,
    matrix: *const T,
    leading: i32,
    values: *mut T,
    step: i32,
) {
    if triangular_codes(order, triangle, transpose, diagonal) {
        let matrix = Stored::full(matrix, leading, order);
        unsafe { triangular::<T, SOLVE>(matrix, triangle, transpose, diagonal, count_of(size), values, step) }
    }
}

extern "C" fn triangular_band<T: Number, const SOLVE: bool>(
    order: i32,
    triangle: i32,
    transpose: i32,
    diagonal: i32,
    size: i32,
    width: i32,
    matrix: *const T,
    leading: i32,
    values: *mut T,
    step: i32,
) {
    if triangular_codes(order, triangle, transpose, diagonal) {
        let matrix = Stored::new(matrix, triangle_band(triangle == UPPER, width, leading), order);
        unsafe { triangular::<T, SOLVE>(matrix, triangle, transpose, diagonal, count_of(size), values, step) }
    }
}

extern "C" fn triangular_packed<T: Number, const SOLVE: bool>(
    order: i32,
    triangle: i32,
    transpose: i32,
    diagonal: i32,
    size: i32,
    matrix: *const T,
    values: *mut T,
    step: i32,
) {
    if triangular_codes(order, triangle, transpose, diagonal) {
        let size = count_of(size);
        let layout = Layout::Packed {
            upper: triangle == UPPER,
            size,
        };
        let matrix = Stored::new(matrix, layout, order);
        unsafe { triangular::<T, SOLVE>(matrix, triangle, transpose, diagonal, size, values, step) }
    }
}

/// `ger`, `geru` and (with `CONJUGATE`) `gerc`: `A += alpha x y^T`.
extern "C" fn general_update<T: Number, const CONJUGATE: bool>(
    order: i32,
    rows: i32,
    columns: i32,
    alpha: T::Argument,
    first: *const T,
    first_step: i32,
    second: *const T,
    second_step: i32,
    matrix: *mut T,
    leading: i32,
) {
    if !checked(c"cblas_ger", &[(order, ORDERS)]) {
        return;
    }
    let matrix = Stored::full(matrix, leading, order);
    let (rows, columns) = (count_of(rows), count_of(columns));
    unsafe {
        let alpha = T::argument(alpha);
        let first = Vector::new(first, first_step, rows).gather(rows);
        let second = Vector::new(second, second_step, columns).gather(columns);
        for (row, &one) in first.iter().enumerate() {
            for (column, &other) in second.iter().enumerate() {
                let other = if CONJUGATE { other.conjugate() } else { other };
                matrix.set(row, column, matrix.get(row, column) + alpha * one * other);
            }
        }
    }
}

/// Adds `term(row, column)` onto one triangle of a symmetric or Hermitian matrix.
pub(super) unsafe fn update_triangle<T: Number>(
    matrix: Stored<T>,
    size: usize,
    upper: bool,
    hermitian: bool,
    keep: T,
    term: impl Fn(usize, usize) -> T,
) {
    for row in 0..size {
        let columns = if upper { row..size } else { 0..row + 1 };
        for column in columns {
            let kept = if keep == T::ZERO {
                T::ZERO
            } else {
                keep * matrix.get(row, column)
            };
            let mut value = kept + term(row, column);
            if hermitian && row == column {
                value = T::from_part(value.part());
            }
            matrix.set(row, column, value);
        }
    }
}

/// `syr`, `her` and their packed forms: `A += alpha x x^T` (or `x x^H`).
unsafe fn rank_one<T: Number>(
    matrix: Stored<T>,
    size: usize,
    upper: bool,
    hermitian: bool,
    alpha: T,
    input: (*const T, i32),
) {
    let input = Vector::new(input.0, input.1, size).gather(size);
    update_triangle(matrix, size, upper, hermitian, T::ONE, |row, column| {
        let other = if hermitian {
            input[column].conjugate()
        } else {
            input[column]
        };
        alpha * input[row] * other
    });
}

/// `syr2`, `her2` and their packed forms.
unsafe fn rank_two<T: Number>(
    matrix: Stored<T>,
    size: usize,
    upper: bool,
    hermitian: bool,
    alpha: T,
    first: (*const T, i32),
    second: (*const T, i32),
) {
    let first = Vector::new(first.0, first.1, size).gather(size);
    let second = Vector::new(second.0, second.1, size).gather(size);
    let (other_alpha, conjugated): (T, fn(T) -> T) = if hermitian {
        (alpha.conjugate(), T::conjugate)
    } else {
        (alpha, std::convert::identity)
    };
    update_triangle(matrix, size, upper, hermitian, T::ONE, |row, column| {
        alpha * first[row] * conjugated(second[column]) + other_alpha * second[row] * conjugated(first[column])
    });
}

/// `syr` for the real kinds.
extern "C" fn symmetric_update<T: Real + Number<Part = T>>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T,
    input: *const T,
    step: i32,
    matrix: *mut T,
    leading: i32,
) {
    if checked(c"cblas_syr", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let matrix = Stored::full(matrix, leading, order);
        unsafe { rank_one(matrix, count_of(size), triangle == UPPER, false, alpha, (input, step)) }
    }
}

extern "C" fn symmetric_update_packed<T: Real + Number<Part = T>>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T,
    input: *const T,
    step: i32,
    matrix: *mut T,
) {
    if checked(c"cblas_spr", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let (size, upper) = (count_of(size), triangle == UPPER);
        let matrix = Stored::new(matrix, Layout::Packed { upper, size }, order);
        unsafe { rank_one(matrix, size, upper, false, alpha, (input, step)) }
    }
}

/// `her` for the complex kinds, whose `alpha` is real.
extern "C" fn hermitian_update<T: Real>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T,
    input: *const Complex<T>,
    step: i32,
    matrix: *mut Complex<T>,
    leading: i32,
) {
    if checked(c"cblas_her", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let matrix = Stored::full(matrix, leading, order);
        let alpha = Complex::new(alpha, T::ZERO);
        unsafe { rank_one(matrix, count_of(size), triangle == UPPER, true, alpha, (input, step)) }
    }
}

extern "C" fn hermitian_update_packed<T: Real>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T,
    input: *const Complex<T>,
    step: i32,
    matrix: *mut Complex<T>,
) {
    if checked(c"cblas_hpr", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let (size, upper) = (count_of(size), triangle == UPPER);
        let matrix = Stored::new(matrix, Layout::Packed { upper, size }, order);
        let alpha = Complex::new(alpha, T::ZERO);
        unsafe { rank_one(matrix, size, upper, true, alpha, (input, step)) }
    }
}

extern "C" fn second_update<T: Number, const HERMITIAN: bool>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T::Argument,
    first: *const T,
    first_step: i32,
    second: *const T,
    second_step: i32,
    matrix: *mut T,
    leading: i32,
) {
    if checked(c"cblas_syr2", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let matrix = Stored::full(matrix, leading, order);
        unsafe {
            rank_two(
                matrix,
                count_of(size),
                triangle == UPPER,
                HERMITIAN,
                T::argument(alpha),
                (first, first_step),
                (second, second_step),
            );
        }
    }
}

extern "C" fn second_update_packed<T: Number, const HERMITIAN: bool>(
    order: i32,
    triangle: i32,
    size: i32,
    alpha: T::Argument,
    first: *const T,
    first_step: i32,
    second: *const T,
    second_step: i32,
    matrix: *mut T,
) {
    if checked(c"cblas_spr2", &[(order, ORDERS), (triangle, TRIANGLES)]) {
        let (size, upper) = (count_of(size), triangle == UPPER);
        let matrix = Stored::new(matrix, Layout::Packed { upper, size }, order);
        unsafe {
            rank_two(
                matrix,
                size,
                upper,
                HERMITIAN,
                T::argument(alpha),
                (first, first_step),
                (second, second_step),
            );
        }
    }
}

/// Registers the level 2 routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! every_kind {
        ($($letter:literal => $kind:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "gemv"), general::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "gbmv"), general_band::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "trmv"), triangular_full::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "trsv"), triangular_full::<$kind, true> as usize);
            registry.function(concat!("cblas_", $letter, "tbmv"), triangular_band::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "tbsv"), triangular_band::<$kind, true> as usize);
            registry.function(concat!("cblas_", $letter, "tpmv"), triangular_packed::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "tpsv"), triangular_packed::<$kind, true> as usize);
        )*};
    }
    every_kind!("s" => f32, "d" => f64, "c" => Complex<f32>, "z" => Complex<f64>);
    macro_rules! real_kinds {
        ($($letter:literal => $kind:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "symv"), symmetric::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "sbmv"), symmetric_band::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "spmv"), symmetric_packed::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "ger"), general_update::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "syr"), symmetric_update::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "spr"), symmetric_update_packed::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "syr2"), second_update::<$kind, false> as usize);
            registry.function(concat!("cblas_", $letter, "spr2"), second_update_packed::<$kind, false> as usize);
        )*};
    }
    real_kinds!("s" => f32, "d" => f64);
    macro_rules! complex_kinds {
        ($($letter:literal => $part:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "hemv"), symmetric::<Complex<$part>, true> as usize);
            registry.function(concat!("cblas_", $letter, "hbmv"), symmetric_band::<Complex<$part>, true> as usize);
            registry.function(concat!("cblas_", $letter, "hpmv"), symmetric_packed::<Complex<$part>, true> as usize);
            registry.function(concat!("cblas_", $letter, "geru"), general_update::<Complex<$part>, false> as usize);
            registry.function(concat!("cblas_", $letter, "gerc"), general_update::<Complex<$part>, true> as usize);
            registry.function(concat!("cblas_", $letter, "her"), hermitian_update::<$part> as usize);
            registry.function(concat!("cblas_", $letter, "hpr"), hermitian_update_packed::<$part> as usize);
            registry.function(concat!("cblas_", $letter, "her2"), second_update::<Complex<$part>, true> as usize);
            registry.function(
                concat!("cblas_", $letter, "hpr2"),
                second_update_packed::<Complex<$part>, true> as usize,
            );
        )*};
    }
    complex_kinds!("c" => f32, "z" => f64);
}
