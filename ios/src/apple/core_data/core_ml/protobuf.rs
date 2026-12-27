//! CoreML protobuf wire reader and schema/linear/tree model loader.
//!
//! Used by `super::{engine, inference}`. Uses `super::engine::{CompiledModel, FeatureSchema,
//! LinearSpec, ModelBackend, TreeEnsembleSpec, TreeNode}` and `super::values`.
//!
//! Main parts, in order: bounded protobuf wire reader, `load_protobuf_bytes`, and per-message
//! decoders for model descriptions, linear models, and tree ensembles.

use std::collections::HashMap;

use super::engine::{CompiledModel, FeatureSchema, LinearSpec, ModelBackend, TreeEnsembleSpec, TreeNode};
use super::values;

const MAX_PROTO_BYTES: usize = 128 * 1024 * 1024;
const MAX_PROTO_FIELDS: usize = 1_000_000;

fn read_varint(bytes: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let mut total = 0u64;
    let mut shift = 0u32;
    while *cursor < bytes.len() && shift < 64 {
        let byte = *bytes
            .get(*cursor)
            .ok_or_else(|| "truncated protobuf varint".to_string())?;
        *cursor += 1;
        total |= ((byte & 0x7F) as u64) << shift;
        if (byte & 0x80) == 0 {
            return Ok(total);
        }
        shift += 7;
    }
    Err("malformed or truncated protobuf varint".to_string())
}

enum WireField<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    #[allow(dead_code)]
    Fixed32(u32),
}

fn next_field<'a>(bytes: &'a [u8], cursor: &mut usize) -> Result<Option<(u32, WireField<'a>)>, String> {
    if *cursor >= bytes.len() {
        return Ok(None);
    }
    let tag = read_varint(bytes, cursor)?;
    let field_number = u32::try_from(tag >> 3).map_err(|_| "protobuf field number overflow".to_string())?;
    if field_number == 0 {
        return Err("invalid protobuf field number 0".to_string());
    }
    let wire_type = (tag & 7) as u32;
    match wire_type {
        0 => Ok(Some((field_number, WireField::Varint(read_varint(bytes, cursor)?)))),
        1 => {
            let end = cursor
                .checked_add(8)
                .ok_or_else(|| "protobuf fixed64 offset overflow".to_string())?;
            let slice = bytes
                .get(*cursor..end)
                .ok_or_else(|| "truncated protobuf fixed64".to_string())?;
            let raw = u64::from_le_bytes(slice.try_into().map_err(|_| "fixed64 slice error".to_string())?);
            *cursor = end;
            Ok(Some((field_number, WireField::Fixed64(raw))))
        }
        2 => {
            let raw_length = read_varint(bytes, cursor)?;
            let length = usize::try_from(raw_length).map_err(|_| "protobuf length exceeds usize".to_string())?;
            let end = cursor
                .checked_add(length)
                .ok_or_else(|| "protobuf length offset overflow".to_string())?;
            let slice = bytes
                .get(*cursor..end)
                .ok_or_else(|| "truncated protobuf length-delimited field".to_string())?;
            *cursor = end;
            Ok(Some((field_number, WireField::Bytes(slice))))
        }
        5 => {
            let end = cursor
                .checked_add(4)
                .ok_or_else(|| "protobuf fixed32 offset overflow".to_string())?;
            let slice = bytes
                .get(*cursor..end)
                .ok_or_else(|| "truncated protobuf fixed32".to_string())?;
            let raw = u32::from_le_bytes(slice.try_into().map_err(|_| "fixed32 slice error".to_string())?);
            *cursor = end;
            Ok(Some((field_number, WireField::Fixed32(raw))))
        }
        _ => Err(format!("unsupported protobuf wire type {wire_type}")),
    }
}

fn read_packed_f64(bytes: &[u8]) -> Result<Vec<f64>, String> {
    if !bytes.len().is_multiple_of(8) {
        return Err("malformed packed f64 field length".to_string());
    }
    Ok(bytes
        .chunks_exact(8)
        .map(|chunk| f64::from_le_bytes(chunk.try_into().unwrap_or([0; 8])))
        .collect())
}

pub(super) fn load_protobuf_bytes(bytes: &[u8]) -> Result<CompiledModel, String> {
    if bytes.is_empty() || bytes.len() > MAX_PROTO_BYTES {
        return Err("CoreML model file is empty or exceeds size limit".to_string());
    }
    let mut cursor = 0usize;
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut class_labels = Vec::new();
    let mut predicted_feature = String::new();
    let mut predicted_probs = String::new();
    let mut backend: Option<ModelBackend> = None;
    let mut field_count = 0usize;

    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        field_count += 1;
        if field_count > MAX_PROTO_FIELDS {
            return Err("CoreML protobuf field limit exceeded".to_string());
        }
        match (field, value) {
            (1, WireField::Varint(_)) => {}
            (2, WireField::Bytes(desc)) => {
                parse_proto_description(
                    desc,
                    &mut inputs,
                    &mut outputs,
                    &mut predicted_feature,
                    &mut predicted_probs,
                )?;
            }
            (400 | 401 | 404, WireField::Bytes(payload)) => {
                let (spec, labels) = parse_proto_linear(payload)?;
                if !labels.is_empty() {
                    class_labels = labels;
                }
                backend = Some(ModelBackend::Linear(spec));
            }
            (402 | 403, WireField::Bytes(payload)) => {
                let (spec, labels) = parse_proto_tree_ensemble(payload)?;
                if !labels.is_empty() {
                    class_labels = labels;
                }
                backend = Some(ModelBackend::TreeEnsemble(spec));
            }
            (500 | 502 | 503, WireField::Bytes(_)) => {
                return Err("raw protobuf neural network models are not supported; compile to .mlmodelc".to_string());
            }
            (200..=3000, _) => {
                return Err(format!("unsupported CoreML protobuf model type field {field}"));
            }
            _ => {}
        }
    }

    let backend = backend.ok_or_else(|| "CoreML model contains no supported model payload".to_string())?;
    Ok(CompiledModel {
        inputs,
        outputs,
        class_labels,
        predicted_feature_name: predicted_feature,
        predicted_probabilities_name: predicted_probs,
        metadata: HashMap::new(),
        backend,
    })
}

fn parse_proto_description(
    bytes: &[u8],
    inputs: &mut Vec<FeatureSchema>,
    outputs: &mut Vec<FeatureSchema>,
    predicted_feature: &mut String,
    predicted_probs: &mut String,
) -> Result<(), String> {
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        match (field, value) {
            (1, WireField::Bytes(entry)) => {
                if let Some(name) = read_proto_first_string(entry)? {
                    inputs.push(FeatureSchema {
                        name,
                        kind: values::FEATURE_TYPE_DOUBLE,
                        shape: vec![1],
                    });
                }
            }
            (10, WireField::Bytes(entry)) => {
                if let Some(name) = read_proto_first_string(entry)? {
                    outputs.push(FeatureSchema {
                        name,
                        kind: values::FEATURE_TYPE_DOUBLE,
                        shape: vec![1],
                    });
                }
            }
            (11, WireField::Bytes(raw)) => {
                *predicted_feature = String::from_utf8_lossy(raw).into_owned();
            }
            (12, WireField::Bytes(raw)) => {
                *predicted_probs = String::from_utf8_lossy(raw).into_owned();
            }
            _ => {}
        }
    }
    Ok(())
}

fn read_proto_first_string(bytes: &[u8]) -> Result<Option<String>, String> {
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        if field == 1 {
            if let WireField::Bytes(raw) = value {
                return Ok(Some(String::from_utf8_lossy(raw).into_owned()));
            }
        }
    }
    Ok(None)
}

fn parse_proto_linear(bytes: &[u8]) -> Result<(LinearSpec, Vec<String>), String> {
    let mut spec = LinearSpec::default();
    let mut labels = Vec::new();
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        match (field, value) {
            (1, WireField::Bytes(weight_msg)) => {
                let mut inner = 0usize;
                let mut row = Vec::new();
                while let Some((sub, sub_value)) = next_field(weight_msg, &mut inner)? {
                    if sub == 1 {
                        match sub_value {
                            WireField::Fixed64(bits) => row.push(f64::from_bits(bits)),
                            WireField::Bytes(packed) => row.extend(read_packed_f64(packed)?),
                            _ => {}
                        }
                    }
                }
                if !row.is_empty() {
                    spec.weights.push(row);
                }
            }
            (2, WireField::Fixed64(bits)) => spec.offsets.push(f64::from_bits(bits)),
            (2, WireField::Bytes(packed)) => spec.offsets.extend(read_packed_f64(packed)?),
            (3, WireField::Varint(mode)) => spec.post_transform = mode as i32,
            (100, WireField::Bytes(label_msg)) => {
                let mut inner = 0usize;
                while let Some((sub, value)) = next_field(label_msg, &mut inner)? {
                    if sub == 1 {
                        if let WireField::Bytes(raw) = value {
                            labels.push(String::from_utf8_lossy(raw).into_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok((spec, labels))
}

fn parse_proto_tree_ensemble(bytes: &[u8]) -> Result<(TreeEnsembleSpec, Vec<String>), String> {
    let mut spec = TreeEnsembleSpec::default();
    let mut labels = Vec::new();
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        match (field, value) {
            (1, WireField::Bytes(params)) => parse_tree_parameters(params, &mut spec)?,
            (2, WireField::Varint(mode)) => spec.post_transform = mode as i32,
            (100, WireField::Bytes(label_msg)) => {
                let mut inner = 0usize;
                while let Some((sub, value)) = next_field(label_msg, &mut inner)? {
                    if sub == 1 {
                        if let WireField::Bytes(raw) = value {
                            labels.push(String::from_utf8_lossy(raw).into_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok((spec, labels))
}

fn parse_tree_parameters(bytes: &[u8], spec: &mut TreeEnsembleSpec) -> Result<(), String> {
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        match (field, value) {
            (1, WireField::Bytes(node_bytes)) => spec.nodes.push(parse_tree_node(node_bytes)?),
            (3, WireField::Fixed64(bits)) => spec.base_prediction.push(f64::from_bits(bits)),
            (3, WireField::Bytes(packed)) => spec.base_prediction.extend(read_packed_f64(packed)?),
            _ => {}
        }
    }
    Ok(())
}

fn parse_tree_node(bytes: &[u8]) -> Result<TreeNode, String> {
    let mut node = TreeNode::default();
    let mut cursor = 0usize;
    while let Some((field, value)) = next_field(bytes, &mut cursor)? {
        match (field, value) {
            (1, WireField::Varint(number)) => node.tree_id = number as i64,
            (2, WireField::Varint(number)) => node.node_id = number as i64,
            (3, WireField::Varint(number)) => node.behavior = number as i32,
            (10, WireField::Varint(number)) => {
                node.feature_index = usize::try_from(number).map_err(|_| "tree feature index overflow".to_string())?;
            }
            (11, WireField::Fixed64(bits)) => node.threshold = f64::from_bits(bits),
            (12, WireField::Varint(number)) => node.true_child = number as i64,
            (13, WireField::Varint(number)) => node.false_child = number as i64,
            (20, WireField::Bytes(eval_bytes)) => {
                let mut inner = 0usize;
                let mut index = 0usize;
                let mut weight = 0.0f64;
                while let Some((sub, sub_value)) = next_field(eval_bytes, &mut inner)? {
                    match (sub, sub_value) {
                        (1, WireField::Varint(number)) => {
                            index = usize::try_from(number).map_err(|_| "leaf index overflow".to_string())?;
                        }
                        (2, WireField::Fixed64(bits)) => weight = f64::from_bits(bits),
                        _ => {}
                    }
                }
                node.leaf_values.push((index, weight));
            }
            _ => {}
        }
    }
    Ok(node)
}
