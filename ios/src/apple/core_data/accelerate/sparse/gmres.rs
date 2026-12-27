//! The restarted GMRES solver of Accelerate Sparse and its single step.
//!
//! Used by `super::register`. Uses the vector helpers and operator calls of `super::iterative`,
//! `super::types`, `super::convert` and `super::super::samples::Real`.
//!
//! Main parts, in order: `gmres_solve`, then `gmres_iterate`.

use super::super::samples::Real;
use super::convert::{dense_dimensions, dense_read, dense_write};
use super::iterative::{
    apply_preconditioner, dot_product, effective_relative_tolerance, invoke_operator, vector_norm,
    DEFAULT_GMRES_VECTORS, DEFAULT_MAX_ITERATIONS,
};
use super::types::{
    DenseMatrix, SparseGmresOptions, SparseOpaquePreconditioner, CBLAS_NO_TRANS, ITERATIVE_CONVERGED,
    ITERATIVE_MAX_ITERATIONS, ITERATIVE_PARAMETER_ERROR,
};

/// Right-preconditioned restarted GMRES solve for general square `A X = B`.
pub extern "C" fn gmres_solve<Number: Real>(
    options: *mut SparseGmresOptions,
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
    let restart = if options.vector_count <= 0 {
        DEFAULT_GMRES_VECTORS.min(size.max(1))
    } else {
        (options.vector_count as usize).min(size.max(1))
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

        let mut total_steps = 0usize;
        let mut converged = false;

        while total_steps < max_iterations && !converged {
            let beta = vector_norm(&residual);
            if beta <= target {
                converged = true;
                break;
            }
            let subspace = restart.min(max_iterations - total_steps);
            let mut basis: Vec<Vec<f64>> = Vec::with_capacity(subspace + 1);
            let mut preconditioned_basis: Vec<Vec<f64>> = Vec::with_capacity(subspace);
            basis.push(residual.iter().map(|&entry| entry / beta).collect());

            let mut hessenberg = vec![vec![0.0; subspace]; subspace + 1];
            let mut cosine = vec![0.0; subspace];
            let mut sine = vec![0.0; subspace];
            let mut right_projected = vec![0.0; subspace + 1];
            right_projected[0] = beta;
            let mut used = 0usize;

            for step in 0..subspace {
                let z = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &basis[step]);
                invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &z, &mut product);
                preconditioned_basis.push(z);
                let mut candidate = product.clone();

                for prior in 0..=step {
                    let projection = dot_product(&candidate, &basis[prior]);
                    hessenberg[prior][step] = projection;
                    for row in 0..size {
                        candidate[row] -= projection * basis[prior][row];
                    }
                }
                let sub_norm = vector_norm(&candidate);
                hessenberg[step + 1][step] = sub_norm;

                if sub_norm > 0.0 {
                    basis.push(candidate.iter().map(|&entry| entry / sub_norm).collect());
                } else {
                    basis.push(vec![0.0; size]);
                }

                for prior in 0..step {
                    let top = hessenberg[prior][step];
                    let bottom = hessenberg[prior + 1][step];
                    hessenberg[prior][step] = cosine[prior] * top + sine[prior] * bottom;
                    hessenberg[prior + 1][step] = -sine[prior] * top + cosine[prior] * bottom;
                }

                let diag = hessenberg[step][step];
                let below = hessenberg[step + 1][step];
                let radius = diag.hypot(below);
                if radius > 0.0 {
                    cosine[step] = diag / radius;
                    sine[step] = below / radius;
                } else {
                    cosine[step] = 1.0;
                    sine[step] = 0.0;
                }
                hessenberg[step][step] = cosine[step] * diag + sine[step] * below;
                hessenberg[step + 1][step] = 0.0;

                let old_right = right_projected[step];
                right_projected[step] = cosine[step] * old_right;
                right_projected[step + 1] = -sine[step] * old_right;

                used = step + 1;
                total_steps += 1;

                if right_projected[step + 1].abs() <= target {
                    converged = true;
                    break;
                }
            }

            let mut coefficients = vec![0.0; used];
            for step in (0..used).rev() {
                let mut sum = right_projected[step];
                for after in step + 1..used {
                    sum -= hessenberg[step][after] * coefficients[after];
                }
                let diag = hessenberg[step][step];
                if diag.abs() > 1e-300 {
                    coefficients[step] = sum / diag;
                }
            }

            for step in 0..used {
                let weight = coefficients[step];
                for row in 0..size {
                    x[row] += weight * preconditioned_basis[step][row];
                }
            }

            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x, &mut product);
            for row in 0..size {
                residual[row] = right[row] - product[row];
            }
            if vector_norm(&residual) <= target {
                converged = true;
            }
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

/// Single-step GMRES iteration performing one preconditioned minimum-residual step.
#[allow(clippy::too_many_arguments)]
pub extern "C" fn gmres_iterate<Number: Real>(
    _options: *const SparseGmresOptions,
    iteration: i32,
    _state: *mut i8,
    converged: *const bool,
    solution_matrix: *mut DenseMatrix<Number>,
    right_matrix: *mut DenseMatrix<Number>,
    residual_matrix: *mut DenseMatrix<Number>,
    preconditioner: *const SparseOpaquePreconditioner<Number>,
    apply_operator: usize,
) {
    if solution_matrix.is_null() || right_matrix.is_null() || residual_matrix.is_null() {
        return;
    }
    let solution_ref = unsafe { &*solution_matrix };
    let right_ref = unsafe { &*right_matrix };
    let residual_ref = unsafe { &*residual_matrix };
    let (size, right_columns) = dense_dimensions(solution_ref);

    for column in 0..right_columns {
        if !converged.is_null() && unsafe { *converged.add(column) } {
            continue;
        }
        let mut x: Vec<f64> = (0..size).map(|row| dense_read(solution_ref, row, column)).collect();
        let right: Vec<f64> = (0..size).map(|row| dense_read(right_ref, row, column)).collect();
        let mut product = vec![0.0; size];

        if iteration == 0 {
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x, &mut product);
            for row in 0..size {
                dense_write(residual_ref, row, column, right[row] - product[row]);
            }
            continue;
        }

        let mut residual: Vec<f64> = (0..size).map(|row| dense_read(residual_ref, row, column)).collect();
        let direction = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &residual);
        invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &direction, &mut product);
        let denom = dot_product(&product, &product);
        if denom <= 1e-300 || !denom.is_finite() {
            continue;
        }
        let alpha = dot_product(&residual, &product) / denom;
        for row in 0..size {
            x[row] += alpha * direction[row];
            residual[row] -= alpha * product[row];
            dense_write(solution_ref, row, column, x[row]);
            dense_write(residual_ref, row, column, residual[row]);
        }
    }
}
