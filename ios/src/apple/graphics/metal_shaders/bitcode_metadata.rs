//! LLVM Bitcode `METADATA_BLOCK` decoder for Apple AIR.
//!
//! Used by `bitcode.rs` to fill the metadata node table that describes each shader's inputs and
//! outputs. Every record that LLVM numbers takes one slot, so later references stay correct.
//! Uses `bitcode_model` and `bitcode_reader`.
//!
//! Main parts, in order: `METADATA_*` record codes, `decode_metadata`, and the bulk string
//! table reader.

use super::bitcode_model::{AirMetadataNode, AirModule, AirType};
use super::bitcode_reader::{BitCursor, BitstreamBlock};

const METADATA_STRING_OLD: u64 = 1;
const METADATA_VALUE: u64 = 2;
const METADATA_NODE: u64 = 3;
const METADATA_NAME: u64 = 4;
const METADATA_DISTINCT_NODE: u64 = 5;
const METADATA_KIND: u64 = 6;
/// Before LLVM 3.6, a node's operands were pairs of a type and a value.
const METADATA_NODE_OLD: u64 = 8;
const METADATA_NAMED_NODE: u64 = 10;
const METADATA_ATTACHMENT: u64 = 11;
const METADATA_STRINGS: u64 = 35;
const METADATA_GLOBAL_DECL_ATTACHMENT: u64 = 36;
const METADATA_INDEX_OFFSET: u64 = 38;
const METADATA_INDEX: u64 = 39;
const METADATA_ARGUMENT_LIST: u64 = 46;

/// Appends the block's nodes and named lists to the module.
pub(crate) fn decode_metadata(block: &BitstreamBlock, module: &mut AirModule) -> Result<(), String> {
    let mut pending_name: Option<String> = None;
    // Values inside older nodes have no number of their own: (node, operand, value).
    let mut inline_values: Vec<(usize, usize, usize)> = Vec::new();
    for record in &block.records {
        let text = || {
            let bytes: Vec<u8> = record.operands.iter().map(|&value| value as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let node = match record.code {
            METADATA_STRING_OLD => AirMetadataNode::String(text()),
            METADATA_VALUE => AirMetadataNode::Value {
                value_id: record.operands.get(1).copied().unwrap_or(0) as usize,
            },
            METADATA_NODE | METADATA_DISTINCT_NODE => AirMetadataNode::Tuple(
                record
                    .operands
                    .iter()
                    .map(|&raw| raw.checked_sub(1).map(|id| id as usize))
                    .collect(),
            ),
            METADATA_NODE_OLD => {
                let node_id = module.metadata_nodes.len();
                let operands = record.operands.chunks_exact(2).enumerate().map(|(place, pair)| {
                    let value = pair[1] as usize;
                    match module.types.get(pair[0] as usize) {
                        Some(AirType::Metadata) => Some(value),
                        Some(AirType::Void) | None => None,
                        Some(_) => {
                            inline_values.push((node_id, place, value));
                            None
                        }
                    }
                });
                AirMetadataNode::Tuple(operands.collect())
            }
            METADATA_STRINGS => {
                let count = record.operands.first().copied().unwrap_or(0) as usize;
                let characters_start = record.operands.get(1).copied().unwrap_or(0) as usize;
                let blob = record.blob.as_deref().unwrap_or_default();
                read_strings(blob, count, characters_start, &mut module.metadata_nodes)?;
                continue;
            }
            METADATA_NAME => {
                pending_name = Some(text());
                continue;
            }
            METADATA_NAMED_NODE => {
                if let Some(name) = pending_name.take() {
                    let node_ids = record.operands.iter().map(|&raw| raw as usize).collect();
                    module.named_metadata.insert(name, node_ids);
                }
                continue;
            }
            METADATA_KIND
            | METADATA_ATTACHMENT
            | METADATA_GLOBAL_DECL_ATTACHMENT
            | METADATA_INDEX_OFFSET
            | METADATA_INDEX
            | METADATA_ARGUMENT_LIST => continue,
            _ => AirMetadataNode::Other,
        };
        module.metadata_nodes.push(node);
    }
    for (node_id, place, value_id) in inline_values {
        let value_node = module.metadata_nodes.len();
        module.metadata_nodes.push(AirMetadataNode::Value { value_id });
        if let Some(AirMetadataNode::Tuple(operands)) = module.metadata_nodes.get_mut(node_id) {
            operands[place] = Some(value_node);
        }
    }
    Ok(())
}

/// Reads the bulk string record: a run of VBR6 lengths, then all the characters.
fn read_strings(
    blob: &[u8],
    count: usize,
    characters_start: usize,
    nodes: &mut Vec<AirMetadataNode>,
) -> Result<(), String> {
    let lengths = blob
        .get(..characters_start)
        .ok_or_else(|| "metadata string table offset is out of range".to_string())?;
    let mut characters = &blob[characters_start..];
    let mut cursor = BitCursor::new(lengths, 0);
    for _ in 0..count {
        let length = cursor.read_vbr(6)? as usize;
        if length > characters.len() {
            return Err("metadata string runs past the string table".to_string());
        }
        let (text, rest) = characters.split_at(length);
        nodes.push(AirMetadataNode::String(String::from_utf8_lossy(text).into_owned()));
        characters = rest;
    }
    Ok(())
}
