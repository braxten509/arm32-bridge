//! The BNNS normalization layers: batch, instance, layer and group normalization, both ways.
//!
//! Used by `super::filters` and `super::register`. Uses `super::filters` for `Filter`,
//! `super::layer_kinds` for batches, `super` for tensors and `loader::symbols`.
//!
//! `y = gamma * (x - mean) / sqrt(variance + epsilon) + beta`, where the mean and variance are taken
//! over a set of values that differs by kind. Images are `[width, height, channels]`.
//!
//! Main parts, in order: the parameters, `Normalization` and its sets, both passes, the creator, the
//! training apply function and `register`.

use super::filters::{finish, lends, Filter, FilterParameters, Stored, Work};
use super::layer_kinds::{load_batch, one_input, store_batch, Gradients, Layer};
use super::tensor_layers::optional;
use super::{described, Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// The `BNNSFilterType` values of the four kinds.
const BATCH: u32 = 2;
const INSTANCE: u32 = 3;
const LAYER: u32 = 4;
const GROUP: u32 = 5;

/// Apple's `BNNSLayerParametersNormalization`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    input: NdArray,
    output: NdArray,
    beta: NdArray,
    gamma: NdArray,
    moving_mean: NdArray,
    moving_variance: NdArray,
    momentum: f32,
    epsilon: f32,
    activation: Activation,
    /// The number of groups for group normalization, the first normalized axis for layer normalization.
    grouping: usize,
}

pub(super) struct Normalization {
    kind: u32,
    sizes: Vec<usize>,
    gamma: Stored,
    beta: Stored,
    /// The running mean and variance, in the program's own memory.
    moving: Option<[(NdArray, Shape); 2]>,
    momentum: f32,
    epsilon: f32,
    grouping: usize,
}

/// Which set each value of an entry belongs to, and which channel it is in.
struct Places {
    set: Vec<usize>,
    channel: Vec<usize>,
    /// Sets added by each further batch entry; 0 when the entries share their sets.
    apart: usize,
}

/// Mean and variance of each set, over all entries.
struct Statistics {
    mean: Vec<f32>,
    variance: Vec<f32>,
    count: Vec<f32>,
}

impl Normalization {
    fn places(&self) -> Places {
        let axis = if self.sizes.len() >= 3 { 2 } else { self.sizes.len() - 1 };
        let below: usize = self.sizes[..axis].iter().product();
        let channels = self.sizes[axis];
        let count: usize = self.sizes.iter().product();
        let outer = count / (below * channels);
        let groups = self.grouping.clamp(1, channels);
        let low: usize = self.sizes.iter().take(self.grouping.min(self.sizes.len())).product();
        let channel: Vec<usize> = (0..count).map(|index| index / below % channels).collect();
        let set = (0..count)
            .map(|index| {
                let block = index / (below * channels);
                match self.kind {
                    INSTANCE => block * channels + channel[index],
                    LAYER => index % low,
                    GROUP => block * groups + channel[index] / channels.div_ceil(groups),
                    _ => channel[index],
                }
            })
            .collect();
        let apart = match self.kind {
            INSTANCE => outer * channels,
            LAYER => low,
            GROUP => outer * groups,
            _ => 0,
        };
        Places { set, channel, apart }
    }

    fn channels(&self) -> usize {
        let axis = if self.sizes.len() >= 3 { 2 } else { self.sizes.len() - 1 };
        self.sizes[axis]
    }

    /// Where value `index` finds its gamma and beta in a list of `count`.
    fn parameter(&self, count: usize, places: &Places, index: usize) -> usize {
        if count == self.channels() {
            places.channel[index]
        } else {
            index % count.max(1)
        }
    }

    fn statistics(&self, entries: &[Vec<f32>], places: &Places) -> Statistics {
        let sets = places.set.iter().max().map_or(0, |&last| last + 1);
        let total = sets + places.apart * entries.len();
        let (mut mean, mut variance, mut count) = (vec![0.0; total], vec![0.0; total], vec![0.0f32; total]);
        for (entry, values) in entries.iter().enumerate() {
            for (&value, &set) in values.iter().zip(&places.set) {
                mean[set + places.apart * entry] += value;
                count[set + places.apart * entry] += 1.0;
            }
        }
        for (mean, &count) in mean.iter_mut().zip(&count) {
            *mean /= count.max(1.0);
        }
        for (entry, values) in entries.iter().enumerate() {
            for (&value, &set) in values.iter().zip(&places.set) {
                let set = set + places.apart * entry;
                variance[set] += (value - mean[set]) * (value - mean[set]);
            }
        }
        for (variance, &count) in variance.iter_mut().zip(&count) {
            *variance /= count.max(1.0);
        }
        Statistics { mean, variance, count }
    }

    fn scaled(&self, entries: &[Vec<f32>], places: &Places, statistics: &Statistics) -> Vec<Vec<f32>> {
        let (gamma, beta) = unsafe { (self.gamma.values(), self.beta.values()) };
        entries
            .iter()
            .enumerate()
            .map(|(entry, values)| {
                let made = values.iter().enumerate().map(|(index, &value)| {
                    let set = places.set[index] + places.apart * entry;
                    let spread = (statistics.variance[set] + self.epsilon).sqrt();
                    let scale = self.parameter(gamma.len(), places, index);
                    let shift = self.parameter(beta.len(), places, index);
                    let normal = (value - statistics.mean[set]) / spread;
                    gamma.get(scale).copied().unwrap_or(1.0) * normal + beta.get(shift).copied().unwrap_or(0.0)
                });
                made.collect()
            })
            .collect()
    }

    /// A training pass over a batch: its own statistics, which also move the running ones.
    fn train(&self, entries: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let places = self.places();
        let statistics = self.statistics(entries, &places);
        if let Some(moving) = &self.moving {
            if self.kind == BATCH {
                for ((array, shape), batch) in moving.iter().zip([&statistics.mean, &statistics.variance]) {
                    let mut running = unsafe { shape.load(array.data) };
                    for (running, &new) in running.iter_mut().zip(batch) {
                        *running = self.momentum * *running + (1.0 - self.momentum) * new;
                    }
                    unsafe { shape.store(array.data, &running) };
                }
            }
        }
        self.scaled(entries, &places, &statistics)
    }
}

impl Layer for Normalization {
    /// Inference: batch normalization uses the running statistics, the others the entry's own.
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let places = self.places();
        let entries = [loaded.first()?.clone()];
        let mut statistics = self.statistics(&entries, &places);
        if let (BATCH, Some([mean, variance])) = (self.kind, &self.moving) {
            statistics.mean = unsafe { mean.1.load(mean.0.data) };
            statistics.variance = unsafe { variance.1.load(variance.0.data) };
            (statistics.mean.len() >= self.channels()).then_some(())?;
        }
        self.scaled(&entries, &places, &statistics).pop()
    }

    /// The gradients of a training pass; weights are gamma and bias is beta.
    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let entries: Vec<Vec<f32>> = inputs.iter().filter_map(|entry| entry.first().cloned()).collect();
        let places = self.places();
        let statistics = self.statistics(&entries, &places);
        let (gamma, beta) = unsafe { (self.gamma.values(), self.beta.values()) };
        let mut gamma_delta = vec![0.0; gamma.len()];
        let mut beta_delta = vec![0.0; beta.len()];
        let total = statistics.mean.len();
        let (mut mean_of_delta, mut mean_of_product) = (vec![0.0; total], vec![0.0; total]);
        let mut normals = Vec::with_capacity(entries.len());
        let mut through = Vec::with_capacity(entries.len());
        for (entry, (values, delta)) in entries.iter().zip(deltas).enumerate() {
            let mut normal = Vec::with_capacity(values.len());
            let mut scaled = Vec::with_capacity(values.len());
            for (index, (&value, &change)) in values.iter().zip(delta).enumerate() {
                let set = places.set[index] + places.apart * entry;
                let spread = (statistics.variance[set] + self.epsilon).sqrt();
                let unit = (value - statistics.mean[set]) / spread;
                let mut scale = 1.0;
                if !gamma.is_empty() {
                    let at = self.parameter(gamma.len(), &places, index);
                    scale = gamma[at];
                    gamma_delta[at] += change * unit;
                }
                if !beta.is_empty() {
                    beta_delta[self.parameter(beta.len(), &places, index)] += change;
                }
                let inner = change * scale;
                mean_of_delta[set] += inner / statistics.count[set];
                mean_of_product[set] += inner * unit / statistics.count[set];
                normal.push(unit);
                scaled.push(inner);
            }
            normals.push(normal);
            through.push(scaled);
        }
        for (entry, (normal, scaled)) in normals.iter().zip(&mut through).enumerate() {
            for (index, (value, &unit)) in scaled.iter_mut().zip(normal).enumerate() {
                let set = places.set[index] + places.apart * entry;
                let spread = (statistics.variance[set] + self.epsilon).sqrt();
                *value = (*value - mean_of_delta[set] - unit * mean_of_product[set]) / spread;
            }
        }
        Some(Gradients {
            weights: gamma_delta,
            bias: beta_delta,
            ..one_input(through)
        })
    }
}

unsafe extern "C" fn create(kind: u32, layer: *const Parameters, parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() || !(BATCH..=GROUP).contains(&kind) {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    let lend = lends(parameters);
    finish((|| {
        let input = Shape::of(&layer.input)?;
        let moving = match (described(&layer.moving_mean), described(&layer.moving_variance)) {
            (Some(mean), Some(variance)) if !mean.0.data.is_null() && !variance.0.data.is_null() => {
                Some([mean, variance])
            }
            _ => None,
        };
        let normalization = Normalization {
            kind,
            sizes: input.sizes.clone(),
            gamma: optional(&layer.gamma, lend),
            beta: optional(&layer.beta, lend),
            moving,
            momentum: layer.momentum,
            epsilon: layer.epsilon,
            grouping: layer.grouping,
        };
        Some(Filter {
            inputs: vec![input],
            output: Shape::of(&layer.output)?,
            activation: layer.activation,
            work: Work::Normalization(Box::new(normalization)),
        })
    })())
}

/// Inference, or a training pass that takes the batch's statistics.
unsafe extern "C" fn apply(
    filter: *const Filter,
    batch: usize,
    input: *const u8,
    input_stride: usize,
    output: *mut u8,
    output_stride: usize,
    training: bool,
) -> i32 {
    let Some(filter) = filter.as_ref() else {
        return -1;
    };
    let Work::Normalization(layer) = &filter.work else {
        return -1;
    };
    let Some(shape) = filter.inputs.first() else {
        return -1;
    };
    if input.is_null() || output.is_null() {
        return -1;
    }
    let entries = load_batch(shape, input, input_stride, batch);
    let mut made = if training {
        layer.train(&entries)
    } else {
        let Some(made) = entries
            .iter()
            .map(|entry| layer.forward(std::slice::from_ref(entry)))
            .collect::<Option<Vec<_>>>()
        else {
            return -1;
        };
        made
    };
    for entry in &mut made {
        filter.activation.apply(entry, filter.output.sizes[0]);
    }
    store_batch(&filter.output, output, output_stride, &made);
    0
}

/// Registers the normalization functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerNormalization", create as usize);
    registry.function("BNNSNormalizationFilterApplyBatch", apply as usize);
}
