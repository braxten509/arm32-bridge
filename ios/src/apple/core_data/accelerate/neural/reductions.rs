//! The BNNS reduction layer: sums, means, extremes and their kin over the output's size-1 dimensions, both ways.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layer_kinds` for the passes,
//! `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the parameters, the functions, `Reduction`, the creator and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::{broadcast, one_input, Gradients, Layer};
use super::{Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

// `BNNSReduceFunction`.
const MAX: u32 = 0;
const MIN: u32 = 1;
const ARG_MAX: u32 = 2;
const ARG_MIN: u32 = 3;
const MEAN: u32 = 4;
const MEAN_OF_NONZERO: u32 = 5;
const SUM: u32 = 6;
const SUM_OF_SQUARES: u32 = 7;
const SUM_OF_LOGARITHMS: u32 = 8;
const SUM_OF_MAGNITUDES: u32 = 9;
const ROOT_OF_SQUARES: u32 = 10;
const ANY: u32 = 11;
const ALL: u32 = 12;
const LOG_SUM_EXPONENTIALS: u32 = 13;
const PRODUCT: u32 = 14;

/// Apple's `BNNSLayerParametersReduction`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    input: NdArray,
    output: NdArray,
    weights: NdArray,
    function: u32,
    epsilon: f32,
}

struct Reduction {
    function: u32,
    /// The input values each output value reduces, in order.
    members: Vec<Vec<usize>>,
    /// One weight per input value; all 1 without a weights descriptor.
    weights: Vec<f32>,
    epsilon: f32,
}

impl Reduction {
    /// The result of one set of weighted values.
    fn result(&self, values: &[f32], weights: &[f32]) -> f32 {
        let extreme = |greater: bool| {
            values.iter().enumerate().fold((0, values[0]), |best, (at, &value)| {
                if (greater && value > best.1) || (!greater && value < best.1) {
                    (at, value)
                } else {
                    best
                }
            })
        };
        match self.function {
            MAX => extreme(true).1,
            MIN => extreme(false).1,
            ARG_MAX => extreme(true).0 as f32,
            ARG_MIN => extreme(false).0 as f32,
            MEAN => values.iter().sum::<f32>() / weights.iter().sum::<f32>(),
            MEAN_OF_NONZERO => {
                let count = values.iter().filter(|&&value| value != 0.0).count();
                values.iter().sum::<f32>() / count.max(1) as f32
            }
            SUM => values.iter().sum(),
            SUM_OF_SQUARES => values.iter().map(|value| value * value).sum(),
            SUM_OF_LOGARITHMS => values.iter().map(|value| (value + self.epsilon).ln()).sum(),
            SUM_OF_MAGNITUDES => values.iter().map(|value| value.abs()).sum(),
            ROOT_OF_SQUARES => values.iter().map(|value| value * value).sum::<f32>().sqrt(),
            ANY => f32::from(u8::from(values.iter().any(|&value| value != 0.0))),
            ALL => f32::from(u8::from(values.iter().all(|&value| value != 0.0))),
            LOG_SUM_EXPONENTIALS => {
                let largest = extreme(true).1;
                largest + values.iter().map(|value| (value - largest).exp()).sum::<f32>().ln()
            }
            _ => values.iter().product(),
        }
    }

    /// The slope of the result against each weighted value of its set.
    fn slopes(&self, values: &[f32], weights: &[f32]) -> Vec<f32> {
        let result = self.result(values, weights);
        let chosen = || values.iter().position(|&value| value == result);
        match self.function {
            MAX | MIN => {
                let at = chosen();
                (0..values.len())
                    .map(|index| f32::from(u8::from(Some(index) == at)))
                    .collect()
            }
            MEAN => vec![1.0 / weights.iter().sum::<f32>(); values.len()],
            MEAN_OF_NONZERO => {
                let count = values.iter().filter(|&&value| value != 0.0).count().max(1) as f32;
                values
                    .iter()
                    .map(|&value| f32::from(u8::from(value != 0.0)) / count)
                    .collect()
            }
            SUM => vec![1.0; values.len()],
            SUM_OF_SQUARES => values.iter().map(|value| 2.0 * value).collect(),
            SUM_OF_LOGARITHMS => values.iter().map(|value| 1.0 / (value + self.epsilon)).collect(),
            SUM_OF_MAGNITUDES => values.iter().map(|value| value.signum()).collect(),
            ROOT_OF_SQUARES => values
                .iter()
                .map(|value| value / result.max(f32::MIN_POSITIVE))
                .collect(),
            LOG_SUM_EXPONENTIALS => values.iter().map(|value| (value - result).exp()).collect(),
            PRODUCT => (0..values.len())
                .map(|skip| {
                    let others = values.iter().enumerate().filter(|(index, _)| *index != skip);
                    others.map(|(_, value)| value).product()
                })
                .collect(),
            // Positions and truth values do not move with their inputs.
            _ => vec![0.0; values.len()],
        }
    }

    fn set(&self, input: &[f32], members: &[usize]) -> Option<(Vec<f32>, Vec<f32>)> {
        let weights: Vec<f32> = members.iter().map(|&member| self.weights[member]).collect();
        let values = members
            .iter()
            .zip(&weights)
            .map(|(&member, weight)| Some(input.get(member)? * weight))
            .collect::<Option<Vec<f32>>>()?;
        Some((values, weights))
    }
}

impl Layer for Reduction {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let input = loaded.first()?;
        self.members
            .iter()
            .map(|members| {
                let (values, weights) = self.set(input, members)?;
                Some(self.result(&values, &weights))
            })
            .collect()
    }

    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let mut made = Vec::with_capacity(inputs.len());
        for (entry, delta) in inputs.iter().zip(deltas) {
            let input = entry.first()?;
            let mut back = vec![0.0; input.len()];
            for (members, &change) in self.members.iter().zip(delta) {
                let (values, weights) = self.set(input, members)?;
                for ((&member, slope), weight) in members.iter().zip(self.slopes(&values, &weights)).zip(&weights) {
                    back[member] += change * slope * weight;
                }
            }
            made.push(back);
        }
        Some(one_input(made))
    }
}

unsafe extern "C" fn create(layer: *const Parameters, _parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        (layer.function <= PRODUCT).then_some(())?;
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        // Which output value each input value goes into: dimensions of size 1 are reduced.
        let targets = broadcast(&output.sizes, &input.sizes)?;
        let mut members = vec![Vec::new(); output.count()];
        for (source, &target) in targets.iter().enumerate() {
            members.get_mut(target)?.push(source);
        }
        let weights = match Shape::of(&layer.weights) {
            Some(shape) if !layer.weights.data.is_null() => {
                let stored = shape.load(layer.weights.data);
                let map = broadcast(&shape.sizes, &input.sizes)?;
                map.iter().map(|&at| stored[at]).collect()
            }
            _ => vec![1.0; input.count()],
        };
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(Reduction {
                function: layer.function,
                members,
                weights,
                epsilon: layer.epsilon,
            })),
        })
    })())
}

/// Registers the reduction creator.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerReduction", create as usize);
}
