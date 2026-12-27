//! Conjugate gradient for Accelerate Sparse, with what every iterative solver shares.
//!
//! Used by `super::register`, `super::gmres` and `super::lsmr`. Uses `super::types`, `super::convert`,
//! `super::super::samples::Real`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: vector norms and operator/preconditioner calls, preconditioner creation and
//! release, then conjugate gradient and its single step. GMRES and LSMR are in their own files.

use std::ptr;

use super::super::samples::Real;
use super::convert::{dense_dimensions, dense_read, dense_write};
use super::types::{
    DenseMatrix, SparseAttributes, SparseConjugateGradientOptions, SparseIterativeMethod, SparseMatrix,
    SparseOpaquePreconditioner, CBLAS_NO_TRANS, ITERATIVE_CONVERGED, ITERATIVE_ILL_CONDITIONED,
    ITERATIVE_MAX_ITERATIONS, ITERATIVE_PARAMETER_ERROR, KIND_SYMMETRIC, KIND_UNIT_TRIANGULAR, METHOD_CG, METHOD_GMRES,
    METHOD_LSMR, PRECONDITIONER_DIAGONAL, PRECONDITIONER_DIAG_SCALING, PRECONDITIONER_NONE, TRIANGLE_LOWER,
};
use crate::apple_system::mach::BlockHeader;

/// Default maximum iterations for CG and GMRES when `maxIterations <= 0`.
pub(super) const DEFAULT_MAX_ITERATIONS: usize = 100;
/// Default Krylov subspace dimension for GMRES when `nvec <= 0`.
pub(super) const DEFAULT_GMRES_VECTORS: usize = 16;

/// Heap-allocated diagonal scale vector owned by a built-in preconditioner.
struct DiagonalPreconditioner {
    factors: Vec<f64>,
}

/// Computes Euclidean inner product of two slices.
pub(super) fn dot_product(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right.iter())
        .map(|(first, second)| first * second)
        .sum()
}

/// Computes Euclidean 2-norm of a slice.
pub(super) fn vector_norm(values: &[f64]) -> f64 {
    dot_product(values, values).sqrt()
}

/// Effective relative tolerance matching Apple's convention (`0.0` -> `sqrt(eps)`, `< 0` -> `0.0`).
pub(super) fn effective_relative_tolerance<Number: Real>(requested: f64) -> f64 {
    if requested == 0.0 {
        Number::EPSILON.double().sqrt()
    } else if requested < 0.0 {
        0.0
    } else {
        requested
    }
}

/// Invokes a guest Objective-C block `ApplyOperator(accumulate, trans, X, Y)`.
pub(super) fn invoke_operator<Number: Real>(
    block: usize,
    accumulate: bool,
    trans: i32,
    input: &[f64],
    output: &mut [f64],
) {
    if block == 0 {
        return;
    }
    let mut input_typed: Vec<Number> = input.iter().map(|&value| Number::from_double(value)).collect();
    let mut output_typed: Vec<Number> = output.iter().map(|&value| Number::from_double(value)).collect();
    let input_matrix = DenseMatrix {
        row_count: input.len() as i32,
        column_count: 1,
        column_stride: input.len().max(1) as i32,
        attributes: SparseAttributes::default(),
        data: input_typed.as_mut_ptr(),
    };
    let output_matrix = DenseMatrix {
        row_count: output.len() as i32,
        column_count: 1,
        column_stride: output.len().max(1) as i32,
        attributes: SparseAttributes::default(),
        data: output_typed.as_mut_ptr(),
    };
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let invoke: extern "C" fn(usize, bool, i32, DenseMatrix<Number>, DenseMatrix<Number>) =
        unsafe { std::mem::transmute(invoke) };
    invoke(block, accumulate, trans, input_matrix, output_matrix);
    for (slot, value) in output.iter_mut().zip(output_typed.iter()) {
        *slot = value.double();
    }
}

/// Applies an optional preconditioner (`Y = P X` or `Y = P^T X`); identity when absent.
pub(super) fn apply_preconditioner<Number: Real>(
    preconditioner: *const SparseOpaquePreconditioner<Number>,
    trans: i32,
    input: &[f64],
) -> Vec<f64> {
    if preconditioner.is_null() {
        return input.to_vec();
    }
    let handle = unsafe { &*preconditioner };
    if handle.kind == PRECONDITIONER_NONE {
        return input.to_vec();
    }
    let Some(apply) = handle.apply else {
        return input.to_vec();
    };
    let mut input_typed: Vec<Number> = input.iter().map(|&value| Number::from_double(value)).collect();
    let mut output_typed: Vec<Number> = vec![Number::ZERO; input.len()];
    let input_matrix = DenseMatrix {
        row_count: input.len() as i32,
        column_count: 1,
        column_stride: input.len().max(1) as i32,
        attributes: SparseAttributes::default(),
        data: input_typed.as_mut_ptr(),
    };
    let output_matrix = DenseMatrix {
        row_count: input.len() as i32,
        column_count: 1,
        column_stride: input.len().max(1) as i32,
        attributes: SparseAttributes::default(),
        data: output_typed.as_mut_ptr(),
    };
    apply(handle.memory, trans, input_matrix, output_matrix);
    output_typed.iter().map(|value| value.double()).collect()
}

/// Preconditioner callback for diagonal and column-norm scaling preconditioners.
extern "C" fn apply_diagonal_preconditioner<Number: Real>(
    memory: *mut u8,
    _trans: i32,
    input: DenseMatrix<Number>,
    output: DenseMatrix<Number>,
) {
    if memory.is_null() {
        return;
    }
    let diagonal = unsafe { &*(memory as *const DiagonalPreconditioner) };
    let (rows, columns) = dense_dimensions(&input);
    for column in 0..columns {
        for row in 0..rows {
            let scale = diagonal.factors.get(row).copied().unwrap_or(1.0);
            dense_write(&output, row, column, dense_read(&input, row, column) * scale);
        }
    }
}

/// Creates a diagonal or diagonal-scaling preconditioner for `matrix`.
pub extern "C" fn create_preconditioner<Number: Real>(
    kind: i32,
    matrix: *mut SparseMatrix<Number>,
) -> SparseOpaquePreconditioner<Number> {
    if matrix.is_null() || (kind != PRECONDITIONER_DIAGONAL && kind != PRECONDITIONER_DIAG_SCALING) {
        return SparseOpaquePreconditioner {
            kind: PRECONDITIONER_NONE,
            memory: ptr::null_mut(),
            apply: None,
        };
    }
    let matrix = unsafe { &*matrix };
    let structure = &matrix.structure;
    let block_rows = structure.row_count.max(0) as usize;
    let block_columns = structure.column_count.max(0) as usize;
    let block_size = structure.block_size.max(1) as usize;
    let stored_rows = block_rows * block_size;
    let stored_columns = block_columns * block_size;
    let transposed = structure.attributes.transposed();
    let logical_columns = if transposed { stored_rows } else { stored_columns };
    let block_elements = block_size * block_size;
    let matrix_kind = structure.attributes.kind();
    let lower = structure.attributes.triangle() == TRIANGLE_LOWER;

    let mut diagonal_entries = vec![0.0; logical_columns];
    let mut column_norm_sq = vec![0.0; logical_columns];

    if !structure.column_starts.is_null() && !structure.row_indices.is_null() && !matrix.data.is_null() {
        for block_column in 0..block_columns {
            let start = unsafe { *structure.column_starts.add(block_column) }.max(0) as usize;
            let end = unsafe { *structure.column_starts.add(block_column + 1) }.max(0) as usize;
            for entry_index in start..end {
                let block_row = unsafe { *structure.row_indices.add(entry_index) };
                if block_row < 0 || (block_row as usize) >= block_rows {
                    continue;
                }
                let block_row = block_row as usize;
                let base = entry_index * block_elements;
                for local_column in 0..block_size {
                    for local_row in 0..block_size {
                        let row = block_row * block_size + local_row;
                        let column = block_column * block_size + local_column;
                        let value =
                            unsafe { (*matrix.data.add(base + local_row + local_column * block_size)).double() };
                        let mut record = |target_row: usize, target_column: usize| {
                            let logical_col = if transposed { target_row } else { target_column };
                            if logical_col < logical_columns {
                                column_norm_sq[logical_col] += value * value;
                                if target_row == target_column {
                                    diagonal_entries[logical_col] += value;
                                }
                            }
                        };
                        if matrix_kind == KIND_SYMMETRIC {
                            let in_triangle = if lower { row >= column } else { row <= column };
                            if in_triangle {
                                record(row, column);
                                if row != column {
                                    record(column, row);
                                }
                            }
                        } else {
                            record(row, column);
                        }
                    }
                }
            }
        }
    }

    if matrix_kind == KIND_UNIT_TRIANGULAR {
        for index in 0..stored_rows.min(stored_columns).min(logical_columns) {
            diagonal_entries[index] = 1.0;
            column_norm_sq[index] += 1.0;
        }
    }

    let factors: Vec<f64> = if kind == PRECONDITIONER_DIAGONAL {
        diagonal_entries
            .into_iter()
            .map(|entry| {
                if entry == 0.0 || !entry.is_finite() {
                    1.0
                } else {
                    1.0 / entry
                }
            })
            .collect()
    } else {
        column_norm_sq
            .into_iter()
            .map(|sum_sq| {
                let norm = sum_sq.sqrt();
                if norm == 0.0 || !norm.is_finite() {
                    1.0
                } else {
                    1.0 / norm
                }
            })
            .collect()
    };

    let boxed = Box::new(DiagonalPreconditioner { factors });
    SparseOpaquePreconditioner {
        kind,
        memory: Box::into_raw(boxed) as *mut u8,
        apply: Some(apply_diagonal_preconditioner::<Number>),
    }
}

/// Releases a built-in preconditioner allocated by `create_preconditioner`.
pub extern "C" fn release_preconditioner<Number: Real>(to_free: *mut SparseOpaquePreconditioner<Number>) {
    if to_free.is_null() {
        return;
    }
    let handle = unsafe { &mut *to_free };
    if !handle.memory.is_null()
        && (handle.kind == PRECONDITIONER_DIAGONAL || handle.kind == PRECONDITIONER_DIAG_SCALING)
    {
        unsafe { drop(Box::from_raw(handle.memory as *mut DiagonalPreconditioner)) };
    }
    handle.kind = PRECONDITIONER_NONE;
    handle.memory = ptr::null_mut();
    handle.apply = None;
}

/// Reports the byte size needed for single-step `SparseIterate` state buffers.
pub extern "C" fn iterative_state_size<Number: Real>(
    method: *const SparseIterativeMethod,
    _has_preconditioner: bool,
    rows: i32,
    columns: i32,
    right_columns: i32,
) -> usize {
    let tag = if method.is_null() {
        METHOD_CG
    } else {
        unsafe { (*method).method }
    };
    let dimension = rows.max(columns).max(1) as usize;
    let rhs = right_columns.max(1) as usize;
    let vectors_per_rhs = match tag {
        METHOD_CG => 4,
        METHOD_GMRES => 20,
        METHOD_LSMR => 8,
        _ => 4,
    };
    (dimension * rhs * vectors_per_rhs + 32) * std::mem::size_of::<f64>()
}

/// Preconditioned Conjugate Gradient solve for `A X = B`.
pub extern "C" fn cg_solve<Number: Real>(
    options: *const SparseConjugateGradientOptions,
    solution_matrix: *mut DenseMatrix<Number>,
    right_matrix: *mut DenseMatrix<Number>,
    apply_operator: usize,
    preconditioner: *const SparseOpaquePreconditioner<Number>,
) -> i32 {
    if options.is_null() || solution_matrix.is_null() || right_matrix.is_null() || apply_operator == 0 {
        return ITERATIVE_PARAMETER_ERROR;
    }
    let options = unsafe { *options };
    let solution_ref = unsafe { &*solution_matrix };
    let right_ref = unsafe { &*right_matrix };
    let (size, right_columns) = dense_dimensions(solution_ref);
    let max_iterations = if options.max_iterations <= 0 {
        DEFAULT_MAX_ITERATIONS
    } else {
        options.max_iterations as usize
    };
    let rtol = effective_relative_tolerance::<Number>(options.relative_tolerance);
    let atol = options.absolute_tolerance.max(0.0);

    let mut all_converged = true;
    for column in 0..right_columns {
        let mut x: Vec<f64> = (0..size).map(|row| dense_read(solution_ref, row, column)).collect();
        let right: Vec<f64> = (0..size).map(|row| dense_read(right_ref, row, column)).collect();
        let mut product = vec![0.0; size];
        invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x, &mut product);
        let mut residual: Vec<f64> = (0..size).map(|row| right[row] - product[row]).collect();
        let initial_norm = vector_norm(&residual);
        let target = rtol * initial_norm + atol;

        if initial_norm <= target {
            continue;
        }

        let mut preconditioned = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &residual);
        let mut direction = preconditioned.clone();
        let mut rho = dot_product(&residual, &preconditioned);
        let mut converged = false;

        for _iteration in 0..max_iterations {
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &direction, &mut product);
            let denom = dot_product(&direction, &product);
            if !denom.is_finite() || denom.abs() <= 1e-300 {
                return ITERATIVE_ILL_CONDITIONED;
            }
            let alpha = rho / denom;
            for row in 0..size {
                x[row] += alpha * direction[row];
                residual[row] -= alpha * product[row];
            }
            if vector_norm(&residual) <= target {
                converged = true;
                break;
            }
            preconditioned = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &residual);
            let next_rho = dot_product(&residual, &preconditioned);
            if !next_rho.is_finite() || rho.abs() <= 1e-300 {
                return ITERATIVE_ILL_CONDITIONED;
            }
            let beta = next_rho / rho;
            for row in 0..size {
                direction[row] = preconditioned[row] + beta * direction[row];
            }
            rho = next_rho;
        }

        for (row, &value) in x.iter().enumerate() {
            dense_write(solution_ref, row, column, value);
        }
        if !converged {
            all_converged = false;
        }
    }

    if all_converged {
        ITERATIVE_CONVERGED
    } else {
        ITERATIVE_MAX_ITERATIONS
    }
}

/// Single-step Conjugate Gradient iteration storing state in caller-supplied `state`.
#[allow(clippy::too_many_arguments)]
pub extern "C" fn cg_iterate<Number: Real>(
    _options: *const SparseConjugateGradientOptions,
    iteration: i32,
    state: *mut i8,
    converged: *const bool,
    solution_matrix: *mut DenseMatrix<Number>,
    right_matrix: *mut DenseMatrix<Number>,
    residual_matrix: *mut DenseMatrix<Number>,
    preconditioner: *const SparseOpaquePreconditioner<Number>,
    apply_operator: usize,
) {
    if state.is_null() || solution_matrix.is_null() || right_matrix.is_null() || residual_matrix.is_null() {
        return;
    }
    let solution_ref = unsafe { &*solution_matrix };
    let right_ref = unsafe { &*right_matrix };
    let residual_ref = unsafe { &*residual_matrix };
    let (size, right_columns) = dense_dimensions(solution_ref);
    let slots = state as *mut f64;
    let stride = size + 1;

    for column in 0..right_columns {
        if !converged.is_null() && unsafe { *converged.add(column) } {
            continue;
        }
        let base = column * stride;
        let mut x: Vec<f64> = (0..size).map(|row| dense_read(solution_ref, row, column)).collect();
        let right: Vec<f64> = (0..size).map(|row| dense_read(right_ref, row, column)).collect();
        let mut product = vec![0.0; size];

        if iteration == 0 {
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x, &mut product);
            let residual: Vec<f64> = (0..size).map(|row| right[row] - product[row]).collect();
            let preconditioned = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &residual);
            let rho = dot_product(&residual, &preconditioned);
            for row in 0..size {
                dense_write(residual_ref, row, column, residual[row]);
                unsafe { *slots.add(base + row) = preconditioned[row] };
            }
            unsafe { *slots.add(base + size) = rho };
            continue;
        }

        let mut residual: Vec<f64> = (0..size).map(|row| dense_read(residual_ref, row, column)).collect();
        let mut direction: Vec<f64> = (0..size).map(|row| unsafe { *slots.add(base + row) }).collect();
        let rho = unsafe { *slots.add(base + size) };
        invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &direction, &mut product);
        let denom = dot_product(&direction, &product);
        if denom.abs() <= 1e-300 || !denom.is_finite() {
            continue;
        }
        let alpha = rho / denom;
        for row in 0..size {
            x[row] += alpha * direction[row];
            residual[row] -= alpha * product[row];
            dense_write(solution_ref, row, column, x[row]);
            dense_write(residual_ref, row, column, residual[row]);
        }
        let preconditioned = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &residual);
        let next_rho = dot_product(&residual, &preconditioned);
        let beta = if rho.abs() > 1e-300 { next_rho / rho } else { 0.0 };
        for row in 0..size {
            direction[row] = preconditioned[row] + beta * direction[row];
            unsafe { *slots.add(base + row) = direction[row] };
        }
        unsafe { *slots.add(base + size) = next_rho };
    }
}
