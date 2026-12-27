//! Old-style Accelerate Sparse BLAS opaque matrix and vector routines (`sparse_*`).
//!
//! Used by `super::register` and `_SparseConvertFromOpaque_*`. Uses `super::types`,
//! `super::convert`, and `super::super::samples::Real`.
//!
//! Main parts, in order: status/property constants, `OpaqueSparseMatrix`, creation and
//! insertion routines, extraction and property queries, BLAS operations, and conversion.

use std::collections::BTreeMap;
use std::ptr;

use super::super::samples::Real;
use super::convert::build_owned_sparse;
use super::types::{
    SparseAttributes, SparseMatrix, KIND_ORDINARY, KIND_SYMMETRIC, KIND_TRIANGULAR, TRIANGLE_LOWER, TRIANGLE_UPPER,
};

/// Sparse BLAS status constants from `Sparse/BLAS/Types.h`.
const SPARSE_SUCCESS: i32 = 0;
const SPARSE_ILLEGAL_PARAMETER: i32 = -1000;

/// Sparse BLAS matrix property bits from `Sparse/BLAS/Types.h`.
const SPARSE_UPPER_TRIANGULAR: u32 = 1;
const SPARSE_LOWER_TRIANGULAR: u32 = 2;
const SPARSE_UPPER_SYMMETRIC: u32 = 4;
const SPARSE_LOWER_SYMMETRIC: u32 = 8;

/// CBLAS order constants.
const CBLAS_ROW_MAJOR: i32 = 101;

/// CBLAS transpose constants.
const CBLAS_TRANS: i32 = 112;

/// Sparse norm selectors from `Sparse/BLAS/Types.h`.
const SPARSE_NORM_ONE: i32 = 171;
const SPARSE_NORM_TWO: i32 = 173;
const SPARSE_NORM_INF: i32 = 175;
const SPARSE_NORM_ROW_ONE: i32 = 179;

/// Heap-allocated opaque sparse matrix used by `sparse_matrix_double` and `sparse_matrix_float`.
pub struct OpaqueSparseMatrix {
    rows: usize,
    columns: usize,
    block_size: usize,
    properties: u32,
    entries: BTreeMap<(usize, usize), f64>,
}

impl OpaqueSparseMatrix {
    /// Creates an empty opaque matrix.
    fn new(rows: usize, columns: usize, block_size: usize) -> *mut Self {
        Box::into_raw(Box::new(Self {
            rows,
            columns,
            block_size: block_size.max(1),
            properties: 0,
            entries: BTreeMap::new(),
        }))
    }

    /// Inserts or sums one scalar entry `(row, column)`.
    fn insert(&mut self, row: isize, column: isize, value: f64) -> i32 {
        if row < 0 || column < 0 || (row as usize) >= self.rows || (column as usize) >= self.columns {
            return SPARSE_ILLEGAL_PARAMETER;
        }
        *self.entries.entry((row as usize, column as usize)).or_insert(0.0) += value;
        SPARSE_SUCCESS
    }

    /// Iterates every logical `(row, column, value)` honoring symmetry/triangular properties.
    fn for_each_logical(&self, mut visit: impl FnMut(usize, usize, f64)) {
        let symmetric_upper = (self.properties & SPARSE_UPPER_SYMMETRIC) != 0;
        let symmetric_lower = (self.properties & SPARSE_LOWER_SYMMETRIC) != 0;
        let triangular_upper = (self.properties & SPARSE_UPPER_TRIANGULAR) != 0;
        let triangular_lower = (self.properties & SPARSE_LOWER_TRIANGULAR) != 0;

        for (&(row, column), &value) in &self.entries {
            if symmetric_upper {
                if row <= column {
                    visit(row, column, value);
                    if row != column {
                        visit(column, row, value);
                    }
                }
            } else if symmetric_lower {
                if row >= column {
                    visit(row, column, value);
                    if row != column {
                        visit(column, row, value);
                    }
                }
            } else if triangular_upper {
                if row <= column {
                    visit(row, column, value);
                }
            } else if triangular_lower {
                if row >= column {
                    visit(row, column, value);
                }
            } else {
                visit(row, column, value);
            }
        }
    }
}

/// Creates a point-entry opaque sparse matrix (`sparse_matrix_create_double`/`float`).
pub extern "C" fn matrix_create(rows: isize, columns: isize) -> *mut OpaqueSparseMatrix {
    if rows <= 0 || columns <= 0 {
        return ptr::null_mut();
    }
    OpaqueSparseMatrix::new(rows as usize, columns as usize, 1)
}

/// Creates a fixed-block opaque sparse matrix (`sparse_matrix_block_create_*`).
pub extern "C" fn matrix_block_create(
    row_blocks: isize,
    column_blocks: isize,
    block_size: isize,
) -> *mut OpaqueSparseMatrix {
    if row_blocks <= 0 || column_blocks <= 0 || block_size <= 0 {
        return ptr::null_mut();
    }
    let size = block_size as usize;
    OpaqueSparseMatrix::new(row_blocks as usize * size, column_blocks as usize * size, size)
}

/// Destroys an opaque sparse matrix (`sparse_matrix_destroy`).
pub extern "C" fn matrix_destroy(matrix: *mut OpaqueSparseMatrix) -> i32 {
    if matrix.is_null() {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    unsafe { drop(Box::from_raw(matrix)) };
    SPARSE_SUCCESS
}

/// Commits pending insertions (`sparse_commit`).
pub extern "C" fn commit(matrix: *mut OpaqueSparseMatrix) -> i32 {
    if matrix.is_null() {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    SPARSE_SUCCESS
}

/// Returns the number of rows (`sparse_get_matrix_number_of_rows`).
pub extern "C" fn matrix_number_of_rows(matrix: *const OpaqueSparseMatrix) -> isize {
    if matrix.is_null() {
        0
    } else {
        unsafe { (*matrix).rows as isize }
    }
}

/// Returns the number of columns (`sparse_get_matrix_number_of_columns`).
pub extern "C" fn matrix_number_of_columns(matrix: *const OpaqueSparseMatrix) -> isize {
    if matrix.is_null() {
        0
    } else {
        unsafe { (*matrix).columns as isize }
    }
}

/// Returns whether a property flag is set (`sparse_get_matrix_property`).
pub extern "C" fn get_matrix_property(matrix: *const OpaqueSparseMatrix, property: u32) -> i32 {
    if matrix.is_null() {
        return 0;
    }
    if (unsafe { (*matrix).properties } & property) != 0 {
        1
    } else {
        0
    }
}

/// Sets a property flag on an opaque sparse matrix (`sparse_set_matrix_property`).
pub extern "C" fn set_matrix_property(matrix: *mut OpaqueSparseMatrix, property: u32) -> i32 {
    if matrix.is_null() {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    unsafe { (*matrix).properties |= property };
    SPARSE_SUCCESS
}

/// Returns the block size for a row or column (`sparse_get_block_dimension_for_*`).
pub extern "C" fn block_dimension(matrix: *const OpaqueSparseMatrix, _index: isize) -> isize {
    if matrix.is_null() {
        0
    } else {
        unsafe { (*matrix).block_size as isize }
    }
}

/// Inserts a single scalar entry (`sparse_insert_entry_*`).
pub extern "C" fn insert_entry<Number: Real>(
    matrix: *mut OpaqueSparseMatrix,
    value: Number,
    row: isize,
    column: isize,
) -> i32 {
    if matrix.is_null() {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    unsafe { (*matrix).insert(row, column, value.double()) }
}

/// Inserts arrays of `(value, row, column)` entries (`sparse_insert_entries_*`).
pub extern "C" fn insert_entries<Number: Real>(
    matrix: *mut OpaqueSparseMatrix,
    count: isize,
    values: *const Number,
    rows: *const isize,
    columns: *const isize,
) -> i32 {
    if matrix.is_null() || count < 0 || (count > 0 && (values.is_null() || rows.is_null() || columns.is_null())) {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &mut *matrix };
    for index in 0..count as usize {
        let status = matrix.insert(unsafe { *rows.add(index) }, unsafe { *columns.add(index) }, unsafe {
            (*values.add(index)).double()
        });
        if status != SPARSE_SUCCESS {
            return status;
        }
    }
    SPARSE_SUCCESS
}

/// Inserts a sparse row (`sparse_insert_row_*`).
pub extern "C" fn insert_row<Number: Real>(
    matrix: *mut OpaqueSparseMatrix,
    row: isize,
    count: isize,
    values: *const Number,
    columns: *const isize,
) -> i32 {
    if matrix.is_null() || count < 0 || (count > 0 && (values.is_null() || columns.is_null())) {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &mut *matrix };
    for index in 0..count as usize {
        let status = matrix.insert(row, unsafe { *columns.add(index) }, unsafe {
            (*values.add(index)).double()
        });
        if status != SPARSE_SUCCESS {
            return status;
        }
    }
    SPARSE_SUCCESS
}

/// Inserts a sparse column (`sparse_insert_col_*`).
pub extern "C" fn insert_column<Number: Real>(
    matrix: *mut OpaqueSparseMatrix,
    column: isize,
    count: isize,
    values: *const Number,
    rows: *const isize,
) -> i32 {
    if matrix.is_null() || count < 0 || (count > 0 && (values.is_null() || rows.is_null())) {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &mut *matrix };
    for index in 0..count as usize {
        let status = matrix.insert(unsafe { *rows.add(index) }, column, unsafe {
            (*values.add(index)).double()
        });
        if status != SPARSE_SUCCESS {
            return status;
        }
    }
    SPARSE_SUCCESS
}

/// Inserts a dense block into a block-structured sparse matrix (`sparse_insert_block_*`).
pub extern "C" fn insert_block<Number: Real>(
    matrix: *mut OpaqueSparseMatrix,
    values: *const Number,
    row_stride: isize,
    column_stride: isize,
    block_row: isize,
    block_column: isize,
) -> i32 {
    if matrix.is_null() || values.is_null() || block_row < 0 || block_column < 0 {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &mut *matrix };
    let size = matrix.block_size;
    for local_row in 0..size {
        for local_column in 0..size {
            let offset = local_row as isize * row_stride + local_column as isize * column_stride;
            let value = unsafe { (*values.offset(offset)).double() };
            let status = matrix.insert(
                block_row * size as isize + local_row as isize,
                block_column * size as isize + local_column as isize,
                value,
            );
            if status != SPARSE_SUCCESS {
                return status;
            }
        }
    }
    SPARSE_SUCCESS
}

/// Extracts nonzeros from a row (`sparse_extract_sparse_row_*`).
#[allow(clippy::too_many_arguments)]
pub extern "C" fn extract_sparse_row<Number: Real>(
    matrix: *const OpaqueSparseMatrix,
    row: isize,
    column_start: isize,
    column_end: *mut isize,
    capacity: isize,
    values: *mut Number,
    columns: *mut isize,
) -> isize {
    if matrix.is_null() || row < 0 || capacity < 0 {
        return SPARSE_ILLEGAL_PARAMETER as isize;
    }
    let matrix = unsafe { &*matrix };
    let target_row = row as usize;
    let start = column_start.max(0) as usize;
    let mut written = 0usize;
    let mut last_column = start;
    for (&(entry_row, entry_column), &value) in &matrix.entries {
        if entry_row == target_row && entry_column >= start {
            if written >= capacity as usize {
                break;
            }
            if !values.is_null() {
                unsafe { *values.add(written) = Number::from_double(value) };
            }
            if !columns.is_null() {
                unsafe { *columns.add(written) = entry_column as isize };
            }
            last_column = entry_column + 1;
            written += 1;
        }
    }
    if !column_end.is_null() {
        unsafe { *column_end = last_column as isize };
    }
    written as isize
}

/// Extracts nonzeros from a column (`sparse_extract_sparse_column_*`).
#[allow(clippy::too_many_arguments)]
pub extern "C" fn extract_sparse_column<Number: Real>(
    matrix: *const OpaqueSparseMatrix,
    column: isize,
    row_start: isize,
    row_end: *mut isize,
    capacity: isize,
    values: *mut Number,
    rows: *mut isize,
) -> isize {
    if matrix.is_null() || column < 0 || capacity < 0 {
        return SPARSE_ILLEGAL_PARAMETER as isize;
    }
    let matrix = unsafe { &*matrix };
    let target_column = column as usize;
    let start = row_start.max(0) as usize;
    let mut written = 0usize;
    let mut last_row = start;
    for (&(entry_row, entry_column), &value) in &matrix.entries {
        if entry_column == target_column && entry_row >= start {
            if written >= capacity as usize {
                break;
            }
            if !values.is_null() {
                unsafe { *values.add(written) = Number::from_double(value) };
            }
            if !rows.is_null() {
                unsafe { *rows.add(written) = entry_row as isize };
            }
            last_row = entry_row + 1;
            written += 1;
        }
    }
    if !row_end.is_null() {
        unsafe { *row_end = last_row as isize };
    }
    written as isize
}

/// Computes `y += alpha * op(A) * x` (`sparse_matrix_vector_product_dense_*`).
pub extern "C" fn matrix_vector_product_dense<Number: Real>(
    trans: i32,
    alpha: Number,
    matrix: *const OpaqueSparseMatrix,
    input: *const Number,
    input_stride: isize,
    output: *mut Number,
    output_stride: isize,
) -> i32 {
    if matrix.is_null() || input.is_null() || output.is_null() {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &*matrix };
    let transposed = trans == CBLAS_TRANS;
    let scale = alpha.double();
    matrix.for_each_logical(|row, column, value| {
        let (target, source) = if transposed { (column, row) } else { (row, column) };
        let input_entry = unsafe { (*input.offset(source as isize * input_stride)).double() };
        let slot = unsafe { output.offset(target as isize * output_stride) };
        let existing = unsafe { (*slot).double() };
        unsafe { *slot = Number::from_double(existing + scale * value * input_entry) };
    });
    SPARSE_SUCCESS
}

/// Computes `C += alpha * op(A) * B` (`sparse_matrix_product_dense_*`).
#[allow(clippy::too_many_arguments)]
pub extern "C" fn matrix_product_dense<Number: Real>(
    order: i32,
    trans: i32,
    columns: isize,
    alpha: Number,
    matrix: *const OpaqueSparseMatrix,
    right: *const Number,
    right_leading: isize,
    output: *mut Number,
    output_leading: isize,
) -> i32 {
    if matrix.is_null() || right.is_null() || output.is_null() || columns < 0 {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &*matrix };
    let transposed = trans == CBLAS_TRANS;
    let scale = alpha.double();
    let row_major = order == CBLAS_ROW_MAJOR;
    for col_index in 0..columns as usize {
        matrix.for_each_logical(|row, column, value| {
            let (target, source) = if transposed { (column, row) } else { (row, column) };
            let right_offset = if row_major {
                source as isize * right_leading + col_index as isize
            } else {
                source as isize + col_index as isize * right_leading
            };
            let output_offset = if row_major {
                target as isize * output_leading + col_index as isize
            } else {
                target as isize + col_index as isize * output_leading
            };
            let entry = unsafe { (*right.offset(right_offset)).double() };
            let slot = unsafe { output.offset(output_offset) };
            let existing = unsafe { (*slot).double() };
            unsafe { *slot = Number::from_double(existing + scale * value * entry) };
        });
    }
    SPARSE_SUCCESS
}

/// Triangular solve `T X = alpha * X` in place (`sparse_matrix_triangular_solve_dense_*`).
#[allow(clippy::too_many_arguments)]
pub extern "C" fn matrix_triangular_solve_dense<Number: Real>(
    order: i32,
    trans: i32,
    columns: isize,
    alpha: Number,
    matrix: *const OpaqueSparseMatrix,
    values: *mut Number,
    leading: isize,
) -> i32 {
    if matrix.is_null() || values.is_null() || columns < 0 {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let matrix = unsafe { &*matrix };
    if matrix.rows != matrix.columns {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let size = matrix.rows;
    let transposed = trans == CBLAS_TRANS;
    let row_major = order == CBLAS_ROW_MAJOR;
    let scale = alpha.double();
    let lower_stored = (matrix.properties & SPARSE_LOWER_TRIANGULAR) != 0;
    let solve_lower = lower_stored ^ transposed;

    let mut dense = vec![0.0; size * size];
    matrix.for_each_logical(|row, column, value| {
        let (target_row, target_col) = if transposed { (column, row) } else { (row, column) };
        dense[target_row + target_col * size] += value;
    });

    for col_index in 0..columns as usize {
        let mut work: Vec<f64> = (0..size)
            .map(|row| {
                let offset = if row_major {
                    row as isize * leading + col_index as isize
                } else {
                    row as isize + col_index as isize * leading
                };
                unsafe { (*values.offset(offset)).double() * scale }
            })
            .collect();
        if solve_lower {
            for row in 0..size {
                let mut sum = work[row];
                for step in 0..row {
                    sum -= dense[row + step * size] * work[step];
                }
                let diag = dense[row + row * size];
                work[row] = if diag == 0.0 { 0.0 } else { sum / diag };
            }
        } else {
            for row in (0..size).rev() {
                let mut sum = work[row];
                for step in row + 1..size {
                    sum -= dense[row + step * size] * work[step];
                }
                let diag = dense[row + row * size];
                work[row] = if diag == 0.0 { 0.0 } else { sum / diag };
            }
        }
        for (row, &result) in work.iter().enumerate() {
            let offset = if row_major {
                row as isize * leading + col_index as isize
            } else {
                row as isize + col_index as isize * leading
            };
            unsafe { *values.offset(offset) = Number::from_double(result) };
        }
    }
    SPARSE_SUCCESS
}

/// Triangular solve for a single dense vector (`sparse_vector_triangular_solve_dense_*`).
pub extern "C" fn vector_triangular_solve_dense<Number: Real>(
    trans: i32,
    alpha: Number,
    matrix: *const OpaqueSparseMatrix,
    values: *mut Number,
    stride: isize,
) -> i32 {
    if matrix.is_null() || values.is_null() || stride <= 0 {
        return SPARSE_ILLEGAL_PARAMETER;
    }
    let size = unsafe { (*matrix).rows };
    let mut packed: Vec<Number> = (0..size)
        .map(|row| unsafe { *values.offset(row as isize * stride) })
        .collect();
    let status = matrix_triangular_solve_dense(102, trans, 1, alpha, matrix, packed.as_mut_ptr(), size as isize);
    for (row, value) in packed.into_iter().enumerate() {
        unsafe { *values.offset(row as isize * stride) = value };
    }
    status
}

/// Sum of diagonal entries (`sparse_matrix_trace_*`).
pub extern "C" fn matrix_trace<Number: Real>(matrix: *const OpaqueSparseMatrix) -> Number {
    if matrix.is_null() {
        return Number::ZERO;
    }
    let matrix = unsafe { &*matrix };
    let mut total = 0.0;
    for index in 0..matrix.rows.min(matrix.columns) {
        if let Some(&value) = matrix.entries.get(&(index, index)) {
            total += value;
        }
    }
    Number::from_double(total)
}

/// Matrix norm (`sparse_matrix_norm_*`).
pub extern "C" fn matrix_norm<Number: Real>(matrix: *const OpaqueSparseMatrix, norm: i32) -> Number {
    if matrix.is_null() {
        return Number::ZERO;
    }
    let matrix = unsafe { &*matrix };
    match norm {
        SPARSE_NORM_ONE => {
            let mut column_sums = vec![0.0; matrix.columns];
            matrix.for_each_logical(|_row, column, value| column_sums[column] += value.abs());
            Number::from_double(column_sums.into_iter().fold(0.0_f64, f64::max))
        }
        SPARSE_NORM_INF => {
            let mut row_sums = vec![0.0; matrix.rows];
            matrix.for_each_logical(|row, _column, value| row_sums[row] += value.abs());
            Number::from_double(row_sums.into_iter().fold(0.0_f64, f64::max))
        }
        SPARSE_NORM_TWO | SPARSE_NORM_ROW_ONE => {
            let mut sum_sq = 0.0;
            matrix.for_each_logical(|_row, _column, value| sum_sq += value * value);
            Number::from_double(sum_sq.sqrt())
        }
        _ => Number::ZERO,
    }
}

/// Sparse vector norm (`sparse_vector_norm_*`).
pub extern "C" fn vector_norm_sparse<Number: Real>(
    count: isize,
    values: *const Number,
    _indices: *const isize,
    norm: i32,
) -> Number {
    if count <= 0 || values.is_null() {
        return Number::ZERO;
    }
    let items = (0..count as usize).map(|index| unsafe { (*values.add(index)).double() });
    let result = match norm {
        SPARSE_NORM_ONE => items.map(f64::abs).sum(),
        SPARSE_NORM_INF => items.map(f64::abs).fold(0.0_f64, f64::max),
        _ => items.map(|value| value * value).sum::<f64>().sqrt(),
    };
    Number::from_double(result)
}

/// Inner product of a sparse vector and dense vector (`sparse_inner_product_dense_*`).
pub extern "C" fn inner_product_dense<Number: Real>(
    count: isize,
    values: *const Number,
    indices: *const isize,
    dense: *const Number,
    stride: isize,
) -> Number {
    if count <= 0 || values.is_null() || indices.is_null() || dense.is_null() {
        return Number::ZERO;
    }
    let sum: f64 = (0..count as usize)
        .map(|index| unsafe {
            let slot = *indices.add(index);
            (*values.add(index)).double() * (*dense.offset(slot * stride)).double()
        })
        .sum();
    Number::from_double(sum)
}

/// Adds a scaled sparse vector into a dense vector (`sparse_vector_add_with_scale_*`).
pub extern "C" fn vector_add_with_scale<Number: Real>(
    count: isize,
    alpha: Number,
    values: *const Number,
    indices: *const isize,
    dense: *mut Number,
    stride: isize,
) {
    if count <= 0 || values.is_null() || indices.is_null() || dense.is_null() {
        return;
    }
    let scale = alpha.double();
    for index in 0..count as usize {
        unsafe {
            let target = dense.offset(*indices.add(index) * stride);
            *target = Number::from_double((*target).double() + scale * (*values.add(index)).double());
        }
    }
}

/// Converts an opaque `sparse_matrix_*` into a `SparseMatrix_*` (`_SparseConvertFromOpaque_*`).
pub extern "C" fn convert_from_opaque<Number: Real>(matrix: *const OpaqueSparseMatrix) -> SparseMatrix<Number> {
    if matrix.is_null() {
        return build_owned_sparse(0, 0, 1, SparseAttributes::default(), &[]);
    }
    let matrix = unsafe { &*matrix };
    let (kind, triangle) = match matrix.properties {
        props if props & SPARSE_UPPER_SYMMETRIC != 0 => (KIND_SYMMETRIC, TRIANGLE_UPPER),
        props if props & SPARSE_LOWER_SYMMETRIC != 0 => (KIND_SYMMETRIC, TRIANGLE_LOWER),
        props if props & SPARSE_UPPER_TRIANGULAR != 0 => (KIND_TRIANGULAR, TRIANGLE_UPPER),
        props if props & SPARSE_LOWER_TRIANGULAR != 0 => (KIND_TRIANGULAR, TRIANGLE_LOWER),
        _ => (KIND_ORDINARY, TRIANGLE_UPPER),
    };
    let attributes = SparseAttributes::build(false, triangle, kind, true);
    let entries: Vec<(i32, i32, Vec<f64>)> = matrix
        .entries
        .iter()
        .map(|(&(row, column), &value)| (row as i32, column as i32, vec![value]))
        .collect();
    build_owned_sparse(matrix.rows as i32, matrix.columns as i32, 1, attributes, &entries)
}
