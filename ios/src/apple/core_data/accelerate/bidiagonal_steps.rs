//! Singular value decomposition the way LAPACK's `gesvd` finds it, so singular vectors get its signs.
//!
//! Used by `super::singular`. Uses `super::bidiagonal_sweeps`, `super::reflections` and
//! `super::lapack_dense`.
//!
//! A much taller (or wider) matrix first becomes square by QR (or LQ) reflections. The square or
//! nearly square matrix becomes bidiagonal (`gebrd`), and `bdsqr` finishes it.
//!
//! Main parts, in order: the triangular factor of a tall or wide matrix, the two bidiagonal forms,
//! and `singular_steps`.

use super::bidiagonal_sweeps::diagonalize;
use super::lapack_dense::Dense;
use super::reflections::{reflect_columns, reflect_rows, reflection, rotation, turn_columns, Precision};

/// How many times longer than wide a matrix is before LAPACK triangularizes it first.
const TRIANGULAR_FIRST: f64 = 1.6;

/// `A = left * diag(values) * right`, with full square `left` and `right` (`U` and `VT`).
pub(super) struct Decomposition {
    pub(super) left: Dense,
    pub(super) values: Vec<f64>,
    pub(super) right: Dense,
    pub(super) settled: bool,
}

/// `matrix = orthogonal * result`, with `result` upper triangular.
fn triangular_below(mut matrix: Dense) -> (Dense, Dense) {
    let rows = matrix.rows;
    let mut orthogonal = Dense::identity(rows);
    for step in 0..matrix.columns.min(rows) {
        let column = matrix.column(step);
        let (beta, tau, vector) = reflection(column[step], &column[step + 1..]);
        let width = matrix.columns;
        reflect_rows(&mut matrix, &vector, tau, step, step + 1..width);
        reflect_columns(&mut orthogonal, &vector, tau, step, 0..rows);
        matrix[(step, step)] = beta;
        for row in step + 1..rows {
            matrix[(row, step)] = 0.0;
        }
    }
    (orthogonal, matrix)
}

/// Upper bidiagonal form of a matrix with at least as many rows as columns.
fn upper_form(mut matrix: Dense) -> (Dense, Vec<f64>, Vec<f64>, Dense) {
    let (rows, columns) = (matrix.rows, matrix.columns);
    let (mut left, mut right) = (Dense::identity(rows), Dense::identity(columns));
    let (mut diagonal, mut off) = (vec![0.0; columns], vec![0.0; columns]);
    for step in 0..columns {
        let column = matrix.column(step);
        let (beta, tau, vector) = reflection(column[step], &column[step + 1..]);
        reflect_rows(&mut matrix, &vector, tau, step, step + 1..columns);
        reflect_columns(&mut left, &vector, tau, step, 0..rows);
        diagonal[step] = beta;
        if step + 1 < columns {
            let tail: Vec<f64> = (step + 2..columns).map(|other| matrix[(step, other)]).collect();
            let (beta, tau, vector) = reflection(matrix[(step, step + 1)], &tail);
            reflect_columns(&mut matrix, &vector, tau, step + 1, step + 1..rows);
            reflect_rows(&mut right, &vector, tau, step + 1, 0..columns);
            off[step] = beta;
        }
    }
    (left, diagonal, off, right)
}

/// A wide matrix becomes lower bidiagonal, then rotations from the left make it upper.
fn wide_form(mut matrix: Dense) -> (Dense, Vec<f64>, Vec<f64>, Dense) {
    let (rows, columns) = (matrix.rows, matrix.columns);
    let (mut left, mut right) = (Dense::identity(rows), Dense::identity(columns));
    let (mut diagonal, mut off) = (vec![0.0; rows], vec![0.0; rows]);
    for step in 0..rows {
        let tail: Vec<f64> = (step + 1..columns).map(|other| matrix[(step, other)]).collect();
        let (beta, tau, vector) = reflection(matrix[(step, step)], &tail);
        reflect_columns(&mut matrix, &vector, tau, step, step + 1..rows);
        reflect_rows(&mut right, &vector, tau, step, 0..columns);
        diagonal[step] = beta;
        if step + 1 < rows {
            let column = matrix.column(step);
            let (beta, tau, vector) = reflection(column[step + 1], &column[step + 2..]);
            reflect_rows(&mut matrix, &vector, tau, step + 1, step + 1..columns);
            reflect_columns(&mut left, &vector, tau, step + 1, 0..rows);
            off[step] = beta;
        }
    }
    for step in 0..rows.saturating_sub(1) {
        let (cosine, sine, length) = rotation(diagonal[step], off[step]);
        diagonal[step] = length;
        off[step] = sine * diagonal[step + 1];
        diagonal[step + 1] *= cosine;
        turn_columns(&mut left, step, step + 1, cosine, sine);
    }
    (left, diagonal, off, right)
}

fn through_bidiagonal(matrix: Dense, precision: Precision) -> Decomposition {
    let (mut left, mut values, mut off, mut right) = if matrix.rows >= matrix.columns {
        upper_form(matrix)
    } else {
        wide_form(matrix)
    };
    let settled = diagonalize(&mut values, &mut off, &mut left, &mut right, precision);
    Decomposition {
        left,
        values,
        right,
        settled,
    }
}

/// `first * second`.
fn product(first: &Dense, second: &Dense) -> Dense {
    let mut result = Dense::zero(first.rows, second.columns);
    for column in 0..second.columns {
        for step in 0..first.columns {
            let factor = second[(step, column)];
            for row in 0..first.rows {
                result[(row, column)] += first[(row, step)] * factor;
            }
        }
    }
    result
}

/// The square `part` in the top left corner of an identity of `size`.
fn widened(part: &Dense, size: usize) -> Dense {
    let mut result = Dense::identity(size);
    for column in 0..part.columns {
        for row in 0..part.rows {
            result[(row, column)] = part[(row, column)];
        }
    }
    result
}

fn corner(matrix: &Dense, size: usize) -> Dense {
    let mut result = Dense::zero(size, size);
    for column in 0..size {
        for row in 0..size {
            result[(row, column)] = matrix[(row, column)];
        }
    }
    result
}

/// The decomposition of a matrix with at least one row and one column, singular values falling.
pub(super) fn singular_steps(matrix: Dense, precision: Precision) -> Decomposition {
    let (rows, columns) = (matrix.rows, matrix.columns);
    let shorter = rows.min(columns);
    let long_enough = (shorter as f64 * TRIANGULAR_FIRST) as usize;
    if rows > columns && rows >= long_enough {
        let (orthogonal, triangle) = triangular_below(matrix);
        let mut parts = through_bidiagonal(corner(&triangle, shorter), precision);
        parts.left = product(&orthogonal, &widened(&parts.left, rows));
        parts
    } else if columns > rows && columns >= long_enough {
        // `A = L Q`, from the triangular factor of the transposed matrix.
        let (orthogonal, triangle) = triangular_below(matrix.transposed());
        let mut parts = through_bidiagonal(corner(&triangle, shorter).transposed(), precision);
        parts.right = product(&widened(&parts.right, columns), &orthogonal.transposed());
        parts
    } else {
        through_bidiagonal(matrix, precision)
    }
}
