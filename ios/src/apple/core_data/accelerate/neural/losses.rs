//! The BNNS loss layers and their two apply functions.
//!
//! Used by `super::filters` and `super::register`. Uses `super::filters` for `Filter`,
//! `super::layer_kinds` for batches, `super` for tensors and `loader::symbols`.
//!
//! Labels have the input's shape. A cross-entropy gives one term per set of classes, the others one
//! per value; the reduction then joins the terms of the whole batch.
//!
//! Main parts, in order: the parameters, the loss functions, the reduction, the creator, the two apply
//! functions and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::{load_batch, store_batch};
use super::{Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

// `BNNSLossFunction`.
const SOFTMAX_CROSS_ENTROPY: u32 = 1;
const SIGMOID_CROSS_ENTROPY: u32 = 2;
const MEAN_SQUARE: u32 = 3;
const HUBER: u32 = 4;
const LOG: u32 = 6;
const COSINE_DISTANCE: u32 = 7;
const HINGE: u32 = 8;
const MEAN_ABSOLUTE: u32 = 9;
const CATEGORICAL_CROSS_ENTROPY: u32 = 10;

// `BNNSLossReductionFunction`.
const NONE: u32 = 0;
const SUM: u32 = 1;
const WEIGHTED_MEAN: u32 = 2;
const MEAN: u32 = 3;
const NONZERO_WEIGHT_MEAN: u32 = 4;

/// Apple's `BNNSLayerParametersLossBase`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Base {
    function: u32,
    input: NdArray,
    output: NdArray,
    reduction: u32,
}

/// The base followed by the one number some losses take: label smoothing, epsilon or the Huber delta.
#[repr(C)]
#[derive(Clone, Copy)]
struct WithSetting {
    function: u32,
    input: NdArray,
    output: NdArray,
    reduction: u32,
    setting: f32,
}

pub(super) struct Loss {
    function: u32,
    reduction: u32,
    setting: f32,
    /// Values from one class to the next, and the number of classes.
    classes: (usize, usize),
}

impl Loss {
    /// Whether one term covers a whole set of classes.
    fn by_classes(&self) -> bool {
        matches!(
            self.function,
            SOFTMAX_CROSS_ENTROPY | CATEGORICAL_CROSS_ENTROPY | COSINE_DISTANCE
        )
    }

    /// The places of the values each term covers.
    fn terms(&self, count: usize) -> Vec<Vec<usize>> {
        if !self.by_classes() {
            return (0..count).map(|index| vec![index]).collect();
        }
        let (apart, classes) = self.classes;
        (0..count / classes)
            .map(|term| {
                let start = term / apart * apart * classes + term % apart;
                (0..classes).map(|class| start + class * apart).collect()
            })
            .collect()
    }

    /// One term and its slope against each of its predictions.
    fn term(&self, x: &[f32], y: &[f32]) -> (f32, Vec<f32>) {
        let count = x.len() as f32;
        let setting = self.setting;
        match self.function {
            SOFTMAX_CROSS_ENTROPY => {
                let largest = x.iter().fold(f32::NEG_INFINITY, |largest, &value| largest.max(value));
                let total: f32 = x.iter().map(|value| (value - largest).exp()).sum();
                let mut loss = 0.0;
                let slopes = x.iter().zip(y).map(|(&x, &y)| {
                    let wanted = y * (1.0 - setting) + setting / count;
                    let log_chance = x - largest - total.ln();
                    loss -= wanted * log_chance;
                    log_chance.exp() - wanted
                });
                let slopes = slopes.collect();
                (loss, slopes)
            }
            CATEGORICAL_CROSS_ENTROPY => {
                let loss = -x
                    .iter()
                    .zip(y)
                    .map(|(x, y)| y * x.max(f32::MIN_POSITIVE).ln())
                    .sum::<f32>();
                let slopes = x.iter().zip(y).map(|(x, y)| -y / x.max(f32::MIN_POSITIVE)).collect();
                (loss, slopes)
            }
            COSINE_DISTANCE => {
                let dot: f32 = x.iter().zip(y).map(|(x, y)| x * y).sum();
                let square: f32 = x.iter().map(|x| x * x).sum();
                let lengths = (square * y.iter().map(|y| y * y).sum::<f32>()).sqrt().max(1e-12);
                let cosine = dot / lengths;
                let slopes = x
                    .iter()
                    .zip(y)
                    .map(|(x, y)| cosine * x / square.max(1e-12) - y / lengths)
                    .collect();
                (1.0 - cosine, slopes)
            }
            _ => {
                let (loss, slope) = self.of_one(x[0], y[0]);
                (loss, vec![slope])
            }
        }
    }

    /// The losses that look at one value at a time.
    fn of_one(&self, x: f32, y: f32) -> (f32, f32) {
        let setting = self.setting;
        let apart = x - y;
        match self.function {
            SIGMOID_CROSS_ENTROPY => {
                let wanted = y * (1.0 - setting) + 0.5 * setting;
                let loss = x.max(0.0) - x * wanted + (-x.abs()).exp().ln_1p();
                (loss, 1.0 / (1.0 + (-x).exp()) - wanted)
            }
            MEAN_SQUARE => (apart * apart, 2.0 * apart),
            HUBER => {
                if apart.abs() <= setting {
                    (0.5 * apart * apart, apart)
                } else {
                    (setting * (apart.abs() - 0.5 * setting), setting * apart.signum())
                }
            }
            LOG => {
                let (on, off) = (x + setting, 1.0 - x + setting);
                let loss = -y * on.ln() - (1.0 - y) * off.ln();
                (loss, -y / on + (1.0 - y) / off)
            }
            HINGE => {
                let sign = 2.0 * y - 1.0;
                let margin = 1.0 - sign * x;
                if margin > 0.0 {
                    (margin, -sign)
                } else {
                    (0.0, 0.0)
                }
            }
            _ => (apart.abs(), if apart == 0.0 { 0.0 } else { apart.signum() }),
        }
    }
}

/// What one pass over a batch gives: the output values and the input gradient of each entry.
struct Pass {
    output: Vec<f32>,
    gradients: Vec<Vec<f32>>,
}

impl Loss {
    /// `weight(entry)` scales each entry's terms; `upstream` is the gradient of the output.
    fn pass(&self, inputs: &[Vec<f32>], labels: &[Vec<f32>], weight: impl Fn(usize) -> f32, upstream: &[f32]) -> Pass {
        let terms = self.terms(inputs.first().map_or(0, Vec::len));
        let total = terms.len() * inputs.len();
        let weights: f32 = (0..inputs.len()).map(|entry| weight(entry) * terms.len() as f32).sum();
        let nonzero = (0..inputs.len()).filter(|&entry| weight(entry) != 0.0).count() * terms.len();
        let share = 1.0
            / match self.reduction {
                NONE | SUM => 1.0,
                WEIGHTED_MEAN => weights.abs().max(f32::MIN_POSITIVE),
                MEAN => total.max(1) as f32,
                _ => nonzero.max(1) as f32,
            };
        let mut each = Vec::with_capacity(total);
        let mut gradients = Vec::with_capacity(inputs.len());
        for (entry, (input, label)) in inputs.iter().zip(labels).enumerate() {
            let mut gradient = vec![0.0; input.len()];
            for places in &terms {
                let x: Vec<f32> = places.iter().map(|&place| input[place]).collect();
                let y: Vec<f32> = places.iter().map(|&place| label[place]).collect();
                let (loss, slopes) = self.term(&x, &y);
                let above = if self.reduction == NONE {
                    upstream.get(each.len()).copied().unwrap_or(1.0)
                } else {
                    upstream.first().copied().unwrap_or(1.0)
                };
                each.push(loss * weight(entry));
                for (&place, slope) in places.iter().zip(slopes) {
                    gradient[place] = slope * weight(entry) * share * above;
                }
            }
            gradients.push(gradient);
        }
        let output = if self.reduction == NONE {
            each
        } else {
            vec![each.iter().sum::<f32>() * share]
        };
        Pass { output, gradients }
    }
}

unsafe extern "C" fn create(layer: *const Base, _parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let base = layer.read_unaligned();
    let takes_setting = matches!(
        base.function,
        SOFTMAX_CROSS_ENTROPY | SIGMOID_CROSS_ENTROPY | HUBER | LOG
    );
    let setting = if takes_setting {
        layer.cast::<WithSetting>().read_unaligned().setting
    } else {
        0.0
    };
    finish((|| {
        let carried = matches!(
            base.function,
            SOFTMAX_CROSS_ENTROPY..=HUBER | LOG..=HINGE | MEAN_ABSOLUTE | CATEGORICAL_CROSS_ENTROPY
        );
        (carried && base.reduction <= NONZERO_WEIGHT_MEAN).then_some(())?;
        let (input, output) = (Shape::of(&base.input)?, Shape::of(&base.output)?);
        // Images have their classes in the channels, vectors and matrices in the first dimension.
        let axis = if input.sizes.len() >= 3 { 2 } else { 0 };
        let classes = (input.sizes[..axis].iter().product(), input.size(axis));
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Loss(Loss {
                function: base.function,
                reduction: base.reduction,
                setting,
                classes,
            }),
        })
    })())
}

/// A program's per-entry weights: one for all when there are fewer than entries.
unsafe fn weight_list(weights: *const f32, size: usize, batch: usize) -> Vec<f32> {
    if weights.is_null() || size == 0 {
        return vec![1.0; batch];
    }
    (0..batch)
        .map(|entry| *weights.add(if size < batch { 0 } else { entry }))
        .collect()
}

unsafe extern "C" fn apply(
    filter: *const Filter,
    batch: usize,
    input: *const u8,
    input_stride: usize,
    labels: *const u8,
    labels_stride: usize,
    weights: *const f32,
    weights_size: usize,
    output: *mut f32,
    input_delta: *mut u8,
    input_delta_stride: usize,
) -> i32 {
    let Some((filter, Work::Loss(loss))) = filter.as_ref().map(|filter| (filter, &filter.work)) else {
        return -1;
    };
    if input.is_null() || labels.is_null() {
        return -1;
    }
    let shape = &filter.inputs[0];
    let inputs = load_batch(shape, input, input_stride, batch);
    let labels = load_batch(shape, labels, labels_stride, batch);
    let weights = weight_list(weights, weights_size, batch);
    let pass = loss.pass(&inputs, &labels, |entry| weights[entry], &[]);
    if !output.is_null() {
        std::ptr::copy_nonoverlapping(pass.output.as_ptr(), output, pass.output.len());
    }
    store_batch(shape, input_delta, input_delta_stride, &pass.gradients);
    0
}

unsafe extern "C" fn apply_backward(
    filter: *const Filter,
    batch: usize,
    input: *const u8,
    input_stride: usize,
    input_delta: *mut u8,
    input_delta_stride: usize,
    labels: *const u8,
    labels_stride: usize,
    weights: *const f32,
    weights_size: usize,
    output_delta: *const f32,
    _output_delta_stride: usize,
) -> i32 {
    let Some((filter, Work::Loss(loss))) = filter.as_ref().map(|filter| (filter, &filter.work)) else {
        return -1;
    };
    if input.is_null() || labels.is_null() || input_delta.is_null() {
        return -1;
    }
    let shape = &filter.inputs[0];
    let inputs = load_batch(shape, input, input_stride, batch);
    let labels = load_batch(shape, labels, labels_stride, batch);
    let weights = weight_list(weights, weights_size, batch);
    let count = if loss.reduction == NONE {
        loss.terms(shape.count()).len() * batch
    } else {
        1
    };
    let upstream = if output_delta.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(output_delta, count)
    };
    let pass = loss.pass(&inputs, &labels, |entry| weights[entry], upstream);
    store_batch(shape, input_delta, input_delta_stride, &pass.gradients);
    0
}

/// Registers the loss functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerLoss", create as usize);
    registry.function("BNNSLossFilterApplyBatch", apply as usize);
    registry.function("BNNSLossFilterApplyBackwardBatch", apply_backward as usize);
}
