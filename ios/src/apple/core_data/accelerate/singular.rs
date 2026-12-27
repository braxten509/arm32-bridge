//! LAPACK's singular value decomposition (`gesvd`, `gesdd`), by one-sided Jacobi rotations.
//!
//! Used by `super::register`. Uses `super::lapack_dense` and `super::samples`.
//!
//! `A = U diag(s) VT`, with the singular values falling.
//!
//! Main parts, in order: the decomposition, completing orthonormal bases, writing the parts asked
//! for, the two entry points, and `register`.

use super::lapack_dense::{asked_size, integer, legal, letter, report, routine, Dense};
use super::samples::Real;
use crate::loader::symbols::Registry;

const MOST_SWEEPS: usize = 60;

struct Parts {
    /// Rows of `A` by `min(rows, columns)`.
    left: Dense,
    values: Vec<f64>,
    /// `columns of A` by `min(rows, columns)`: `V`, not yet transposed.
    right: Dense,
    settled: bool,
}

fn inner(first: &[f64], second: &[f64]) -> f64 {
    first.iter().zip(second).map(|(a, b)| a * b).sum()
}

fn rotate_columns(matrix: &mut Dense, low_index: usize, high_index: usize, cosine: f64, sine: f64) {
    for row in 0..matrix.rows {
        let (one, other) = (matrix[(row, low_index)], matrix[(row, high_index)]);
        matrix[(row, low_index)] = cosine * one - sine * other;
        matrix[(row, high_index)] = sine * one + cosine * other;
    }
}

/// Makes the columns of a tall matrix orthogonal; their lengths are the singular values.
fn decompose_tall(mut work: Dense) -> Parts {
    let count = work.columns;
    let mut right = Dense::identity(count);
    let mut settled = false;
    for _ in 0..MOST_SWEEPS {
        let mut turned = false;
        for low_index in 0..count {
            for high_index in low_index + 1..count {
                let alpha = inner(work.column(low_index), work.column(low_index));
                let beta = inner(work.column(high_index), work.column(high_index));
                let gamma = inner(work.column(low_index), work.column(high_index));
                if gamma.abs() <= 1e-15 * (alpha * beta).sqrt() {
                    continue;
                }
                turned = true;
                let zeta = (beta - alpha) / (2.0 * gamma);
                let tangent = zeta.signum() / (zeta.abs() + zeta.hypot(1.0));
                let cosine = 1.0 / tangent.hypot(1.0);
                let sine = cosine * tangent;
                rotate_columns(&mut work, low_index, high_index, cosine, sine);
                rotate_columns(&mut right, low_index, high_index, cosine, sine);
            }
        }
        if !turned {
            settled = true;
            break;
        }
    }
    let lengths: Vec<f64> = (0..count)
        .map(|step| inner(work.column(step), work.column(step)).sqrt())
        .collect();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&first, &second| lengths[second].total_cmp(&lengths[first]));
    let mut left = Dense::zero(work.rows, count);
    let mut sorted_right = Dense::zero(count, count);
    let mut present = vec![false; count];
    for (place, &step) in order.iter().enumerate() {
        for row in 0..count {
            sorted_right[(row, place)] = right[(row, step)];
        }
        if lengths[step] > 0.0 {
            let mut column: Vec<f64> = (0..work.rows).map(|row| work[(row, step)] / lengths[step]).collect();
            // Re-orthogonalize against accepted columns so tiny nonzero singular values keep their sign.
            for _ in 0..2 {
                for (earlier, &accepted) in present.iter().enumerate().take(place) {
                    if accepted {
                        let share = inner(left.column(earlier), &column);
                        for (value, &other) in column.iter_mut().zip(left.column(earlier)) {
                            *value -= share * other;
                        }
                    }
                }
            }
            let residual = inner(&column, &column).sqrt();
            if residual > 0.5 {
                for (row, value) in column.into_iter().enumerate() {
                    left[(row, place)] = value / residual;
                }
                present[place] = true;
            }
        }
    }
    // Columns of zero singular values still have to be unit vectors at right angles to the rest.
    for place in 0..count {
        if present[place] {
            continue;
        }
        for axis in 0..work.rows {
            let mut candidate = vec![0.0; work.rows];
            candidate[axis] = 1.0;
            for _ in 0..2 {
                for (other_place, &accepted) in present.iter().enumerate() {
                    if accepted {
                        let share = inner(left.column(other_place), &candidate);
                        for (value, &other) in candidate.iter_mut().zip(left.column(other_place)) {
                            *value -= share * other;
                        }
                    }
                }
            }
            let length = inner(&candidate, &candidate).sqrt();
            if length > 0.5 / (work.rows as f64).sqrt() {
                for (row, value) in candidate.into_iter().enumerate() {
                    left[(row, place)] = value / length;
                }
                present[place] = true;
                break;
            }
        }
    }
    Parts {
        left,
        values: order.iter().map(|&step| lengths[step]).collect(),
        right: sorted_right,
        settled,
    }
}

fn decompose(matrix: Dense) -> Parts {
    if matrix.rows >= matrix.columns {
        return decompose_tall(matrix);
    }
    let parts = decompose_tall(matrix.transposed());
    Parts {
        left: parts.right,
        values: parts.values,
        right: parts.left,
        settled: parts.settled,
    }
}

/// The first `kept` columns of `basis`, filled up with orthonormal vectors to `total` columns.
fn completed(basis: &Dense, kept: usize, total: usize) -> Dense {
    let rows = basis.rows;
    let mut result = Dense::zero(rows, total);
    result.values[..kept * rows].copy_from_slice(&basis.values[..kept * rows]);
    let mut filled = kept;
    for axis in 0..rows {
        if filled == total {
            break;
        }
        let mut candidate = vec![0.0; rows];
        candidate[axis] = 1.0;
        // Twice, so rounding does not leave it leaning.
        for _ in 0..2 {
            for step in 0..filled {
                let share = inner(result.column(step), &candidate);
                for (value, &other) in candidate.iter_mut().zip(result.column(step)) {
                    *value -= share * other;
                }
            }
        }
        let length = inner(&candidate, &candidate).sqrt();
        // Some axis always keeps at least this much of itself outside the span.
        if length > 0.5 / (rows as f64).sqrt() {
            for (row, value) in candidate.into_iter().enumerate() {
                result[(row, filled)] = value / length;
            }
            filled += 1;
        }
    }
    result
}

/// Which columns of `U` (or rows of `VT`) a job letter asks for, and where they go.
struct Wanted<T> {
    /// How many vectors: all of them, the leading ones, or none.
    count: usize,
    target: *mut T,
    leading: usize,
}

/// Writes `U` as columns and `V` as the rows of `VT`.
unsafe fn write_parts<T: Real>(parts: &Parts, values: *mut T, left: Wanted<T>, right: Wanted<T>) {
    for (index, &value) in parts.values.iter().enumerate() {
        values.add(index).write_unaligned(T::from_double(value));
    }
    if left.count > 0 {
        let full = completed(&parts.left, parts.left.columns.min(left.count), left.count);
        full.write(left.target, left.leading);
    }
    if right.count > 0 {
        let full = completed(&parts.right, parts.right.columns.min(right.count), right.count);
        full.transposed().write(right.target, right.leading);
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
        if !legal(info, &tests) || asked_size(work, lwork, 5 * rows.max(columns).max(1) as usize) || size == 0 {
            return 0;
        }
        let (rows, columns, leading) = (rows as usize, columns as usize, leading as usize);
        let parts = decompose(Dense::read(matrix, leading, rows, columns));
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
        if !legal(info, &tests) || asked_size(work, lwork, best) || size == 0 {
            return 0;
        }
        let (rows, columns, leading) = (rows as usize, columns as usize, leading as usize);
        let (left_leading, right_leading) = (left_leading as usize, right_leading as usize);
        let parts = decompose(Dense::read(matrix, leading, rows, columns));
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
