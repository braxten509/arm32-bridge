//! Multiplying and solving with one part of a factorization (`_SparseMultiplySubfactor`, `_SparseSolveSubfactor`).
//!
//! Used by `super::register`. Uses the triangular and permutation primitives of `super::solve`,
//! `super::factor`'s records, `super::types`, `super::convert` and `super::super::samples::Real`.
//!
//! Main parts, in order: one vector against a subfactor, the shared driver, the two entry points, and
//! the workspace query.

use super::super::samples::Real;
use super::convert::{dense_dimensions, dense_read, dense_write};
use super::factor::{FactorData, NumericRecord};
use super::solve::{
    apply_permutation, multiply_diagonal, multiply_lower, multiply_upper, solve_diagonal, solve_lower, solve_upper,
};
use super::types::{
    DenseMatrix, SparseOpaqueFactorization, SparseOpaqueSubfactor, MINIMUM_BUFFER_BYTES, SUBFACTOR_COLUMN_SCALING,
    SUBFACTOR_DIAGONAL, SUBFACTOR_HALF_QR, SUBFACTOR_HALF_SYMMETRIC, SUBFACTOR_LOWER, SUBFACTOR_ORTHOGONAL,
    SUBFACTOR_PERMUTATION, SUBFACTOR_ROW_SCALING, SUBFACTOR_SCALING, SUBFACTOR_UPPER,
};

/// Applies a subfactor multiply (`solve_mode == false`) or solve (`solve_mode == true`) to one vector.
fn apply_subfactor_vector(
    data: &FactorData,
    contents: u8,
    transposed: bool,
    solve_mode: bool,
    input: &[f64],
) -> Vec<f64> {
    match (data, contents) {
        (
            FactorData::Cholesky { permutation, .. }
            | FactorData::SymmetricIndefinite { permutation, .. }
            | FactorData::OrthogonalTriangular { permutation, .. },
            SUBFACTOR_PERMUTATION,
        ) => {
            let forward = transposed ^ solve_mode;
            apply_permutation(permutation, &input[..permutation.len()], !forward)
        }
        (FactorData::LowerUpper { row_permutation, .. }, SUBFACTOR_PERMUTATION) => {
            let forward = transposed ^ solve_mode;
            apply_permutation(row_permutation, &input[..row_permutation.len()], !forward)
        }
        (FactorData::LowerUpper { column_permutation, .. }, SUBFACTOR_ORTHOGONAL) => {
            let forward = transposed ^ solve_mode;
            apply_permutation(column_permutation, &input[..column_permutation.len()], !forward)
        }
        (FactorData::Cholesky { scaling, .. } | FactorData::SymmetricIndefinite { scaling, .. }, SUBFACTOR_SCALING) => {
            scaling
                .iter()
                .enumerate()
                .map(|(index, &scale)| {
                    if solve_mode {
                        input[index] / scale
                    } else {
                        input[index] * scale
                    }
                })
                .collect()
        }
        (FactorData::LowerUpper { row_scaling, .. }, SUBFACTOR_ROW_SCALING) => row_scaling
            .iter()
            .enumerate()
            .map(|(index, &scale)| {
                if solve_mode {
                    input[index] / scale
                } else {
                    input[index] * scale
                }
            })
            .collect(),
        (FactorData::LowerUpper { column_scaling, .. }, SUBFACTOR_COLUMN_SCALING) => column_scaling
            .iter()
            .enumerate()
            .map(|(index, &scale)| {
                if solve_mode {
                    input[index] / scale
                } else {
                    input[index] * scale
                }
            })
            .collect(),
        (FactorData::Cholesky { size, lower, .. }, SUBFACTOR_LOWER) => {
            if solve_mode {
                let mut work = input[..*size].to_vec();
                solve_lower(lower, *size, &mut work, transposed, false);
                work
            } else {
                multiply_lower(lower, *size, &input[..*size], transposed)
            }
        }
        (FactorData::SymmetricIndefinite { size, lower, .. }, SUBFACTOR_LOWER) => {
            if solve_mode {
                let mut work = input[..*size].to_vec();
                solve_lower(lower, *size, &mut work, transposed, true);
                work
            } else {
                multiply_lower(lower, *size, &input[..*size], transposed)
            }
        }
        (FactorData::SymmetricIndefinite { diagonal, .. }, SUBFACTOR_DIAGONAL) => {
            if solve_mode {
                let mut work = input.to_vec();
                solve_diagonal(diagonal, &mut work);
                work
            } else {
                multiply_diagonal(diagonal, input)
            }
        }
        (
            FactorData::Cholesky {
                size,
                permutation,
                scaling,
                lower,
            },
            SUBFACTOR_HALF_SYMMETRIC,
        ) => {
            if solve_mode {
                if !transposed {
                    let mut work: Vec<f64> = (0..*size).map(|index| scaling[index] * input[index]).collect();
                    work = apply_permutation(permutation, &work, true);
                    solve_lower(lower, *size, &mut work, false, false);
                    apply_permutation(permutation, &work, false)
                } else {
                    let mut work = apply_permutation(permutation, &input[..*size], true);
                    solve_lower(lower, *size, &mut work, true, false);
                    work = apply_permutation(permutation, &work, false);
                    for index in 0..*size {
                        work[index] *= scaling[index];
                    }
                    work
                }
            } else if !transposed {
                let work = apply_permutation(permutation, &input[..*size], true);
                let work = multiply_lower(lower, *size, &work, false);
                let work = apply_permutation(permutation, &work, false);
                (0..*size).map(|index| work[index] / scaling[index]).collect()
            } else {
                let work: Vec<f64> = (0..*size).map(|index| input[index] / scaling[index]).collect();
                let work = apply_permutation(permutation, &work, true);
                let work = multiply_lower(lower, *size, &work, true);
                apply_permutation(permutation, &work, false)
            }
        }
        (
            FactorData::SymmetricIndefinite {
                size,
                permutation,
                scaling,
                lower,
                diagonal,
            },
            SUBFACTOR_HALF_SYMMETRIC,
        ) => {
            if solve_mode {
                if !transposed {
                    let mut work: Vec<f64> = (0..*size).map(|index| scaling[index] * input[index]).collect();
                    work = apply_permutation(permutation, &work, true);
                    solve_lower(lower, *size, &mut work, false, true);
                    apply_permutation(permutation, &work, false)
                } else {
                    let mut work = apply_permutation(permutation, &input[..*size], true);
                    solve_diagonal(diagonal, &mut work);
                    solve_lower(lower, *size, &mut work, true, true);
                    work = apply_permutation(permutation, &work, false);
                    for index in 0..*size {
                        work[index] *= scaling[index];
                    }
                    work
                }
            } else if !transposed {
                let work = apply_permutation(permutation, &input[..*size], true);
                let work = multiply_lower(lower, *size, &work, false);
                let work = apply_permutation(permutation, &work, false);
                (0..*size).map(|index| work[index] / scaling[index]).collect()
            } else {
                let work: Vec<f64> = (0..*size).map(|index| input[index] / scaling[index]).collect();
                let work = apply_permutation(permutation, &work, true);
                let work = multiply_lower(lower, *size, &work, true);
                let work = multiply_diagonal(diagonal, &work);
                apply_permutation(permutation, &work, false)
            }
        }
        (
            FactorData::OrthogonalTriangular {
                tall,
                narrow,
                orthogonal,
                ..
            },
            SUBFACTOR_ORTHOGONAL,
        ) => {
            let apply_transpose = transposed ^ solve_mode;
            if !apply_transpose {
                let mut output = vec![0.0; *tall];
                for row in 0..*tall {
                    let mut sum = 0.0;
                    for column in 0..*narrow {
                        sum += orthogonal[row + column * tall] * input[column];
                    }
                    output[row] = sum;
                }
                output
            } else {
                let mut output = vec![0.0; *narrow];
                for column in 0..*narrow {
                    let mut sum = 0.0;
                    for row in 0..*tall {
                        sum += orthogonal[row + column * tall] * input[row];
                    }
                    output[column] = sum;
                }
                output
            }
        }
        (FactorData::OrthogonalTriangular { narrow, upper, .. }, SUBFACTOR_UPPER) => {
            if solve_mode {
                let mut work = input[..*narrow].to_vec();
                solve_upper(upper, *narrow, &mut work, transposed);
                work
            } else {
                multiply_upper(upper, *narrow, &input[..*narrow], transposed)
            }
        }
        (
            FactorData::OrthogonalTriangular {
                narrow,
                permutation,
                upper,
                ..
            },
            SUBFACTOR_HALF_QR,
        ) => {
            if solve_mode {
                if !transposed {
                    let mut work = input[..*narrow].to_vec();
                    solve_upper(upper, *narrow, &mut work, false);
                    apply_permutation(permutation, &work, false)
                } else {
                    let mut work = apply_permutation(permutation, &input[..*narrow], true);
                    solve_upper(upper, *narrow, &mut work, true);
                    work
                }
            } else if !transposed {
                let work = apply_permutation(permutation, &input[..*narrow], true);
                multiply_upper(upper, *narrow, &work, false)
            } else {
                let work = multiply_upper(upper, *narrow, &input[..*narrow], true);
                apply_permutation(permutation, &work, false)
            }
        }
        _ => input.to_vec(),
    }
}

/// Shared driver for `_SparseMultiplySubfactor` and `_SparseSolveSubfactor`.
fn run_subfactor<Number: Real>(
    subfactor: *const SparseOpaqueSubfactor,
    input_matrix: *const DenseMatrix<Number>,
    output_matrix: *const DenseMatrix<Number>,
    solve_mode: bool,
) {
    if subfactor.is_null() || output_matrix.is_null() {
        return;
    }
    let handle = unsafe { &*subfactor };
    if handle.factor.numeric_factorization.is_null() {
        return;
    }
    let record = unsafe { &*(handle.factor.numeric_factorization as *const NumericRecord) };
    let guard = record.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(data) = guard.as_ref() else {
        return;
    };

    let source_matrix = if input_matrix.is_null() {
        unsafe { &*output_matrix }
    } else {
        unsafe { &*input_matrix }
    };
    let target_matrix = unsafe { &*output_matrix };
    let (source_rows, right_columns) = dense_dimensions(source_matrix);
    let (target_rows, _) = dense_dimensions(target_matrix);
    let transposed = handle.attributes.transposed();

    for column in 0..right_columns {
        let vector: Vec<f64> = (0..source_rows)
            .map(|row| dense_read(source_matrix, row, column))
            .collect();
        let result = apply_subfactor_vector(data, handle.contents, transposed, solve_mode, &vector);
        for row in 0..target_rows {
            dense_write(target_matrix, row, column, result.get(row).copied().unwrap_or(0.0));
        }
    }
}

/// Multiplies a dense matrix or vector by a subfactor.
pub extern "C" fn multiply_subfactor<Number: Real>(
    subfactor: *const SparseOpaqueSubfactor,
    input: *const DenseMatrix<Number>,
    output: *const DenseMatrix<Number>,
    _workspace: *mut i8,
) {
    run_subfactor(subfactor, input, output, false);
}

/// Solves a dense system against a subfactor.
pub extern "C" fn solve_subfactor<Number: Real>(
    subfactor: *const SparseOpaqueSubfactor,
    right: *const DenseMatrix<Number>,
    solution: *const DenseMatrix<Number>,
    _workspace: *mut i8,
) {
    run_subfactor(subfactor, right, solution, true);
}

/// Reports workspace sizes needed for a subfactor operation.
pub extern "C" fn workspace_required<Number: Real>(
    _subfactor: u8,
    factor: SparseOpaqueFactorization,
    work_static: *mut usize,
    work_per_rhs: *mut usize,
) {
    let block_size = factor.symbolic_factorization.block_size.max(1) as usize;
    let dimension = (factor.symbolic_factorization.row_count.max(0) as usize * block_size)
        .max(factor.symbolic_factorization.column_count.max(0) as usize * block_size);
    if !work_static.is_null() {
        unsafe { *work_static = MINIMUM_BUFFER_BYTES };
    }
    if !work_per_rhs.is_null() {
        unsafe { *work_per_rhs = (dimension * std::mem::size_of::<Number>()).max(MINIMUM_BUFFER_BYTES) };
    }
}
