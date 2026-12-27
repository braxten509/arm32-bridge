//! The BNNS Gram matrix and dropout layers, both ways.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layer_kinds` for the passes,
//! `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the parameters, `Gram`, dropout, the creators and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::{one_input, Gradients, Layer, Taps};
use super::{Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// Apple's `BNNSLayerParametersGram`.
#[repr(C)]
#[derive(Clone, Copy)]
struct GramParameters {
    alpha: f32,
    input: NdArray,
    output: NdArray,
}

/// Apple's `BNNSLayerParametersDropout`.
#[repr(C)]
#[derive(Clone, Copy)]
struct DropoutParameters {
    input: NdArray,
    output: NdArray,
    rate: f32,
    seed: u32,
    /// Nonzero turns dropping on.
    control: u8,
}

/// `alpha` times the products of every pair of channels, summed over width and height.
struct Gram {
    alpha: f32,
    /// Values in one channel.
    plane: usize,
    channels: usize,
}

impl Layer for Gram {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let input = loaded.first()?;
        let block = self.plane * self.channels;
        let mut made = Vec::new();
        for image in input.chunks_exact(block) {
            let planes: Vec<&[f32]> = image.chunks_exact(self.plane).collect();
            for &second in &planes {
                for &first in &planes {
                    let sum: f32 = first.iter().zip(second).map(|(a, b)| a * b).sum();
                    made.push(self.alpha * sum);
                }
            }
        }
        Some(made)
    }

    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let (plane, channels) = (self.plane, self.channels);
        let mut made = Vec::with_capacity(inputs.len());
        for (entry, delta) in inputs.iter().zip(deltas) {
            let input = entry.first()?;
            let mut back = vec![0.0; input.len()];
            for (number, change) in delta.chunks_exact(channels * channels).enumerate() {
                let start = number * plane * channels;
                for first in 0..channels {
                    for second in 0..channels {
                        let both = change[second * channels + first] + change[first * channels + second];
                        for at in 0..plane {
                            back[start + first * plane + at] += self.alpha * both * input[start + second * plane + at];
                        }
                    }
                }
            }
            made.push(back);
        }
        Some(one_input(made))
    }
}

/// Which values survive, from the seed; survivors are scaled up so the mean stays.
fn dropout_taps(count: usize, rate: f32, seed: u32) -> Taps {
    let keep = (1.0 - rate).max(f32::MIN_POSITIVE);
    let mut state = u64::from(seed) | 1 << 32;
    let taps = (0..count)
        .filter_map(|index| {
            // A xorshift generator, so a backward pass drops what the forward pass dropped.
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let chance = (state >> 40) as f32 / (1u32 << 24) as f32;
            (chance >= rate).then_some((index, index, 1.0 / keep))
        })
        .collect();
    Taps {
        base: vec![0.0; count],
        taps,
    }
}

unsafe extern "C" fn create_gram(layer: *const GramParameters, _parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let input = Shape::of(&layer.input)?;
        let gram = Gram {
            alpha: layer.alpha,
            plane: input.size(0) * input.size(1),
            channels: input.size(2),
        };
        Some(Filter {
            inputs: vec![input],
            output: Shape::of(&layer.output)?,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(gram)),
        })
    })())
}

unsafe extern "C" fn create_dropout(
    layer: *const DropoutParameters,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        (input.count() == output.count() && (0.0..1.0).contains(&layer.rate)).then_some(())?;
        let rate = if layer.control == 0 { 0.0 } else { layer.rate };
        let taps = dropout_taps(input.count(), rate, layer.seed);
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(taps)),
        })
    })())
}

/// Registers the Gram and dropout creators.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerGram", create_gram as usize);
    registry.function("BNNSFilterCreateLayerDropout", create_dropout as usize);
}
