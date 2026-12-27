//! Matrix products and sums.
//!
//! Used by `super` (`matrix_kernels`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_product(
    this: Id,
    _: Sel,
    device: Id,
    transpose_left: u8,
    transpose_right: u8,
    rows: usize,
    columns: usize,
    interior: usize,
    alpha: f64,
    beta: f64,
) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags = [transpose_left != 0, transpose_right != 0, false, false];
        settings.sizes = [rows, columns, interior];
        settings.alpha = alpha;
        settings.beta = beta;
    });
    this
}

pub(super) extern "C" fn init_plain_product(
    this: Id,
    selector: Sel,
    device: Id,
    rows: usize,
    columns: usize,
    interior: usize,
) -> Id {
    init_product(this, selector, device, 0, 0, rows, columns, interior, 1.0, 0.0)
}

/// `result = alpha · op(left) · op(right) + beta · result`.
pub(super) extern "C" fn multiply(this: Id, _: Sel, command_buffer: Id, left: Id, right: Id, result: Id) {
    let found = settings(this);
    let [first, second, target] = [left, right, result].map(Table::of_matrix);
    let range = batch(this, target.matrices);
    let reads = [first.buffer, second.buffer];
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let [transpose_left, transpose_right, ..] = found.flags;
        let [rows, columns, interior] = found.sizes;
        for index in range.clone() {
            let left = Read::new(&first, index.min(first.matrices.saturating_sub(1)), found.origins[0]);
            let right = Read::new(&second, index.min(second.matrices.saturating_sub(1)), found.origins[1]);
            let old = Read::new(&target, index, found.origins[2]);
            let mut output = vec![0.0f32; rows * columns];
            super::super::picture::in_rows(&mut output, columns.max(1), |row, numbers| {
                for (column, value) in numbers.iter_mut().enumerate() {
                    let mut sum = 0.0f64;
                    for inner in 0..interior {
                        let near = if transpose_left {
                            left.at(inner, row)
                        } else {
                            left.at(row, inner)
                        };
                        let far = if transpose_right {
                            right.at(column, inner)
                        } else {
                            right.at(inner, column)
                        };
                        sum += f64::from(near) * f64::from(far);
                    }
                    let kept = if found.beta == 0.0 {
                        0.0
                    } else {
                        found.beta * f64::from(old.at(row, column))
                    };
                    *value = (found.alpha * sum + kept) as f32;
                }
            });
            let origin = found.origins[2];
            target.write_block(index, origin.x, origin.y, &output, rows, columns);
        }
    });
    [left, right].iter().for_each(|&matrix| arrays::note_read(matrix));
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_vector_product(
    this: Id,
    _: Sel,
    device: Id,
    transpose: u8,
    rows: usize,
    columns: usize,
    alpha: f64,
    beta: f64,
) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags[0] = transpose != 0;
        settings.sizes = [rows, columns, 0];
        settings.alpha = alpha;
        settings.beta = beta;
    });
    this
}

pub(super) extern "C" fn init_plain_vector_product(
    this: Id,
    selector: Sel,
    device: Id,
    rows: usize,
    columns: usize,
) -> Id {
    init_vector_product(this, selector, device, 0, rows, columns, 1.0, 0.0)
}

/// `result = alpha · op(matrix) · vector + beta · result`.
pub(super) extern "C" fn multiply_vector(this: Id, _: Sel, command_buffer: Id, matrix: Id, vector: Id, result: Id) {
    let found = settings(this);
    let first = Table::of_matrix(matrix);
    let second = Table::of_vector(vector);
    let target = Table::of_vector(result);
    let reads = [first.buffer, second.buffer];
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let [rows, columns, _] = found.sizes;
        let near = Read::new(&first, 0, found.origins[0]);
        let far = second.read(0);
        let old = target.read(0);
        let values: Vec<f32> = (0..rows)
            .map(|row| {
                let sum: f64 = (0..columns)
                    .map(|column| {
                        let entry = if found.flags[0] {
                            near.at(column, row)
                        } else {
                            near.at(row, column)
                        };
                        f64::from(entry) * f64::from(far.get(column).copied().unwrap_or(0.0))
                    })
                    .sum();
                let kept = if found.beta == 0.0 {
                    0.0
                } else {
                    found.beta * f64::from(old.get(row).copied().unwrap_or(0.0))
                };
                (found.alpha * sum + kept) as f32
            })
            .collect();
        target.write_block(0, 0, 0, &values, 1, values.len());
    });
    arrays::note_read(matrix);
    arrays::note_read(vector);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_sum(
    this: Id,
    _: Sel,
    device: Id,
    count: usize,
    rows: usize,
    columns: usize,
    transpose: u8,
) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.sizes = [rows, columns, count];
        settings.flags[0] = transpose != 0;
    });
    this
}

pub(super) extern "C" fn set_neuron(
    this: Id,
    _: Sel,
    kind: i32,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) {
    property_set(this, "neuronType", kind as u64);
    set_real(this, "a", first_value);
    set_real(this, "b", second_value);
    set_real(this, "c", third_value);
}

pub(super) extern "C" fn neuron_type(this: Id, _: Sel) -> i32 {
    whole(this, "neuronType", neurons::NONE) as i32
}

pub(crate) fn neuron_of(this: Id) -> Neuron {
    Neuron::new(
        whole(this, "neuronType", neurons::NONE),
        real(this, "a", 0.0),
        real(this, "b", 0.0),
        real(this, "c", 0.0),
    )
}

/// A vector's numbers, or nothing for nil.
pub(super) fn vector_values(table: Option<Table>) -> Vec<f32> {
    table.map(|table| table.read(0)).unwrap_or_default()
}

pub(super) fn vector_table(vector: Id) -> Option<Table> {
    (vector != 0).then(|| Table::of_vector(vector))
}

/// Sums several matrices, each scaled and shifted, then adds the bias and applies the neuron.
#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn add_matrices(
    this: Id,
    _: Sel,
    command_buffer: Id,
    sources: Id,
    result: Id,
    scale: Id,
    offset: Id,
    bias: Id,
    first: usize,
) {
    let found = settings(this);
    let neuron = neuron_of(this);
    let tables: Vec<Table> = collections::array_items(sources)
        .into_iter()
        .map(Table::of_matrix)
        .collect();
    let target = Table::of_matrix(result);
    let [scale, offset, bias] = [scale, offset, bias].map(vector_table);
    let mut reads: Vec<Id> = tables.iter().map(|table| table.buffer).collect();
    reads.extend([scale, offset, bias].iter().flatten().map(|table| table.buffer));
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let [rows, columns, count] = found.sizes;
        let [scales, offsets, biases] = [scale, offset, bias].map(vector_values);
        let mut output = vec![0.0f32; rows * columns];
        for (index, table) in tables.iter().take(count).enumerate() {
            let read = Read::new(table, first.min(table.matrices.saturating_sub(1)), found.origins[0]);
            let factor = scales.get(index).copied().unwrap_or(1.0);
            let shift = offsets.get(index).copied().unwrap_or(0.0);
            for (place, value) in output.iter_mut().enumerate() {
                let (row, column) = (place / columns, place % columns);
                let entry = if found.flags[0] {
                    read.at(column, row)
                } else {
                    read.at(row, column)
                };
                *value += factor * entry + shift;
            }
        }
        for (place, value) in output.iter_mut().enumerate() {
            let column = place % columns;
            *value = neuron.apply(*value + biases.get(column).copied().unwrap_or(0.0), column);
        }
        let origin = found.origins[2];
        target.write_block(0, origin.x, origin.y, &output, rows, columns);
    });
}
