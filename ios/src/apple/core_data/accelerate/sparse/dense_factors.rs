//! The dense factorization routines behind Sparse Solvers: Cholesky, Bunch-Kaufman LDLT, QR and pivoted LU.
//!
//! Used by `super::factor`, which keeps the records and the C entry points. Uses `super::types`,
//! `super::convert` and `super::super::samples::Real`.
//!
//! Main parts, in order: symmetric scaling, the symmetric factorizations, QR, then LU.

use super::super::samples::Real;
use super::convert::expand_sparse_to_dense;
use super::factor::{apply_ignored_masks, FactorData, PivotBlock, SymbolicRecord};
use super::types::{
    SparseMatrix, SparseNumericFactorOptions, FACTOR_CHOLESKY, FACTOR_LDLT_UNPIVOTED, FACTOR_LU_UNPIVOTED,
    SCALING_DEFAULT, SCALING_EQUILIBRATION_INF, SCALING_USER, STATUS_FACTORIZATION_FAILED, STATUS_MATRIX_IS_SINGULAR,
    STATUS_PARAMETER_ERROR,
};

/// Computes diagonal equilibration scaling for a symmetric matrix if requested.
fn compute_symmetric_scaling<Number: Real>(
    dense: &[f64],
    size: usize,
    factor_type: u8,
    options: &SparseNumericFactorOptions,
) -> Vec<f64> {
    let default_equilibrate = factor_type != FACTOR_CHOLESKY;
    let use_user = options.scaling_method == SCALING_USER;
    let use_equilibrate = options.scaling_method == SCALING_EQUILIBRATION_INF
        || (options.scaling_method == SCALING_DEFAULT && default_equilibrate);

    if use_user {
        if options.scaling.is_null() {
            return vec![1.0; size];
        }
        let pointer = options.scaling as *const Number;
        return (0..size)
            .map(|index| {
                let value = unsafe { (*pointer.add(index)).double() };
                if value == 0.0 || !value.is_finite() {
                    1.0
                } else {
                    value
                }
            })
            .collect();
    }

    if !use_equilibrate {
        let ones = vec![1.0; size];
        if !options.scaling.is_null() {
            let pointer = options.scaling as *mut Number;
            for index in 0..size {
                unsafe { *pointer.add(index) = Number::ONE };
            }
        }
        return ones;
    }

    let mut scaling = vec![1.0; size];
    for row in 0..size {
        let mut peak = 0.0_f64;
        for column in 0..size {
            let magnitude = dense[row + column * size].abs();
            if magnitude > peak {
                peak = magnitude;
            }
        }
        if peak > 0.0 && peak.is_finite() {
            scaling[row] = 1.0 / peak.sqrt();
        }
    }
    if !options.scaling.is_null() {
        let pointer = options.scaling as *mut Number;
        for (index, &value) in scaling.iter().enumerate() {
            unsafe { *pointer.add(index) = Number::from_double(value) };
        }
    }
    scaling
}

/// Factors a symmetric matrix via Cholesky or Bunch-Kaufman LDLT.
pub(super) fn factor_symmetric_dense<Number: Real>(
    symbolic: &SymbolicRecord,
    matrix: &SparseMatrix<Number>,
    options: &SparseNumericFactorOptions,
) -> Result<FactorData, i32> {
    let (rows, columns, mut dense) = expand_sparse_to_dense(matrix);
    if rows != columns || rows != symbolic.rows {
        return Err(STATUS_PARAMETER_ERROR);
    }
    let size = rows;
    apply_ignored_masks(
        &mut dense,
        size,
        size,
        &symbolic.ignored_rows,
        &symbolic.ignored_columns,
    );
    let scaling = compute_symmetric_scaling::<Number>(&dense, size, symbolic.factor_type, options);
    let mut permutation = symbolic.user_order.clone().unwrap_or_else(|| (0..size).collect());

    let mut work = vec![0.0; size * size];
    for column in 0..size {
        for row in 0..size {
            let orig_row = permutation[row];
            let orig_column = permutation[column];
            work[row + column * size] = scaling[orig_row] * dense[orig_row + orig_column * size] * scaling[orig_column];
        }
    }

    let zero_tolerance = options.zero_tolerance.max(0.0);

    if symbolic.factor_type == FACTOR_CHOLESKY {
        let mut lower = vec![0.0; size * size];
        for step in 0..size {
            let mut sum = 0.0;
            for prior in 0..step {
                let entry = lower[step + prior * size];
                sum += entry * entry;
            }
            let diagonal = work[step + step * size] - sum;
            if !diagonal.is_finite() || diagonal <= zero_tolerance {
                return Err(STATUS_FACTORIZATION_FAILED);
            }
            let root = diagonal.sqrt();
            lower[step + step * size] = root;
            for row in step + 1..size {
                let mut dot = 0.0;
                for prior in 0..step {
                    dot += lower[row + prior * size] * lower[step + prior * size];
                }
                lower[row + step * size] = (work[row + step * size] - dot) / root;
            }
        }
        return Ok(FactorData::Cholesky {
            size,
            permutation,
            scaling,
            lower,
        });
    }

    let unpivoted = symbolic.factor_type == FACTOR_LDLT_UNPIVOTED;
    let alpha = (1.0 + 17.0_f64.sqrt()) / 8.0;
    let mut lower = vec![0.0; size * size];
    for step in 0..size {
        lower[step + step * size] = 1.0;
    }
    let mut diagonal = Vec::new();
    let mut step = 0usize;

    while step < size {
        let pivot_abs = work[step + step * size].abs();
        let mut best_row = step;
        let mut max_off = 0.0_f64;
        for row in step + 1..size {
            let candidate = work[row + step * size].abs();
            if candidate > max_off {
                max_off = candidate;
                best_row = row;
            }
        }

        let mut use_pair = false;
        if !unpivoted && step + 1 < size && pivot_abs < alpha * max_off {
            if max_off <= zero_tolerance && pivot_abs <= zero_tolerance {
                return Err(STATUS_MATRIX_IS_SINGULAR);
            }
            let mut sigma = 0.0_f64;
            for row in step..size {
                if row != best_row {
                    let candidate = work[row + best_row * size].abs();
                    if candidate > sigma {
                        sigma = candidate;
                    }
                }
            }
            if pivot_abs * sigma >= alpha * max_off * max_off {
                use_pair = false;
            } else if work[best_row + best_row * size].abs() >= alpha * sigma {
                swap_symmetric(&mut work, &mut lower, &mut permutation, size, step, best_row);
                use_pair = false;
            } else {
                swap_symmetric(&mut work, &mut lower, &mut permutation, size, step + 1, best_row);
                use_pair = true;
            }
        }

        if !use_pair {
            let pivot = work[step + step * size];
            if !pivot.is_finite() || pivot.abs() <= zero_tolerance {
                return Err(STATUS_MATRIX_IS_SINGULAR);
            }
            diagonal.push(PivotBlock::Single(pivot));
            for row in step + 1..size {
                lower[row + step * size] = work[row + step * size] / pivot;
            }
            for column in step + 1..size {
                let multiplier = lower[column + step * size];
                for row in column..size {
                    let updated = work[row + column * size] - lower[row + step * size] * pivot * multiplier;
                    work[row + column * size] = updated;
                    work[column + row * size] = updated;
                }
            }
            step += 1;
        } else {
            let first = work[step + step * size];
            let off = work[(step + 1) + step * size];
            let second = work[(step + 1) + (step + 1) * size];
            let determinant = first * second - off * off;
            if !determinant.is_finite() || determinant.abs() <= zero_tolerance * zero_tolerance {
                return Err(STATUS_MATRIX_IS_SINGULAR);
            }
            diagonal.push(PivotBlock::Pair(first, off, second));
            for row in step + 2..size {
                let left = work[row + step * size];
                let right = work[row + (step + 1) * size];
                lower[row + step * size] = (second * left - off * right) / determinant;
                lower[row + (step + 1) * size] = (first * right - off * left) / determinant;
            }
            for column in step + 2..size {
                let factor_first = lower[column + step * size];
                let factor_second = lower[column + (step + 1) * size];
                let scaled_first = first * factor_first + off * factor_second;
                let scaled_second = off * factor_first + second * factor_second;
                for row in column..size {
                    let updated = work[row + column * size]
                        - lower[row + step * size] * scaled_first
                        - lower[row + (step + 1) * size] * scaled_second;
                    work[row + column * size] = updated;
                    work[column + row * size] = updated;
                }
            }
            step += 2;
        }
    }

    Ok(FactorData::SymmetricIndefinite {
        size,
        permutation,
        scaling,
        lower,
        diagonal,
    })
}

/// Symmetrically swaps two indices in `work`, the already-computed columns of `lower`, and `permutation`.
fn swap_symmetric(
    work: &mut [f64],
    lower: &mut [f64],
    permutation: &mut [usize],
    size: usize,
    first: usize,
    second: usize,
) {
    if first == second {
        return;
    }
    permutation.swap(first, second);
    for column in 0..size {
        work.swap(first + column * size, second + column * size);
    }
    for row in 0..size {
        work.swap(row + first * size, row + second * size);
    }
    let limit = first.min(second);
    for column in 0..limit {
        lower.swap(first + column * size, second + column * size);
    }
}

/// Factors a general matrix via Householder QR (`m >= n`, or `A^T` when `m < n`).
pub(super) fn factor_qr_dense<Number: Real>(
    symbolic: &SymbolicRecord,
    matrix: &SparseMatrix<Number>,
    options: &SparseNumericFactorOptions,
) -> Result<FactorData, i32> {
    let (rows, columns, mut dense) = expand_sparse_to_dense(matrix);
    if rows != symbolic.rows || columns != symbolic.columns {
        return Err(STATUS_PARAMETER_ERROR);
    }
    apply_ignored_masks(
        &mut dense,
        rows,
        columns,
        &symbolic.ignored_rows,
        &symbolic.ignored_columns,
    );

    let wide_transposed = rows < columns;
    let (tall, narrow) = if wide_transposed {
        (columns, rows)
    } else {
        (rows, columns)
    };
    let permutation = symbolic.user_order.clone().unwrap_or_else(|| (0..narrow).collect());

    let mut work = vec![0.0; tall * narrow];
    for column in 0..narrow {
        let source_column = permutation[column];
        for row in 0..tall {
            work[row + column * tall] = if wide_transposed {
                dense[source_column + row * rows]
            } else {
                dense[row + source_column * rows]
            };
        }
    }

    let mut tau = vec![0.0; narrow];
    let mut reflectors: Vec<Vec<f64>> = Vec::with_capacity(narrow);
    for step in 0..narrow {
        let mut norm_sq = 0.0;
        for row in step..tall {
            let entry = work[row + step * tall];
            norm_sq += entry * entry;
        }
        let norm = norm_sq.sqrt();
        if norm == 0.0 {
            tau[step] = 0.0;
            reflectors.push(vec![0.0; tall - step]);
            continue;
        }
        let head = work[step + step * tall];
        let beta = if head >= 0.0 { -norm } else { norm };
        let scale = head - beta;
        let mut reflector = vec![0.0; tall - step];
        reflector[0] = 1.0;
        for row in step + 1..tall {
            reflector[row - step] = work[row + step * tall] / scale;
        }
        let factor = -scale / beta;
        tau[step] = factor;
        work[step + step * tall] = beta;
        for row in step + 1..tall {
            work[row + step * tall] = 0.0;
        }
        for column in step + 1..narrow {
            let mut dot = 0.0;
            for row in step..tall {
                dot += reflector[row - step] * work[row + column * tall];
            }
            let scaled = factor * dot;
            for row in step..tall {
                work[row + column * tall] -= scaled * reflector[row - step];
            }
        }
        reflectors.push(reflector);
    }

    let zero_tolerance = options.zero_tolerance.max(0.0);
    let mut upper = vec![0.0; narrow * narrow];
    for column in 0..narrow {
        for row in 0..=column {
            upper[row + column * narrow] = work[row + column * tall];
        }
        let diag = upper[column + column * narrow];
        if !diag.is_finite() || diag.abs() <= zero_tolerance {
            return Err(STATUS_MATRIX_IS_SINGULAR);
        }
    }

    let mut orthogonal = vec![0.0; tall * narrow];
    for column in 0..narrow {
        orthogonal[column + column * tall] = 1.0;
    }
    for step in (0..narrow).rev() {
        let factor = tau[step];
        if factor == 0.0 {
            continue;
        }
        let reflector = &reflectors[step];
        for column in step..narrow {
            let mut dot = 0.0;
            for row in step..tall {
                dot += reflector[row - step] * orthogonal[row + column * tall];
            }
            let scaled = factor * dot;
            for row in step..tall {
                orthogonal[row + column * tall] -= scaled * reflector[row - step];
            }
        }
    }

    Ok(FactorData::OrthogonalTriangular {
        tall,
        narrow,
        wide_transposed,
        permutation,
        orthogonal,
        upper,
    })
}

/// Factors a square matrix via LU with partial pivoting (or unpivoted).
pub(super) fn factor_lu_dense<Number: Real>(
    symbolic: &SymbolicRecord,
    matrix: &SparseMatrix<Number>,
    options: &SparseNumericFactorOptions,
) -> Result<FactorData, i32> {
    let (rows, columns, mut dense) = expand_sparse_to_dense(matrix);
    if rows != columns || rows != symbolic.rows {
        return Err(STATUS_PARAMETER_ERROR);
    }
    let size = rows;
    apply_ignored_masks(
        &mut dense,
        size,
        size,
        &symbolic.ignored_rows,
        &symbolic.ignored_columns,
    );

    let mut row_permutation: Vec<usize> = (0..size).collect();
    let column_permutation: Vec<usize> = (0..size).collect();
    let row_scaling = vec![1.0; size];
    let column_scaling = vec![1.0; size];
    let unpivoted = symbolic.factor_type == FACTOR_LU_UNPIVOTED;
    let zero_tolerance = options.zero_tolerance.max(0.0);

    let mut lower = vec![0.0; size * size];
    let mut upper = dense;
    for step in 0..size {
        lower[step + step * size] = 1.0;
        if !unpivoted {
            let mut best = step;
            let mut peak = upper[step + step * size].abs();
            for row in step + 1..size {
                let candidate = upper[row + step * size].abs();
                if candidate > peak {
                    peak = candidate;
                    best = row;
                }
            }
            if best != step {
                row_permutation.swap(step, best);
                for column in step..size {
                    upper.swap(step + column * size, best + column * size);
                }
                for column in 0..step {
                    lower.swap(step + column * size, best + column * size);
                }
            }
        }
        let pivot = upper[step + step * size];
        if !pivot.is_finite() || pivot.abs() <= zero_tolerance {
            return Err(STATUS_MATRIX_IS_SINGULAR);
        }
        for row in step + 1..size {
            let factor = upper[row + step * size] / pivot;
            lower[row + step * size] = factor;
            upper[row + step * size] = 0.0;
            for column in step + 1..size {
                upper[row + column * size] -= factor * upper[step + column * size];
            }
        }
    }

    Ok(FactorData::LowerUpper {
        size,
        row_permutation,
        column_permutation,
        row_scaling,
        column_scaling,
        lower,
        upper,
    })
}
