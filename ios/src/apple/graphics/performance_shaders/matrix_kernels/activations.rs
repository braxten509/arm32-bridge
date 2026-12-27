//! Softmax, top values and neurons on matrices.
//!
//! Used by `super` (`matrix_kernels`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn init_sized(this: Id, _: Sel, device: Id, rows: usize, columns: usize) -> Id {
    start(this, device);
    keep_settings(this, |settings| settings.sizes = [rows, columns, 0]);
    this
}

/// The logarithms of each row's softmax.
pub(super) fn log_shares(row: &[f32]) -> Vec<f32> {
    let most = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let total: f32 = row.iter().map(|value| (value - most).exp()).sum();
    row.iter().map(|value| value - most - total.ln()).collect()
}

/// Runs `work` on each row of the block of one source matrix after another.
pub(super) fn by_rows(this: Id, command_buffer: Id, source: Id, result: Id, work: fn(Vec<f32>) -> Vec<f32>) {
    let found = settings(this);
    let from = Table::of_matrix(source);
    let target = Table::of_matrix(result);
    let range = batch(this, from.matrices);
    states::record(command_buffer, &[from.buffer], &[target.buffer], &[], move || {
        let [rows, columns, _] = found.sizes;
        for index in range.clone() {
            let read = Read::new(&from, index, found.origins[0]);
            let output: Vec<f32> = (0..rows)
                .flat_map(|row| work((0..columns).map(|column| read.at(row, column)).collect()))
                .collect();
            let origin = found.origins[2];
            target.write_block(index, origin.x, origin.y, &output, rows, columns);
        }
    });
    arrays::note_read(source);
}

pub(super) extern "C" fn soft_max(this: Id, _: Sel, command_buffer: Id, source: Id, result: Id) {
    by_rows(this, command_buffer, source, result, |row| {
        log_shares(&row).into_iter().map(f32::exp).collect()
    });
}

pub(super) extern "C" fn log_soft_max(this: Id, _: Sel, command_buffer: Id, source: Id, result: Id) {
    by_rows(this, command_buffer, source, result, |row| log_shares(&row));
}

/// Passes a gradient back through softmax, given the values it produced.
pub(super) fn backward(this: Id, command_buffer: Id, matrices: [Id; 3], logarithms: bool) {
    let found = settings(this);
    let [gradient, value, target] = matrices.map(Table::of_matrix);
    let range = batch(this, gradient.matrices);
    let reads = [gradient.buffer, value.buffer];
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let [rows, columns, _] = found.sizes;
        for index in range.clone() {
            let incoming = Read::new(&gradient, index, found.origins[0]);
            let produced = Read::new(&value, index, found.origins[1]);
            let output: Vec<f32> = (0..rows)
                .flat_map(|row| {
                    let shares: Vec<f32> = (0..columns)
                        .map(|column| {
                            let found = produced.at(row, column);
                            if logarithms {
                                found.exp()
                            } else {
                                found
                            }
                        })
                        .collect();
                    let slopes: Vec<f32> = (0..columns).map(|column| incoming.at(row, column)).collect();
                    let mixed: f32 = if logarithms {
                        slopes.iter().sum()
                    } else {
                        shares.iter().zip(&slopes).map(|(share, slope)| share * slope).sum()
                    };
                    (0..columns)
                        .map(|column| {
                            if logarithms {
                                slopes[column] - shares[column] * mixed
                            } else {
                                shares[column] * (slopes[column] - mixed)
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            let origin = found.origins[2];
            target.write_block(index, origin.x, origin.y, &output, rows, columns);
        }
    });
}

pub(super) extern "C" fn soft_max_gradient(this: Id, _: Sel, command_buffer: Id, gradient: Id, value: Id, result: Id) {
    backward(this, command_buffer, [gradient, value, result], false);
}

pub(super) extern "C" fn log_soft_max_gradient(
    this: Id,
    _: Sel,
    command_buffer: Id,
    gradient: Id,
    value: Id,
    result: Id,
) {
    backward(this, command_buffer, [gradient, value, result], true);
}

pub(super) extern "C" fn init_top(this: Id, _: Sel, device: Id, count: usize) -> Id {
    start(this, device);
    property_set(this, "numberOfTopKValues", count as u64);
    this
}

/// The largest numbers of each row and the columns they are in, largest first.
pub(super) extern "C" fn find_top(this: Id, _: Sel, command_buffer: Id, source: Id, indices: Id, values: Id) {
    let found = settings(this);
    let count = whole(this, "numberOfTopKValues", 1);
    let first_index = whole(this, "indexOffset", 0);
    let from = Table::of_matrix(source);
    let [index_table, value_table] = [indices, values].map(Table::of_matrix);
    let rows = match whole(this, "sourceRows", 0) {
        0 => from.rows,
        rows => rows,
    };
    let columns = match whole(this, "sourceColumns", 0) {
        0 => from.columns,
        columns => columns,
    };
    let range = batch(this, from.matrices);
    let writes = [index_table.buffer, value_table.buffer];
    states::record(command_buffer, &[from.buffer], &writes, &[], move || {
        for matrix in range.clone() {
            let read = Read::new(&from, matrix, found.origins[0]);
            let mut chosen = vec![0.0f32; rows * count];
            let mut places = vec![0.0f32; rows * count];
            for row in 0..rows {
                let mut all: Vec<(usize, f32)> = (0..columns).map(|column| (column, read.at(row, column))).collect();
                all.sort_by(|first, second| second.1.total_cmp(&first.1).then(first.0.cmp(&second.0)));
                for (rank, (column, value)) in all.into_iter().take(count).enumerate() {
                    chosen[row * count + rank] = value;
                    places[row * count + rank] = (column + first_index) as f32;
                }
            }
            let origin = found.origins[2];
            index_table.write_block(matrix, origin.x, origin.y, &places, rows, count);
            value_table.write_block(matrix, origin.x, origin.y, &chosen, rows, count);
        }
    });
    arrays::note_read(source);
}

/// Applies the neuron to each number of the source plus its column's bias.
pub(super) extern "C" fn run_neuron(this: Id, _: Sel, command_buffer: Id, source: Id, bias: Id, result: Id) {
    let neuron = neuron_of(this);
    let found = settings(this);
    let from = Table::of_matrix(source);
    let target = Table::of_matrix(result);
    let bias = vector_table(bias);
    let range = batch(this, from.matrices);
    let mut reads = vec![from.buffer];
    reads.extend(bias.map(|table| table.buffer));
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let biases = vector_values(bias);
        for matrix in range.clone() {
            let mut values = from.read(matrix);
            for (place, value) in values.iter_mut().enumerate() {
                let column = place % from.columns.max(1);
                *value = neuron.apply(*value + biases.get(column).copied().unwrap_or(0.0), column);
            }
            let origin = found.origins[2];
            target.write_block(matrix, origin.x, origin.y, &values, from.rows, from.columns);
        }
    });
    arrays::note_read(source);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn run_neuron_gradient(
    this: Id,
    _: Sel,
    command_buffer: Id,
    gradient: Id,
    source: Id,
    bias: Id,
    result: Id,
    bias_result: Id,
) {
    let neuron = neuron_of(this);
    let [incoming, from, target] = [gradient, source, result].map(Table::of_matrix);
    let bias = vector_table(bias);
    let bias_target = vector_table(bias_result);
    let mut reads = vec![incoming.buffer, from.buffer];
    reads.extend(bias.map(|table| table.buffer));
    let mut writes = vec![target.buffer];
    writes.extend(bias_target.map(|table| table.buffer));
    states::record(command_buffer, &reads, &writes, &[], move || {
        let biases = vector_values(bias);
        let mut sums = vec![0.0f32; from.columns];
        let slopes = incoming.read(0);
        let inputs = from.read(0);
        let values: Vec<f32> = inputs
            .iter()
            .zip(&slopes)
            .enumerate()
            .map(|(place, (&input, &slope))| {
                let column = place % from.columns.max(1);
                let shifted = input + biases.get(column).copied().unwrap_or(0.0);
                let passed = slope * neuron.slope(shifted, column);
                sums[column] += passed;
                passed
            })
            .collect();
        target.write(0, &values);
        if let Some(bias_target) = bias_target {
            bias_target.write_block(0, 0, 0, &sums, 1, sums.len());
        }
    });
}
