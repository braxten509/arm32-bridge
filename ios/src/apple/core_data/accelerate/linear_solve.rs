//! LAPACK's square systems: LU and Cholesky factoring, solving and inverting.
//!
//! Used by `super::register`. Uses `super::lapack_dense` and `super::samples`.
//!
//! Main parts, in order: the factorings on `Dense`, the LU routines, the Cholesky routines, the
//! triangular solve, and `register`.

use super::lapack_dense::{integer, legal, letter, report, routine, workspace_ends_call, Dense};
use super::samples::Real;
use crate::loader::symbols::Registry;

/// LU with row pivoting in place; answers the pivot rows (from 1) and the first zero pivot (or 0).
fn factor_pivoting(matrix: &mut Dense) -> (Vec<i32>, i32) {
    let steps = matrix.rows.min(matrix.columns);
    let mut pivots = Vec::with_capacity(steps);
    let mut singular = 0;
    for step in 0..steps {
        let pivot = (step..matrix.rows)
            .max_by(|&first, &second| matrix[(first, step)].abs().total_cmp(&matrix[(second, step)].abs()))
            .unwrap_or(step);
        pivots.push(pivot as i32 + 1);
        if matrix[(pivot, step)] == 0.0 {
            if singular == 0 {
                singular = step as i32 + 1;
            }
            continue;
        }
        matrix.swap_rows(step, pivot);
        for row in step + 1..matrix.rows {
            matrix[(row, step)] /= matrix[(step, step)];
        }
        for column in step + 1..matrix.columns {
            let top = matrix[(step, column)];
            for row in step + 1..matrix.rows {
                matrix[(row, column)] -= matrix[(row, step)] * top;
            }
        }
    }
    (pivots, singular)
}

/// Solves with an LU factoring; `transposed` solves `A^T X = B`.
fn solve_pivoted(factors: &Dense, pivots: &[i32], right: &mut Dense, transposed: bool) {
    let size = factors.rows;
    if !transposed {
        for (row, &pivot) in pivots.iter().enumerate() {
            right.swap_rows(row, (pivot as usize - 1).min(size - 1));
        }
        for column in 0..right.columns {
            for row in 0..size {
                for step in 0..row {
                    right[(row, column)] -= factors[(row, step)] * right[(step, column)];
                }
            }
            for row in (0..size).rev() {
                for step in row + 1..size {
                    right[(row, column)] -= factors[(row, step)] * right[(step, column)];
                }
                right[(row, column)] /= factors[(row, row)];
            }
        }
    } else {
        for column in 0..right.columns {
            for row in 0..size {
                for step in 0..row {
                    right[(row, column)] -= factors[(step, row)] * right[(step, column)];
                }
                right[(row, column)] /= factors[(row, row)];
            }
            for row in (0..size).rev() {
                for step in row + 1..size {
                    right[(row, column)] -= factors[(step, row)] * right[(step, column)];
                }
            }
        }
        for (row, &pivot) in pivots.iter().enumerate().rev() {
            right.swap_rows(row, (pivot as usize - 1).min(size - 1));
        }
    }
}

/// Cholesky into the lower triangle of `matrix`, which holds the symmetric input there.
///
/// Answers 0, or the size of the first leading block that is not positive.
fn factor_positive(matrix: &mut Dense) -> i32 {
    let size = matrix.rows;
    for step in 0..size {
        let diagonal = matrix[(step, step)] - (0..step).map(|j| matrix[(step, j)] * matrix[(step, j)]).sum::<f64>();
        if diagonal <= 0.0 || diagonal.is_nan() {
            matrix[(step, step)] = diagonal;
            return step as i32 + 1;
        }
        matrix[(step, step)] = diagonal.sqrt();
        for row in step + 1..size {
            let sum: f64 = (0..step).map(|j| matrix[(row, j)] * matrix[(step, j)]).sum();
            matrix[(row, step)] = (matrix[(row, step)] - sum) / matrix[(step, step)];
        }
    }
    0
}

/// Solves `L L^T X = B` with a lower Cholesky factor.
fn solve_positive(factor: &Dense, right: &mut Dense) {
    let size = factor.rows;
    for column in 0..right.columns {
        for row in 0..size {
            for step in 0..row {
                right[(row, column)] -= factor[(row, step)] * right[(step, column)];
            }
            right[(row, column)] /= factor[(row, row)];
        }
        for row in (0..size).rev() {
            for step in row + 1..size {
                right[(row, column)] -= factor[(step, row)] * right[(step, column)];
            }
            right[(row, column)] /= factor[(row, row)];
        }
    }
}

/// Reads the named triangle of a symmetric matrix as a lower one.
unsafe fn read_lower<T: Real>(matrix: *const T, leading: usize, size: usize, upper: bool) -> Dense {
    let full = Dense::read(matrix, leading, size, size);
    if upper {
        full.transposed()
    } else {
        full
    }
}

/// Writes only the named triangle back, from a lower-triangle result.
unsafe fn write_triangle<T: Real>(lower: &Dense, matrix: *mut T, leading: usize, upper: bool) {
    for column in 0..lower.columns {
        for row in column..lower.rows {
            let (row_place, column_place) = if upper { (column, row) } else { (row, column) };
            matrix
                .add(column_place * leading + row_place)
                .write_unaligned(T::from_double(lower[(row, column)]));
        }
    }
}

extern "C" fn lu_factor<T: Real>(
    height: *const i32,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    pivots: *mut i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (rows, columns, leading) = (integer(height), integer(width), integer(lda));
        if !legal(info, &[(1, rows >= 0), (2, columns >= 0), (4, leading >= rows.max(1))]) {
            return 0;
        }
        let mut dense = Dense::read(matrix, leading as usize, rows as usize, columns as usize);
        let (found, singular) = factor_pivoting(&mut dense);
        dense.write(matrix, leading as usize);
        std::ptr::copy_nonoverlapping(found.as_ptr(), pivots, found.len());
        report(info, singular);
    }
    0
}

extern "C" fn lu_solve<T: Real>(
    trans: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *const T,
    lda: *const i32,
    pivots: *const i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (kind, size, count) = (letter(trans), integer(width), integer(nrhs));
        let (leading, right_leading) = (integer(lda), integer(ldb));
        let tests = [
            (1, matches!(kind, b'N' | b'T' | b'C')),
            (2, size >= 0),
            (3, count >= 0),
            (5, leading >= size.max(1)),
            (8, right_leading >= size.max(1)),
        ];
        if !legal(info, &tests) || size == 0 || count == 0 {
            return 0;
        }
        let factors = Dense::read(matrix, leading as usize, size as usize, size as usize);
        let pivots = std::slice::from_raw_parts(pivots, size as usize);
        let mut solution = Dense::read(right, right_leading as usize, size as usize, count as usize);
        solve_pivoted(&factors, pivots, &mut solution, kind != b'N');
        solution.write(right, right_leading as usize);
    }
    0
}

extern "C" fn lu_inverse<T: Real>(
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    pivots: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (size, leading) = (integer(width), integer(lda));
        if !legal(info, &[(1, size >= 0), (3, leading >= size.max(1))]) {
            return 0;
        }
        let best = size as usize * BLOCK;
        if workspace_ends_call(work, lwork, info, 6, size as usize, best) || size == 0 {
            return 0;
        }
        let factors = Dense::read(matrix, leading as usize, size as usize, size as usize);
        if let Some(zero) = (0..size as usize).find(|&step| factors[(step, step)] == 0.0) {
            report(info, zero as i32 + 1);
            return 0;
        }
        let pivots = std::slice::from_raw_parts(pivots, size as usize);
        let mut inverse = Dense::identity(size as usize);
        solve_pivoted(&factors, pivots, &mut inverse, false);
        inverse.write(matrix, leading as usize);
    }
    0
}

/// The workspace size per row the blocked routines are told to use.
const BLOCK: usize = 64;

extern "C" fn general_solve<T: Real>(
    width: *const i32,
    nrhs: *const i32,
    matrix: *mut T,
    lda: *const i32,
    pivots: *mut i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (size, count, leading, right_leading) = (integer(width), integer(nrhs), integer(lda), integer(ldb));
        let tests = [
            (1, size >= 0),
            (2, count >= 0),
            (4, leading >= size.max(1)),
            (7, right_leading >= size.max(1)),
        ];
        if !legal(info, &tests) || size == 0 {
            return 0;
        }
        let mut factors = Dense::read(matrix, leading as usize, size as usize, size as usize);
        let (found, singular) = factor_pivoting(&mut factors);
        factors.write(matrix, leading as usize);
        std::ptr::copy_nonoverlapping(found.as_ptr(), pivots, found.len());
        report(info, singular);
        if singular == 0 {
            let mut solution = Dense::read(right, right_leading as usize, size as usize, count as usize);
            solve_pivoted(&factors, &found, &mut solution, false);
            solution.write(right, right_leading as usize);
        }
    }
    0
}

extern "C" fn positive_factor<T: Real>(
    uplo: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, size, leading) = (letter(uplo), integer(width), integer(lda));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, size >= 0),
            (4, leading >= size.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let upper = triangle == b'U';
        let mut factor = read_lower(matrix, leading as usize, size as usize, upper);
        report(info, factor_positive(&mut factor));
        write_triangle(&factor, matrix, leading as usize, upper);
    }
    0
}

/// `potrs` and `posv` (which factors first).
unsafe fn positive_system<T: Real>(
    factor_first: bool,
    uplo: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *mut T,
    lda: *const i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) {
    let (triangle, size, count) = (letter(uplo), integer(width), integer(nrhs));
    let (leading, right_leading) = (integer(lda), integer(ldb));
    let tests = [
        (1, matches!(triangle, b'U' | b'L')),
        (2, size >= 0),
        (3, count >= 0),
        (5, leading >= size.max(1)),
        (7, right_leading >= size.max(1)),
    ];
    if !legal(info, &tests) || size == 0 {
        return;
    }
    let upper = triangle == b'U';
    let mut factor = read_lower(matrix, leading as usize, size as usize, upper);
    if factor_first {
        let status = factor_positive(&mut factor);
        write_triangle(&factor, matrix, leading as usize, upper);
        report(info, status);
        if status != 0 {
            return;
        }
    }
    let mut solution = Dense::read(right, right_leading as usize, size as usize, count as usize);
    solve_positive(&factor, &mut solution);
    solution.write(right, right_leading as usize);
}

extern "C" fn positive_solve<T: Real, const FACTOR: bool>(
    uplo: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *mut T,
    lda: *const i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe { positive_system(FACTOR, uplo, width, nrhs, matrix, lda, right, ldb, info) };
    0
}

extern "C" fn positive_inverse<T: Real>(
    uplo: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, size, leading) = (letter(uplo), integer(width), integer(lda));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, size >= 0),
            (4, leading >= size.max(1)),
        ];
        if !legal(info, &tests) || size == 0 {
            return 0;
        }
        let upper = triangle == b'U';
        let factor = read_lower(matrix, leading as usize, size as usize, upper);
        if let Some(zero) = (0..size as usize).find(|&step| factor[(step, step)] == 0.0) {
            report(info, zero as i32 + 1);
            return 0;
        }
        let mut inverse = Dense::identity(size as usize);
        solve_positive(&factor, &mut inverse);
        write_triangle(&inverse, matrix, leading as usize, upper);
    }
    0
}

extern "C" fn triangular_solve<T: Real>(
    uplo: *const u8,
    trans: *const u8,
    diag: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *const T,
    lda: *const i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, kind, unit) = (letter(uplo), letter(trans), letter(diag) == b'U');
        let (size, count, leading, right_leading) = (integer(width), integer(nrhs), integer(lda), integer(ldb));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, matches!(kind, b'N' | b'T' | b'C')),
            (4, size >= 0),
            (5, count >= 0),
            (7, leading >= size.max(1)),
            (9, right_leading >= size.max(1)),
        ];
        if !legal(info, &tests) || size == 0 {
            return 0;
        }
        let size = size as usize;
        let mut system = Dense::read(matrix, leading as usize, size, size);
        if kind != b'N' {
            system = system.transposed();
        }
        if !unit {
            if let Some(zero) = (0..size).find(|&step| system[(step, step)] == 0.0) {
                report(info, zero as i32 + 1);
                return 0;
            }
        }
        let lower = (triangle == b'L') == (kind == b'N');
        let mut solution = Dense::read(right, right_leading as usize, size, count as usize);
        for column in 0..solution.columns {
            for place in 0..size {
                let row = if lower { place } else { size - 1 - place };
                let solved = if lower { 0..row } else { row + 1..size };
                for step in solved {
                    solution[(row, column)] -= system[(row, step)] * solution[(step, column)];
                }
                if !unit {
                    solution[(row, column)] /= system[(row, row)];
                }
            }
        }
        solution.write(right, right_leading as usize);
    }
    0
}

/// Registers the square system routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($($letter:literal => $kind:ty),*) => {$(
            routine(registry, concat!($letter, "getrf"), lu_factor::<$kind> as usize);
            routine(registry, concat!($letter, "getrs"), lu_solve::<$kind> as usize);
            routine(registry, concat!($letter, "getri"), lu_inverse::<$kind> as usize);
            routine(registry, concat!($letter, "gesv"), general_solve::<$kind> as usize);
            routine(registry, concat!($letter, "potrf"), positive_factor::<$kind> as usize);
            routine(registry, concat!($letter, "potrs"), positive_solve::<$kind, false> as usize);
            routine(registry, concat!($letter, "posv"), positive_solve::<$kind, true> as usize);
            routine(registry, concat!($letter, "potri"), positive_inverse::<$kind> as usize);
            routine(registry, concat!($letter, "trtrs"), triangular_solve::<$kind> as usize);
        )*};
    }
    precision!("s" => f32, "d" => f64);
}
