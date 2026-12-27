//! LAPACK's QR factoring, the orthogonal factor, and least squares or minimum norm solutions.
//!
//! Used by `super::register`; `super::singular` completes bases with the reflectors. Uses
//! `super::lapack_dense` and `super::samples`.
//!
//! Reflectors are stored as LAPACK does: `H = I - tau v v^T`, with `v`'s leading 1 not stored.
//!
//! Main parts, in order: the Householder factoring and applying, `geqrf`, `orgqr` and `ormqr`,
//! `gels`, and `register`.

use super::lapack_dense::{integer, legal, letter, report, routine, workspace_ends_call, Dense};
use super::samples::Real;
use crate::loader::symbols::Registry;

const BLOCK: usize = 64;

/// Householder QR in place: `R` on and above the diagonal, the reflectors below; answers the taus.
pub(super) fn factor_orthogonal(matrix: &mut Dense) -> Vec<f64> {
    let steps = matrix.rows.min(matrix.columns);
    let mut scales = Vec::with_capacity(steps);
    for step in 0..steps {
        let head = matrix[(step, step)];
        let below = (step + 1..matrix.rows).fold(0.0f64, |norm, row| norm.hypot(matrix[(row, step)]));
        if below == 0.0 {
            scales.push(0.0);
            continue;
        }
        let diagonal = -head.hypot(below).copysign(head);
        let scale = (diagonal - head) / diagonal;
        for row in step + 1..matrix.rows {
            matrix[(row, step)] /= head - diagonal;
        }
        matrix[(step, step)] = diagonal;
        scales.push(scale);
        for column in step + 1..matrix.columns {
            reflect(matrix, step, scale, column, None);
        }
    }
    scales
}

/// Applies reflector `k` of `factors` to one column, of another matrix when given.
fn reflect(factors: &mut Dense, step: usize, scale: f64, column: usize, other: Option<&mut Dense>) {
    let rows = factors.rows;
    let vector: Vec<f64> = (step..rows)
        .map(|row| if row == step { 1.0 } else { factors[(row, step)] })
        .collect();
    let target = match other {
        Some(other) => other,
        None => factors,
    };
    let weight: f64 = scale
        * vector
            .iter()
            .enumerate()
            .map(|(i, &v)| v * target[(step + i, column)])
            .sum::<f64>();
    for (i, &value) in vector.iter().enumerate() {
        target[(step + i, column)] -= weight * value;
    }
}

/// `target = Q^T target` when `transposed`, else `Q target`, for the reflectors in `factors`.
pub(super) fn apply_orthogonal(factors: &Dense, scales: &[f64], target: &mut Dense, transposed: bool) {
    let mut factors = factors.clone();
    let order: Vec<usize> = if transposed {
        (0..scales.len()).collect()
    } else {
        (0..scales.len()).rev().collect()
    };
    for step in order {
        if scales[step] == 0.0 {
            continue;
        }
        for column in 0..target.columns {
            reflect(&mut factors, step, scales[step], column, Some(target));
        }
    }
}

extern "C" fn orthogonal_factor<T: Real>(
    height: *const i32,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    scales: *mut T,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (rows, columns, leading) = (integer(height), integer(width), integer(lda));
        if !legal(info, &[(1, rows >= 0), (2, columns >= 0), (4, leading >= rows.max(1))]) {
            return 0;
        }
        let best = columns as usize * BLOCK;
        if workspace_ends_call(work, lwork, info, 7, columns as usize, best) {
            return 0;
        }
        let mut dense = Dense::read(matrix, leading as usize, rows as usize, columns as usize);
        let found = factor_orthogonal(&mut dense);
        dense.write(matrix, leading as usize);
        for (index, scale) in found.into_iter().enumerate() {
            scales.add(index).write_unaligned(T::from_double(scale));
        }
    }
    0
}

unsafe fn read_scales<T: Real>(scales: *const T, count: usize) -> Vec<f64> {
    (0..count)
        .map(|index| scales.add(index).read_unaligned().double())
        .collect()
}

/// Writes out the first `n` columns of `Q`.
extern "C" fn orthogonal_build<T: Real>(
    height: *const i32,
    width: *const i32,
    reflectors: *const i32,
    matrix: *mut T,
    lda: *const i32,
    scales: *const T,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (rows, columns, count, leading) = (integer(height), integer(width), integer(reflectors), integer(lda));
        let tests = [
            (1, rows >= 0),
            (2, columns >= 0 && columns <= rows),
            (3, count >= 0 && count <= columns),
            (5, leading >= rows.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let best = columns as usize * BLOCK;
        if workspace_ends_call(work, lwork, info, 8, columns as usize, best) {
            return 0;
        }
        let (rows, columns) = (rows as usize, columns as usize);
        let factors = Dense::read(matrix, leading as usize, rows, columns);
        let mut result = Dense::zero(rows, columns);
        for index in 0..columns {
            result[(index, index)] = 1.0;
        }
        apply_orthogonal(&factors, &read_scales(scales, count as usize), &mut result, false);
        result.write(matrix, leading as usize);
    }
    0
}

/// `C = op(Q) C` or `C op(Q)`.
extern "C" fn orthogonal_apply<T: Real>(
    side: *const u8,
    trans: *const u8,
    height: *const i32,
    width: *const i32,
    reflectors: *const i32,
    matrix: *const T,
    lda: *const i32,
    scales: *const T,
    target: *mut T,
    ldc: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (side, kind) = (letter(side), letter(trans));
        let (rows, columns, count) = (integer(height), integer(width), integer(reflectors));
        let (leading, target_leading) = (integer(lda), integer(ldc));
        let order = if side == b'L' { rows } else { columns };
        let tests = [
            (1, matches!(side, b'L' | b'R')),
            (2, matches!(kind, b'N' | b'T')),
            (3, rows >= 0),
            (4, columns >= 0),
            (5, count >= 0 && count <= order),
            (7, leading >= order.max(1)),
            (10, target_leading >= rows.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let best = rows.max(columns) as usize * BLOCK;
        let smallest = if side == b'L' { columns } else { rows } as usize;
        if workspace_ends_call(work, lwork, info, 12, smallest, best) || rows == 0 || columns == 0 {
            return 0;
        }
        let factors = Dense::read(matrix, leading as usize, order as usize, count as usize);
        let scales = read_scales(scales, count as usize);
        let mut values = Dense::read(target, target_leading as usize, rows as usize, columns as usize);
        if side == b'L' {
            apply_orthogonal(&factors, &scales, &mut values, kind == b'T');
        } else {
            // C op(Q) = (op(Q)^T C^T)^T.
            let mut turned = values.transposed();
            apply_orthogonal(&factors, &scales, &mut turned, kind != b'T');
            values = turned.transposed();
        }
        values.write(target, target_leading as usize);
    }
    0
}

/// Least squares for tall systems, minimum norm for wide ones.
extern "C" fn least_squares<T: Real>(
    trans: *const u8,
    height: *const i32,
    width: *const i32,
    nrhs: *const i32,
    matrix: *mut T,
    lda: *const i32,
    right: *mut T,
    ldb: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let kind = letter(trans);
        let (rows, columns, count) = (integer(height), integer(width), integer(nrhs));
        let (leading, right_leading) = (integer(lda), integer(ldb));
        let tests = [
            (1, matches!(kind, b'N' | b'T')),
            (2, rows >= 0),
            (3, columns >= 0),
            (4, count >= 0),
            (6, leading >= rows.max(1)),
            (8, right_leading >= rows.max(columns).max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let smallest = (rows.min(columns) + count.max(rows.min(columns))) as usize;
        if workspace_ends_call(work, lwork, info, 10, smallest, smallest * BLOCK) {
            return 0;
        }
        let (rows, columns, count) = (rows as usize, columns as usize, count as usize);
        let original = Dense::read(matrix, leading as usize, rows, columns);
        let system = if kind == b'N' { original } else { original.transposed() };
        let (height, width) = (system.rows, system.columns);
        let tall = height >= width;
        let mut factors = if tall { system } else { system.transposed() };
        let scales = factor_orthogonal(&mut factors);
        // The factored matrix goes back in the caller's shape: QR, or LQ as the transposed QR.
        let back = if (kind == b'N') == tall {
            factors.clone()
        } else {
            factors.transposed()
        };
        back.write(matrix, leading as usize);
        let size = factors.columns;
        if let Some(zero) = (0..size).find(|&step| factors[(step, step)] == 0.0) {
            report(info, zero as i32 + 1);
            return 0;
        }
        let mut solution = Dense::read(right, right_leading as usize, height.max(width), count);
        if tall {
            apply_orthogonal(&factors, &scales, &mut solution, true);
            for column in 0..count {
                for row in (0..size).rev() {
                    for step in row + 1..size {
                        solution[(row, column)] -= factors[(row, step)] * solution[(step, column)];
                    }
                    solution[(row, column)] /= factors[(row, row)];
                }
            }
        } else {
            for column in 0..count {
                for row in 0..size {
                    for step in 0..row {
                        solution[(row, column)] -= factors[(step, row)] * solution[(step, column)];
                    }
                    solution[(row, column)] /= factors[(row, row)];
                }
                for row in size..width {
                    solution[(row, column)] = 0.0;
                }
            }
            apply_orthogonal(&factors, &scales, &mut solution, false);
        }
        solution.write(right, right_leading as usize);
    }
    0
}

/// Registers the orthogonal factoring routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($($letter:literal => $kind:ty),*) => {$(
            routine(registry, concat!($letter, "geqrf"), orthogonal_factor::<$kind> as usize);
            routine(registry, concat!($letter, "orgqr"), orthogonal_build::<$kind> as usize);
            routine(registry, concat!($letter, "ormqr"), orthogonal_apply::<$kind> as usize);
            routine(registry, concat!($letter, "gels"), least_squares::<$kind> as usize);
        )*};
    }
    precision!("s" => f32, "d" => f64);
}
