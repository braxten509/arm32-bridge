//! LAPACK's symmetric eigenvalue problem, solved by Jacobi rotations.
//!
//! Used by `super::register`. Uses `super::lapack_dense` and `super::samples`.
//!
//! Eigenvalues come out in rising order, with their unit eigenvectors in the columns of `A`.
//!
//! Main parts, in order: the rotations, the `syev` and `syevd` entry points, and `register`.

use super::lapack_dense::{asked_size, integer, legal, letter, report, routine, Dense};
use super::samples::Real;
use crate::loader::symbols::Registry;

/// Sweeps after which the rotations stop; symmetric matrices settle in about ten.
const MOST_SWEEPS: usize = 60;

/// Diagonalizes a symmetric matrix; answers its eigenvalues (rising), their vectors, and whether it settled.
fn jacobi(mut matrix: Dense) -> (Vec<f64>, Dense, bool) {
    let size = matrix.rows;
    let mut vectors = Dense::identity(size);
    let whole: f64 = matrix.values.iter().map(|value| value * value).sum();
    let mut settled = false;
    for _ in 0..MOST_SWEEPS {
        let mut off = 0.0;
        for low_index in 0..size {
            for high_index in low_index + 1..size {
                off += matrix[(low_index, high_index)] * matrix[(low_index, high_index)];
            }
        }
        if off <= whole * 1e-30 {
            settled = true;
            break;
        }
        for low_index in 0..size {
            for high_index in low_index + 1..size {
                let coupling = matrix[(low_index, high_index)];
                if coupling == 0.0 {
                    continue;
                }
                let theta = (matrix[(high_index, high_index)] - matrix[(low_index, low_index)]) / (2.0 * coupling);
                let tangent = theta.signum() / (theta.abs() + theta.hypot(1.0));
                let cosine = 1.0 / tangent.hypot(1.0);
                let sine = tangent * cosine;
                for step in 0..size {
                    let (one, other) = (matrix[(step, low_index)], matrix[(step, high_index)]);
                    matrix[(step, low_index)] = cosine * one - sine * other;
                    matrix[(step, high_index)] = sine * one + cosine * other;
                }
                for step in 0..size {
                    let (one, other) = (matrix[(low_index, step)], matrix[(high_index, step)]);
                    matrix[(low_index, step)] = cosine * one - sine * other;
                    matrix[(high_index, step)] = sine * one + cosine * other;
                }
                for step in 0..size {
                    let (one, other) = (vectors[(step, low_index)], vectors[(step, high_index)]);
                    vectors[(step, low_index)] = cosine * one - sine * other;
                    vectors[(step, high_index)] = sine * one + cosine * other;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..size).collect();
    order.sort_by(|&first, &second| matrix[(first, first)].total_cmp(&matrix[(second, second)]));
    let values = order.iter().map(|&step| matrix[(step, step)]).collect();
    let mut sorted = Dense::zero(size, size);
    for (place, &step) in order.iter().enumerate() {
        for row in 0..size {
            sorted[(row, place)] = vectors[(row, step)];
        }
    }
    (values, sorted, settled)
}

/// The work of `syev` once its arguments passed.
unsafe fn solve<T: Real>(
    jobz: u8,
    uplo: u8,
    size: usize,
    matrix: *mut T,
    leading: usize,
    values: *mut T,
    info: *mut i32,
) {
    let mut symmetric = Dense::read(matrix, leading, size, size);
    // Only the named triangle is given.
    for column in 0..size {
        for row in 0..column {
            if uplo == b'U' {
                symmetric[(column, row)] = symmetric[(row, column)];
            } else {
                symmetric[(row, column)] = symmetric[(column, row)];
            }
        }
    }
    let (found, vectors, settled) = jacobi(symmetric);
    for (index, value) in found.into_iter().enumerate() {
        values.add(index).write_unaligned(T::from_double(value));
    }
    if jobz == b'V' {
        vectors.write(matrix, leading);
    }
    report(info, i32::from(!settled));
}

extern "C" fn symmetric_eigen<T: Real>(
    jobz: *const u8,
    uplo: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    values: *mut T,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (job, triangle, size, leading) = (letter(jobz), letter(uplo), integer(width), integer(lda));
        let tests = [
            (1, matches!(job, b'N' | b'V')),
            (2, matches!(triangle, b'U' | b'L')),
            (3, size >= 0),
            (5, leading >= size.max(1)),
        ];
        if !legal(info, &tests) || asked_size(work, lwork, (size as usize * 34).max(1)) || size == 0 {
            return 0;
        }
        solve(job, triangle, size as usize, matrix, leading as usize, values, info);
    }
    0
}

/// The divide and conquer interface, with an integer workspace as well.
extern "C" fn symmetric_eigen_divided<T: Real>(
    jobz: *const u8,
    uplo: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    values: *mut T,
    work: *mut T,
    lwork: *const i32,
    integer_work: *mut i32,
    liwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (job, triangle, size, leading) = (letter(jobz), letter(uplo), integer(width), integer(lda));
        let tests = [
            (1, matches!(job, b'N' | b'V')),
            (2, matches!(triangle, b'U' | b'L')),
            (3, size >= 0),
            (5, leading >= size.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let count = size as usize;
        let (best, integers) = if job == b'V' {
            (1 + 6 * count + 2 * count * count, 3 + 5 * count)
        } else {
            (2 * count + 1, 1)
        };
        if !integer_work.is_null() {
            integer_work.write_unaligned(integers as i32);
        }
        if asked_size(work, lwork, best) || integer(liwork) == -1 || size == 0 {
            return 0;
        }
        solve(job, triangle, count, matrix, leading as usize, values, info);
    }
    0
}

/// Registers the symmetric eigenvalue routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($($letter:literal => $kind:ty),*) => {$(
            routine(registry, concat!($letter, "syev"), symmetric_eigen::<$kind> as usize);
            routine(registry, concat!($letter, "syevd"), symmetric_eigen_divided::<$kind> as usize);
        )*};
    }
    precision!("s" => f32, "d" => f64);
}
