//! The BNNS backward passes: gradients of the activations and of the first five layer kinds.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layers` for the layer shapes,
//! `super::layer_kinds` for batches, `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: activation gradients, one function per layer kind, dispatch, the two backward
//! apply functions and `register`.

use super::filters::{matrix_of, Filter, Work};
use super::layer_kinds::{load_batch, one_input, store_batch, Gradients, Layer};
use super::layers::{Convolution, Matrix, Window};
use super::{described, Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

const DONE: i32 = 0;
const FAILED: i32 = -1;

impl Activation {
    /// The slope of the function at `x`, for every function but the two softmaxes.
    fn slope(&self, x: f32) -> f32 {
        let (alpha, beta) = (self.alpha, self.beta);
        let sigmoid = |x: f32| 1.0 / (1.0 + (-x).exp());
        let step = |on: bool| if on { 1.0 } else { 0.0 };
        match self.function {
            1 => step(x > 0.0),
            2 => {
                if x >= 0.0 {
                    1.0
                } else {
                    alpha
                }
            }
            3 => sigmoid(x) * (1.0 - sigmoid(x)),
            4 => 1.0 - x.tanh() * x.tanh(),
            5 => alpha * beta * (1.0 - (beta * x).tanh().powi(2)),
            6 => x.signum(),
            7 => alpha,
            8 => step(x > alpha.min(beta) && x < beta.max(alpha)),
            12 => {
                let inner = (0.797_884_6 * (x + 0.044_715 * x * x * x)).tanh();
                let growth = 0.797_884_6 * (1.0 + 3.0 * 0.044_715 * x * x);
                0.5 * (1.0 + inner) + 0.5 * x * (1.0 - inner * inner) * growth
            }
            15 => 2.5 * sigmoid(x * 2.5) * (1.0 - sigmoid(x * 2.5)),
            16 => sigmoid(x),
            18 => {
                if x >= 0.0 {
                    1.0
                } else {
                    alpha * x.exp()
                }
            }
            19 => {
                if x >= 0.0 {
                    step(x < beta)
                } else {
                    alpha
                }
            }
            24 if x < 0.0 && alpha != 0.0 => (x / alpha).exp(),
            30 => {
                if x >= 3.0 {
                    1.0
                } else if x <= -3.0 {
                    0.0
                } else {
                    (2.0 * x + 3.0) / 6.0
                }
            }
            31 => sigmoid(x) + x * sigmoid(x) * (1.0 - sigmoid(x)),
            _ => 1.0,
        }
    }

    /// Turns the gradient after the function into the gradient before it; `raw` is what went in.
    pub(super) fn pull_back(&self, raw: &[f32], delta: &mut [f32], row: usize) {
        if self.function == 0 {
            return;
        }
        // Softmax (11) and its logarithm (21) mix the values of one row.
        if self.function == 11 || self.function == 21 {
            let beta = if self.beta == 0.0 { 1.0 } else { self.beta };
            let mut chances = raw.to_vec();
            let softmax = Activation { function: 11, ..*self };
            softmax.apply(&mut chances, row);
            for (chances, delta) in chances.chunks(row.max(1)).zip(delta.chunks_mut(row.max(1))) {
                if self.function == 11 {
                    let mean: f32 = chances.iter().zip(delta.iter()).map(|(s, d)| s * d).sum();
                    for (delta, &chance) in delta.iter_mut().zip(chances) {
                        *delta = beta * chance * (*delta - mean);
                    }
                } else {
                    let total: f32 = delta.iter().sum();
                    for (delta, &chance) in delta.iter_mut().zip(chances) {
                        *delta = beta * (*delta - chance * total);
                    }
                }
            }
        } else {
            for (delta, &x) in delta.iter_mut().zip(raw) {
                *delta *= self.slope(x);
            }
        }
    }
}

/// The sum of each channel plane, which is the gradient of a per-channel bias.
pub(super) fn channel_sums(totals: &mut Vec<f32>, delta: &[f32], plane: usize) {
    for (channel, values) in delta.chunks(plane.max(1)).enumerate() {
        if totals.len() <= channel {
            totals.resize(channel + 1, 0.0);
        }
        totals[channel] += values.iter().sum::<f32>();
    }
}

fn fully_connected(weights: &[f32], column_major: bool, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Gradients {
    let (count, outputs) = (inputs[0][0].len(), deltas[0].len());
    let mut made = Gradients {
        weights: vec![0.0; count * outputs],
        bias: vec![0.0; outputs],
        ..Gradients::default()
    };
    for (entry, delta) in inputs.iter().zip(deltas) {
        let input = &entry[0];
        let mut back = vec![0.0; count];
        for (target, &change) in delta.iter().enumerate() {
            made.bias[target] += change;
            for source in 0..count {
                let at = target * count + source;
                back[source] += weights.get(at).copied().unwrap_or(0.0) * change;
                made.weights[at] += input[source] * change;
            }
        }
        made.inputs.push(vec![back]);
    }
    if column_major {
        let matrix = Matrix {
            values: made.weights,
            rows: outputs,
            columns: count,
        };
        made.weights = matrix.transposed().values;
    }
    made
}

fn convolution(layer: &Convolution, weights: &[f32], inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Gradients {
    let mut made = Gradients {
        weights: vec![0.0; layer.weight_count()],
        ..Gradients::default()
    };
    for (entry, delta) in inputs.iter().zip(deltas) {
        let input = &entry[0];
        let mut back = vec![0.0; input.len()];
        layer.each(|from, to, weight| {
            back[from] += weights[weight] * delta[to];
            made.weights[weight] += input[from] * delta[to];
        });
        channel_sums(&mut made.bias, delta, layer.output[0] * layer.output[1]);
        made.inputs.push(vec![back]);
    }
    made
}

/// Maximum pooling sends each gradient to the value that won; average shares it out.
fn pooling(
    window: &Window,
    [width, height, channels]: [usize; 3],
    output: [usize; 3],
    average: bool,
    inputs: &[Vec<Vec<f32>>],
    deltas: &[Vec<f32>],
) -> Gradients {
    let mut bias = Vec::new();
    let mut made = Vec::new();
    for (entry, delta) in inputs.iter().zip(deltas) {
        let input = &entry[0];
        let mut back = vec![0.0; input.len()];
        for (target, &change) in delta.iter().enumerate() {
            let (x, y) = (target % output[0], target / output[0] % output[1]);
            let channel = target / (output[0] * output[1]);
            if channel >= channels {
                break;
            }
            let sources: Vec<usize> = (0..window.kernel.1)
                .filter_map(|ky| window.down(y, ky, height))
                .flat_map(|from_y| {
                    (0..window.kernel.0)
                        .filter_map(move |kx| window.across(x, kx, width))
                        .map(move |from_x| (channel * height + from_y) * width + from_x)
                })
                .collect();
            if average {
                let share = change / sources.len().max(1) as f32;
                sources.iter().for_each(|&source| back[source] += share);
            } else if let Some(&best) = sources
                .iter()
                .max_by(|&&first, &&second| input[first].total_cmp(&input[second]))
            {
                back[best] += change;
            }
        }
        channel_sums(&mut bias, delta, output[0] * output[1]);
        made.push(back);
    }
    Gradients {
        bias,
        ..one_input(made)
    }
}

/// For `C = alpha op(A) op(B)`: `dA = alpha dC op(B)'` and `dB = alpha op(A)' dC`.
fn matrix_product(filter: &Filter, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
    let Work::MatrixProduct {
        alpha,
        transpose,
        column_major,
        ..
    } = filter.work
    else {
        return None;
    };
    let (rows, columns) = (filter.output.size(0), filter.output.size(1));
    let mut made = Gradients::default();
    for (entry, delta) in inputs.iter().zip(deltas) {
        let mut backs = [Vec::new(), Vec::new()];
        for (index, change) in delta.chunks((rows * columns).max(1)).enumerate() {
            let mut change = Matrix {
                values: change.to_vec(),
                rows,
                columns,
            };
            if column_major[2] {
                change = Matrix {
                    values: change.values,
                    rows: columns,
                    columns: rows,
                }
                .transposed();
            }
            let mut first = matrix_of(&entry[0], &filter.inputs[0], column_major[0], index);
            let mut second = matrix_of(&entry[1], &filter.inputs[1], column_major[1], index);
            if transpose.0 {
                first = first.transposed();
            }
            if transpose.1 {
                second = second.transposed();
            }
            let second_turned = Matrix {
                values: second.values.clone(),
                rows: second.rows,
                columns: second.columns,
            }
            .transposed();
            let mut one = change.times(&second_turned, alpha)?;
            let mut two = first.transposed().times(&change, alpha)?;
            if transpose.0 {
                one = one.transposed();
            }
            if transpose.1 {
                two = two.transposed();
            }
            for ((back, matrix), column_major) in backs.iter_mut().zip([one, two]).zip(column_major) {
                let matrix = if column_major { matrix.transposed() } else { matrix };
                back.extend(matrix.values);
            }
        }
        made.inputs.push(backs.to_vec());
    }
    Some(made)
}

/// The gradients of a layer before its activation.
unsafe fn work_gradients(filter: &Filter, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
    Some(match &filter.work {
        Work::FullyConnected {
            weights, column_major, ..
        } => fully_connected(&weights.values(), *column_major, inputs, deltas),
        Work::Convolution { layer, weights, .. } => convolution(layer, &weights.values(), inputs, deltas),
        Work::Pooling {
            window,
            input,
            output,
            average,
            ..
        } => pooling(window, *input, *output, *average, inputs, deltas),
        Work::Activation => one_input(deltas.to_vec()),
        Work::MatrixProduct { .. } => matrix_product(filter, inputs, deltas)?,
        Work::Normalization(layer) => layer.backward(inputs, deltas)?,
        Work::Arithmetic(layer) => layer.backward(inputs, deltas)?,
        Work::Layer(layer) => layer.backward(inputs, deltas)?,
        Work::Loss(_) | Work::Attention(_) => return None,
    })
}

/// The gradients of a whole filter: back through its activation, then through its layer.
pub(super) unsafe fn gradients(filter: &Filter, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
    if inputs.is_empty() {
        return Some(Gradients::default());
    }
    let mut deltas = deltas.to_vec();
    if filter.activation.function != 0 {
        // The activation's slope is taken where the layer's plain result was.
        for (entry, delta) in inputs.iter().zip(&mut deltas) {
            let raw = match &filter.work {
                Work::Activation => entry[0].clone(),
                _ => plain_result(filter, entry)?,
            };
            filter.activation.pull_back(&raw, delta, filter.output.size(0));
        }
    }
    work_gradients(filter, inputs, &deltas)
}

/// One entry's forward result without the activation.
unsafe fn plain_result(filter: &Filter, entry: &[Vec<f32>]) -> Option<Vec<f32>> {
    Some(match &filter.work {
        Work::FullyConnected { weights, bias, .. } => {
            let outputs = filter.output.count();
            super::layers::fully_connected(&entry[0], &weights.values(), &bias.values(), outputs)
        }
        Work::Convolution { layer, weights, bias } => layer.apply(&entry[0], &weights.values(), &bias.values()),
        Work::Pooling {
            window,
            input,
            output,
            average,
            bias,
        } => super::layers::pool(window, &entry[0], *input, *output, *average, &bias.values()),
        Work::Normalization(layer) => layer.forward(entry)?,
        Work::Arithmetic(layer) => layer.forward(entry)?,
        Work::Layer(layer) => layer.forward(entry)?,
        _ => return None,
    })
}

/// Writes a weight or bias gradient into the program's tensor, if it gave one.
pub(super) unsafe fn store_gradient(target: *const NdArray, values: &[f32]) {
    if let Some((array, shape)) = described(target) {
        if !array.data.is_null() && !values.is_empty() {
            shape.store(array.data, values);
        }
    }
}

/// One side of a backward pass: the input, where its gradient goes, and both strides in elements.
struct Side {
    input: *const u8,
    stride: usize,
    delta: *mut u8,
    delta_stride: usize,
}

/// Loads the batch, takes the gradients and stores each side's part.
unsafe fn run(
    filter: *const Filter,
    batch: usize,
    sides: &[Side],
    output_delta: (*const u8, usize),
) -> Option<Gradients> {
    let filter = filter.as_ref()?;
    if sides.len() != filter.inputs.len() || output_delta.0.is_null() {
        return None;
    }
    if sides.iter().any(|side| side.input.is_null()) {
        return None;
    }
    let loaded: Vec<Vec<Vec<f32>>> = sides
        .iter()
        .zip(&filter.inputs)
        .map(|(side, shape)| load_batch(shape, side.input, side.stride, batch))
        .collect();
    let entries: Vec<Vec<Vec<f32>>> = (0..batch)
        .map(|entry| loaded.iter().map(|input| input[entry].clone()).collect())
        .collect();
    let deltas = load_batch(&filter.output, output_delta.0, output_delta.1, batch);
    let made = gradients(filter, &entries, &deltas)?;
    for (index, (side, shape)) in sides.iter().zip(&filter.inputs).enumerate() {
        store_input_gradient(shape, side.delta, side.delta_stride, &made, index);
    }
    Some(made)
}

/// Writes the gradient of input `index` for every batch entry.
pub(super) unsafe fn store_input_gradient(
    shape: &Shape,
    target: *mut u8,
    stride: usize,
    made: &Gradients,
    index: usize,
) {
    let values: Vec<Vec<f32>> = made
        .inputs
        .iter()
        .filter_map(|entry| entry.get(index).cloned())
        .collect();
    store_batch(shape, target, stride, &values);
}

unsafe extern "C" fn apply_backward(
    filter: *const Filter,
    batch: usize,
    input: *const u8,
    stride: usize,
    delta: *mut u8,
    delta_stride: usize,
    _output: *const u8,
    _output_stride: usize,
    output_delta: *const u8,
    output_delta_stride: usize,
    weights_delta: *const NdArray,
    bias_delta: *const NdArray,
) -> i32 {
    let side = Side {
        input,
        stride,
        delta,
        delta_stride,
    };
    match run(filter, batch, &[side], (output_delta, output_delta_stride)) {
        Some(made) => {
            store_gradient(weights_delta, &made.weights);
            store_gradient(bias_delta, &made.bias);
            DONE
        }
        None => FAILED,
    }
}

unsafe extern "C" fn apply_backward_two(
    filter: *const Filter,
    batch: usize,
    first: *const u8,
    first_stride: usize,
    first_delta: *mut u8,
    first_delta_stride: usize,
    second: *const u8,
    second_stride: usize,
    second_delta: *mut u8,
    second_delta_stride: usize,
    _output: *const u8,
    _output_stride: usize,
    output_delta: *const u8,
    output_delta_stride: usize,
) -> i32 {
    let sides = [
        Side {
            input: first,
            stride: first_stride,
            delta: first_delta,
            delta_stride: first_delta_stride,
        },
        Side {
            input: second,
            stride: second_stride,
            delta: second_delta,
            delta_stride: second_delta_stride,
        },
    ];
    match run(filter, batch, &sides, (output_delta, output_delta_stride)) {
        Some(_) => DONE,
        None => FAILED,
    }
}

/// Registers the backward apply functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterApplyBackwardBatch", apply_backward as usize);
    registry.function("BNNSFilterApplyBackwardTwoInputBatch", apply_backward_two as usize);
}
