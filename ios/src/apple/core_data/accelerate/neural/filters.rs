//! `BNNSFilter`: what a filter holds, applying it and destroying it.
//!
//! Used by `super::register`, `super::descriptor_layers` and `super::tensor_layers`. Uses `super` for
//! tensors and activations, `super::layers` for the math and `loader::symbols`.
//!
//! Main parts, in order: `Filter` and its stored data, what creators share, applying, and `register`.

use super::arithmetic::Arithmetic;
use super::attention::Attention;
use super::layer_kinds::{apart, Layer};
use super::layers::{fully_connected, pool, Convolution, Matrix, Window};
use super::losses::Loss;
use super::normalization::Normalization;
use super::{descriptor_layers, tensor_layers, Activation, Shape};
use crate::loader::symbols::Registry;
use std::borrow::Cow;

/// `BNNSFlagsUseClientPtr`: the program's weights are read at each use, not copied.
const USE_CLIENT_POINTER: u32 = 1;
const DONE: i32 = 0;
const FAILED: i32 = -1;

/// Weights or biases: copied when the filter is made, or still the program's.
pub(super) enum Stored {
    Owned(Vec<f32>),
    Lent(Shape, *const u8),
}

impl Stored {
    pub(super) unsafe fn values(&self) -> Cow<'_, [f32]> {
        match self {
            Stored::Owned(values) => Cow::Borrowed(values),
            Stored::Lent(shape, data) => Cow::Owned(shape.load(*data)),
        }
    }
}

pub(super) enum Work {
    FullyConnected {
        weights: Stored,
        bias: Stored,
        /// The program's weight matrix was column major, so its gradient is too.
        column_major: bool,
    },
    Convolution {
        layer: Convolution,
        weights: Stored,
        bias: Stored,
    },
    Pooling {
        window: Window,
        input: [usize; 3],
        output: [usize; 3],
        average: bool,
        bias: Stored,
    },
    Activation,
    MatrixProduct {
        alpha: f32,
        beta: f32,
        transpose: (bool, bool),
        column_major: [bool; 3],
    },
    Normalization(Box<Normalization>),
    Arithmetic(Arithmetic),
    Loss(Loss),
    Attention(Box<Attention>),
    /// The other layers, which only compute forward and backward.
    Layer(Box<dyn Layer>),
}

pub(super) struct Filter {
    pub(super) inputs: Vec<Shape>,
    pub(super) output: Shape,
    pub(super) activation: Activation,
    pub(super) work: Work,
}

/// Apple's `BNNSFilterParameters`, of which only the flags matter here.
#[repr(C)]
pub(super) struct FilterParameters {
    flags: u32,
    threads: usize,
    allocate: usize,
    free: usize,
}

pub(super) unsafe fn lends(parameters: *const FilterParameters) -> bool {
    !parameters.is_null() && (*parameters).flags & USE_CLIENT_POINTER != 0
}

pub(super) fn stored(shape: Shape, data: *const u8, lend: bool) -> Stored {
    if data.is_null() {
        Stored::Owned(Vec::new())
    } else if lend {
        Stored::Lent(shape, data)
    } else {
        Stored::Owned(unsafe { shape.load(data) })
    }
}

/// Hands the program a filter, or null when the description cannot be carried out.
pub(super) fn finish(filter: Option<Filter>) -> *mut Filter {
    match filter {
        Some(filter) if filter.activation.known() => Box::into_raw(Box::new(filter)),
        _ => std::ptr::null_mut(),
    }
}

/// The matrix at `index` of a tensor whose dimensions past the second count matrices.
pub(super) fn matrix_of(values: &[f32], shape: &Shape, column_major: bool, index: usize) -> Matrix {
    let size = |dimension: usize| shape.sizes.get(dimension).copied().unwrap_or(1);
    let (fast, slow) = (size(0), size(1));
    let batches = (values.len() / (fast * slow)).max(1);
    let stored = Matrix {
        values: values[index % batches * fast * slow..][..fast * slow].to_vec(),
        rows: slow,
        columns: fast,
    };
    if column_major {
        stored.transposed()
    } else {
        stored
    }
}

impl Filter {
    /// Runs one batch entry; false when the sizes do not fit together.
    unsafe fn run(&self, inputs: &[*const u8], output: *mut u8) -> bool {
        if output.is_null() || inputs.len() != self.inputs.len() || inputs.iter().any(|data| data.is_null()) {
            return false;
        }
        let loaded: Vec<Vec<f32>> = self
            .inputs
            .iter()
            .zip(inputs)
            .map(|(shape, &data)| shape.load(data))
            .collect();
        let mut result = match &self.work {
            Work::FullyConnected { weights, bias, .. } => {
                fully_connected(&loaded[0], &weights.values(), &bias.values(), self.output.count())
            }
            Work::Convolution { layer, weights, bias } => {
                if loaded[0].len() < layer.input.iter().product() {
                    return false;
                }
                layer.apply(&loaded[0], &weights.values(), &bias.values())
            }
            Work::Pooling {
                window,
                input,
                output,
                average,
                bias,
            } => {
                if loaded[0].len() < input.iter().product() {
                    return false;
                }
                pool(window, &loaded[0], *input, *output, *average, &bias.values())
            }
            Work::Activation => loaded[0].clone(),
            Work::MatrixProduct {
                alpha,
                beta,
                transpose,
                column_major,
            } => {
                let prior = if *beta == 0.0 {
                    Vec::new()
                } else {
                    self.output.load(output)
                };
                let [rows, columns] = [0, 1].map(|dimension| self.output.sizes.get(dimension).copied().unwrap_or(1));
                let count = self.output.count() / (rows * columns);
                let mut made = Vec::with_capacity(self.output.count());
                for index in 0..count {
                    let mut first = matrix_of(&loaded[0], &self.inputs[0], column_major[0], index);
                    let mut second = matrix_of(&loaded[1], &self.inputs[1], column_major[1], index);
                    if transpose.0 {
                        first = first.transposed();
                    }
                    if transpose.1 {
                        second = second.transposed();
                    }
                    let Some(mut product) = first.times(&second, *alpha) else {
                        return false;
                    };
                    if column_major[2] {
                        product = product.transposed();
                    }
                    made.extend(product.values);
                }
                for (value, old) in made.iter_mut().zip(prior) {
                    *value += beta * old;
                }
                made
            }
            Work::Normalization(layer) => match layer.forward(&loaded) {
                Some(made) => made,
                None => return false,
            },
            Work::Arithmetic(layer) => match layer.forward(&loaded) {
                Some(made) => made,
                None => return false,
            },
            Work::Layer(layer) => match layer.forward(&loaded) {
                Some(made) => made,
                None => return false,
            },
            // Losses and attention have apply functions of their own.
            Work::Loss(_) | Work::Attention(_) => return false,
        };
        if !matches!(self.work, Work::MatrixProduct { .. }) {
            self.activation.apply(&mut result, self.output.sizes[0]);
        }
        self.output.store(output, &result);
        true
    }

    /// Runs `batch` entries whose starts are the given numbers of elements apart (0 for packed).
    unsafe fn run_batch(&self, batch: usize, inputs: &[(*const u8, usize)], output: (*mut u8, usize)) -> i32 {
        if output.0.is_null() || inputs.len() != self.inputs.len() {
            return FAILED;
        }
        for entry in 0..batch {
            let data: Vec<*const u8> = inputs
                .iter()
                .zip(&self.inputs)
                .map(|(&(data, stride), shape)| {
                    if data.is_null() {
                        data
                    } else {
                        data.add(entry * apart(shape, stride))
                    }
                })
                .collect();
            if !self.run(&data, output.0.add(entry * apart(&self.output, output.1))) {
                return FAILED;
            }
        }
        DONE
    }
}

unsafe extern "C" fn apply(filter: *const Filter, input: *const u8, output: *mut u8) -> i32 {
    let Some(filter) = filter.as_ref() else {
        return FAILED;
    };
    if filter.run(&[input], output) {
        DONE
    } else {
        FAILED
    }
}

unsafe extern "C" fn apply_batch(
    filter: *const Filter,
    batch: usize,
    input: *const u8,
    input_stride: usize,
    output: *mut u8,
    output_stride: usize,
) -> i32 {
    match filter.as_ref() {
        Some(filter) => filter.run_batch(batch, &[(input, input_stride)], (output, output_stride)),
        None => FAILED,
    }
}

unsafe extern "C" fn apply_two(filter: *const Filter, first: *const u8, second: *const u8, output: *mut u8) -> i32 {
    let Some(filter) = filter.as_ref() else {
        return FAILED;
    };
    if filter.run(&[first, second], output) {
        DONE
    } else {
        FAILED
    }
}

unsafe extern "C" fn apply_two_batch(
    filter: *const Filter,
    batch: usize,
    first: *const u8,
    first_stride: usize,
    second: *const u8,
    second_stride: usize,
    output: *mut u8,
    output_stride: usize,
) -> i32 {
    match filter.as_ref() {
        Some(filter) => {
            let inputs = [(first, first_stride), (second, second_stride)];
            filter.run_batch(batch, &inputs, (output, output_stride))
        }
        None => FAILED,
    }
}

unsafe extern "C" fn destroy(filter: *mut Filter) {
    if !filter.is_null() {
        drop(Box::from_raw(filter));
    }
}

/// Registers the filter functions.
pub(super) fn register(registry: &mut Registry) {
    descriptor_layers::register(registry);
    tensor_layers::register(registry);
    for (name, function) in [
        ("BNNSFilterApply", apply as usize),
        ("BNNSFilterApplyBatch", apply_batch as usize),
        ("BNNSFilterApplyTwoInput", apply_two as usize),
        ("BNNSFilterApplyTwoInputBatch", apply_two_batch as usize),
        ("BNNSFilterDestroy", destroy as usize),
    ] {
        registry.function(name, function);
    }
}
