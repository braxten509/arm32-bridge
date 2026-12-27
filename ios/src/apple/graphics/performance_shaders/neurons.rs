//! The activation functions of `MPSCNNNeuron`: what each type computes, and its slope.
//!
//! Used by the matrix and network kernels here.
//!
//! Main parts: the `MPSCNNNeuronType` numbers, `Neuron`, its value and its slope.

use std::sync::Arc;

pub(super) const NONE: usize = 0;
pub(super) const RECTIFIED: usize = 1;
pub(super) const LINEAR: usize = 2;
pub(super) const SIGMOID: usize = 3;
pub(super) const HARD_SIGMOID: usize = 4;
pub(super) const HYPERBOLIC: usize = 5;
pub(super) const ABSOLUTE: usize = 6;
pub(super) const SOFT_PLUS: usize = 7;
pub(super) const SOFT_SIGN: usize = 8;
pub(super) const EXPONENTIAL_LINEAR: usize = 9;
pub(super) const PARAMETRIC: usize = 10;
pub(super) const CAPPED: usize = 11;
pub(super) const POWER: usize = 12;
pub(super) const EXPONENTIAL: usize = 13;
pub(super) const LOGARITHM: usize = 14;
pub(super) const GAUSSIAN_ERROR: usize = 15;
/// The step used to take a slope from two values.
const SLOPE_STEP: f32 = 1e-3;

/// One activation function with its parameters.
#[derive(Clone, Default, Debug)]
pub(super) struct Neuron {
    pub kind: usize,
    pub first_value: f32,
    pub second_value: f32,
    pub third_value: f32,
    /// `PReLU`'s slope for each feature channel.
    pub slopes: Arc<Vec<f32>>,
}

impl Neuron {
    pub(super) fn new(kind: usize, first_value: f32, second_value: f32, third_value: f32) -> Neuron {
        Neuron {
            kind,
            first_value,
            second_value,
            third_value,
            slopes: Arc::default(),
        }
    }

    /// What `x` of feature channel `channel` becomes.
    pub(super) fn apply(&self, x: f32, channel: usize) -> f32 {
        let (first_value, second_value, third_value) = (self.first_value, self.second_value, self.third_value);
        match self.kind {
            RECTIFIED => {
                if x >= 0.0 {
                    x
                } else {
                    first_value * x
                }
            }
            LINEAR => first_value * x + second_value,
            SIGMOID => 1.0 / (1.0 + (-x).exp()),
            HARD_SIGMOID => (first_value * x + second_value).clamp(0.0, 1.0),
            HYPERBOLIC => first_value * (second_value * x).tanh(),
            ABSOLUTE => x.abs(),
            SOFT_PLUS => {
                let inside = second_value * x;
                // For large values the exponential's logarithm is the value itself.
                let logarithm = if inside > 30.0 { inside } else { inside.exp().ln_1p() };
                first_value * logarithm
            }
            SOFT_SIGN => x / (1.0 + x.abs()),
            EXPONENTIAL_LINEAR => {
                if x >= 0.0 {
                    x
                } else {
                    first_value * x.exp_m1()
                }
            }
            PARAMETRIC => {
                if x >= 0.0 {
                    x
                } else {
                    self.slopes.get(channel).copied().unwrap_or(first_value) * x
                }
            }
            CAPPED => x.max(first_value * x).min(second_value),
            POWER => (first_value * x + second_value).powf(third_value),
            EXPONENTIAL => {
                let base = if third_value == -1.0 {
                    std::f32::consts::E
                } else {
                    third_value
                };
                base.powf(first_value * x + second_value)
            }
            LOGARITHM => {
                let base = if third_value == -1.0 {
                    std::f32::consts::E
                } else {
                    third_value
                };
                (first_value * x + second_value).ln() / base.ln()
            }
            GAUSSIAN_ERROR => x * 0.5 * (1.0 + error_function(x * std::f32::consts::FRAC_1_SQRT_2)),
            _ => x,
        }
    }

    /// How fast the value changes at `x`.
    pub(super) fn slope(&self, x: f32, channel: usize) -> f32 {
        match self.kind {
            NONE => 1.0,
            RECTIFIED => {
                if x >= 0.0 {
                    1.0
                } else {
                    self.first_value
                }
            }
            LINEAR => self.first_value,
            SIGMOID => {
                let value = self.apply(x, channel);
                value * (1.0 - value)
            }
            _ => (self.apply(x + SLOPE_STEP, channel) - self.apply(x - SLOPE_STEP, channel)) / (2.0 * SLOPE_STEP),
        }
    }
}

/// The error function, by Abramowitz and Stegun's formula 7.1.26.
pub(super) fn error_function(x: f32) -> f32 {
    let turned = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let series = turned
        * (0.254_829_6
            + turned * (-0.284_496_72 + turned * (1.421_413_8 + turned * (-1.453_152 + turned * 1.061_405_4))));
    (1.0 - series * (-x * x).exp()).copysign(x)
}
