//! CoreML protobuf reader and CPU inference kernels (neural networks, trees, linear/GLM).
//!
//! Used by `super::engine`. Uses `super::engine::{CompiledModel, FeatureSchema, LinearSpec,
//! ModelBackend, NetworkLayer, TreeEnsembleSpec, TreeNode}`, `super::values`, and
//! `apple_objects::runtime::Id`.
//!
//! Main parts, in order: CoreML protobuf wire reader, neural network CPU operators, tree
//! ensemble traversal, and linear/GLM evaluation.

use std::collections::HashMap;

use super::engine::{CompiledModel, LinearSpec, NetworkLayer, TreeEnsembleSpec, TreeNode};
pub(super) use super::protobuf::load_protobuf_bytes;
use super::values;
use crate::apple_objects::runtime::Id;

const MAX_TENSOR_ELEMENTS: usize = 16 * 1024 * 1024;
const MAX_LAYER_OPS: u64 = 250_000_000;
const MAX_KERNEL_DIM: usize = 256;
const MAX_PADDING: usize = 1024;

/// Validates that an Espresso layer type and its dimensions/weights are supported and bounded.
pub(super) fn validate_network_layer(layer: &NetworkLayer) -> Result<(), String> {
    match layer.layer_type.as_str() {
        "inner_product" => {
            let out_count = layer.output_channels.max(layer.bias.len());
            if out_count == 0 || out_count > MAX_TENSOR_ELEMENTS {
                return Err(format!("inner_product layer {} invalid output channels", layer.name));
            }
            if layer.input_channels > MAX_TENSOR_ELEMENTS {
                return Err(format!("inner_product layer {} invalid input channels", layer.name));
            }
            if layer.input_channels > 0 {
                let needed = out_count
                    .checked_mul(layer.input_channels)
                    .ok_or_else(|| "inner_product weight count overflow".to_string())?;
                if (needed as u64) > MAX_LAYER_OPS || layer.weights.len() < needed {
                    return Err(format!(
                        "inner_product layer {} weight count mismatch or too large",
                        layer.name
                    ));
                }
            }
            Ok(())
        }
        "convolution" => {
            let out_channels = layer.output_channels.max(layer.bias.len());
            let in_channels = layer.input_channels;
            if out_channels == 0
                || in_channels == 0
                || layer.kernel_height == 0
                || layer.kernel_width == 0
                || layer.stride == 0
                || layer.kernel_height > MAX_KERNEL_DIM
                || layer.kernel_width > MAX_KERNEL_DIM
                || layer.padding > MAX_PADDING
                || out_channels > MAX_TENSOR_ELEMENTS
                || in_channels > MAX_TENSOR_ELEMENTS
            {
                return Err(format!("convolution layer {} has invalid dimensions", layer.name));
            }
            let needed = out_channels
                .checked_mul(in_channels)
                .and_then(|value| value.checked_mul(layer.kernel_height))
                .and_then(|value| value.checked_mul(layer.kernel_width))
                .ok_or_else(|| "convolution weight count overflow".to_string())?;
            if layer.weights.len() < needed {
                return Err(format!(
                    "convolution layer {} has fewer weights than required",
                    layer.name
                ));
            }
            Ok(())
        }
        "activation" | "softmax" | "batchnorm" | "pooling" | "elementwise" | "concat" | "load_constant" => Ok(()),
        other => Err(format!("unsupported CoreML Espresso layer type '{other}'")),
    }
}

// ----- CPU Inference -----

pub(super) fn run_neural_network(
    model: &CompiledModel,
    layers: &[NetworkLayer],
    mut tensors: HashMap<String, Vec<f32>>,
) -> Result<Id, String> {
    for layer in layers {
        let primary = layer
            .inputs
            .first()
            .and_then(|name| tensors.get(name))
            .cloned()
            .unwrap_or_default();
        let output = match layer.layer_type.as_str() {
            "inner_product" => eval_inner_product(layer, &primary)?,
            "convolution" => eval_conv2d(layer, &primary)?,
            "activation" => eval_activation(&primary, &layer.activation_mode, layer.alpha),
            "softmax" => eval_softmax(&primary),
            "batchnorm" => eval_batchnorm(layer, &primary),
            "pooling" => eval_pooling(layer, &primary),
            "elementwise" => {
                let secondary = layer
                    .inputs
                    .get(1)
                    .and_then(|name| tensors.get(name))
                    .cloned()
                    .unwrap_or_default();
                eval_elementwise(&primary, &secondary, layer.alpha)
            }
            "concat" => {
                let mut merged = Vec::new();
                for name in &layer.inputs {
                    if let Some(part) = tensors.get(name) {
                        if merged.len().saturating_add(part.len()) > MAX_TENSOR_ELEMENTS {
                            return Err("concat output exceeds tensor limit".to_string());
                        }
                        merged.extend_from_slice(part);
                    }
                }
                merged
            }
            "load_constant" => layer.weights.clone(),
            other => return Err(format!("unsupported CoreML layer type '{other}'")),
        };
        if let Some(output_name) = layer.outputs.first() {
            tensors.insert(output_name.clone(), output);
        }
    }

    let mut pairs = Vec::new();
    for schema in &model.outputs {
        let data = tensors.get(&schema.name).cloned().unwrap_or_else(|| vec![0.0]);
        let shape = if schema.shape.iter().product::<usize>() == data.len() {
            schema.shape.clone()
        } else {
            vec![data.len().max(1)]
        };
        pairs.push((schema.name.clone(), values::make_feature_multi_array(&shape, &data)));
    }
    if pairs.is_empty() {
        if let Some(last) = layers.last().and_then(|layer| layer.outputs.first()) {
            let data = tensors.get(last).cloned().unwrap_or_else(|| vec![0.0]);
            pairs.push((
                last.clone(),
                values::make_feature_multi_array(&[data.len().max(1)], &data),
            ));
        }
    }
    Ok(values::make_dictionary_provider(&pairs))
}

fn eval_inner_product(layer: &NetworkLayer, input: &[f32]) -> Result<Vec<f32>, String> {
    let out_count = layer.output_channels.max(layer.bias.len()).max(1);
    let in_count = if layer.input_channels > 0 {
        layer.input_channels
    } else if !layer.weights.is_empty() {
        (layer.weights.len() / out_count).max(1)
    } else {
        input.len().max(1)
    };
    if out_count > MAX_TENSOR_ELEMENTS {
        return Err("inner_product output size exceeds limit".to_string());
    }
    let ops = (out_count as u64)
        .checked_mul(in_count as u64)
        .ok_or_else(|| "inner_product work overflow".to_string())?;
    if ops > MAX_LAYER_OPS {
        return Err("inner_product work exceeds limit".to_string());
    }
    let needed = out_count
        .checked_mul(in_count)
        .ok_or_else(|| "inner_product weight count overflow".to_string())?;
    if !layer.weights.is_empty() && layer.weights.len() < needed {
        return Err("inner_product weights truncated".to_string());
    }
    let mut output = vec![0.0f32; out_count];
    let limit = in_count.min(input.len());
    for (row, slot) in output.iter_mut().enumerate() {
        let mut sum = layer.bias.get(row).copied().unwrap_or(0.0);
        let row_start = row * in_count;
        for (column, &input_value) in input.iter().take(limit).enumerate() {
            if let Some(&weight) = layer.weights.get(row_start + column) {
                sum += weight * input_value;
            }
        }
        *slot = sum;
    }
    Ok(output)
}

fn eval_conv2d(layer: &NetworkLayer, input: &[f32]) -> Result<Vec<f32>, String> {
    validate_network_layer(layer)?;
    let out_channels = layer.output_channels.max(layer.bias.len());
    let in_channels = layer.input_channels;
    let spatial = (input.len() / in_channels).max(1);
    let side = (spatial as f64).sqrt().round().max(1.0) as usize;
    let padded = side
        .checked_add(
            layer
                .padding
                .checked_mul(2)
                .ok_or_else(|| "conv padding overflow".to_string())?,
        )
        .ok_or_else(|| "conv spatial size overflow".to_string())?;
    if padded < layer.kernel_width || padded < layer.kernel_height {
        return Err("convolution kernel larger than padded input".to_string());
    }
    let out_side = ((padded - layer.kernel_width) / layer.stride) + 1;
    let out_plane = out_side
        .checked_mul(out_side)
        .ok_or_else(|| "conv output plane overflow".to_string())?;
    let out_total = out_channels
        .checked_mul(out_plane)
        .ok_or_else(|| "conv output tensor overflow".to_string())?;
    if out_total > MAX_TENSOR_ELEMENTS {
        return Err("conv output tensor exceeds limit".to_string());
    }
    let total_ops = (out_total as u64)
        .checked_mul(in_channels as u64)
        .and_then(|value| value.checked_mul(layer.kernel_height as u64))
        .and_then(|value| value.checked_mul(layer.kernel_width as u64))
        .ok_or_else(|| "conv work count overflow".to_string())?;
    if total_ops > MAX_LAYER_OPS {
        return Err("conv work count exceeds limit".to_string());
    }
    let mut output = vec![0.0f32; out_total];
    let in_plane = side
        .checked_mul(side)
        .ok_or_else(|| "conv input plane overflow".to_string())?;
    for oc in 0..out_channels {
        let bias = layer.bias.get(oc).copied().unwrap_or(0.0);
        for oy in 0..out_side {
            for ox in 0..out_side {
                let mut sum = bias;
                for ic in 0..in_channels {
                    for ky in 0..layer.kernel_height {
                        for kx in 0..layer.kernel_width {
                            let iy = (oy * layer.stride + ky) as isize - layer.padding as isize;
                            let ix = (ox * layer.stride + kx) as isize - layer.padding as isize;
                            if iy >= 0 && ix >= 0 && (iy as usize) < side && (ix as usize) < side {
                                let in_slot = ic * in_plane + (iy as usize) * side + (ix as usize);
                                let w_slot =
                                    ((oc * in_channels + ic) * layer.kernel_height + ky) * layer.kernel_width + kx;
                                if let (Some(&sample), Some(&weight)) = (input.get(in_slot), layer.weights.get(w_slot))
                                {
                                    sum += sample * weight;
                                }
                            }
                        }
                    }
                }
                output[oc * out_plane + oy * out_side + ox] = sum;
            }
        }
    }
    Ok(output)
}

fn eval_activation(input: &[f32], mode: &str, alpha: f32) -> Vec<f32> {
    input
        .iter()
        .map(|&sample| match mode {
            "sigmoid" => 1.0 / (1.0 + (-sample).exp()),
            "tanh" => sample.tanh(),
            "leaky_relu" => {
                if sample >= 0.0 {
                    sample
                } else {
                    sample * alpha
                }
            }
            "elu" => {
                if sample >= 0.0 {
                    sample
                } else {
                    alpha * (sample.exp() - 1.0)
                }
            }
            "softplus" => (1.0 + sample.exp()).ln(),
            _ => sample.max(0.0),
        })
        .collect()
}

fn eval_softmax(input: &[f32]) -> Vec<f32> {
    let peak = input.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = input.iter().map(|&sample| (sample - peak).exp()).collect();
    let total: f32 = exps.iter().sum::<f32>().max(1e-12);
    exps.into_iter().map(|sample| sample / total).collect()
}

fn eval_batchnorm(layer: &NetworkLayer, input: &[f32]) -> Vec<f32> {
    let channels = layer.output_channels.max(1);
    input
        .iter()
        .enumerate()
        .map(|(slot, &sample)| {
            let channel = slot % channels;
            let scale = layer.weights.get(channel).copied().unwrap_or(1.0);
            let offset = layer.bias.get(channel).copied().unwrap_or(0.0);
            sample * scale + offset
        })
        .collect()
}

fn eval_pooling(layer: &NetworkLayer, input: &[f32]) -> Vec<f32> {
    let stride = layer.stride.max(layer.kernel_width).max(1);
    input
        .chunks(stride)
        .map(|chunk| chunk.iter().copied().fold(f32::NEG_INFINITY, f32::max))
        .collect()
}

fn eval_elementwise(first: &[f32], second: &[f32], alpha: f32) -> Vec<f32> {
    if second.is_empty() {
        return first.iter().map(|&sample| sample + alpha).collect();
    }
    first
        .iter()
        .enumerate()
        .map(|(slot, &sample)| sample + second.get(slot % second.len()).copied().unwrap_or(0.0))
        .collect()
}

pub(super) fn run_tree_ensemble(
    model: &CompiledModel,
    ensemble: &TreeEnsembleSpec,
    features: &[f32],
) -> Result<Id, String> {
    let mut scores = if ensemble.base_prediction.is_empty() {
        vec![0.0f64; model.class_labels.len().max(1)]
    } else {
        ensemble.base_prediction.clone()
    };
    let mut by_tree: HashMap<i64, HashMap<i64, &TreeNode>> = HashMap::new();
    for node in &ensemble.nodes {
        by_tree.entry(node.tree_id).or_default().insert(node.node_id, node);
    }
    for tree in by_tree.values() {
        let mut current = 0i64;
        for _ in 0..256 {
            let Some(node) = tree.get(&current) else { break };
            if node.behavior == 6 {
                for &(index, weight) in &node.leaf_values {
                    if index < scores.len() {
                        scores[index] += weight;
                    }
                }
                break;
            }
            let sample = features.get(node.feature_index).copied().unwrap_or(0.0) as f64;
            let go_true = match node.behavior {
                0 => sample <= node.threshold,
                1 => sample < node.threshold,
                2 => sample > node.threshold,
                3 => sample >= node.threshold,
                4 => (sample - node.threshold).abs() < 1e-12,
                5 => (sample - node.threshold).abs() >= 1e-12,
                _ => false,
            };
            current = if go_true { node.true_child } else { node.false_child };
        }
    }
    Ok(pack_scores(model, &scores, ensemble.post_transform))
}

pub(super) fn run_linear(model: &CompiledModel, linear: &LinearSpec, features: &[f32]) -> Result<Id, String> {
    let count = linear.weights.len().max(linear.offsets.len()).max(1);
    let mut scores = vec![0.0f64; count];
    for (row, score) in scores.iter_mut().enumerate() {
        let mut sum = linear.offsets.get(row).copied().unwrap_or(0.0);
        if let Some(weights) = linear.weights.get(row) {
            for (slot, &weight) in weights.iter().enumerate() {
                sum += weight * features.get(slot).copied().unwrap_or(0.0) as f64;
            }
        }
        *score = sum;
    }
    Ok(pack_scores(model, &scores, linear.post_transform))
}

fn pack_scores(model: &CompiledModel, raw: &[f64], post_transform: i32) -> Id {
    let transformed: Vec<f64> = match post_transform {
        1 => raw.iter().map(|&number| 1.0 / (1.0 + (-number).exp())).collect(),
        2 => {
            let peak = raw.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let exps: Vec<f64> = raw.iter().map(|&number| (number - peak).exp()).collect();
            let total: f64 = exps.iter().sum::<f64>().max(1e-12);
            exps.into_iter().map(|number| number / total).collect()
        }
        _ => raw.to_vec(),
    };
    let mut pairs = Vec::new();
    if !model.class_labels.is_empty() {
        let best_slot = transformed
            .iter()
            .enumerate()
            .max_by(|left, right| left.1.total_cmp(right.1))
            .map(|(slot, _)| slot)
            .unwrap_or(0);
        let best_label = model.class_labels.get(best_slot).cloned().unwrap_or_default();
        let label_key = if model.predicted_feature_name.is_empty() {
            "classLabel".to_string()
        } else {
            model.predicted_feature_name.clone()
        };
        pairs.push((label_key, values::make_feature_string(&best_label)));
        let prob_key = if model.predicted_probabilities_name.is_empty() {
            "classProbability".to_string()
        } else {
            model.predicted_probabilities_name.clone()
        };
        let prob_pairs: Vec<(String, f64)> = model
            .class_labels
            .iter()
            .enumerate()
            .map(|(slot, label)| (label.clone(), transformed.get(slot).copied().unwrap_or(0.0)))
            .collect();
        pairs.push((prob_key, values::make_feature_probabilities(&prob_pairs)));
    } else {
        let name = model
            .outputs
            .first()
            .map(|schema| schema.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "output".to_string());
        pairs.push((
            name,
            values::make_feature_double(transformed.first().copied().unwrap_or(0.0)),
        ));
    }
    values::make_dictionary_provider(&pairs)
}
