//! `BNNSOptimizerStep`: SGD with momentum, Adam, AdamW, AMSGrad and RMSProp, with their penalties and clipping.
//!
//! Used by `super::register`. Uses `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the settings, preparing a gradient, one rule per optimizer, the step and
//! `register`.

use super::{described, NdArray, Shape};
use crate::loader::symbols::Registry;

// `BNNSOptimizerFunction`.
const SGD: u32 = 1;
const ADAM: u32 = 2;
const RMS_PROP: u32 = 3;
const ADAM_W: u32 = 4;
const AMS_GRAD: u32 = 5;
const ADAM_W_AMS_GRAD: u32 = 6;
const SGD_CLIPPED: u32 = 7;
const ADAM_CLIPPED: u32 = 8;
const ADAM_W_CLIPPED: u32 = 9;
const RMS_PROP_CLIPPED: u32 = 10;
const AMS_GRAD_CLIPPED: u32 = 11;
const ADAM_W_AMS_GRAD_CLIPPED: u32 = 12;

/// `BNNSOptimizerRegularizationFunction`: the L1 (magnitude) and L2 (square) penalties.
const MAGNITUDE_PENALTY: u32 = 1;
const SQUARE_PENALTY: u32 = 2;

/// `BNNSOptimizerClippingFunction`: by value, by each tensor's norm, by the norm of all of them.
const BY_VALUE: u32 = 0;
const BY_NORM: u32 = 1;
const BY_GLOBAL_NORM: u32 = 2;

/// Apple's `BNNSOptimizerSGDMomentumFields`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SgdFields {
    learning_rate: f32,
    momentum: f32,
    gradient_scale: f32,
    regularization_scale: f32,
    nesterov: bool,
    regularization: u32,
    variant: u32,
}

/// Apple's `BNNSOptimizerAdamFields`.
#[repr(C)]
#[derive(Clone, Copy)]
struct AdamFields {
    learning_rate: f32,
    beta1: f32,
    beta2: f32,
    time_step: f32,
    epsilon: f32,
    gradient_scale: f32,
    regularization_scale: f32,
    regularization: u32,
}

/// Apple's `BNNSOptimizerRMSPropFields`.
#[repr(C)]
#[derive(Clone, Copy)]
struct RmsPropFields {
    learning_rate: f32,
    alpha: f32,
    epsilon: f32,
    centered: bool,
    momentum: f32,
    gradient_scale: f32,
    regularization_scale: f32,
    regularization: u32,
}

/// The fields every `WithClipping` structure ends with.
#[repr(C)]
#[derive(Clone, Copy)]
struct Clipping {
    function: u32,
    lowest: f32,
    highest: f32,
    largest_norm: f32,
    /// The global norm the program already knows, or 0 to measure it.
    known_norm: f32,
}

/// A structure followed by the clipping fields.
#[repr(C)]
#[derive(Clone, Copy)]
struct Clipped<Fields> {
    fields: Fields,
    clipping: Clipping,
}

#[derive(Clone, Copy)]
enum Rule {
    Sgd(SgdFields),
    Adam {
        fields: AdamFields,
        decoupled: bool,
        maximum: bool,
    },
    RmsProp(RmsPropFields),
}

impl Rule {
    /// Reads the settings of `function` and, for the clipping ones, their clipping.
    unsafe fn read(function: u32, settings: *const u8) -> Option<(Rule, Option<Clipping>)> {
        if settings.is_null() {
            return None;
        }
        let adam = |decoupled, maximum, fields| Rule::Adam {
            fields,
            decoupled,
            maximum,
        };
        Some(match function {
            SGD => (Rule::Sgd(settings.cast::<SgdFields>().read_unaligned()), None),
            SGD_CLIPPED => {
                let both = settings.cast::<Clipped<SgdFields>>().read_unaligned();
                (Rule::Sgd(both.fields), Some(both.clipping))
            }
            ADAM | ADAM_W | AMS_GRAD | ADAM_W_AMS_GRAD => {
                let decoupled = matches!(function, ADAM_W | ADAM_W_AMS_GRAD);
                let maximum = matches!(function, AMS_GRAD | ADAM_W_AMS_GRAD);
                let fields = settings.cast::<AdamFields>().read_unaligned();
                (adam(decoupled, maximum, fields), None)
            }
            ADAM_CLIPPED | ADAM_W_CLIPPED | AMS_GRAD_CLIPPED | ADAM_W_AMS_GRAD_CLIPPED => {
                let decoupled = matches!(function, ADAM_W_CLIPPED | ADAM_W_AMS_GRAD_CLIPPED);
                let maximum = matches!(function, AMS_GRAD_CLIPPED | ADAM_W_AMS_GRAD_CLIPPED);
                let both = settings.cast::<Clipped<AdamFields>>().read_unaligned();
                (adam(decoupled, maximum, both.fields), Some(both.clipping))
            }
            RMS_PROP => (Rule::RmsProp(settings.cast::<RmsPropFields>().read_unaligned()), None),
            RMS_PROP_CLIPPED => {
                let both = settings.cast::<Clipped<RmsPropFields>>().read_unaligned();
                (Rule::RmsProp(both.fields), Some(both.clipping))
            }
            _ => return None,
        })
    }

    /// Accumulators each parameter has.
    fn accumulators(&self) -> usize {
        match self {
            Rule::Sgd(_) => 1,
            Rule::Adam { maximum, .. } => 2 + usize::from(*maximum),
            Rule::RmsProp(fields) => 1 + usize::from(fields.centered) + usize::from(fields.momentum != 0.0),
        }
    }

    /// Gradient scale, regularization scale and kind.
    fn preparation(&self) -> (f32, f32, u32) {
        match self {
            Rule::Sgd(fields) => (
                fields.gradient_scale,
                fields.regularization_scale,
                fields.regularization,
            ),
            Rule::Adam { fields, decoupled, .. } => {
                // AdamW shrinks the parameter itself instead.
                let regularization = if *decoupled { 0 } else { fields.regularization };
                (fields.gradient_scale, fields.regularization_scale, regularization)
            }
            Rule::RmsProp(fields) => (
                fields.gradient_scale,
                fields.regularization_scale,
                fields.regularization,
            ),
        }
    }

    fn update(&self, parameter: &mut [f32], gradient: &[f32], accumulators: &mut [Vec<f32>]) {
        match self {
            Rule::Sgd(fields) => sgd(fields, parameter, gradient, &mut accumulators[0]),
            Rule::Adam {
                fields,
                decoupled,
                maximum,
            } => adam(fields, *decoupled, *maximum, parameter, gradient, accumulators),
            Rule::RmsProp(fields) => rms_prop(fields, parameter, gradient, accumulators),
        }
    }
}

fn sgd(fields: &SgdFields, parameter: &mut [f32], gradient: &[f32], velocity: &mut [f32]) {
    let (rate, momentum) = (fields.learning_rate, fields.momentum);
    for ((value, &slope), speed) in parameter.iter_mut().zip(gradient).zip(velocity) {
        let step = match fields.variant {
            // The velocity carries the learning rate.
            1 => {
                *speed = momentum * *speed + rate * slope;
                if fields.nesterov {
                    momentum * *speed + rate * slope
                } else {
                    *speed
                }
            }
            variant => {
                // Variant 2 weighs the new gradient by what the momentum leaves.
                let weight = if variant == 2 { 1.0 - momentum } else { 1.0 };
                *speed = momentum * *speed + weight * slope;
                let direction = if fields.nesterov {
                    slope + momentum * *speed
                } else {
                    *speed
                };
                rate * direction
            }
        };
        *value -= step;
    }
}

fn adam(
    fields: &AdamFields,
    decoupled: bool,
    maximum: bool,
    parameter: &mut [f32],
    gradient: &[f32],
    accumulators: &mut [Vec<f32>],
) {
    let time = fields.time_step.max(1.0);
    let rate = fields.learning_rate * (1.0 - fields.beta2.powf(time)).sqrt() / (1.0 - fields.beta1.powf(time));
    for (index, (value, &slope)) in parameter.iter_mut().zip(gradient).enumerate() {
        if decoupled {
            *value -= fields.learning_rate * fields.regularization_scale * *value;
        }
        let first = fields.beta1 * accumulators[0][index] + (1.0 - fields.beta1) * slope;
        let second = fields.beta2 * accumulators[1][index] + (1.0 - fields.beta2) * slope * slope;
        accumulators[0][index] = first;
        accumulators[1][index] = second;
        let spread = if maximum {
            accumulators[2][index] = accumulators[2][index].max(second);
            accumulators[2][index]
        } else {
            second
        };
        *value -= rate * first / (spread.sqrt() + fields.epsilon);
    }
}

fn rms_prop(fields: &RmsPropFields, parameter: &mut [f32], gradient: &[f32], accumulators: &mut [Vec<f32>]) {
    let momentum_at = 1 + usize::from(fields.centered);
    for (index, (value, &slope)) in parameter.iter_mut().zip(gradient).enumerate() {
        let square = fields.alpha * accumulators[0][index] + (1.0 - fields.alpha) * slope * slope;
        accumulators[0][index] = square;
        let mut variance = square;
        if fields.centered {
            let mean = fields.alpha * accumulators[1][index] + (1.0 - fields.alpha) * slope;
            accumulators[1][index] = mean;
            variance -= mean * mean;
        }
        let mut step = slope / (variance.max(0.0).sqrt() + fields.epsilon);
        if fields.momentum != 0.0 {
            step += fields.momentum * accumulators[momentum_at][index];
            accumulators[momentum_at][index] = step;
        }
        *value -= fields.learning_rate * step;
    }
}

fn norm(values: &[f32]) -> f32 {
    values.iter().map(|value| value * value).sum::<f32>().sqrt()
}

/// Clips every gradient; a global norm is measured over all of them together.
fn clip(clipping: &Clipping, gradients: &mut [Vec<f32>]) {
    let global = if clipping.known_norm > 0.0 {
        clipping.known_norm
    } else {
        gradients
            .iter()
            .map(|values| norm(values) * norm(values))
            .sum::<f32>()
            .sqrt()
    };
    for values in gradients {
        match clipping.function {
            BY_VALUE => values
                .iter_mut()
                .for_each(|value| *value = value.max(clipping.lowest).min(clipping.highest)),
            BY_NORM | BY_GLOBAL_NORM => {
                let length = if clipping.function == BY_NORM {
                    norm(values)
                } else {
                    global
                };
                if length > clipping.largest_norm {
                    let scale = clipping.largest_norm / length;
                    values.iter_mut().for_each(|value| *value *= scale);
                }
            }
            _ => {}
        }
    }
}

/// The tensor the `index`th pointer of a list describes.
unsafe fn listed(list: *const *const NdArray, index: usize) -> Option<(*mut u8, Shape)> {
    let (array, shape) = described(*list.add(index))?;
    (!array.data.is_null()).then_some((array.data, shape))
}

unsafe extern "C" fn step(
    function: u32,
    settings: *const u8,
    count: usize,
    parameters: *const *const NdArray,
    gradients: *const *const NdArray,
    accumulators: *const *const NdArray,
    _filter_parameters: usize,
) -> i32 {
    let done = (|| {
        let (rule, clipping) = Rule::read(function, settings)?;
        if parameters.is_null() || gradients.is_null() || accumulators.is_null() {
            return None;
        }
        let (scale, decay, kind) = rule.preparation();
        let mut targets = Vec::with_capacity(count);
        let mut slopes = Vec::with_capacity(count);
        for index in 0..count {
            let (data, shape) = listed(parameters, index)?;
            let (slope_data, slope_shape) = listed(gradients, index)?;
            (slope_shape.count() == shape.count()).then_some(())?;
            let values = shape.load(data);
            let mut slope = slope_shape.load(slope_data);
            for (slope, &value) in slope.iter_mut().zip(&values) {
                *slope *= if scale == 0.0 { 1.0 } else { scale };
                match kind {
                    MAGNITUDE_PENALTY => *slope += decay * value.signum(),
                    SQUARE_PENALTY => *slope += decay * value,
                    _ => {}
                }
            }
            targets.push((data, shape, values));
            slopes.push(slope);
        }
        if let Some(clipping) = clipping {
            clip(&clipping, &mut slopes);
        }
        let each = rule.accumulators();
        for (index, ((data, shape, mut values), slope)) in targets.into_iter().zip(slopes).enumerate() {
            let held = (0..each)
                .map(|number| listed(accumulators, index * each + number))
                .collect::<Option<Vec<_>>>()?;
            (held.iter().all(|(_, held)| held.count() == shape.count())).then_some(())?;
            let mut running: Vec<Vec<f32>> = held.iter().map(|(data, shape)| shape.load(*data)).collect();
            rule.update(&mut values, &slope, &mut running);
            shape.store(data, &values);
            for ((data, shape), values) in held.iter().zip(&running) {
                shape.store(*data, values);
            }
        }
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

/// Registers the optimizer step.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSOptimizerStep", step as usize);
}
