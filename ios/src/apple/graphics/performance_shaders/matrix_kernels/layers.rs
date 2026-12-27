//! Fully connected layers and batch normalization on matrices.
//!
//! Used by `super` (`matrix_kernels`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// `result = neuron(input · weightsᵀ + bias)`: one row of weights for each output.
pub(super) extern "C" fn run_connected(
    this: Id,
    _: Sel,
    command_buffer: Id,
    input: Id,
    weights: Id,
    bias: Id,
    result: Id,
) {
    let neuron = neuron_of(this);
    let found = settings(this);
    let [from, weighed, target] = [input, weights, result].map(Table::of_matrix);
    let bias = vector_table(bias);
    let range = batch(this, from.matrices);
    let mut reads = vec![from.buffer, weighed.buffer];
    reads.extend(bias.map(|table| table.buffer));
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let biases = vector_values(bias);
        let weights = Read::new(&weighed, 0, found.origins[1]);
        let outputs = weighed.rows;
        let inputs = weighed.columns;
        for matrix in range.clone() {
            let read = Read::new(&from, matrix, found.origins[0]);
            let mut values = vec![0.0f32; from.rows * outputs];
            super::super::picture::in_rows(&mut values, outputs.max(1), |row, numbers| {
                for (output, value) in numbers.iter_mut().enumerate() {
                    let sum: f32 = (0..inputs)
                        .map(|input| read.at(row, input) * weights.at(output, input))
                        .sum();
                    *value = neuron.apply(sum + biases.get(output).copied().unwrap_or(0.0), output);
                }
            });
            let origin = found.origins[2];
            target.write_block(matrix, origin.x, origin.y, &values, from.rows, outputs);
        }
    });
    arrays::note_read(input);
}

/// The gradient for the layer's input: the gradient times the weights.
pub(super) extern "C" fn connected_data_gradient(
    _: Id,
    _: Sel,
    command_buffer: Id,
    gradient: Id,
    weights: Id,
    result: Id,
) {
    let [incoming, weighed, target] = [gradient, weights, result].map(Table::of_matrix);
    let reads = [incoming.buffer, weighed.buffer];
    states::record(command_buffer, &reads, &[target.buffer], &[], move || {
        let slopes = Read::new(&incoming, 0, MetalOrigin::default());
        let weights = Read::new(&weighed, 0, MetalOrigin::default());
        let values: Vec<f32> = (0..target.rows * target.columns)
            .map(|place| {
                let (row, input) = (place / target.columns, place % target.columns);
                (0..weighed.rows)
                    .map(|output| slopes.at(row, output) * weights.at(output, input))
                    .sum()
            })
            .collect();
        target.write(0, &values);
    });
}

/// The gradients for the weights and the bias, summed over all samples.
pub(super) extern "C" fn connected_weight_gradient(
    _: Id,
    _: Sel,
    command_buffer: Id,
    gradient: Id,
    input: Id,
    weights_result: Id,
    bias_result: Id,
) {
    let [incoming, from, target] = [gradient, input, weights_result].map(Table::of_matrix);
    let bias_target = vector_table(bias_result);
    let mut writes = vec![target.buffer];
    writes.extend(bias_target.map(|table| table.buffer));
    states::record(
        command_buffer,
        &[incoming.buffer, from.buffer],
        &writes,
        &[],
        move || {
            let slopes = Read::new(&incoming, 0, MetalOrigin::default());
            let samples = Read::new(&from, 0, MetalOrigin::default());
            let values: Vec<f32> = (0..target.rows * target.columns)
                .map(|place| {
                    let (output, feature) = (place / target.columns, place % target.columns);
                    (0..incoming.rows)
                        .map(|row| slopes.at(row, output) * samples.at(row, feature))
                        .sum()
                })
                .collect();
            target.write(0, &values);
            if let Some(bias_target) = bias_target {
                let sums: Vec<f32> = (0..incoming.columns)
                    .map(|output| (0..incoming.rows).map(|row| slopes.at(row, output)).sum())
                    .collect();
                bias_target.write_block(0, 0, 0, &sums, 1, sums.len());
            }
        },
    );
}

pub(super) extern "C" fn init_normalization(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    set_real(this, "epsilon", f32::EPSILON);
    this
}

/// Mean and variance of each column.
pub(super) fn column_statistics(values: &[f32], rows: usize, columns: usize) -> (Vec<f32>, Vec<f32>) {
    let count = rows.max(1) as f32;
    let means: Vec<f32> = (0..columns)
        .map(|column| (0..rows).map(|row| values[row * columns + column]).sum::<f32>() / count)
        .collect();
    let variances = (0..columns)
        .map(|column| {
            (0..rows)
                .map(|row| (values[row * columns + column] - means[column]).powi(2))
                .sum::<f32>()
                / count
        })
        .collect();
    (means, variances)
}

/// `gamma · (x − mean) / √(variance + epsilon) + beta`, column by column, then the neuron.
#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn normalize(
    this: Id,
    _: Sel,
    command_buffer: Id,
    input: Id,
    mean: Id,
    variance: Id,
    gamma: Id,
    beta: Id,
    result: Id,
) {
    let neuron = neuron_of(this);
    let measure = whole(this, "computeStatistics", 1) != 0;
    let epsilon = real(this, "epsilon", f32::EPSILON);
    let [from, target] = [input, result].map(Table::of_matrix);
    let [mean, variance, gamma, beta] = [mean, variance, gamma, beta].map(vector_table);
    let mut reads = vec![from.buffer];
    reads.extend([gamma, beta].iter().flatten().map(|table| table.buffer));
    let mut writes = vec![target.buffer];
    let measured = [mean, variance];
    let statistics = measured.iter().flatten().map(|table| table.buffer);
    if measure {
        writes.extend(statistics);
    } else {
        reads.extend(statistics);
    }
    states::record(command_buffer, &reads, &writes, &[], move || {
        let values = from.read(0);
        let (means, variances) = if measure {
            column_statistics(&values, from.rows, from.columns)
        } else {
            (vector_values(mean), vector_values(variance))
        };
        if measure {
            for (table, found) in [(mean, &means), (variance, &variances)] {
                if let Some(table) = table {
                    table.write_block(0, 0, 0, found, 1, found.len());
                }
            }
        }
        let [gammas, betas] = [gamma, beta].map(vector_values);
        let output: Vec<f32> = values
            .iter()
            .enumerate()
            .map(|(place, &value)| {
                let column = place % from.columns.max(1);
                let of = |list: &[f32], usual: f32| list.get(column).copied().unwrap_or(usual);
                let scaled = (value - of(&means, 0.0)) / (of(&variances, 1.0) + epsilon).sqrt();
                neuron.apply(of(&gammas, 1.0) * scaled + of(&betas, 0.0), column)
            })
            .collect();
        target.write(0, &output);
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn normalize_gradient(
    this: Id,
    _: Sel,
    command_buffer: Id,
    gradient: Id,
    input: Id,
    mean: Id,
    variance: Id,
    gamma: Id,
    beta: Id,
    result: Id,
    gamma_result: Id,
    beta_result: Id,
) {
    let epsilon = real(this, "epsilon", f32::EPSILON);
    let [incoming, from, target] = [gradient, input, result].map(Table::of_matrix);
    let [mean, variance, gamma, beta, gamma_target, beta_target] =
        [mean, variance, gamma, beta, gamma_result, beta_result].map(vector_table);
    let mut reads = vec![incoming.buffer, from.buffer];
    reads.extend([mean, variance, gamma, beta].iter().flatten().map(|table| table.buffer));
    let mut writes = vec![target.buffer];
    writes.extend([gamma_target, beta_target].iter().flatten().map(|table| table.buffer));
    states::record(command_buffer, &reads, &writes, &[], move || {
        let values = from.read(0);
        let slopes = incoming.read(0);
        let (rows, columns) = (from.rows, from.columns);
        let [means, variances, gammas] = [mean, variance, gamma].map(vector_values);
        let count = rows.max(1) as f32;
        let mut output = vec![0.0f32; values.len()];
        let mut gamma_sums = vec![0.0f32; columns];
        let mut beta_sums = vec![0.0f32; columns];
        for column in 0..columns {
            let of = |list: &[f32], usual: f32| list.get(column).copied().unwrap_or(usual);
            let spread = 1.0 / (of(&variances, 1.0) + epsilon).sqrt();
            let centered = |row: usize| (values[row * columns + column] - of(&means, 0.0)) * spread;
            let slope = |row: usize| slopes.get(row * columns + column).copied().unwrap_or(0.0);
            let total: f32 = (0..rows).map(slope).sum();
            let along: f32 = (0..rows).map(|row| slope(row) * centered(row)).sum();
            gamma_sums[column] = along;
            beta_sums[column] = total;
            for row in 0..rows {
                let kept = slope(row) - total / count - centered(row) * along / count;
                output[row * columns + column] = of(&gammas, 1.0) * spread * kept;
            }
        }
        target.write(0, &output);
        for (table, sums) in [(gamma_target, &gamma_sums), (beta_target, &beta_sums)] {
            if let Some(table) = table {
                table.write_block(0, 0, 0, sums, 1, sums.len());
            }
        }
    });
}
