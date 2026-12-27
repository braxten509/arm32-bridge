//! The BNNS embedding layer: each index in the input picks one vector out of a dictionary, both ways.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layer_kinds` for the passes,
//! `super` for tensors and `loader::symbols`.
//!
//! The dictionary is `[vector length, number of vectors]`; the output is `[vector length, indices]`.
//!
//! Main parts, in order: the parameters, `Embedding`, the creator and `register`.

use super::filters::{finish, lends, Filter, FilterParameters, Stored, Work};
use super::layer_kinds::{Gradients, Layer};
use super::tensor_layers::optional;
use super::{Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// `BNNSEmbeddingFlagScaleGradientByFrequency`.
const SCALE_BY_FREQUENCY: u32 = 1;

/// Apple's `BNNSLayerParametersEmbedding`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    flags: u32,
    input: NdArray,
    output: NdArray,
    dictionary: NdArray,
    padding_index: usize,
    max_norm: f32,
    norm_type: u32,
}

struct Embedding {
    flags: u32,
    length: usize,
    vectors: usize,
    dictionary: Stored,
    /// The vector training never changes.
    padding_index: usize,
    /// Vectors longer than this are shortened as they are read; 0 for no limit.
    max_norm: f32,
}

impl Embedding {
    fn index(&self, value: f32) -> Option<usize> {
        let index = value.round();
        (index >= 0.0 && (index as usize) < self.vectors).then_some(index as usize)
    }
}

impl Layer for Embedding {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let dictionary = unsafe { self.dictionary.values() };
        let mut made = Vec::new();
        for &value in loaded.first()? {
            let start = self.index(value)? * self.length;
            let vector = dictionary.get(start..start + self.length)?;
            let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
            let scale = if self.max_norm > 0.0 && norm > self.max_norm {
                self.max_norm / norm
            } else {
                1.0
            };
            made.extend(vector.iter().map(|value| value * scale));
        }
        Some(made)
    }

    /// Indices have no gradient; the weights' gradient is the dictionary's.
    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let mut made = Gradients {
            weights: vec![0.0; self.length * self.vectors],
            ..Gradients::default()
        };
        let mut uses = vec![0.0f32; self.vectors];
        for entry in inputs {
            for &value in entry.first()? {
                uses[self.index(value)?] += 1.0;
            }
        }
        for (entry, delta) in inputs.iter().zip(deltas) {
            let indices = entry.first()?;
            for (&value, change) in indices.iter().zip(delta.chunks(self.length)) {
                let index = self.index(value)?;
                if index == self.padding_index {
                    continue;
                }
                let scale = if self.flags & SCALE_BY_FREQUENCY != 0 {
                    1.0 / uses[index]
                } else {
                    1.0
                };
                let row = &mut made.weights[index * self.length..][..self.length];
                row.iter_mut()
                    .zip(change)
                    .for_each(|(total, change)| *total += change * scale);
            }
            made.inputs.push(vec![vec![0.0; indices.len()]]);
        }
        Some(made)
    }
}

unsafe extern "C" fn create(layer: *const Parameters, parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    let lend = lends(parameters);
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let dictionary = Shape::of(&layer.dictionary)?;
        let embedding = Embedding {
            flags: layer.flags,
            length: dictionary.size(0),
            vectors: dictionary.size(1),
            dictionary: optional(&layer.dictionary, lend),
            padding_index: layer.padding_index,
            max_norm: layer.max_norm,
        };
        (!layer.dictionary.data.is_null() && output.count() == input.count() * embedding.length).then_some(())?;
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(embedding)),
        })
    })())
}

/// Registers the embedding creator.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerEmbedding", create as usize);
}
