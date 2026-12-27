//! LAPACK's singular value decomposition (`gesvd`, `gesdd`): the calls.
//!
//! Used by `super::register`. Uses `super::bidiagonal_steps`, `super::reflections`,
//! `super::lapack_dense` and `super::samples`.
//!
//! `A = U diag(s) VT`, with the singular values falling and the vectors signed as LAPACK signs them.
//!
//! Main parts, in order: writing the parts asked for, the two entry points, and `register`.

use super::bidiagonal_steps::{singular_steps, Decomposition};
use super::lapack_dense::{integer, legal, letter, report, routine, workspace_ends_call, Dense};
use super::reflections::Precision;
use super::samples::Real;
use crate::loader::symbols::Registry;

/// Which columns of `U` (or rows of `VT`) a job letter asks for, and where they go.
struct Wanted<T> {
    /// How many vectors: all of them, the leading ones, or none.
    count: usize,
    target: *mut T,
    leading: usize,
}

/// Writes the leading columns of `U` and the leading rows of `VT`.
unsafe fn write_parts<T: Real>(parts: &Decomposition, values: *mut T, left: Wanted<T>, right: Wanted<T>) {
    for (index, &value) in parts.values.iter().enumerate() {
        values.add(index).write_unaligned(T::from_double(value));
    }
    for column in 0..left.count {
        for row in 0..parts.left.rows {
            let place = left.target.add(column * left.leading + row);
            place.write_unaligned(T::from_double(parts.left[(row, column)]));
        }
    }
    for row in 0..right.count {
        for column in 0..parts.right.columns {
            let place = right.target.add(column * right.leading + row);
            place.write_unaligned(T::from_double(parts.right[(row, column)]));
        }
    }
}

extern "C" fn decomposition<T: Real>(
    jobu: *const u8,
    jobvt: *const u8,
    height: *const i32,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    values: *mut T,
    left: *mut T,
    ldu: *const i32,
    right: *mut T,
    ldvt: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (left_job, right_job) = (letter(jobu), letter(jobvt));
        let (rows, columns, leading) = (integer(height), integer(width), integer(lda));
        let (left_leading, right_leading) = (integer(ldu), integer(ldvt));
        let jobs = |job: u8| matches!(job, b'A' | b'S' | b'O' | b'N');
        let tests = [
            (1, jobs(left_job)),
            (2, jobs(right_job) && !(left_job == b'O' && right_job == b'O')),
            (3, rows >= 0),
            (4, columns >= 0),
            (6, leading >= rows.max(1)),
            (
                9,
                left_leading >= 1 && (!matches!(left_job, b'A' | b'S') || left_leading >= rows.max(1)),
            ),
            (
                11,
                right_leading >= 1
                    && (right_job != b'A' || right_leading >= columns.max(1))
                    && (right_job != b'S' || right_leading >= rows.min(columns).max(1)),
            ),
        ];
        let size = rows.min(columns).max(0) as usize;
        if !legal(info, &tests) {
            return 0;
        }
        let longest = rows.max(columns) as usize;
        let smallest = if size == 0 {
            1
        } else {
            (3 * size + longest).max(5 * size)
        };
        if workspace_ends_call(work, lwork, info, 13, smallest, 5 * longest.max(1)) || size == 0 {
            return 0;
        }
        let (rows, columns, leading) = (rows as usize, columns as usize, leading as usize);
        let parts = singular_steps(Dense::read(matrix, leading, rows, columns), Precision::of::<T>());
        report(info, i32::from(!parts.settled));
        let wanted = |job: u8, whole: usize, target: *mut T, target_leading: i32| match job {
            b'A' => Wanted {
                count: whole,
                target,
                leading: target_leading as usize,
            },
            b'S' => Wanted {
                count: size,
                target,
                leading: target_leading as usize,
            },
            b'O' => Wanted {
                count: size,
                target: matrix,
                leading,
            },
            _ => Wanted {
                count: 0,
                target,
                leading: 1,
            },
        };
        write_parts(
            &parts,
            values,
            wanted(left_job, rows, left, left_leading),
            wanted(right_job, columns, right, right_leading),
        );
    }
    0
}

/// The divide and conquer interface.
extern "C" fn decomposition_divided<T: Real>(
    jobz: *const u8,
    height: *const i32,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    values: *mut T,
    left: *mut T,
    ldu: *const i32,
    right: *mut T,
    ldvt: *const i32,
    work: *mut T,
    lwork: *const i32,
    _integer_work: *mut i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let job = letter(jobz);
        let (rows, columns, leading) = (integer(height), integer(width), integer(lda));
        let (left_leading, right_leading) = (integer(ldu), integer(ldvt));
        let tests = [
            (1, matches!(job, b'A' | b'S' | b'O' | b'N')),
            (2, rows >= 0),
            (3, columns >= 0),
            (5, leading >= rows.max(1)),
            (
                8,
                left_leading >= 1
                    && (!(matches!(job, b'A' | b'S') || (job == b'O' && rows < columns))
                        || left_leading >= rows.max(1)),
            ),
            (
                10,
                right_leading >= 1
                    && (!(job == b'A' || (job == b'O' && rows >= columns)) || right_leading >= columns.max(1))
                    && (job != b'S' || right_leading >= rows.min(columns).max(1)),
            ),
        ];
        let (size, longest) = (rows.min(columns).max(0) as usize, rows.max(columns).max(1) as usize);
        let best = 4 * size * size + 7 * size + longest;
        if !legal(info, &tests) {
            return 0;
        }
        // LAPACK's smallest length here differs between its versions, so only an empty one is refused.
        if workspace_ends_call(work, lwork, info, 12, 1, best) || size == 0 {
            return 0;
        }
        let (rows, columns, leading) = (rows as usize, columns as usize, leading as usize);
        let (left_leading, right_leading) = (left_leading as usize, right_leading as usize);
        let parts = singular_steps(Dense::read(matrix, leading, rows, columns), Precision::of::<T>());
        report(info, i32::from(!parts.settled));
        let tall = rows >= columns;
        let (left_wanted, right_wanted) = match job {
            b'A' => ((rows, left, left_leading), (columns, right, right_leading)),
            b'S' => ((size, left, left_leading), (size, right, right_leading)),
            b'O' if tall => ((size, matrix, leading), (columns, right, right_leading)),
            b'O' => ((rows, left, left_leading), (size, matrix, leading)),
            _ => ((0, left, 1), (0, right, 1)),
        };
        let pack = |(count, target, leading): (usize, *mut T, usize)| Wanted { count, target, leading };
        write_parts(&parts, values, pack(left_wanted), pack(right_wanted));
    }
    0
}

/// Registers the singular value routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($($letter:literal => $kind:ty),*) => {$(
            routine(registry, concat!($letter, "gesvd"), decomposition::<$kind> as usize);
            routine(registry, concat!($letter, "gesdd"), decomposition_divided::<$kind> as usize);
        )*};
    }
    precision!("s" => f32, "d" => f64);
}
