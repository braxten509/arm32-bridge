//! Coordinate conversion, sparse matrix-vector products, and dense matrix helpers for Accelerate Sparse.
//!
//! Used by `super::factor`, `super::solve`, `super::iterative`, and `super::register`.
//! Uses `super::types` and `super::super::samples::Real`.
//!
//! Main parts, in order: dense matrix read/write helpers, block-CSC extraction,
//! `_SparseConvertFromCoordinate`, and `_SparseSpMV`.

use std::collections::BTreeMap;
use std::ptr;

use super::super::samples::Real;
use super::types::{
    DenseMatrix, SparseAttributes, SparseMatrix, SparseMatrixStructure, ALLOCATED_BY_SPARSE, KIND_ORDINARY,
    KIND_SYMMETRIC, KIND_TRIANGULAR, KIND_UNIT_TRIANGULAR, TRIANGLE_LOWER,
};

/// Logical dimensions `(rows, columns)` of a `DenseMatrix`, honoring its transpose attribute.
pub fn dense_dimensions<Number: Real>(matrix: &DenseMatrix<Number>) -> (usize, usize) {
    let rows = matrix.row_count.max(0) as usize;
    let columns = matrix.column_count.max(0) as usize;
    if matrix.attributes.transposed() {
        (columns, rows)
    } else {
        (rows, columns)
    }
}

/// Reads logical `(row, column)` from a `DenseMatrix` as `f64`.
pub fn dense_read<Number: Real>(matrix: &DenseMatrix<Number>, row: usize, column: usize) -> f64 {
    if matrix.data.is_null() {
        return 0.0;
    }
    let stride = matrix.column_stride.max(1) as usize;
    let offset = if matrix.attributes.transposed() {
        column + row * stride
    } else {
        row + column * stride
    };
    unsafe { (*matrix.data.add(offset)).double() }
}

/// Writes `value` into logical `(row, column)` of a `DenseMatrix`.
pub fn dense_write<Number: Real>(matrix: &DenseMatrix<Number>, row: usize, column: usize, value: f64) {
    if matrix.data.is_null() {
        return;
    }
    let stride = matrix.column_stride.max(1) as usize;
    let offset = if matrix.attributes.transposed() {
        column + row * stride
    } else {
        row + column * stride
    };
    unsafe {
        *matrix.data.add(offset) = Number::from_double(value);
    }
}

/// Expands a block-CSC `SparseMatrix` into a logical column-major dense `Vec<f64>`.
///
/// Honors `attributes.kind`, `attributes.triangle`, and `attributes.transpose`.
pub fn expand_sparse_to_dense<Number: Real>(matrix: &SparseMatrix<Number>) -> (usize, usize, Vec<f64>) {
    let structure = &matrix.structure;
    let block_rows = structure.row_count.max(0) as usize;
    let block_columns = structure.column_count.max(0) as usize;
    let block_size = structure.block_size.max(1) as usize;
    let stored_rows = block_rows * block_size;
    let stored_columns = block_columns * block_size;
    let transposed = structure.attributes.transposed();
    let logical_rows = if transposed { stored_columns } else { stored_rows };
    let logical_columns = if transposed { stored_rows } else { stored_columns };
    let mut dense = vec![0.0; logical_rows * logical_columns];

    let kind = structure.attributes.kind();
    let lower = structure.attributes.triangle() == TRIANGLE_LOWER;
    let block_elements = block_size * block_size;

    let mut add_entry = |row: usize, column: usize, entry: f64| {
        if row >= stored_rows || column >= stored_columns {
            return;
        }
        let (target_row, target_column) = if transposed { (column, row) } else { (row, column) };
        dense[target_row + target_column * logical_rows] += entry;
    };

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
                        let entry =
                            unsafe { (*matrix.data.add(base + local_row + local_column * block_size)).double() };
                        match kind {
                            KIND_ORDINARY => add_entry(row, column, entry),
                            KIND_SYMMETRIC => {
                                let in_triangle = if lower { row >= column } else { row <= column };
                                if in_triangle {
                                    add_entry(row, column, entry);
                                    if row != column {
                                        add_entry(column, row, entry);
                                    }
                                }
                            }
                            KIND_TRIANGULAR => {
                                let in_triangle = if lower { row >= column } else { row <= column };
                                if in_triangle {
                                    add_entry(row, column, entry);
                                }
                            }
                            KIND_UNIT_TRIANGULAR => {
                                let in_strict = if lower { row > column } else { row < column };
                                if in_strict {
                                    add_entry(row, column, entry);
                                }
                            }
                            _ => add_entry(row, column, entry),
                        }
                    }
                }
            }
        }
    }

    if kind == KIND_UNIT_TRIANGULAR {
        let diagonal_count = stored_rows.min(stored_columns);
        for step in 0..diagonal_count {
            add_entry(step, step, 1.0);
        }
    }

    (logical_rows, logical_columns, dense)
}

/// Converts coordinate lists into block-CSC storage backed by `storage`.
#[allow(clippy::too_many_arguments)]
pub extern "C" fn convert_from_coordinate<Number: Real>(
    row_count: i32,
    column_count: i32,
    block_count: isize,
    block_size: u8,
    attributes: SparseAttributes,
    rows: *const i32,
    columns: *const i32,
    values: *const Number,
    storage: *mut u8,
    _workspace: *mut i32,
) -> SparseMatrix<Number> {
    let block_rows = row_count.max(0) as usize;
    let block_columns = column_count.max(0) as usize;
    let count = block_count.max(0) as usize;
    let size = block_size.max(1) as usize;
    let block_elements = size * size;
    let kind = attributes.kind();
    let lower = attributes.triangle() == TRIANGLE_LOWER;

    let mut buckets: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
    if !rows.is_null() && !columns.is_null() && !values.is_null() {
        for index in 0..count {
            let mut row = unsafe { *rows.add(index) };
            let mut column = unsafe { *columns.add(index) };
            if row < 0 || column < 0 || (row as usize) >= block_rows || (column as usize) >= block_columns {
                continue;
            }
            let mut transpose_block = false;
            if kind == KIND_TRIANGULAR || kind == KIND_UNIT_TRIANGULAR {
                let wrong = if lower { row < column } else { row > column };
                if wrong {
                    continue;
                }
            } else if kind == KIND_SYMMETRIC {
                let wrong = if lower { row < column } else { row > column };
                if wrong {
                    std::mem::swap(&mut row, &mut column);
                    transpose_block = true;
                }
            }
            let target = buckets
                .entry((column as usize, row as usize))
                .or_insert_with(|| vec![0.0; block_elements]);
            let base = index * block_elements;
            for local_column in 0..size {
                for local_row in 0..size {
                    let source_offset = if transpose_block {
                        local_column + local_row * size
                    } else {
                        local_row + local_column * size
                    };
                    let entry = unsafe { (*values.add(base + source_offset)).double() };
                    target[local_row + local_column * size] += entry;
                }
            }
        }
    }

    // The arrays lie in the caller's storage, so `SparseCleanup` must not free them: the header sets
    // the mark itself when it allocated that storage.
    let attributes = SparseAttributes {
        bits: attributes.bits & !ALLOCATED_BY_SPARSE,
    };
    let unique_blocks = buckets.len();
    let column_starts = storage as *mut isize;
    let starts_bytes = (block_columns + 1) * std::mem::size_of::<isize>();
    let row_indices = unsafe { storage.add(starts_bytes) } as *mut i32;
    let indices_bytes = unique_blocks * std::mem::size_of::<i32>();
    let alignment = std::mem::align_of::<Number>();
    let raw_data_offset = starts_bytes + indices_bytes;
    let aligned_data_offset = (raw_data_offset + alignment - 1) & !(alignment - 1);
    let data = unsafe { storage.add(aligned_data_offset) } as *mut Number;

    let mut per_column: Vec<Vec<(usize, Vec<f64>)>> = vec![Vec::new(); block_columns];
    for ((column, row), block_values) in buckets {
        per_column[column].push((row, block_values));
    }

    let mut written = 0usize;
    for (column, entries) in per_column.into_iter().enumerate() {
        unsafe { *column_starts.add(column) = written as isize };
        for (row, block_values) in entries {
            unsafe { *row_indices.add(written) = row as i32 };
            let base = written * block_elements;
            for (offset, entry) in block_values.into_iter().enumerate() {
                unsafe { *data.add(base + offset) = Number::from_double(entry) };
            }
            written += 1;
        }
    }
    unsafe { *column_starts.add(block_columns) = written as isize };

    SparseMatrix {
        structure: SparseMatrixStructure {
            row_count,
            column_count,
            column_starts,
            row_indices,
            attributes,
            block_size,
        },
        data,
    }
}

/// Computes `y = alpha * A * x` (or `y += alpha * A * x` when `accumulate` is true).
pub extern "C" fn sparse_multiply<Number: Real>(
    alpha: Number,
    matrix: SparseMatrix<Number>,
    input: DenseMatrix<Number>,
    accumulate: bool,
    output: DenseMatrix<Number>,
) {
    let scale = alpha.double();
    let structure = &matrix.structure;
    let block_rows = structure.row_count.max(0) as usize;
    let block_columns = structure.column_count.max(0) as usize;
    let block_size = structure.block_size.max(1) as usize;
    let stored_rows = block_rows * block_size;
    let stored_columns = block_columns * block_size;
    let transposed = structure.attributes.transposed();
    let (output_rows, right_columns) = dense_dimensions(&output);
    let (input_rows, _) = dense_dimensions(&input);

    if !accumulate {
        for column in 0..right_columns {
            for row in 0..output_rows {
                dense_write(&output, row, column, 0.0);
            }
        }
    }

    if scale == 0.0 || right_columns == 0 {
        return;
    }

    let kind = structure.attributes.kind();
    let lower = structure.attributes.triangle() == TRIANGLE_LOWER;
    let block_elements = block_size * block_size;

    let accumulate_entry = |row: usize, column: usize, entry: f64| {
        let (target_row, source_row) = if transposed { (column, row) } else { (row, column) };
        if target_row >= output_rows || source_row >= input_rows {
            return;
        }
        let scaled = scale * entry;
        for right_column in 0..right_columns {
            let product = scaled * dense_read(&input, source_row, right_column);
            let existing = dense_read(&output, target_row, right_column);
            dense_write(&output, target_row, right_column, existing + product);
        }
    };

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
                        let entry =
                            unsafe { (*matrix.data.add(base + local_row + local_column * block_size)).double() };
                        if entry == 0.0 {
                            continue;
                        }
                        match kind {
                            KIND_ORDINARY => accumulate_entry(row, column, entry),
                            KIND_SYMMETRIC => {
                                let in_triangle = if lower { row >= column } else { row <= column };
                                if in_triangle {
                                    accumulate_entry(row, column, entry);
                                    if row != column {
                                        accumulate_entry(column, row, entry);
                                    }
                                }
                            }
                            KIND_TRIANGULAR => {
                                let in_triangle = if lower { row >= column } else { row <= column };
                                if in_triangle {
                                    accumulate_entry(row, column, entry);
                                }
                            }
                            KIND_UNIT_TRIANGULAR => {
                                let in_strict = if lower { row > column } else { row < column };
                                if in_strict {
                                    accumulate_entry(row, column, entry);
                                }
                            }
                            _ => accumulate_entry(row, column, entry),
                        }
                    }
                }
            }
        }
    }

    if kind == KIND_UNIT_TRIANGULAR {
        let diagonal_count = stored_rows.min(stored_columns);
        for step in 0..diagonal_count {
            accumulate_entry(step, step, 1.0);
        }
    }
}

/// Allocates a standalone block-CSC `SparseMatrix` owned by `malloc` for `_SparseConvertFromOpaque`.
pub fn build_owned_sparse<Number: Real>(
    row_count: i32,
    column_count: i32,
    block_size: u8,
    attributes: SparseAttributes,
    entries: &[(i32, i32, Vec<f64>)],
) -> SparseMatrix<Number> {
    let block_columns = column_count.max(0) as usize;
    let size = block_size.max(1) as usize;
    let block_elements = size * size;
    let count = entries.len();
    let total_bytes = 32
        + (block_columns + 1) * std::mem::size_of::<isize>()
        + count * std::mem::size_of::<i32>()
        + count * block_elements * std::mem::size_of::<Number>();
    let storage = unsafe { libc::malloc(total_bytes.max(1)) as *mut u8 };
    if storage.is_null() {
        return SparseMatrix {
            structure: SparseMatrixStructure {
                row_count: -1,
                column_count: -1,
                column_starts: ptr::null_mut(),
                row_indices: ptr::null_mut(),
                attributes: SparseAttributes::default(),
                block_size: 0,
            },
            data: ptr::null_mut(),
        };
    }

    let mut rows = Vec::with_capacity(count);
    let mut columns = Vec::with_capacity(count);
    let mut flat_values = Vec::with_capacity(count * block_elements);
    for (row, column, block) in entries {
        rows.push(*row);
        columns.push(*column);
        for value in block {
            flat_values.push(Number::from_double(*value));
        }
    }
    let mut result = convert_from_coordinate(
        row_count,
        column_count,
        count as isize,
        block_size,
        attributes,
        rows.as_ptr(),
        columns.as_ptr(),
        flat_values.as_ptr(),
        storage,
        ptr::null_mut(),
    );
    result.structure.attributes.bits |= ALLOCATED_BY_SPARSE;
    result
}
