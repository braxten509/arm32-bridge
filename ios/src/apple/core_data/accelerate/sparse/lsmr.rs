//! The LSMR least-squares solver of Accelerate Sparse and its single step.
//!
//! Used by `super::register`. Uses the vector helpers and operator calls of `super::iterative`,
//! `super::types`, `super::convert` and `super::super::samples::Real`.
//!
//! Main parts, in order: `lsmr_solve`, then `lsmr_iterate`.

use super::super::samples::Real;
use super::convert::{dense_dimensions, dense_read, dense_write};
use super::iterative::{apply_preconditioner, dot_product, effective_relative_tolerance, invoke_operator, vector_norm};
use super::types::{
    DenseMatrix, SparseLsmrOptions, SparseOpaquePreconditioner, CBLAS_NO_TRANS, CBLAS_TRANS, ITERATIVE_CONVERGED,
    ITERATIVE_MAX_ITERATIONS, ITERATIVE_PARAMETER_ERROR, LSMR_TEST_FONG_SAUNDERS,
};

/// Preconditioned LSMR least-squares solve for `min || A X - B ||_2 + lambda || X ||_2`.
pub extern "C" fn lsmr_solve<Number: Real>(
    options: *mut SparseLsmrOptions,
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
    let (columns, right_columns) = dense_dimensions(solution_ref);
    let (rows, _) = dense_dimensions(right_ref);
    let max_iterations = if options.max_iterations <= 0 {
        (4 * columns).max(1)
    } else {
        options.max_iterations as usize
    };
    let damping = options.damping;
    let eps = Number::EPSILON.double();
    let fong_saunders = options.convergence_test == LSMR_TEST_FONG_SAUNDERS;
    let rtol = effective_relative_tolerance::<Number>(options.relative_tolerance);
    let atol = if fong_saunders && options.absolute_tolerance == 0.0 {
        eps
    } else {
        options.absolute_tolerance.max(0.0)
    };
    let btol = if options.right_tolerance == 0.0 {
        eps
    } else {
        options.right_tolerance.max(0.0)
    };

    let mut all_converged = true;
    for column in 0..right_columns {
        let x_initial: Vec<f64> = (0..columns).map(|row| dense_read(solution_ref, row, column)).collect();
        let right: Vec<f64> = (0..rows).map(|row| dense_read(right_ref, row, column)).collect();
        let right_norm = vector_norm(&right);

        // Work in shifted variable delta so `A (x0 + delta) = b` => `A delta = b - A x0`.
        let mut shifted_right = vec![0.0; rows];
        invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x_initial, &mut shifted_right);
        for row in 0..rows {
            shifted_right[row] = right[row] - shifted_right[row];
        }

        let mut initial_normal = vec![0.0; columns];
        invoke_operator::<Number>(apply_operator, false, CBLAS_TRANS, &shifted_right, &mut initial_normal);
        for index in 0..columns {
            initial_normal[index] -= damping * damping * x_initial[index];
        }
        let initial_normal_norm = vector_norm(&initial_normal);
        let default_target = rtol * initial_normal_norm + atol;

        let mut beta = vector_norm(&shifted_right);
        if beta == 0.0 || (!fong_saunders && initial_normal_norm <= default_target) {
            continue;
        }

        let mut left_vec: Vec<f64> = shifted_right.iter().map(|&entry| entry / beta).collect();
        let mut right_work = vec![0.0; columns];
        invoke_operator::<Number>(apply_operator, false, CBLAS_TRANS, &left_vec, &mut right_work);
        let mut right_vec = apply_preconditioner(preconditioner, CBLAS_TRANS, &right_work);
        let mut alpha = vector_norm(&right_vec);
        if alpha > 0.0 {
            for entry in &mut right_vec {
                *entry /= alpha;
            }
        } else {
            continue;
        }

        let mut alpha_bar = alpha;
        let mut zeta_bar = alpha * beta;
        let mut rho = 1.0_f64;
        let mut rho_bar = 1.0_f64;
        let mut cosine_bar = 1.0_f64;
        let mut sine_bar = 0.0_f64;

        let mut direction = right_vec.clone();
        let mut step_bar = vec![0.0; columns];
        let mut delta = vec![0.0; columns];
        let mut norm_matrix_sq = 0.0_f64;
        let mut converged = false;

        for _iteration in 0..max_iterations {
            let pre_right = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &right_vec);
            let mut next_left = vec![0.0; rows];
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &pre_right, &mut next_left);
            for row in 0..rows {
                next_left[row] -= alpha * left_vec[row];
            }
            beta = vector_norm(&next_left);
            if beta > 0.0 {
                for entry in &mut next_left {
                    *entry /= beta;
                }
            }
            left_vec = next_left;

            invoke_operator::<Number>(apply_operator, false, CBLAS_TRANS, &left_vec, &mut right_work);
            let mut next_right = apply_preconditioner(preconditioner, CBLAS_TRANS, &right_work);
            for index in 0..columns {
                next_right[index] -= beta * right_vec[index];
            }
            alpha = vector_norm(&next_right);
            if alpha > 0.0 {
                for entry in &mut next_right {
                    *entry /= alpha;
                }
            }
            right_vec = next_right;

            let alpha_hat = alpha_bar.hypot(damping);
            let rho_old = rho;
            rho = alpha_hat.hypot(beta);
            let cosine = alpha_hat / rho;
            let sine = beta / rho;
            let theta_new = sine * alpha;
            alpha_bar = cosine * alpha;

            let rho_bar_old = rho_bar;
            let zeta_old = zeta_bar;
            let theta_bar = sine_bar * rho;
            let rho_temp = cosine_bar * rho;
            rho_bar = rho_temp.hypot(theta_new);
            cosine_bar = rho_temp / rho_bar;
            sine_bar = theta_new / rho_bar;
            let zeta = cosine_bar * zeta_bar;
            zeta_bar *= -sine_bar;

            let scale_bar = theta_bar * rho / (rho_old * rho_bar_old);
            let update_step = zeta / (rho * rho_bar);
            for index in 0..columns {
                step_bar[index] = direction[index] - scale_bar * step_bar[index];
                delta[index] += update_step * step_bar[index];
                direction[index] = right_vec[index] - (theta_new / rho) * direction[index];
            }

            norm_matrix_sq += alpha * alpha + beta * beta + damping * damping;

            let delta_solution = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &delta);
            let candidate: Vec<f64> = (0..columns)
                .map(|index| x_initial[index] + delta_solution[index])
                .collect();
            let mut check_residual = vec![0.0; rows];
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &candidate, &mut check_residual);
            for row in 0..rows {
                check_residual[row] = right[row] - check_residual[row];
            }
            let residual_norm = vector_norm(&check_residual);
            let mut normal_residual = vec![0.0; columns];
            invoke_operator::<Number>(
                apply_operator,
                false,
                CBLAS_TRANS,
                &check_residual,
                &mut normal_residual,
            );
            for index in 0..columns {
                normal_residual[index] -= damping * damping * candidate[index];
            }
            let normal_norm = vector_norm(&normal_residual);

            if !fong_saunders {
                if normal_norm <= default_target {
                    converged = true;
                    break;
                }
            } else {
                let norm_matrix = norm_matrix_sq.sqrt();
                let x_norm = vector_norm(&candidate);
                if residual_norm <= btol * right_norm + atol * norm_matrix * x_norm
                    || (residual_norm > 0.0 && normal_norm <= atol * norm_matrix * residual_norm)
                    || zeta_old.abs() <= 1e-300
                {
                    converged = true;
                    break;
                }
            }
        }

        let delta_solution = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &delta);
        for index in 0..columns {
            dense_write(solution_ref, index, column, x_initial[index] + delta_solution[index]);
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

/// Single-step LSMR iteration advancing the normal-equation descent.
#[allow(clippy::too_many_arguments)]
pub extern "C" fn lsmr_iterate<Number: Real>(
    options: *const SparseLsmrOptions,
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
    let damping = if options.is_null() {
        0.0
    } else {
        unsafe { (*options).damping }
    };
    let solution_ref = unsafe { &*solution_matrix };
    let right_ref = unsafe { &*right_matrix };
    let residual_ref = unsafe { &*residual_matrix };
    let (columns, right_columns) = dense_dimensions(solution_ref);
    let (rows, _) = dense_dimensions(right_ref);

    for column in 0..right_columns {
        if !converged.is_null() && unsafe { *converged.add(column) } {
            continue;
        }
        let mut x: Vec<f64> = (0..columns).map(|row| dense_read(solution_ref, row, column)).collect();
        let right: Vec<f64> = (0..rows).map(|row| dense_read(right_ref, row, column)).collect();
        let mut product = vec![0.0; rows];

        if iteration == 0 {
            invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &x, &mut product);
            for row in 0..rows {
                dense_write(residual_ref, row, column, right[row] - product[row]);
            }
            continue;
        }

        let mut residual: Vec<f64> = (0..rows).map(|row| dense_read(residual_ref, row, column)).collect();
        let mut gradient = vec![0.0; columns];
        invoke_operator::<Number>(apply_operator, false, CBLAS_TRANS, &residual, &mut gradient);
        for index in 0..columns {
            gradient[index] -= damping * damping * x[index];
        }
        let direction = apply_preconditioner(preconditioner, CBLAS_NO_TRANS, &gradient);
        invoke_operator::<Number>(apply_operator, false, CBLAS_NO_TRANS, &direction, &mut product);
        let denom = dot_product(&product, &product) + damping * damping * dot_product(&direction, &direction);
        if denom <= 1e-300 || !denom.is_finite() {
            continue;
        }
        let alpha = dot_product(&gradient, &direction) / denom;
        for index in 0..columns {
            x[index] += alpha * direction[index];
            dense_write(solution_ref, index, column, x[index]);
        }
        for row in 0..rows {
            residual[row] -= alpha * product[row];
            dense_write(residual_ref, row, column, residual[row]);
        }
    }
}
