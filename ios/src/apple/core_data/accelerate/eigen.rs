//! LAPACK's symmetric eigenvalue problem (`syev`, `syevd`): the calls.
//!
//! Used by `super::register`. Uses `super::symmetric_steps`, `super::reflections`,
//! `super::lapack_dense` and `super::samples`.
//!
//! Eigenvalues come out in rising order, with their unit eigenvectors in the columns of `A`.
//!
//! Main parts, in order: the `syev` and `syevd` entry points, and `register`.

use super::lapack_dense::{
    answer_size, integer, legal, letter, report, routine, workspace_ends_call, workspace_is_enough, Dense,
};
use super::reflections::Precision;
use super::samples::Real;
use super::symmetric_steps::eigen_steps;
use crate::loader::symbols::Registry;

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
    // Only the named triangle is given.
    let given = Dense::read(matrix, leading, size, size);
    let (found, vectors, settled) = eigen_steps(given, uplo == b'U', Precision::of::<T>());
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
        if !legal(info, &tests) {
            return 0;
        }
        let (smallest, best) = ((3 * size as usize).saturating_sub(1), size as usize * 34);
        if workspace_ends_call(work, lwork, info, 8, smallest, best) || size == 0 {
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
        let (length, integer_length) = (integer(lwork), integer(liwork));
        let asking = length == -1 || integer_length == -1;
        let (smallest, smallest_integers) = if count <= 1 { (1, 1) } else { (best, integers) };
        if !asking && !workspace_is_enough(length, smallest) {
            report(info, -8);
            return 0;
        }
        if !asking && !workspace_is_enough(integer_length, smallest_integers) {
            report(info, -10);
            return 0;
        }
        if !integer_work.is_null() {
            integer_work.write_unaligned(integers as i32);
        }
        answer_size(work, best);
        if asking || size == 0 {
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
