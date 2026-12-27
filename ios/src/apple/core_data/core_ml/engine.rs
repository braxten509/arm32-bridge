//! CoreML compiled model loader and CPU execution engine (neural networks, trees, linear/GLM).
//!
//! Used by `super::model`. Uses `core_data::{json, string}`, `super::values`, and
//! `apple_objects::runtime`.
//!
//! Parses `.mlmodelc` bundles (`metadata.json`, `model.espresso.net`, `model.espresso.weights`)
//! and raw CoreML protobuf `.mlmodel` / `coremldata.bin` specs without external crates, then
//! evaluates dense, convolution, batchnorm, pooling, activation, softmax, elementwise, tree
//! ensemble, and linear/GLM models on the CPU.
//!
//! Main parts, in order: model representation (`CompiledModel`, `NetworkLayer`, `TreeNode`),
//! `.mlmodelc` and Espresso JSON/weights loader, CoreML protobuf reader, and CPU inference.

use std::collections::HashMap;
use std::path::Path;

use super::values;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};

#[derive(Clone, Default)]
pub(super) struct FeatureSchema {
    pub(super) name: String,
    pub(super) kind: isize,
    pub(super) shape: Vec<usize>,
}

#[derive(Clone)]
pub(super) struct NetworkLayer {
    pub(super) name: String,
    pub(super) layer_type: String,
    pub(super) inputs: Vec<String>,
    pub(super) outputs: Vec<String>,
    pub(super) weights: Vec<f32>,
    pub(super) bias: Vec<f32>,
    pub(super) input_channels: usize,
    pub(super) output_channels: usize,
    pub(super) kernel_height: usize,
    pub(super) kernel_width: usize,
    pub(super) stride: usize,
    pub(super) padding: usize,
    pub(super) activation_mode: String,
    pub(super) alpha: f32,
}

#[derive(Clone, Default)]
pub(super) struct TreeNode {
    pub(super) tree_id: i64,
    pub(super) node_id: i64,
    pub(super) behavior: i32,
    pub(super) feature_index: usize,
    pub(super) threshold: f64,
    pub(super) true_child: i64,
    pub(super) false_child: i64,
    pub(super) leaf_values: Vec<(usize, f64)>,
}

#[derive(Clone, Default)]
pub(super) struct LinearSpec {
    pub(super) weights: Vec<Vec<f64>>,
    pub(super) offsets: Vec<f64>,
    pub(super) post_transform: i32,
}

#[derive(Clone, Default)]
pub(super) struct TreeEnsembleSpec {
    pub(super) nodes: Vec<TreeNode>,
    pub(super) base_prediction: Vec<f64>,
    pub(super) post_transform: i32,
}

#[derive(Clone)]
pub(super) enum ModelBackend {
    NeuralNetwork(Vec<NetworkLayer>),
    TreeEnsemble(TreeEnsembleSpec),
    Linear(LinearSpec),
}

#[derive(Clone)]
pub(super) struct CompiledModel {
    pub(super) inputs: Vec<FeatureSchema>,
    pub(super) outputs: Vec<FeatureSchema>,
    pub(super) class_labels: Vec<String>,
    pub(super) predicted_feature_name: String,
    pub(super) predicted_probabilities_name: String,
    pub(super) metadata: HashMap<String, String>,
    pub(super) backend: ModelBackend,
}

const MAX_MODEL_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_WEIGHT_BLOBS: usize = 65_536;

fn read_bounded_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|failure| failure.to_string())?;
    if meta.len() > MAX_MODEL_FILE_BYTES {
        return Err("CoreML model file exceeds size limit".to_string());
    }
    std::fs::read(path).map_err(|failure| failure.to_string())
}

/// Loads a compiled `.mlmodelc` directory or raw `.mlmodel` protobuf file from disk.
pub(super) fn load_model(path: &Path) -> Result<CompiledModel, String> {
    if path.is_dir() {
        load_mlmodelc_directory(path)
    } else if path.is_file() {
        let bytes = read_bounded_bytes(path)?;
        super::inference::load_protobuf_bytes(&bytes)
    } else {
        Err(format!("CoreML model path does not exist: {}", path.display()))
    }
}

/// Runs CPU inference on a loaded `CompiledModel` given an `MLFeatureProvider`.
pub(super) fn predict(model: &CompiledModel, provider: Id) -> Result<Id, String> {
    let mut tensors: HashMap<String, Vec<f32>> = HashMap::new();
    let mut primary_input = Vec::new();
    for schema in &model.inputs {
        let name_object = crate::apple::shared::counted::autorelease(string::make(&schema.name));
        let feature = runtime::send(provider, "featureValueForName:", &[name_object]);
        let values_vec = values::read_feature_as_floats(feature);
        if primary_input.is_empty() && !values_vec.is_empty() {
            primary_input = values_vec.clone();
        }
        tensors.insert(schema.name.clone(), values_vec);
    }
    if primary_input.is_empty() {
        let names = runtime::send(provider, "featureNames", &[]);
        let name_list = runtime::send(names, "allObjects", &[]);
        for name_object in crate::apple::core_data::collections::array_items(name_list) {
            let feature = runtime::send(provider, "featureValueForName:", &[name_object]);
            let values_vec = values::read_feature_as_floats(feature);
            let name = string::get(name_object);
            if primary_input.is_empty() && !values_vec.is_empty() {
                primary_input = values_vec.clone();
            }
            tensors.insert(name, values_vec);
        }
    }

    match &model.backend {
        ModelBackend::NeuralNetwork(layers) => super::inference::run_neural_network(model, layers, tensors),
        ModelBackend::TreeEnsemble(ensemble) => super::inference::run_tree_ensemble(model, ensemble, &primary_input),
        ModelBackend::Linear(linear) => super::inference::run_linear(model, linear, &primary_input),
    }
}

// ----- .mlmodelc / Espresso loader -----

fn load_mlmodelc_directory(folder: &Path) -> Result<CompiledModel, String> {
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut class_labels = Vec::new();
    let mut predicted_feature = String::new();
    let mut predicted_probs = String::new();
    let mut metadata = HashMap::new();

    let metadata_path = folder.join("metadata.json");
    if let Ok(text) = std::fs::read_to_string(&metadata_path) {
        parse_metadata_json(
            &text,
            &mut inputs,
            &mut outputs,
            &mut class_labels,
            &mut predicted_feature,
            &mut predicted_probs,
            &mut metadata,
        );
    }

    let net_path = folder.join("model.espresso.net");
    if net_path.is_file() {
        let net_bytes = read_bounded_bytes(&net_path)?;
        let net_text = String::from_utf8(net_bytes).map_err(|failure| failure.to_string())?;
        let weights_blobs = load_espresso_weights(&folder.join("model.espresso.weights"))?;
        let layers = parse_espresso_net(&net_text, &weights_blobs)?;
        if layers.is_empty() {
            return Err("CoreML Espresso network has no layers".to_string());
        }
        for layer in &layers {
            super::inference::validate_network_layer(layer)?;
        }
        if inputs.is_empty() {
            if let Some(first) = layers.first() {
                for name in &first.inputs {
                    inputs.push(FeatureSchema {
                        name: name.clone(),
                        kind: values::FEATURE_TYPE_MULTI_ARRAY,
                        shape: vec![first.input_channels.max(1)],
                    });
                }
            }
        }
        if outputs.is_empty() {
            if let Some(last) = layers.last() {
                for name in &last.outputs {
                    outputs.push(FeatureSchema {
                        name: name.clone(),
                        kind: values::FEATURE_TYPE_MULTI_ARRAY,
                        shape: vec![last.output_channels.max(1)],
                    });
                }
            }
        }
        return Ok(CompiledModel {
            inputs,
            outputs,
            class_labels,
            predicted_feature_name: predicted_feature,
            predicted_probabilities_name: predicted_probs,
            metadata,
            backend: ModelBackend::NeuralNetwork(layers),
        });
    }

    let coreml_bin = folder.join("coremldata.bin");
    if coreml_bin.is_file() {
        let bytes = read_bounded_bytes(&coreml_bin)?;
        let mut parsed = super::inference::load_protobuf_bytes(&bytes)?;
        if parsed.inputs.is_empty() {
            parsed.inputs = inputs;
        }
        if parsed.outputs.is_empty() {
            parsed.outputs = outputs;
        }
        if parsed.class_labels.is_empty() {
            parsed.class_labels = class_labels;
        }
        parsed.metadata.extend(metadata);
        return Ok(parsed);
    }

    Err(format!(
        "No supported CoreML network or spec found in {}",
        folder.display()
    ))
}

fn load_espresso_weights(path: &Path) -> Result<HashMap<usize, Vec<f32>>, String> {
    let mut blobs = HashMap::new();
    if !path.is_file() {
        return Ok(blobs);
    }
    let bytes = read_bounded_bytes(path)?;
    if bytes.len() < 16 {
        return Err("truncated espresso weights header".to_string());
    }
    let count_raw = u64::from_le_bytes(bytes[0..8].try_into().unwrap_or([0; 8]));
    let count = usize::try_from(count_raw).map_err(|_| "espresso weight blob count overflow".to_string())?;
    if count > MAX_WEIGHT_BLOBS {
        return Err("espresso weight blob count exceeds limit".to_string());
    }
    let table_end = count
        .checked_mul(16)
        .and_then(|value| value.checked_add(16))
        .ok_or_else(|| "espresso weight table size overflow".to_string())?;
    if table_end > bytes.len() {
        return Err("truncated espresso weight directory".to_string());
    }
    let mut cursor = table_end;
    for i in 0..count {
        let entry = 16 + i * 16;
        let blob_raw = u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap_or([0; 8]));
        let size_raw = u64::from_le_bytes(bytes[entry + 8..entry + 16].try_into().unwrap_or([0; 8]));
        let blob_index = usize::try_from(blob_raw).map_err(|_| "espresso blob index overflow".to_string())?;
        let byte_size = usize::try_from(size_raw).map_err(|_| "espresso blob size overflow".to_string())?;
        let end = cursor
            .checked_add(byte_size)
            .ok_or_else(|| "espresso blob offset overflow".to_string())?;
        let slice = bytes
            .get(cursor..end)
            .ok_or_else(|| "truncated espresso weight blob".to_string())?;
        let floats: Vec<f32> = slice
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
        blobs.insert(blob_index, floats);
        cursor = end;
    }
    Ok(blobs)
}

fn extract_json_strings_after(text: &str, key: &str) -> Vec<String> {
    let mut results = Vec::new();
    let needle = format!("\"{key}\"");
    let mut rest = text;
    while let Some(found) = rest.find(&needle) {
        rest = &rest[found + needle.len()..];
        let Some(colon) = rest.find(':') else { break };
        rest = rest[colon + 1..].trim_start();
        if let Some(after_quote) = rest.strip_prefix('"') {
            if let Some(end) = after_quote.find('"') {
                results.push(after_quote[..end].to_string());
                rest = &after_quote[end + 1..];
            }
        }
    }
    results
}

fn extract_json_number(block: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\"");
    let found = block.find(&needle)?;
    let after = block[found + needle.len()..].split_once(':')?.1.trim_start();
    let token: String = after
        .chars()
        .take_while(|letter| letter.is_ascii_digit() || matches!(letter, '.' | '-' | '+' | 'e' | 'E'))
        .collect();
    token.parse::<f64>().ok()
}

fn extract_json_string(block: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let found = block.find(&needle)?;
    let after = block[found + needle.len()..].split_once(':')?.1.trim_start();
    let stripped = after.strip_prefix('"')?;
    let end = stripped.find('"')?;
    Some(stripped[..end].to_string())
}

fn parse_metadata_json(
    text: &str,
    inputs: &mut Vec<FeatureSchema>,
    outputs: &mut Vec<FeatureSchema>,
    class_labels: &mut Vec<String>,
    predicted_feature: &mut String,
    predicted_probs: &mut String,
    metadata: &mut HashMap<String, String>,
) {
    for (json_key, ml_key) in [
        ("author", "MLModelAuthorKey"),
        ("shortDescription", "MLModelDescriptionKey"),
        ("version", "MLModelVersionStringKey"),
        ("license", "MLModelLicenseKey"),
    ] {
        if let Some(found) = extract_json_string(text, json_key) {
            metadata.insert(ml_key.to_string(), found);
        }
    }
    if let Some(found) = extract_json_string(text, "predictedFeatureName") {
        *predicted_feature = found;
    }
    if let Some(found) = extract_json_string(text, "predictedProbabilitiesName") {
        *predicted_probs = found;
    }
    if let Some(section) = slice_json_array(text, "inputSchema") {
        for name in extract_json_strings_after(section, "name") {
            inputs.push(FeatureSchema {
                name,
                kind: values::FEATURE_TYPE_MULTI_ARRAY,
                shape: vec![1],
            });
        }
    }
    if let Some(section) = slice_json_array(text, "outputSchema") {
        for name in extract_json_strings_after(section, "name") {
            outputs.push(FeatureSchema {
                name,
                kind: values::FEATURE_TYPE_MULTI_ARRAY,
                shape: vec![1],
            });
        }
    }
    if let Some(section) = slice_json_array(text, "classLabels") {
        let mut cursor = section;
        while let Some(start) = cursor.find('"') {
            cursor = &cursor[start + 1..];
            let Some(end) = cursor.find('"') else { break };
            class_labels.push(cursor[..end].to_string());
            cursor = &cursor[end + 1..];
        }
    }
}

fn slice_json_array<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let found = text.find(&needle)?;
    let after = &text[found + needle.len()..];
    let open = after.find('[')?;
    let mut depth = 0usize;
    for (offset, byte) in after[open..].bytes().enumerate() {
        if byte == b'[' {
            depth += 1;
        } else if byte == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(&after[open + 1..open + offset]);
            }
        }
    }
    None
}

fn parse_espresso_net(text: &str, blobs: &HashMap<usize, Vec<f32>>) -> Result<Vec<NetworkLayer>, String> {
    let Some(layers_section) = slice_json_array(text, "layers") else {
        return Err("espresso net missing layers array".to_string());
    };
    let mut layers = Vec::new();
    let mut depth = 0usize;
    let mut object_start = None;
    for (offset, byte) in layers_section.bytes().enumerate() {
        if byte == b'{' {
            if depth == 0 {
                object_start = Some(offset);
            }
            depth += 1;
        } else if byte == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                if let Some(start) = object_start.take() {
                    let block = &layers_section[start..=offset];
                    layers.push(parse_espresso_layer(block, blobs));
                }
            }
        }
    }
    Ok(layers)
}

fn parse_espresso_layer(block: &str, blobs: &HashMap<usize, Vec<f32>>) -> NetworkLayer {
    let name = extract_json_string(block, "name").unwrap_or_default();
    let layer_type = extract_json_string(block, "type").unwrap_or_default();
    let bottom = extract_json_string(block, "bottom").unwrap_or_default();
    let top = extract_json_string(block, "top").unwrap_or_default();
    let inputs: Vec<String> = bottom
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    let outputs: Vec<String> = top
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    let blob_weights = extract_json_number(block, "blob_weights").map(|number| number as usize);
    let blob_biases = extract_json_number(block, "blob_biases").map(|number| number as usize);
    let weights = blob_weights.and_then(|id| blobs.get(&id).cloned()).unwrap_or_default();
    let bias = blob_biases.and_then(|id| blobs.get(&id).cloned()).unwrap_or_default();
    let input_channels = extract_json_number(block, "nB")
        .or_else(|| extract_json_number(block, "K"))
        .unwrap_or(0.0) as usize;
    let output_channels = extract_json_number(block, "nC")
        .or_else(|| extract_json_number(block, "C"))
        .unwrap_or(bias.len() as f64) as usize;
    let kernel_height = extract_json_number(block, "Ny").unwrap_or(1.0).max(1.0) as usize;
    let kernel_width = extract_json_number(block, "Nx").unwrap_or(1.0).max(1.0) as usize;
    let stride = extract_json_number(block, "stride_x").unwrap_or(1.0).max(1.0) as usize;
    let padding = extract_json_number(block, "pad_l").unwrap_or(0.0).max(0.0) as usize;
    let mode_number = extract_json_number(block, "mode").unwrap_or(0.0) as i32;
    let activation_mode = match mode_number {
        0 => "relu",
        1 => "tanh",
        2 => "leaky_relu",
        3 => "sigmoid",
        5 => "elu",
        9 => "softplus",
        _ => "relu",
    }
    .to_string();
    let alpha = extract_json_number(block, "alpha").unwrap_or(0.01) as f32;
    NetworkLayer {
        name,
        layer_type,
        inputs,
        outputs,
        weights,
        bias,
        input_channels,
        output_channels,
        kernel_height,
        kernel_width,
        stride,
        padding,
        activation_mode,
        alpha,
    }
}
