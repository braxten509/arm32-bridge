//! Full direct solves with a factorization of Accelerate's Sparse Solvers (`_SparseSolveOpaque`).
//!
//! Used by `super::register` and `super::subfactors`. Uses `super::types`, `super::convert`,
//! `super::factor`, and `super::super::samples::Real`.
//!
//! Main parts, in order: triangular, diagonal and permutation primitives, one vector against the
//! whole factorization, then the entry point.

use super::super::samples::Real;
use super::convert::{dense_dimensions, dense_read, dense_write};
use super::factor::{FactorData, NumericRecord, PivotBlock};
use super::types::{DenseMatrix, SparseOpaqueFactorization, FACTOR_CHOLESKY_ATA};

/// Solves `L y = b` (or `L^T y = b`) for lower-triangular `size x size` matrix `lower`.
pub(super) fn solve_lower(lower: &[f64], size: usize, values: &mut [f64], transposed: bool, unit: bool) {
    if !transposed {
        for row in 0..size {
            let mut sum = values[row];
            for step in 0..row {
                sum -= lower[row + step * size] * values[step];
            }
            values[row] = if unit { sum } else { sum / lower[row + row * size] };
        }
    } else {
        for row in (0..size).rev() {
            let mut sum = values[row];
            for step in row + 1..size {
                sum -= lower[step + row * size] * values[step];
            }
            values[row] = if unit { sum } else { sum / lower[row + row * size] };
        }
    }
}

/// Multiplies `y = L x` (or `y = L^T x`) for lower-triangular `size x size` matrix `lower`.
pub(super) fn multiply_lower(lower: &[f64], size: usize, input: &[f64], transposed: bool) -> Vec<f64> {
    let mut output = vec![0.0; size];
    if !transposed {
        for row in 0..size {
            let mut sum = 0.0;
            for column in 0..=row {
                sum += lower[row + column * size] * input[column];
            }
            output[row] = sum;
        }
    } else {
        for row in 0..size {
            let mut sum = 0.0;
            for column in row..size {
                sum += lower[column + row * size] * input[column];
            }
            output[row] = sum;
        }
    }
    output
}

/// Solves `U y = b` (or `U^T y = b`) for upper-triangular `size x size` matrix `upper`.
pub(super) fn solve_upper(upper: &[f64], size: usize, values: &mut [f64], transposed: bool) {
    if !transposed {
        for row in (0..size).rev() {
            let mut sum = values[row];
            for step in row + 1..size {
                sum -= upper[row + step * size] * values[step];
            }
            values[row] = sum / upper[row + row * size];
        }
    } else {
        for row in 0..size {
            let mut sum = values[row];
            for step in 0..row {
                sum -= upper[step + row * size] * values[step];
            }
            values[row] = sum / upper[row + row * size];
        }
    }
}

/// Multiplies `y = U x` (or `y = U^T x`) for upper-triangular `size x size` matrix `upper`.
pub(super) fn multiply_upper(upper: &[f64], size: usize, input: &[f64], transposed: bool) -> Vec<f64> {
    let mut output = vec![0.0; size];
    if !transposed {
        for row in 0..size {
            let mut sum = 0.0;
            for column in row..size {
                sum += upper[row + column * size] * input[column];
            }
            output[row] = sum;
        }
    } else {
        for row in 0..size {
            let mut sum = 0.0;
            for column in 0..=row {
                sum += upper[column + row * size] * input[column];
            }
            output[row] = sum;
        }
    }
    output
}

/// Applies `y = P x` (`forward`) where `y[i] = x[perm[i]]`, or `y = P^T x` (`!forward`).
pub(super) fn apply_permutation(permutation: &[usize], input: &[f64], forward: bool) -> Vec<f64> {
    let size = permutation.len();
    let mut output = vec![0.0; size];
    if forward {
        for (index, &source) in permutation.iter().enumerate() {
            output[index] = input[source];
        }
    } else {
        for (index, &target) in permutation.iter().enumerate() {
            output[target] = input[index];
        }
    }
    output
}

/// Applies `D^{-1}` in place for Bunch-Kaufman 1x1 and 2x2 diagonal blocks.
pub(super) fn solve_diagonal(blocks: &[PivotBlock], values: &mut [f64]) {
    let mut offset = 0usize;
    for &block in blocks {
        match block {
            PivotBlock::Single(pivot) => {
                values[offset] /= pivot;
                offset += 1;
            }
            PivotBlock::Pair(first, off, second) => {
                let determinant = first * second - off * off;
                let left = values[offset];
                let right = values[offset + 1];
                values[offset] = (second * left - off * right) / determinant;
                values[offset + 1] = (first * right - off * left) / determinant;
                offset += 2;
            }
        }
    }
}

/// Multiplies `y = D x` for Bunch-Kaufman 1x1 and 2x2 diagonal blocks.
pub(super) fn multiply_diagonal(blocks: &[PivotBlock], input: &[f64]) -> Vec<f64> {
    let mut output = vec![0.0; input.len()];
    let mut offset = 0usize;
    for &block in blocks {
        match block {
            PivotBlock::Single(pivot) => {
                output[offset] = pivot * input[offset];
                offset += 1;
            }
            PivotBlock::Pair(first, off, second) => {
                output[offset] = first * input[offset] + off * input[offset + 1];
                output[offset + 1] = off * input[offset] + second * input[offset + 1];
                offset += 2;
            }
        }
    }
    output
}

/// Solves a single right-hand side vector against `data`.
fn solve_one_vector(
    data: &FactorData,
    factor_type: u8,
    transposed: bool,
    ignored_rows: &[bool],
    ignored_columns: &[bool],
    right: &[f64],
) -> Vec<f64> {
    let mut input = right.to_vec();
    let ignore_input = if transposed { ignored_columns } else { ignored_rows };
    for (index, &ignored) in ignore_input.iter().enumerate() {
        if ignored && index < input.len() {
            input[index] = 0.0;
        }
    }

    let mut solution = match data {
        FactorData::Cholesky {
            size,
            permutation,
            scaling,
            lower,
        } => {
            let mut work: Vec<f64> = (0..*size).map(|index| scaling[index] * input[index]).collect();
            work = apply_permutation(permutation, &work, true);
            solve_lower(lower, *size, &mut work, false, false);
            solve_lower(lower, *size, &mut work, true, false);
            work = apply_permutation(permutation, &work, false);
            for index in 0..*size {
                work[index] *= scaling[index];
            }
            work
        }
        FactorData::SymmetricIndefinite {
            size,
            permutation,
            scaling,
            lower,
            diagonal,
        } => {
            let mut work: Vec<f64> = (0..*size).map(|index| scaling[index] * input[index]).collect();
            work = apply_permutation(permutation, &work, true);
            solve_lower(lower, *size, &mut work, false, true);
            solve_diagonal(diagonal, &mut work);
            solve_lower(lower, *size, &mut work, true, true);
            work = apply_permutation(permutation, &work, false);
            for index in 0..*size {
                work[index] *= scaling[index];
            }
            work
        }
        FactorData::OrthogonalTriangular {
            tall,
            narrow,
            wide_transposed,
            permutation,
            orthogonal,
            upper,
        } => {
            if factor_type == FACTOR_CHOLESKY_ATA {
                let mut work = apply_permutation(permutation, &input[..*narrow], true);
                solve_upper(upper, *narrow, &mut work, true);
                solve_upper(upper, *narrow, &mut work, false);
                apply_permutation(permutation, &work, false)
            } else if transposed == *wide_transposed {
                let mut projected = vec![0.0; *narrow];
                for column in 0..*narrow {
                    let mut dot = 0.0;
                    for row in 0..*tall {
                        dot += orthogonal[row + column * tall] * input[row];
                    }
                    projected[column] = dot;
                }
                solve_upper(upper, *narrow, &mut projected, false);
                apply_permutation(permutation, &projected, false)
            } else {
                let mut work = apply_permutation(permutation, &input[..*narrow], true);
                solve_upper(upper, *narrow, &mut work, true);
                let mut expanded = vec![0.0; *tall];
                for row in 0..*tall {
                    let mut sum = 0.0;
                    for column in 0..*narrow {
                        sum += orthogonal[row + column * tall] * work[column];
                    }
                    expanded[row] = sum;
                }
                expanded
            }
        }
        FactorData::LowerUpper {
            size,
            row_permutation,
            column_permutation,
            row_scaling,
            column_scaling,
            lower,
            upper,
        } => {
            if !transposed {
                let mut work: Vec<f64> = (0..*size).map(|index| row_scaling[index] * input[index]).collect();
                work = apply_permutation(row_permutation, &work, true);
                solve_lower(lower, *size, &mut work, false, true);
                solve_upper(upper, *size, &mut work, false);
                work = apply_permutation(column_permutation, &work, false);
                for index in 0..*size {
                    work[index] *= column_scaling[index];
                }
                work
            } else {
                let mut work: Vec<f64> = (0..*size).map(|index| column_scaling[index] * input[index]).collect();
                work = apply_permutation(column_permutation, &work, true);
                solve_upper(upper, *size, &mut work, true);
                solve_lower(lower, *size, &mut work, true, true);
                work = apply_permutation(row_permutation, &work, false);
                for index in 0..*size {
                    work[index] *= row_scaling[index];
                }
                work
            }
        }
    };

    let ignore_output = if transposed { ignored_rows } else { ignored_columns };
    for (index, &ignored) in ignore_output.iter().enumerate() {
        if ignored && index < solution.len() {
            solution[index] = 0.0;
        }
    }
    solution
}

/// Solves a dense system using a completed `SparseOpaqueFactorization`.
pub extern "C" fn solve_opaque<Number: Real>(
    factored: *const SparseOpaqueFactorization,
    right_matrix: *const DenseMatrix<Number>,
    solution_matrix: *const DenseMatrix<Number>,
    _workspace: *mut u8,
) {
    if factored.is_null() || solution_matrix.is_null() {
        return;
    }
    let handle = unsafe { &*factored };
    if handle.numeric_factorization.is_null() {
        return;
    }
    let record = unsafe { &*(handle.numeric_factorization as *const NumericRecord) };
    let guard = record.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(data) = guard.as_ref() else {
        return;
    };

    let source_matrix = if right_matrix.is_null() {
        unsafe { &*solution_matrix }
    } else {
        unsafe { &*right_matrix }
    };
    let target_matrix = unsafe { &*solution_matrix };
    let (source_rows, right_columns) = dense_dimensions(source_matrix);
    let (target_rows, _) = dense_dimensions(target_matrix);
    let transposed = handle.symbolic_factorization.attributes.transposed() ^ handle.attributes.transposed();

    for column in 0..right_columns {
        let right_vector: Vec<f64> = (0..source_rows)
            .map(|row| dense_read(source_matrix, row, column))
            .collect();
        let result = solve_one_vector(
            data,
            record.symbolic.factor_type,
            transposed,
            &record.symbolic.ignored_rows,
            &record.symbolic.ignored_columns,
            &right_vector,
        );
        for row in 0..target_rows {
            dense_write(target_matrix, row, column, result.get(row).copied().unwrap_or(0.0));
        }
    }
}
