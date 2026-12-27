//! The BNNS multihead attention layer and its forward apply function.
//!
//! Used by `super::filters` and `super::register`. Uses `super::filters` for `Filter`,
//! `super::layer_kinds` for batches, `super` for tensors and `loader::symbols`.
//!
//! Each head projects query, key and value, weighs the values by the softmax of the scaled dot products,
//! and the output projection joins the heads. A sequence may be stored with either dimension fastest.
//!
//! Main parts, in order: the parameters, `Projection`, `Attention`, the creator, the apply function and
//! `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::apart;
use super::{described, Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// Bytes reported for the workspace and the backpropagation cache; neither is used.
const SCRATCH_BYTES: usize = 16;

/// Apple's `BNNSMHAProjectionParameters`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ProjectionParameters {
    target: NdArray,
    weights: NdArray,
    bias: NdArray,
}

/// Apple's `BNNSLayerParametersMultiheadAttention`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    query: ProjectionParameters,
    key: ProjectionParameters,
    value: ProjectionParameters,
    add_zero_attention: bool,
    key_bias: NdArray,
    value_bias: NdArray,
    output: ProjectionParameters,
    dropout: f32,
    seed: u32,
}

/// A tensor's values, or none when the program gave none.
unsafe fn optional_values(array: &NdArray) -> Vec<f32> {
    match Shape::of(array) {
        Some(shape) if !array.data.is_null() => shape.load(array.data),
        _ => Vec::new(),
    }
}

/// How one sequence tensor is laid out: `[features, length]` or `[length, features]`.
struct Sequence {
    shape: Shape,
    features: usize,
    length: usize,
    features_first: bool,
}

impl Sequence {
    fn new(shape: Shape, features_first: bool) -> Sequence {
        let (features, length) = if features_first {
            (shape.size(0), shape.size(1))
        } else {
            (shape.size(1), shape.size(0))
        };
        Sequence {
            shape,
            features,
            length,
            features_first,
        }
    }

    fn place(&self, position: usize, feature: usize) -> usize {
        if self.features_first {
            position * self.features + feature
        } else {
            feature * self.length + position
        }
    }

    /// One batch entry as a list of feature vectors.
    unsafe fn read(&self, data: *const u8, stride: usize, entry: usize) -> Vec<Vec<f32>> {
        let values = self.shape.load(data.add(entry * apart(&self.shape, stride)));
        (0..self.length)
            .map(|position| {
                (0..self.features)
                    .map(|feature| values.get(self.place(position, feature)).copied().unwrap_or(0.0))
                    .collect()
            })
            .collect()
    }
}

/// A linear map per head: `out[o] = sum of weights[o][i] * in[i] + bias[o]`.
struct Projection {
    /// `[head][output][input]`.
    weights: Vec<Vec<Vec<f32>>>,
    bias: Vec<f32>,
    outputs: usize,
}

impl Projection {
    /// Reads weights of `[first, second, heads]`, where one of the first two is the `inputs` size.
    unsafe fn new(parameters: &ProjectionParameters, inputs: usize, heads: usize) -> Option<Projection> {
        let shape = Shape::of(&parameters.weights)?;
        let (first, second) = (shape.size(0), shape.size(1));
        let inputs_first = first == inputs;
        (inputs_first || second == inputs).then_some(())?;
        let outputs = if inputs_first { second } else { first };
        let values = optional_values(&parameters.weights);
        (values.len() >= first * second * heads).then_some(())?;
        let weights = (0..heads)
            .map(|head| {
                let block = &values[head * first * second..][..first * second];
                (0..outputs)
                    .map(|output| {
                        let at = |input: usize| {
                            if inputs_first {
                                output * first + input
                            } else {
                                input * first + output
                            }
                        };
                        (0..inputs).map(|input| block[at(input)]).collect()
                    })
                    .collect()
            })
            .collect();
        Some(Projection {
            weights,
            bias: optional_values(&parameters.bias),
            outputs,
        })
    }

    fn apply(&self, head: usize, input: &[f32]) -> Vec<f32> {
        self.weights[head]
            .iter()
            .enumerate()
            .map(|(output, weights)| {
                let sum: f32 = weights.iter().zip(input).map(|(weight, value)| weight * value).sum();
                // A bias per head, or one shared by all.
                let at = head * self.outputs + output;
                sum + self
                    .bias
                    .get(at)
                    .or_else(|| self.bias.get(output))
                    .copied()
                    .unwrap_or(0.0)
            })
            .collect()
    }
}

pub(super) struct Attention {
    heads: usize,
    query: Sequence,
    key: Sequence,
    value: Sequence,
    result: Sequence,
    projections: [Projection; 3],
    /// `[head][output][input]` of the output projection, over one head's values or all of them.
    output: Projection,
    key_bias: Vec<f32>,
    value_bias: Vec<f32>,
    add_zero: bool,
}

impl Attention {
    /// `key_mask[key]` hides keys; `added[query][key]` shifts scores.
    fn run(
        &self,
        query: &[Vec<f32>],
        key: &[Vec<f32>],
        value: &[Vec<f32>],
        key_mask: &[f32],
        added: &[f32],
    ) -> Vec<Vec<f32>> {
        let [query_map, key_map, value_map] = &self.projections;
        let width = value_map.outputs;
        let mut joined = vec![Vec::with_capacity(self.heads * width); query.len()];
        for head in 0..self.heads {
            let mut keys: Vec<Vec<f32>> = key.iter().map(|key| key_map.apply(head, key)).collect();
            let mut values: Vec<Vec<f32>> = value.iter().map(|value| value_map.apply(head, value)).collect();
            let extra = |bias: &[f32], size: usize| {
                let start = head * size;
                bias.get(start..start + size).map(<[f32]>::to_vec)
            };
            if let (Some(key), Some(value)) = (extra(&self.key_bias, key_map.outputs), extra(&self.value_bias, width)) {
                keys.push(key);
                values.push(value);
            }
            if self.add_zero {
                keys.push(vec![0.0; key_map.outputs]);
                values.push(vec![0.0; width]);
            }
            let scale = 1.0 / (key_map.outputs.max(1) as f32).sqrt();
            for (position, (query, joined)) in query.iter().zip(&mut joined).enumerate() {
                let query = query_map.apply(head, query);
                let scores: Vec<f32> = keys
                    .iter()
                    .enumerate()
                    .map(|(number, key)| {
                        if key_mask.get(number).is_some_and(|&hidden| hidden != 0.0) {
                            return f32::NEG_INFINITY;
                        }
                        let dot: f32 = query.iter().zip(key).map(|(q, k)| q * k).sum();
                        let shift = if number < self.key.length {
                            added.get(position * self.key.length + number).copied().unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        dot * scale + shift
                    })
                    .collect();
                let largest = scores.iter().fold(f32::MIN, |largest, &score| largest.max(score));
                let total: f32 = scores.iter().map(|score| (score - largest).exp()).sum();
                let mut mixed = vec![0.0; width];
                for (score, value) in scores.iter().zip(&values) {
                    let chance = (score - largest).exp() / total.max(f32::MIN_POSITIVE);
                    mixed.iter_mut().zip(value).for_each(|(mixed, v)| *mixed += chance * v);
                }
                joined.extend(mixed);
            }
        }
        joined
            .iter()
            .map(|joined| {
                if self.output.weights.len() == 1 {
                    return self.output.apply(0, joined);
                }
                let mut sum = vec![0.0; self.output.outputs];
                for (head, part) in joined.chunks(width.max(1)).enumerate() {
                    let made = self.output.apply(head, part);
                    sum.iter_mut().zip(made).for_each(|(sum, value)| *sum += value);
                }
                sum
            })
            .collect()
    }
}

/// The sequence a projection reads, laid out so that its features match the weights.
unsafe fn sequence_of(parameters: &ProjectionParameters) -> Option<Sequence> {
    let shape = Shape::of(&parameters.target)?;
    let weights = Shape::of(&parameters.weights)?;
    let matches = |size: usize| size == weights.size(0) || size == weights.size(1);
    let features_first = matches(shape.size(0));
    (features_first || matches(shape.size(1))).then_some(())?;
    Some(Sequence::new(shape, features_first))
}

unsafe fn build(layer: &Parameters) -> Option<Attention> {
    let heads = Shape::of(&layer.query.weights)?.size(2);
    let (query, key, value) = (
        sequence_of(&layer.query)?,
        sequence_of(&layer.key)?,
        sequence_of(&layer.value)?,
    );
    let projections = [
        Projection::new(&layer.query, query.features, heads)?,
        Projection::new(&layer.key, key.features, heads)?,
        Projection::new(&layer.value, value.features, heads)?,
    ];
    let width = projections[2].outputs;
    let output_weights = Shape::of(&layer.output.weights)?;
    // Either one matrix per head, or one over all the heads' values joined.
    let per_head = output_weights.size(2) == heads && heads > 1;
    let (taken, matrices) = if per_head { (width, heads) } else { (width * heads, 1) };
    let output = Projection::new(&layer.output, taken, matrices)?;
    let target = Shape::of(&layer.output.target)?;
    let result = Sequence::new(target.clone(), target.size(0) == output.outputs);
    (result.features == output.outputs && key.length == value.length).then_some(())?;
    Some(Attention {
        heads,
        query,
        key,
        value,
        result,
        projections,
        output,
        key_bias: optional_values(&layer.key_bias),
        value_bias: optional_values(&layer.value_bias),
        add_zero: layer.add_zero_attention,
    })
}

unsafe extern "C" fn create(layer: *const Parameters, _parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let attention = build(&layer)?;
        Some(Filter {
            inputs: vec![
                attention.query.shape.clone(),
                attention.key.shape.clone(),
                attention.value.shape.clone(),
            ],
            output: attention.result.shape.clone(),
            activation: Activation::NONE,
            work: Work::Attention(Box::new(attention)),
        })
    })())
}

unsafe extern "C" fn apply(
    filter: *const Filter,
    batch: usize,
    query: *const u8,
    query_stride: usize,
    key: *const u8,
    key_stride: usize,
    value: *const u8,
    value_stride: usize,
    key_mask: *const NdArray,
    attention_mask: *const NdArray,
    output: *mut u8,
    output_stride: usize,
    added: *const NdArray,
    cache_size: *mut usize,
    _cache: *mut u8,
    workspace_size: *mut usize,
    _workspace: *mut u8,
) -> i32 {
    for size in [cache_size, workspace_size] {
        if !size.is_null() {
            *size = SCRATCH_BYTES;
        }
    }
    // Without buffers the call only asks for those sizes.
    if query.is_null() || output.is_null() {
        return 0;
    }
    let Some(Work::Attention(layer)) = filter.as_ref().map(|filter| &filter.work) else {
        return -1;
    };
    if key.is_null() || value.is_null() {
        return -1;
    }
    let listed = |array: *const NdArray| match described(array) {
        Some((array, shape)) if !array.data.is_null() => shape.load(array.data),
        _ => Vec::new(),
    };
    let (key_mask, attention_mask, added) = (listed(key_mask), listed(attention_mask), listed(added));
    let pairs = layer.query.length * layer.key.length;
    // A mask of true or false hides pairs; numbers to add shift their scores.
    let shifts: Vec<f32> = (0..pairs)
        .map(|pair| {
            let hidden = attention_mask.get(pair).is_some_and(|&hidden| hidden != 0.0);
            let shift = added.get(pair).copied().unwrap_or(0.0);
            if hidden {
                f32::NEG_INFINITY
            } else {
                shift
            }
        })
        .collect();
    for entry in 0..batch {
        let mask = key_mask
            .chunks(layer.key.length.max(1))
            .nth(entry)
            .or_else(|| key_mask.chunks(layer.key.length.max(1)).next())
            .unwrap_or(&[]);
        let made = layer.run(
            &layer.query.read(query, query_stride, entry),
            &layer.key.read(key, key_stride, entry),
            &layer.value.read(value, value_stride, entry),
            mask,
            &shifts,
        );
        let mut flat = vec![0.0; layer.result.shape.count()];
        for (position, vector) in made.iter().take(layer.result.length).enumerate() {
            for (feature, &value) in vector.iter().enumerate() {
                flat[layer.result.place(position, feature)] = value;
            }
        }
        let target = output.add(entry * apart(&layer.result.shape, output_stride));
        layer.result.shape.store(target, &flat);
    }
    0
}

/// Registers the attention functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerMultiheadAttention", create as usize);
    registry.function("BNNSApplyMultiheadAttention", apply as usize);
}
