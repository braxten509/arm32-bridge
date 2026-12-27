//! The BNNS long short-term memory (LSTM) functions: a training forward pass and its backward pass.
//!
//! Used by `super::register`. Uses `super` for tensors and activations and `loader::symbols`.
//!
//! One layer, forward in time. Data is `[features, batch, steps]` (or `[features, steps, batch]` when
//! the sizes say so). Each gate is `act(W x + U h + C c + b)`; the backward pass computes the forward
//! values again, so the program's training cache is not used.
//!
//! Main parts, in order: the parameters, weight matrices, the cell, the forward pass, the backward pass
//! and `register`.

use super::{described, Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

const SIGMOID: u32 = 3;
const TANH: u32 = 4;
/// Bytes of training cache asked for; nothing is kept in it.
const CACHE_BYTES: usize = 16;

/// Apple's `BNNSLSTMDataDescriptor`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Data {
    data: NdArray,
    hidden: NdArray,
    cell: NdArray,
}

/// Apple's `BNNSLSTMGateDescriptor`; the second input weights are those of the backward direction.
#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    input_weights: [NdArray; 2],
    hidden_weights: NdArray,
    cell_weights: NdArray,
    bias: NdArray,
    activation: Activation,
}

/// Apple's `BNNSLayerParametersLSTM`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    input_size: usize,
    hidden_size: usize,
    batch_size: usize,
    num_layers: usize,
    seq_len: usize,
    dropout: f32,
    flags: u32,
    sequence: NdArray,
    input: Data,
    output: Data,
    /// The input, forget, candidate and output gates, in the structure's order.
    gates: [Gate; 4],
    hidden_activation: Activation,
}

const INPUT: usize = 0;
const FORGET: usize = 1;
const CANDIDATE: usize = 2;
const OUTPUT: usize = 3;

/// A tensor's values, or `count` zeros when the program gave none.
unsafe fn values_of(array: &NdArray, count: usize) -> Vec<f32> {
    match described(array) {
        Some((array, shape)) if !array.data.is_null() => {
            let mut values = shape.load(array.data);
            values.resize(values.len().max(count), 0.0);
            values
        }
        _ => vec![0.0; count],
    }
}

unsafe fn store(array: &NdArray, values: &[f32]) {
    if let Some((array, shape)) = described(array) {
        if !array.data.is_null() {
            shape.store(array.data, values);
        }
    }
}

/// A `rows` by `columns` matrix in either of the two orders a program may store it.
struct Weights {
    values: Vec<f32>,
    rows: usize,
    columns: usize,
    /// The row index runs fastest instead of the column index.
    turned: bool,
}

impl Weights {
    unsafe fn new(array: &NdArray, rows: usize, columns: usize) -> Weights {
        let turned =
            Shape::of(array).is_some_and(|shape| rows != columns && shape.size(0) == rows && shape.size(1) == columns);
        Weights {
            values: values_of(array, rows * columns),
            rows,
            columns,
            turned,
        }
    }

    fn at(&self, row: usize, column: usize) -> usize {
        if self.turned {
            column * self.rows + row
        } else {
            row * self.columns + column
        }
    }

    /// Adds `matrix * vector` to `sum`.
    fn add_product(&self, vector: &[f32], sum: &mut [f32]) {
        for (row, sum) in sum.iter_mut().enumerate() {
            for (column, value) in vector.iter().enumerate() {
                *sum += self.values[self.at(row, column)] * value;
            }
        }
    }

    /// Adds `matrix' * change` to `back`, and `change * vector'` to the matrix's gradient.
    fn pull_back(&self, change: &[f32], vector: &[f32], back: &mut [f32], gradient: &mut [f32]) {
        for (row, &change) in change.iter().enumerate() {
            for (column, &value) in vector.iter().enumerate() {
                back[column] += self.values[self.at(row, column)] * change;
                gradient[self.at(row, column)] += change * value;
            }
        }
    }
}

/// One gate's weights; the cell's are a diagonal, a whole matrix or absent.
struct Cell {
    input: Weights,
    hidden: Weights,
    cell: Vec<f32>,
    bias: Vec<f32>,
    activation: Activation,
}

impl Cell {
    unsafe fn new(gate: &Gate, inputs: usize, hidden: usize, fallback: u32) -> Cell {
        let peephole = Shape::of(&gate.cell_weights)
            .filter(|_| !gate.cell_weights.data.is_null())
            .map_or_else(Vec::new, |shape| shape.load(gate.cell_weights.data));
        let activation = if gate.activation.function == 0 {
            Activation {
                function: fallback,
                ..Activation::NONE
            }
        } else {
            gate.activation
        };
        Cell {
            input: Weights::new(&gate.input_weights[0], hidden, inputs),
            hidden: Weights::new(&gate.hidden_weights, hidden, hidden),
            cell: peephole,
            bias: values_of(&gate.bias, hidden),
            activation,
        }
    }

    /// The gate's sum before its activation, and after it.
    fn run(&self, x: &[f32], h: &[f32], cell_state: &[f32]) -> [Vec<f32>; 2] {
        let hidden = h.len();
        let mut sum = self.bias[..hidden].to_vec();
        self.input.add_product(x, &mut sum);
        self.hidden.add_product(h, &mut sum);
        if self.cell.len() == hidden {
            for ((sum, weight), value) in sum.iter_mut().zip(&self.cell).zip(cell_state) {
                *sum += weight * value;
            }
        } else if self.cell.len() >= hidden * hidden {
            for (row, sum) in sum.iter_mut().enumerate() {
                *sum += (0..hidden)
                    .map(|column| self.cell[row * hidden + column] * cell_state[column])
                    .sum::<f32>();
            }
        }
        let mut made = sum.clone();
        self.activation.apply(&mut made, hidden);
        [sum, made]
    }

    /// Adds `C' * change` to the gradient of the cell state it read.
    fn cell_back(&self, change: &[f32], cell_state: &[f32], back: &mut [f32], gradient: &mut [f32]) {
        let hidden = change.len();
        if self.cell.len() == hidden {
            for index in 0..hidden {
                back[index] += self.cell[index] * change[index];
                gradient[index] += change[index] * cell_state[index];
            }
        } else if self.cell.len() >= hidden * hidden {
            for row in 0..hidden {
                for column in 0..hidden {
                    back[column] += self.cell[row * hidden + column] * change[row];
                    gradient[row * hidden + column] += change[row] * cell_state[column];
                }
            }
        }
    }
}

/// Everything one time step of one sequence computed.
struct Step {
    x: Vec<f32>,
    h_before: Vec<f32>,
    c_before: Vec<f32>,
    /// `[sum, value]` of each gate.
    gates: [[Vec<f32>; 2]; 4],
    cell_state: Vec<f32>,
    squashed: Vec<f32>,
}

/// The layer read out of the parameters, and every step of every batch entry.
struct Network {
    inputs: usize,
    hidden: usize,
    batch: usize,
    steps: usize,
    /// Data is `[features, steps, batch]` rather than `[features, batch, steps]`.
    steps_first: bool,
    cells: Vec<Cell>,
    hidden_activation: Activation,
}

impl Network {
    unsafe fn new(parameters: &Parameters) -> Option<Network> {
        let (inputs, hidden) = (parameters.input_size, parameters.hidden_size);
        let (batch, steps) = (parameters.batch_size.max(1), parameters.seq_len);
        let fits = |size: usize| (1..=4096).contains(&size);
        if parameters.num_layers > 1 || !fits(inputs) || !fits(hidden) || !fits(batch) || !fits(steps) {
            return None;
        }
        let steps_first = Shape::of(&parameters.input.data)
            .is_some_and(|shape| batch != steps && shape.size(1) == steps && shape.size(2) == batch);
        let cells = parameters
            .gates
            .iter()
            .enumerate()
            .map(|(number, gate)| {
                let fallback = if number == CANDIDATE { TANH } else { SIGMOID };
                Cell::new(gate, inputs, hidden, fallback)
            })
            .collect();
        let mut hidden_activation = parameters.hidden_activation;
        if hidden_activation.function == 0 {
            hidden_activation.function = TANH;
        }
        Some(Network {
            inputs,
            hidden,
            batch,
            steps,
            steps_first,
            cells,
            hidden_activation,
        })
    }

    /// Where the features of one step start, for data of `features` per step.
    fn start(&self, features: usize, entry: usize, step: usize) -> usize {
        if self.steps_first {
            features * (step + self.steps * entry)
        } else {
            features * (entry + self.batch * step)
        }
    }

    fn step(&self, x: &[f32], h: &[f32], cell_state: &[f32]) -> (Step, Vec<f32>) {
        let input = self.cells[INPUT].run(x, h, cell_state);
        let forget = self.cells[FORGET].run(x, h, cell_state);
        let candidate = self.cells[CANDIDATE].run(x, h, cell_state);
        let made: Vec<f32> = (0..self.hidden)
            .map(|at| forget[1][at] * cell_state[at] + input[1][at] * candidate[1][at])
            .collect();
        // The output gate looks at the new cell state.
        let output = self.cells[OUTPUT].run(x, h, &made);
        let mut squashed = made.clone();
        self.hidden_activation.apply(&mut squashed, self.hidden);
        let next: Vec<f32> = output[1]
            .iter()
            .zip(&squashed)
            .map(|(gate_value, cell_state)| gate_value * cell_state)
            .collect();
        let step = Step {
            x: x.to_vec(),
            h_before: h.to_vec(),
            c_before: cell_state.to_vec(),
            gates: [input, forget, candidate, output],
            cell_state: made,
            squashed,
        };
        (step, next)
    }

    /// The steps of one sequence, and its last hidden state.
    fn sequence(&self, entry: usize, data: &[f32], h: &[f32], cell_state: &[f32]) -> (Vec<Step>, Vec<f32>) {
        let mut h = h[entry * self.hidden..][..self.hidden].to_vec();
        let mut cell_state = cell_state[entry * self.hidden..][..self.hidden].to_vec();
        let mut steps = Vec::with_capacity(self.steps);
        for step in 0..self.steps {
            let x = &data[self.start(self.inputs, entry, step)..][..self.inputs];
            let (made, next) = self.step(x, &h, &cell_state);
            cell_state = made.cell_state.clone();
            h = next;
            steps.push(made);
        }
        (steps, h)
    }
}

/// Runs the layer and writes every step's output, or only the last where the output is that small.
unsafe extern "C" fn training_caching(
    parameters: *const Parameters,
    _filter_parameters: usize,
    _cache: *mut u8,
    _capacity: usize,
) -> i32 {
    let done = (|| {
        let parameters = parameters.as_ref()?;
        let network = Network::new(parameters)?;
        let (hidden, batch, steps) = (network.hidden, network.batch, network.steps);
        let data = values_of(&parameters.input.data, network.inputs * batch * steps);
        let h = values_of(&parameters.input.hidden, hidden * batch);
        let cell_state = values_of(&parameters.input.cell, hidden * batch);
        let every = Shape::of(&parameters.output.data)?.count() >= hidden * batch * steps;
        let mut outputs = vec![0.0; hidden * batch * if every { steps } else { 1 }];
        let mut last_hidden = Vec::new();
        let mut last_cell = Vec::new();
        for entry in 0..batch {
            let (made, last) = network.sequence(entry, &data, &h, &cell_state);
            for number in 0..made.len() {
                let next = made.get(number + 1).map_or(&last, |after| &after.h_before);
                if every {
                    outputs[network.start(hidden, entry, number)..][..hidden].copy_from_slice(next);
                } else if number + 1 == steps {
                    outputs[entry * hidden..][..hidden].copy_from_slice(next);
                }
            }
            last_cell.extend_from_slice(&made.last()?.cell_state);
            last_hidden.extend(last);
        }
        store(&parameters.output.data, &outputs);
        store(&parameters.output.hidden, &last_hidden);
        store(&parameters.output.cell, &last_cell);
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

/// The gradients of one gate's weights.
#[derive(Clone)]
struct CellGradient {
    input: Vec<f32>,
    hidden: Vec<f32>,
    cell: Vec<f32>,
    bias: Vec<f32>,
}

/// Backpropagation through time. The deltas' `output` holds the gradients of the results; the deltas'
/// `input` and gates receive the gradients of the inputs and weights.
unsafe extern "C" fn backward(
    parameters: *const Parameters,
    deltas: *const Parameters,
    _filter_parameters: usize,
    _cache: *const u8,
    _capacity: usize,
) -> i32 {
    let done = (|| {
        let (parameters, deltas) = (parameters.as_ref()?, deltas.as_ref()?);
        let network = Network::new(parameters)?;
        let (inputs, hidden) = (network.inputs, network.hidden);
        let (batch, steps) = (network.batch, network.steps);
        let data = values_of(&parameters.input.data, inputs * batch * steps);
        let h = values_of(&parameters.input.hidden, hidden * batch);
        let cell_state = values_of(&parameters.input.cell, hidden * batch);
        let output_delta = values_of(&deltas.output.data, hidden * batch);
        let every = output_delta.len() >= hidden * batch * steps;
        let final_hidden = values_of(&deltas.output.hidden, hidden * batch);
        let final_cell = values_of(&deltas.output.cell, hidden * batch);
        let empty: Vec<CellGradient> = network
            .cells
            .iter()
            .map(|cell| CellGradient {
                input: vec![0.0; hidden * inputs],
                hidden: vec![0.0; hidden * hidden],
                cell: vec![0.0; cell.cell.len()],
                bias: vec![0.0; hidden],
            })
            .collect();
        let mut gradients = empty;
        let mut data_delta = vec![0.0; inputs * batch * steps];
        let (mut hidden_delta, mut cell_delta) = (Vec::new(), Vec::new());
        for entry in 0..batch {
            let (made, _) = network.sequence(entry, &data, &h, &cell_state);
            let mut dh = final_hidden[entry * hidden..][..hidden].to_vec();
            let mut dc = final_cell[entry * hidden..][..hidden].to_vec();
            for (number, step) in made.iter().enumerate().rev() {
                if every || number + 1 == steps {
                    let start = if every {
                        network.start(hidden, entry, number)
                    } else {
                        entry * hidden
                    };
                    for (dh, delta) in dh.iter_mut().zip(&output_delta[start..][..hidden]) {
                        *dh += delta;
                    }
                }
                let [input, forget, candidate, output] = &step.gates;
                let mut changes: [Vec<f32>; 4] = Default::default();
                // h = o * squash(c)
                changes[OUTPUT] = dh
                    .iter()
                    .zip(&step.squashed)
                    .map(|(delta, cell_state)| delta * cell_state)
                    .collect();
                network.cells[OUTPUT]
                    .activation
                    .pull_back(&output[0], &mut changes[OUTPUT], hidden);
                let mut through: Vec<f32> = dh
                    .iter()
                    .zip(&output[1])
                    .map(|(delta, gate_value)| delta * gate_value)
                    .collect();
                network
                    .hidden_activation
                    .pull_back(&step.cell_state, &mut through, hidden);
                dc.iter_mut().zip(through).for_each(|(dc, more)| *dc += more);
                network.cells[OUTPUT].cell_back(
                    &changes[OUTPUT],
                    &step.cell_state,
                    &mut dc,
                    &mut gradients[OUTPUT].cell,
                );
                // c = f * c_before + i * candidate
                changes[INPUT] = dc
                    .iter()
                    .zip(&candidate[1])
                    .map(|(delta, value)| delta * value)
                    .collect();
                changes[FORGET] = dc
                    .iter()
                    .zip(&step.c_before)
                    .map(|(delta, value)| delta * value)
                    .collect();
                changes[CANDIDATE] = dc.iter().zip(&input[1]).map(|(delta, value)| delta * value).collect();
                for (number, gate) in [(INPUT, input), (FORGET, forget), (CANDIDATE, candidate)] {
                    let activation = &network.cells[number].activation;
                    activation.pull_back(&gate[0], &mut changes[number], hidden);
                }
                let mut dc_before: Vec<f32> = dc
                    .iter()
                    .zip(&forget[1])
                    .map(|(delta, forget_value)| delta * forget_value)
                    .collect();
                let mut dh_before = vec![0.0; hidden];
                let mut dx = vec![0.0; inputs];
                for (number, (cell, change)) in network.cells.iter().zip(&changes).enumerate() {
                    let gradient = &mut gradients[number];
                    cell.input.pull_back(change, &step.x, &mut dx, &mut gradient.input);
                    cell.hidden
                        .pull_back(change, &step.h_before, &mut dh_before, &mut gradient.hidden);
                    if number != OUTPUT {
                        cell.cell_back(change, &step.c_before, &mut dc_before, &mut gradient.cell);
                    }
                    gradient
                        .bias
                        .iter_mut()
                        .zip(change)
                        .for_each(|(total, delta)| *total += delta);
                }
                data_delta[network.start(inputs, entry, number)..][..inputs].copy_from_slice(&dx);
                (dh, dc) = (dh_before, dc_before);
            }
            hidden_delta.extend(dh);
            cell_delta.extend(dc);
        }
        store(&deltas.input.data, &data_delta);
        store(&deltas.input.hidden, &hidden_delta);
        store(&deltas.input.cell, &cell_delta);
        for (gate, gradient) in deltas.gates.iter().zip(&gradients) {
            store(&gate.input_weights[0], &gradient.input);
            store(&gate.hidden_weights, &gradient.hidden);
            store(&gate.cell_weights, &gradient.cell);
            store(&gate.bias, &gradient.bias);
        }
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

extern "C" fn cache_capacity(_parameters: *const Parameters) -> usize {
    CACHE_BYTES
}

/// Registers the LSTM functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSDirectApplyLSTMBatchTrainingCaching", training_caching as usize);
    registry.function("BNNSDirectApplyLSTMBatchBackward", backward as usize);
    registry.function("BNNSComputeLSTMTrainingCacheCapacity", cache_capacity as usize);
}
