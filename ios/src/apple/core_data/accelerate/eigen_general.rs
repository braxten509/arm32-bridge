//! LAPACK's nonsymmetric eigenvalue problem `geev`: the call.
//!
//! Used by `super::register`. Uses `super::hessenberg_steps`, `super::schur_vectors`,
//! `super::reflections`, `super::lapack_dense` and `super::samples`.
//!
//! Complex pairs are written back in LAPACK's real layout: real parts in one column, imaginary in
//! the next.
//!
//! Main parts, in order: the `geev` entry point and `register`.

use super::hessenberg_steps::schur_steps;
use super::lapack_dense::{integer, legal, letter, report, routine, workspace_ends_call, Dense};
use super::reflections::Precision;
use super::samples::Real;
use super::schur_vectors::eigenvector;
use crate::loader::symbols::Registry;

extern "C" fn general_eigen<T: Real>(
    jobvl: *const u8,
    jobvr: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    real_parts: *mut T,
    imaginary_parts: *mut T,
    left: *mut T,
    ldvl: *const i32,
    right: *mut T,
    ldvr: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (want_left, want_right) = (letter(jobvl), letter(jobvr));
        let (size, leading) = (integer(width), integer(lda));
        let (left_leading, right_leading) = (integer(ldvl), integer(ldvr));
        let tests = [
            (1, matches!(want_left, b'N' | b'V')),
            (2, matches!(want_right, b'N' | b'V')),
            (3, size >= 0),
            (5, leading >= size.max(1)),
            (9, left_leading >= 1 && (want_left == b'N' || left_leading >= size)),
            (11, right_leading >= 1 && (want_right == b'N' || right_leading >= size)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let vectors = want_left == b'V' || want_right == b'V';
        let smallest = if vectors { 4 } else { 3 } * size as usize;
        if workspace_ends_call(work, lwork, info, 13, smallest, 4 * size.max(1) as usize) || size == 0 {
            return 0;
        }
        let size = size as usize;
        let source = Dense::read(matrix, leading as usize, size, size);
        let precision = Precision::of::<T>();
        let scale = source
            .values
            .iter()
            .fold(0.0f64, |largest, value| largest.max(value.abs()));
        let smallest = (scale * precision.ulp).max(precision.smallest);
        let schur = schur_steps(source, precision);
        report(info, schur.unsettled as i32);
        if schur.unsettled != 0 {
            return 0;
        }
        for (place, &(real, imaginary)) in schur.values.iter().enumerate() {
            real_parts.add(place).write_unaligned(T::from_double(real));
            imaginary_parts.add(place).write_unaligned(T::from_double(imaginary));
            // The second of a pair was written with the first.
            if imaginary < 0.0 {
                continue;
            }
            for (wanted, is_left, output, output_leading) in [
                (want_left, true, left, left_leading),
                (want_right, false, right, right_leading),
            ] {
                if wanted != b'V' {
                    continue;
                }
                let vector = eigenvector(&schur, place, is_left, smallest);
                let column = output.add(place * output_leading as usize);
                for (row, part) in vector.iter().enumerate() {
                    column.add(row).write_unaligned(T::from_double(part.real));
                    if imaginary > 0.0 {
                        column
                            .add(output_leading as usize + row)
                            .write_unaligned(T::from_double(part.imaginary));
                    }
                }
            }
        }
    }
    0
}

/// Registers `sgeev` and `dgeev`.
pub(super) fn register(registry: &mut Registry) {
    routine(registry, "sgeev", general_eigen::<f32> as usize);
    routine(registry, "dgeev", general_eigen::<f64> as usize);
}
