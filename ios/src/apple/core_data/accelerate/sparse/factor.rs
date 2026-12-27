//! Symbolic and numeric sparse matrix factorizations (Cholesky, LDLT, QR, CholeskyAtA, LU).
//!
//! Used by `super::solve`, `super::subfactors` and `super::register`. Uses `super::types`,
//! `super::dense_factors` and `super::super::samples::Real`.
//!
//! Main parts, in order: the symbolic and numeric records, ordering and ignored rows, building a
//! numeric factorization, then the C entry points.

use std::ptr;
use std::sync::{Arc, Mutex};

use super::super::samples::Real;
use super::dense_factors::{factor_lu_dense, factor_qr_dense, factor_symmetric_dense};
use super::types::{
    SparseAttributes, SparseMatrix, SparseMatrixStructure, SparseNumericFactorOptions, SparseOpaqueFactorization,
    SparseOpaqueSymbolicFactorization, SparseSymbolicFactorOptions, FACTOR_CHOLESKY, FACTOR_CHOLESKY_ATA, FACTOR_LDLT,
    FACTOR_LDLT_SBK, FACTOR_LDLT_TPP, FACTOR_LDLT_UNPIVOTED, FACTOR_LU, FACTOR_LU_SPP, FACTOR_LU_TPP,
    FACTOR_LU_UNPIVOTED, FACTOR_QR, MINIMUM_BUFFER_BYTES, ORDER_USER, STATUS_INTERNAL_ERROR, STATUS_OK,
    STATUS_PARAMETER_ERROR, STATUS_RELEASED,
};

/// Internal record held behind `SparseOpaqueSymbolicFactorization.factorization`.
pub struct SymbolicRecord {
    pub factor_type: u8,
    pub rows: usize,
    pub columns: usize,
    pub options: SparseSymbolicFactorOptions,
    pub user_order: Option<Vec<usize>>,
    pub ignored_rows: Vec<bool>,
    pub ignored_columns: Vec<bool>,
}

/// Diagonal block descriptor for `L D L^T`.
#[derive(Clone, Copy)]
pub enum PivotBlock {
    Single(f64),
    Pair(f64, f64, f64),
}

/// Computed numerical factors stored inside `NumericRecord`.
pub enum FactorData {
    Cholesky {
        size: usize,
        permutation: Vec<usize>,
        scaling: Vec<f64>,
        lower: Vec<f64>,
    },
    SymmetricIndefinite {
        size: usize,
        permutation: Vec<usize>,
        scaling: Vec<f64>,
        lower: Vec<f64>,
        diagonal: Vec<PivotBlock>,
    },
    OrthogonalTriangular {
        tall: usize,
        narrow: usize,
        wide_transposed: bool,
        permutation: Vec<usize>,
        orthogonal: Vec<f64>,
        upper: Vec<f64>,
    },
    LowerUpper {
        size: usize,
        row_permutation: Vec<usize>,
        column_permutation: Vec<usize>,
        row_scaling: Vec<f64>,
        column_scaling: Vec<f64>,
        lower: Vec<f64>,
        upper: Vec<f64>,
    },
}

/// Internal record held behind `SparseOpaqueFactorization.numeric_factorization`.
pub struct NumericRecord {
    pub symbolic: Arc<SymbolicRecord>,
    pub options: Mutex<SparseNumericFactorOptions>,
    pub data: Mutex<Option<FactorData>>,
    pub factor_storage: usize,
}

/// Reads a negative-terminated `ignoreRowsAndColumns` list into row/column masks.
fn read_ignored(pointer: *const i32, rows: usize, columns: usize, symmetric: bool) -> (Vec<bool>, Vec<bool>) {
    let mut ignored_rows = vec![false; rows];
    let mut ignored_columns = vec![false; columns];
    if pointer.is_null() {
        return (ignored_rows, ignored_columns);
    }
    let mut offset = 0usize;
    loop {
        let entry = unsafe { *pointer.add(offset) };
        if entry < 0 {
            break;
        }
        let index = entry as usize;
        if symmetric {
            if index < rows {
                ignored_rows[index] = true;
            }
            if index < columns {
                ignored_columns[index] = true;
            }
        } else if index < rows {
            ignored_rows[index] = true;
        } else if index - rows < columns {
            ignored_columns[index - rows] = true;
        }
        offset += 1;
    }
    (ignored_rows, ignored_columns)
}

/// Validates and copies a user permutation, or writes an identity permutation if requested.
fn resolve_order(options: &SparseSymbolicFactorOptions, size: usize) -> Result<Vec<usize>, i32> {
    if options.order_method == ORDER_USER && !options.order.is_null() {
        let mut seen = vec![false; size];
        let mut order = Vec::with_capacity(size);
        for index in 0..size {
            let value = unsafe { *options.order.add(index) };
            if value < 0 || (value as usize) >= size || seen[value as usize] {
                return Err(STATUS_PARAMETER_ERROR);
            }
            seen[value as usize] = true;
            order.push(value as usize);
        }
        return Ok(order);
    }
    let identity: Vec<usize> = (0..size).collect();
    if !options.order.is_null() {
        for (index, &value) in identity.iter().enumerate() {
            unsafe { *options.order.add(index) = value as i32 };
        }
    }
    Ok(identity)
}

/// Builds a `SparseOpaqueSymbolicFactorization` from a matrix structure and options.
fn build_symbolic(
    factor_type: u8,
    structure: *const SparseMatrixStructure,
    options: *const SparseSymbolicFactorOptions,
) -> SparseOpaqueSymbolicFactorization {
    if structure.is_null() {
        return SparseOpaqueSymbolicFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    let structure = unsafe { *structure };
    let block_size = structure.block_size.max(1) as usize;
    let stored_rows = structure.row_count.max(0) as usize * block_size;
    let stored_columns = structure.column_count.max(0) as usize * block_size;
    if stored_rows == 0 || stored_columns == 0 {
        return SparseOpaqueSymbolicFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    let (rows, columns) = if structure.attributes.transposed() {
        (stored_columns, stored_rows)
    } else {
        (stored_rows, stored_columns)
    };
    let symbolic_options = if options.is_null() {
        SparseSymbolicFactorOptions::default()
    } else {
        unsafe { *options }.normalized()
    };
    let is_symmetric = matches!(
        factor_type,
        FACTOR_CHOLESKY | FACTOR_LDLT | FACTOR_LDLT_UNPIVOTED | FACTOR_LDLT_SBK | FACTOR_LDLT_TPP
    );
    if is_symmetric && rows != columns {
        return SparseOpaqueSymbolicFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    let order_size = if matches!(factor_type, FACTOR_QR | FACTOR_CHOLESKY_ATA) {
        rows.min(columns)
    } else {
        rows
    };
    let user_order = match resolve_order(&symbolic_options, order_size) {
        Ok(order) => Some(order),
        Err(status) => return SparseOpaqueSymbolicFactorization::failed(status),
    };
    let (ignored_rows, ignored_columns) =
        read_ignored(symbolic_options.ignore_rows_and_columns, rows, columns, is_symmetric);

    let record = Arc::new(SymbolicRecord {
        factor_type,
        rows,
        columns,
        options: symbolic_options,
        user_order,
        ignored_rows,
        ignored_columns,
    });
    let element_count = (rows * columns).max(16);
    SparseOpaqueSymbolicFactorization {
        status: STATUS_OK,
        row_count: structure.row_count,
        column_count: structure.column_count,
        attributes: structure.attributes,
        block_size: structure.block_size,
        factor_type,
        factorization: Arc::into_raw(record) as *mut u8,
        workspace_size_float: (element_count * 4).max(MINIMUM_BUFFER_BYTES),
        workspace_size_double: (element_count * 8).max(MINIMUM_BUFFER_BYTES),
        factor_size_float: (element_count * 4).max(MINIMUM_BUFFER_BYTES),
        factor_size_double: (element_count * 8).max(MINIMUM_BUFFER_BYTES),
    }
}

/// Applies ignored row/column masks to a dense matrix (`1.0` on ignored diagonals, `0.0` off-diagonal).
pub(super) fn apply_ignored_masks(
    dense: &mut [f64],
    rows: usize,
    columns: usize,
    ignored_rows: &[bool],
    ignored_columns: &[bool],
) {
    for column in 0..columns {
        for row in 0..rows {
            if ignored_rows[row] || ignored_columns[column] {
                dense[row + column * rows] = if row == column { 1.0 } else { 0.0 };
            }
        }
    }
}

/// Runs the numeric factorization matching `symbolic.factor_type`.
fn compute_numeric<Number: Real>(
    symbolic: &SymbolicRecord,
    matrix: &SparseMatrix<Number>,
    options: &SparseNumericFactorOptions,
) -> Result<FactorData, i32> {
    match symbolic.factor_type {
        FACTOR_CHOLESKY | FACTOR_LDLT | FACTOR_LDLT_UNPIVOTED | FACTOR_LDLT_SBK | FACTOR_LDLT_TPP => {
            factor_symmetric_dense(symbolic, matrix, options)
        }
        FACTOR_QR | FACTOR_CHOLESKY_ATA => factor_qr_dense(symbolic, matrix, options),
        FACTOR_LU | FACTOR_LU_UNPIVOTED | FACTOR_LU_SPP | FACTOR_LU_TPP => factor_lu_dense(symbolic, matrix, options),
        _ => Err(STATUS_PARAMETER_ERROR),
    }
}

/// Builds a `SparseOpaqueFactorization` from a symbolic factorization and numeric matrix.
fn build_numeric<Number: Real>(
    symbolic_handle: &SparseOpaqueSymbolicFactorization,
    matrix: *const SparseMatrix<Number>,
    options: *const SparseNumericFactorOptions,
    factor_storage: *mut u8,
) -> SparseOpaqueFactorization {
    if symbolic_handle.status != STATUS_OK || symbolic_handle.factorization.is_null() || matrix.is_null() {
        return SparseOpaqueFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    let symbolic_pointer = symbolic_handle.factorization as *const SymbolicRecord;
    unsafe { Arc::increment_strong_count(symbolic_pointer) };
    let symbolic_arc = unsafe { Arc::from_raw(symbolic_pointer) };

    let numeric_options = if options.is_null() {
        SparseNumericFactorOptions::default()
    } else {
        unsafe { *options }
    };
    let matrix_ref = unsafe { &*matrix };
    let computed = compute_numeric(&symbolic_arc, matrix_ref, &numeric_options);
    let (status, data) = match computed {
        Ok(factor_data) => (STATUS_OK, Some(factor_data)),
        Err(code) => (code, None),
    };
    let dimension = symbolic_arc.rows.max(symbolic_arc.columns);
    let numeric_record = Arc::new(NumericRecord {
        symbolic: symbolic_arc,
        options: Mutex::new(numeric_options),
        data: Mutex::new(data),
        factor_storage: factor_storage as usize,
    });
    // Retain one extra reference on symbolic so the embedded copy remains valid if user destroys theirs.
    unsafe { Arc::increment_strong_count(symbolic_pointer) };

    SparseOpaqueFactorization {
        status,
        attributes: SparseAttributes::default(),
        symbolic_factorization: *symbolic_handle,
        // Storage that was handed in is the caller's. The header's own `SparseFactor` allocates it
        // itself when the program gave none, and then clears this flag so that destroying frees it.
        user_factor_storage: !factor_storage.is_null(),
        numeric_factorization: Arc::into_raw(numeric_record) as *mut u8,
        solve_workspace_required_static: MINIMUM_BUFFER_BYTES,
        solve_workspace_required_per_rhs: (dimension * std::mem::size_of::<Number>()).max(MINIMUM_BUFFER_BYTES),
    }
}

/// Symbolic factorization for symmetric matrices.
pub extern "C" fn symbolic_factor_symmetric(
    factor_type: u8,
    matrix: *const SparseMatrixStructure,
    options: *const SparseSymbolicFactorOptions,
) -> SparseOpaqueSymbolicFactorization {
    build_symbolic(factor_type, matrix, options)
}

/// Symbolic factorization for QR and CholeskyAtA matrices.
pub extern "C" fn symbolic_factor_qr(
    factor_type: u8,
    matrix: *const SparseMatrixStructure,
    options: *const SparseSymbolicFactorOptions,
) -> SparseOpaqueSymbolicFactorization {
    build_symbolic(factor_type, matrix, options)
}

/// Symbolic factorization for LU matrices.
pub extern "C" fn symbolic_factor_lu(
    factor_type: u8,
    matrix: *const SparseMatrixStructure,
    options: *const SparseSymbolicFactorOptions,
) -> SparseOpaqueSymbolicFactorization {
    build_symbolic(factor_type, matrix, options)
}

/// Increments the reference count of a symbolic factorization.
pub extern "C" fn retain_symbolic(factor: *mut SparseOpaqueSymbolicFactorization) {
    if factor.is_null() {
        return;
    }
    let handle = unsafe { &*factor };
    if handle.status == STATUS_OK && !handle.factorization.is_null() {
        unsafe { Arc::increment_strong_count(handle.factorization as *const SymbolicRecord) };
    }
}

/// Releases a symbolic factorization reference.
pub extern "C" fn destroy_symbolic(factor: *mut SparseOpaqueSymbolicFactorization) {
    if factor.is_null() {
        return;
    }
    let handle = unsafe { &mut *factor };
    if !handle.factorization.is_null() && handle.status != STATUS_RELEASED {
        unsafe { drop(Arc::from_raw(handle.factorization as *const SymbolicRecord)) };
        handle.factorization = ptr::null_mut();
        handle.status = STATUS_RELEASED;
    }
}

/// Returns the `SparseSymbolicFactorOptions` stored in a symbolic factorization.
pub extern "C" fn options_from_symbolic(factor: *mut SparseOpaqueSymbolicFactorization) -> SparseSymbolicFactorOptions {
    if factor.is_null() {
        return SparseSymbolicFactorOptions::default();
    }
    let handle = unsafe { &*factor };
    if handle.factorization.is_null() {
        return SparseSymbolicFactorOptions::default();
    }
    let record = unsafe { &*(handle.factorization as *const SymbolicRecord) };
    record.options.normalized()
}

/// Numeric factorization using a pre-computed symbolic factor.
pub extern "C" fn numeric_factor<Number: Real>(
    symbolic: *mut SparseOpaqueSymbolicFactorization,
    matrix: *const SparseMatrix<Number>,
    options: *const SparseNumericFactorOptions,
    factor_storage: *mut u8,
    _workspace: *mut u8,
) -> SparseOpaqueFactorization {
    if symbolic.is_null() {
        return SparseOpaqueFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    build_numeric(unsafe { &*symbolic }, matrix, options, factor_storage)
}

/// Combined symbolic + numeric factorization.
pub extern "C" fn combined_factor<Number: Real>(
    factor_type: u8,
    matrix: *const SparseMatrix<Number>,
    symbolic_options: *const SparseSymbolicFactorOptions,
    numeric_options: *const SparseNumericFactorOptions,
) -> SparseOpaqueFactorization {
    if matrix.is_null() {
        return SparseOpaqueFactorization::failed(STATUS_PARAMETER_ERROR);
    }
    let structure = unsafe { (*matrix).structure };
    let symbolic = build_symbolic(factor_type, &structure, symbolic_options);
    if symbolic.status != STATUS_OK {
        return SparseOpaqueFactorization::failed(symbolic.status);
    }
    let result = build_numeric(&symbolic, matrix, numeric_options, ptr::null_mut());
    // Release the temporary local reference; `result` holds its own references.
    let mut owned_symbolic = symbolic;
    destroy_symbolic(&mut owned_symbolic);
    result
}

/// Refactors a numeric factorization in place using new matrix values.
pub extern "C" fn refactor<Number: Real>(
    matrix: *const SparseMatrix<Number>,
    factorization: *mut SparseOpaqueFactorization,
    options: *const SparseNumericFactorOptions,
    _workspace: *mut u8,
) {
    if matrix.is_null() || factorization.is_null() {
        return;
    }
    let handle = unsafe { &mut *factorization };
    if handle.numeric_factorization.is_null() {
        handle.status = STATUS_INTERNAL_ERROR;
        return;
    }
    let record = unsafe { &*(handle.numeric_factorization as *const NumericRecord) };
    let numeric_options = if options.is_null() {
        *record.options.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    } else {
        let updated = unsafe { *options };
        *record.options.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = updated;
        updated
    };
    let matrix_ref = unsafe { &*matrix };
    match compute_numeric(&record.symbolic, matrix_ref, &numeric_options) {
        Ok(factor_data) => {
            *record.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(factor_data);
            handle.status = STATUS_OK;
        }
        Err(code) => {
            *record.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            handle.status = code;
        }
    }
}

/// Updates an LU factorization with modified entries by re-factoring from `new_matrix`.
pub extern "C" fn update_partial_refactor_lu<Number: Real>(
    factorization: *mut SparseOpaqueFactorization,
    _update_count: i32,
    _updated_indices: *const i32,
    new_matrix: SparseMatrix<Number>,
) {
    refactor(&new_matrix, factorization, ptr::null(), ptr::null_mut());
}

/// Increments the reference count of a numeric factorization.
pub extern "C" fn retain_numeric(factor: *mut SparseOpaqueFactorization) {
    if factor.is_null() {
        return;
    }
    let handle = unsafe { &*factor };
    if !handle.numeric_factorization.is_null() && handle.status != STATUS_RELEASED {
        unsafe { Arc::increment_strong_count(handle.numeric_factorization as *const NumericRecord) };
    }
    if !handle.symbolic_factorization.factorization.is_null() && handle.symbolic_factorization.status != STATUS_RELEASED
    {
        unsafe {
            Arc::increment_strong_count(handle.symbolic_factorization.factorization as *const SymbolicRecord);
        }
    }
}

/// Releases a numeric factorization reference and frees internal factor storage when last.
pub extern "C" fn destroy_numeric(factor: *mut SparseOpaqueFactorization) {
    if factor.is_null() {
        return;
    }
    let handle = unsafe { &mut *factor };
    if !handle.numeric_factorization.is_null() && handle.status != STATUS_RELEASED {
        let arc = unsafe { Arc::from_raw(handle.numeric_factorization as *const NumericRecord) };
        if Arc::strong_count(&arc) == 1 && !handle.user_factor_storage && arc.factor_storage != 0 {
            if let Some(deallocate) = arc.symbolic.options.deallocate {
                deallocate(arc.factor_storage as *mut u8);
            }
        }
        drop(arc);
        handle.numeric_factorization = ptr::null_mut();
        handle.status = STATUS_RELEASED;
    }
    if !handle.symbolic_factorization.factorization.is_null() && handle.symbolic_factorization.status != STATUS_RELEASED
    {
        destroy_symbolic(&mut handle.symbolic_factorization);
    }
}

/// Returns the `SparseNumericFactorOptions` stored in a numeric factorization.
pub extern "C" fn options_from_numeric(factor: *mut SparseOpaqueFactorization) -> SparseNumericFactorOptions {
    if factor.is_null() {
        return SparseNumericFactorOptions::default();
    }
    let handle = unsafe { &*factor };
    if handle.numeric_factorization.is_null() {
        return SparseNumericFactorOptions::default();
    }
    let record = unsafe { &*(handle.numeric_factorization as *const NumericRecord) };
    *record.options.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
