//! LLVM Bitcode module, type table, global, symbol table and constant decoder for Apple AIR.
//!
//! Used by `compile_metallib` in `metal_shaders/mod.rs` to decode top-level LLVM module sections
//! into an `AirModule`, handing metadata to `bitcode_metadata.rs` and function bodies to
//! `bitcode_functions.rs`. Uses `air_inline`, `bitcode_attributes`, `bitcode_reader` and
//! `bitcode_model`.
//!
//! Main parts, in order: LLVM block and record codes, `decode_bitcode`, the shared constant and
//! signed-VBR helpers, and private decoders for string tables, types, globals and symbol tables.

use std::collections::HashMap;

use super::air_inline::inline_calls;
use super::bitcode_attributes::read_alignments;
use super::bitcode_functions::decode_function_body;
use super::bitcode_metadata::decode_metadata;
use super::bitcode_model::{AirConstant, AirFunction, AirGlobal, AirGlobalValue, AirModule, AirType};
use super::bitcode_reader::{parse_bitstream, BitstreamBlock, BitstreamRecord};

pub(crate) const CONSTANTS_BLOCK_ID: u32 = 11;

const MODULE_BLOCK_ID: u32 = 8;
const FUNCTION_BLOCK_ID: u32 = 12;
const VALUE_SYMTAB_BLOCK_ID: u32 = 14;
const METADATA_BLOCK_ID: u32 = 15;
const TYPE_BLOCK_ID_NEW: u32 = 17;
const STRTAB_BLOCK_ID: u32 = 23;

const MODULE_CODE_VERSION: u64 = 1;
const MODULE_CODE_GLOBALVAR: u64 = 7;
const MODULE_CODE_FUNCTION: u64 = 8;
const MODULE_CODE_ALIAS_OLD: u64 = 9;
const MODULE_CODE_ALIAS: u64 = 14;
const MODULE_CODE_IFUNC: u64 = 15;
/// From this module version on, names live in the string table block.
const STRING_TABLE_VERSION: u64 = 2;

const TYPE_CODE_NUMENTRY: u64 = 1;
const TYPE_CODE_VOID: u64 = 2;
const TYPE_CODE_FLOAT: u64 = 3;
const TYPE_CODE_DOUBLE: u64 = 4;
const TYPE_CODE_LABEL: u64 = 5;
const TYPE_CODE_OPAQUE: u64 = 6;
const TYPE_CODE_INTEGER: u64 = 7;
const TYPE_CODE_POINTER: u64 = 8;
const TYPE_CODE_FUNCTION_OLD: u64 = 9;
const TYPE_CODE_HALF: u64 = 10;
const TYPE_CODE_ARRAY: u64 = 11;
const TYPE_CODE_VECTOR: u64 = 12;
const TYPE_CODE_METADATA: u64 = 16;
const TYPE_CODE_STRUCT_ANON: u64 = 18;
const TYPE_CODE_STRUCT_NAME: u64 = 19;
const TYPE_CODE_STRUCT_NAMED: u64 = 20;
const TYPE_CODE_FUNCTION: u64 = 21;
const TYPE_CODE_BFLOAT: u64 = 23;
const TYPE_CODE_OPAQUE_POINTER: u64 = 25;

const CST_CODE_SETTYPE: u64 = 1;
const CST_CODE_NULL: u64 = 2;
const CST_CODE_UNDEF: u64 = 3;
const CST_CODE_INTEGER: u64 = 4;
const CST_CODE_FLOAT: u64 = 6;
const CST_CODE_AGGREGATE: u64 = 7;
const CST_CODE_STRING: u64 = 8;
const CST_CODE_CSTRING: u64 = 9;
const CST_CODE_CE_CAST: u64 = 11;
const CST_CODE_CE_GEP_OLD: u64 = 12;
const CST_CODE_CE_INBOUNDS_GEP_OLD: u64 = 20;
const CST_CODE_DATA: u64 = 22;
const CST_CODE_POISON: u64 = 26;
const CST_CODE_CE_GEP: u64 = 32;

const VST_CODE_ENTRY: u64 = 1;
const VST_CODE_FNENTRY: u64 = 3;
const STRTAB_BLOB: u64 = 1;

/// Decodes a raw `BC\xC0\xDE` Apple AIR bitcode buffer into an `AirModule`.
pub(crate) fn decode_bitcode(bytes: &[u8]) -> Result<AirModule, String> {
    let top_blocks = parse_bitstream(bytes)?;
    let string_table = extract_string_table(&top_blocks);
    let module_block = top_blocks
        .iter()
        .find(|block| block.block_id == MODULE_BLOCK_ID)
        .ok_or_else(|| "LLVM bitcode contains no MODULE_BLOCK".to_string())?;

    let version = module_block
        .records
        .iter()
        .find(|record| record.code == MODULE_CODE_VERSION)
        .and_then(|record| record.operands.first().copied())
        .unwrap_or(0);
    let names = (version >= STRING_TABLE_VERSION).then_some(string_table.as_slice());

    let mut module = AirModule {
        parameter_alignments: read_alignments(module_block),
        ..AirModule::default()
    };
    for subblock in &module_block.subblocks {
        if subblock.block_id == TYPE_BLOCK_ID_NEW {
            decode_types(subblock, &mut module);
        }
    }

    for record in &module_block.records {
        match record.code {
            MODULE_CODE_GLOBALVAR => decode_global_var(record, names, &mut module),
            MODULE_CODE_FUNCTION => decode_function_header(record, names, &mut module),
            MODULE_CODE_ALIAS_OLD | MODULE_CODE_ALIAS | MODULE_CODE_IFUNC => {
                module.global_values.push(AirGlobalValue::Other);
            }
            _ => {}
        }
    }

    for subblock in &module_block.subblocks {
        match subblock.block_id {
            CONSTANTS_BLOCK_ID => {
                let mut current_type = 0usize;
                for record in &subblock.records {
                    if let Some(constant) = decode_constant_record(record, &mut current_type, &module) {
                        module.global_values.push(AirGlobalValue::Constant(constant));
                    }
                }
            }
            VALUE_SYMTAB_BLOCK_ID => apply_module_symtab(subblock, &mut module),
            METADATA_BLOCK_ID => decode_metadata(subblock, &mut module)?,
            _ => {}
        }
    }

    // Function blocks follow the order of the function records that have bodies.
    let defined: Vec<usize> = (0..module.functions.len())
        .filter(|&index| !module.functions[index].is_declaration)
        .collect();
    let bodies = module_block
        .subblocks
        .iter()
        .filter(|block| block.block_id == FUNCTION_BLOCK_ID);
    for (body, function_index) in bodies.zip(defined) {
        decode_function_body(body, function_index, version >= 1, &mut module)?;
    }
    inline_calls(&mut module);
    Ok(module)
}

/// Decodes one LLVM constant record; `SETTYPE` records change the type and yield no value.
pub(crate) fn decode_constant_record(
    record: &BitstreamRecord,
    current_type: &mut usize,
    module: &AirModule,
) -> Option<AirConstant> {
    let operands = &record.operands;
    let first = operands.first().copied().unwrap_or(0);
    let type_index = *current_type;
    Some(match record.code {
        CST_CODE_SETTYPE => {
            *current_type = first as usize;
            return None;
        }
        CST_CODE_NULL | CST_CODE_UNDEF | CST_CODE_POISON => AirConstant::Zero { type_index },
        CST_CODE_INTEGER => AirConstant::Integer {
            type_index,
            value: decode_signed_vbr(first),
        },
        // Newer LLVM writes a vector of one repeated number as a scalar record of vector type.
        CST_CODE_FLOAT => match module.type_at(element_type(module, type_index)) {
            AirType::Half => AirConstant::Float {
                type_index,
                value: decode_half_float(first as u16),
            },
            AirType::Float => AirConstant::Float {
                type_index,
                value: f32::from_bits(first as u32),
            },
            AirType::BFloat => AirConstant::Float {
                type_index,
                value: f32::from_bits((first as u32) << 16),
            },
            AirType::Double => AirConstant::Float {
                type_index,
                value: f64::from_bits(first) as f32,
            },
            _ => AirConstant::Unsupported { type_index },
        },
        CST_CODE_AGGREGATE => AirConstant::Aggregate {
            type_index,
            elements: operands.iter().map(|&id| id as usize).collect(),
        },
        CST_CODE_DATA | CST_CODE_STRING => AirConstant::Data {
            type_index,
            values: operands.clone(),
        },
        CST_CODE_CSTRING => AirConstant::Data {
            type_index,
            values: operands.iter().copied().chain([0]).collect(),
        },
        // Only pointer casts are ever followed, so which cast it is does not matter.
        CST_CODE_CE_CAST if operands.len() >= 3 => AirConstant::Cast {
            type_index,
            operand: operands[2] as usize,
        },
        CST_CODE_CE_GEP_OLD | CST_CODE_CE_INBOUNDS_GEP_OLD => {
            // An odd length means the source element type comes first.
            let (source_type, pairs) = if operands.len() % 2 == 1 {
                (Some(first as usize), &operands[1..])
            } else {
                (None, &operands[..])
            };
            element_pointer(type_index, source_type, pairs)
        }
        CST_CODE_CE_GEP if operands.len() >= 2 => element_pointer(type_index, Some(first as usize), &operands[2..]),
        _ => AirConstant::Unsupported { type_index },
    })
}

/// Decodes an LLVM sign-rotated VBR integer (`lsb = sign`).
pub(crate) fn decode_signed_vbr(encoded: u64) -> i64 {
    if (encoded & 1) == 0 {
        (encoded >> 1) as i64
    } else if encoded == 1 {
        i64::MIN
    } else {
        -((encoded >> 1) as i64)
    }
}

/// The lane type of a vector type, or the type itself.
fn element_type(module: &AirModule, type_index: usize) -> usize {
    match module.type_at(type_index) {
        AirType::Vector { element, .. } => *element,
        _ => type_index,
    }
}

/// Builds a constant element pointer from `(type, value)` operand pairs.
fn element_pointer(type_index: usize, source_type: Option<usize>, pairs: &[u64]) -> AirConstant {
    let values: Vec<usize> = pairs.chunks_exact(2).map(|pair| pair[1] as usize).collect();
    match values.split_first() {
        Some((&base, indices)) => AirConstant::GetElementPtr {
            type_index,
            source_type,
            base,
            indices: indices.to_vec(),
        },
        None => AirConstant::Unsupported { type_index },
    }
}

fn extract_string_table(top_blocks: &[BitstreamBlock]) -> Vec<u8> {
    top_blocks
        .iter()
        .filter(|block| block.block_id == STRTAB_BLOCK_ID)
        .flat_map(|block| &block.records)
        .find(|record| record.code == STRTAB_BLOB)
        .and_then(|record| record.blob.clone())
        .unwrap_or_default()
}

fn read_table_name(table: &[u8], offset: u64, size: u64) -> String {
    let start = offset as usize;
    start
        .checked_add(size as usize)
        .and_then(|end| table.get(start..end))
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .unwrap_or_default()
}

fn decode_types(block: &BitstreamBlock, module: &mut AirModule) {
    let mut pending_struct_name: Option<String> = None;
    for record in &block.records {
        let operands = &record.operands;
        let operand = |index: usize| operands.get(index).copied().unwrap_or(0) as usize;
        let rest = |skip: usize| operands.iter().skip(skip).map(|&index| index as usize).collect();
        let decoded = match record.code {
            TYPE_CODE_NUMENTRY => continue,
            TYPE_CODE_STRUCT_NAME => {
                let text: Vec<u8> = operands.iter().map(|&value| value as u8).collect();
                pending_struct_name = Some(String::from_utf8_lossy(&text).into_owned());
                continue;
            }
            TYPE_CODE_VOID => AirType::Void,
            TYPE_CODE_HALF => AirType::Half,
            TYPE_CODE_BFLOAT => AirType::BFloat,
            TYPE_CODE_FLOAT => AirType::Float,
            TYPE_CODE_DOUBLE => AirType::Double,
            TYPE_CODE_LABEL => AirType::Label,
            TYPE_CODE_METADATA => AirType::Metadata,
            TYPE_CODE_OPAQUE => AirType::Opaque(pending_struct_name.take().unwrap_or_default()),
            TYPE_CODE_INTEGER => AirType::Integer(operand(0) as u32),
            TYPE_CODE_POINTER => AirType::Pointer {
                pointee: Some(operand(0)),
                address_space: operand(1) as u32,
            },
            TYPE_CODE_OPAQUE_POINTER => AirType::Pointer {
                pointee: None,
                address_space: operand(0) as u32,
            },
            TYPE_CODE_ARRAY => AirType::Array {
                element: operand(1),
                count: operand(0) as u64,
            },
            TYPE_CODE_VECTOR => AirType::Vector {
                element: operand(1),
                count: operand(0) as u32,
            },
            TYPE_CODE_STRUCT_ANON | TYPE_CODE_STRUCT_NAMED => {
                pending_struct_name = None;
                AirType::Struct {
                    fields: rest(1),
                    packed: operand(0) != 0,
                }
            }
            TYPE_CODE_FUNCTION => AirType::Function {
                return_type: operand(1),
                parameters: rest(2),
                variadic: operand(0) != 0,
            },
            TYPE_CODE_FUNCTION_OLD => AirType::Function {
                return_type: operand(2),
                parameters: rest(3),
                variadic: operand(0) != 0,
            },
            _ => AirType::Unknown,
        };
        module.types.push(decoded);
    }
}

fn decode_global_var(record: &BitstreamRecord, names: Option<&[u8]>, module: &mut AirModule) {
    let base = if names.is_some() { 2 } else { 0 };
    let operand = |index: usize| record.operands.get(base + index).copied().unwrap_or(0);
    let declared = operand(0) as usize;
    let flags = operand(1);
    let initializer = operand(2);
    // Bit 1 says the declared type is the value's type rather than a pointer to it.
    let (value_type, address_space) = if flags & 2 != 0 {
        (declared, (flags >> 2) as u32)
    } else {
        match module.type_at(declared) {
            AirType::Pointer {
                pointee: Some(inner),
                address_space,
            } => (*inner, *address_space),
            _ => (declared, 0),
        }
    };
    let global_index = module.globals.len();
    module.globals.push(AirGlobal {
        value_type,
        address_space,
        is_constant: flags & 1 != 0,
        initializer: initializer.checked_sub(1).map(|id| id as usize),
    });
    module.global_values.push(AirGlobalValue::Global(global_index));
}

fn decode_function_header(record: &BitstreamRecord, names: Option<&[u8]>, module: &mut AirModule) {
    let operands = &record.operands;
    let (name, base) = match names {
        Some(table) if operands.len() >= 2 => (read_table_name(table, operands[0], operands[1]), 2),
        _ => (String::new(), 0),
    };
    let mut function_type = operands.get(base).copied().unwrap_or(0) as usize;
    let is_prototype = operands.get(base + 2).copied().unwrap_or(0) != 0;
    if let AirType::Pointer {
        pointee: Some(inner), ..
    } = module.type_at(function_type)
    {
        function_type = *inner;
    }
    let (return_type, parameter_types) = match module.type_at(function_type) {
        AirType::Function {
            return_type,
            parameters,
            ..
        } => (*return_type, parameters.clone()),
        _ => (0, Vec::new()),
    };
    let function_index = module.functions.len();
    module.functions.push(AirFunction {
        name,
        return_type,
        parameter_types,
        is_declaration: is_prototype,
        local_constants: HashMap::new(),
        value_types: HashMap::new(),
        blocks: Vec::new(),
    });
    module.global_values.push(AirGlobalValue::Function(function_index));
}

/// Names functions of old bitcode, which keeps them in a value symbol table.
fn apply_module_symtab(block: &BitstreamBlock, module: &mut AirModule) {
    for record in &block.records {
        let name_start = match record.code {
            VST_CODE_ENTRY => 1,
            VST_CODE_FNENTRY => 2,
            _ => continue,
        };
        let Some(&value_id) = record.operands.first() else {
            continue;
        };
        let bytes: Vec<u8> = record
            .operands
            .iter()
            .skip(name_start)
            .map(|&value| value as u8)
            .collect();
        let Some(AirGlobalValue::Function(function_index)) = module.global_values.get(value_id as usize) else {
            continue;
        };
        if let Some(function) = module.functions.get_mut(*function_index) {
            if function.name.is_empty() {
                function.name = String::from_utf8_lossy(&bytes).into_owned();
            }
        }
    }
}

fn decode_half_float(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = u32::from((bits >> 10) & 0x1F);
    let mantissa = u32::from(bits & 0x03FF);
    match exponent {
        0 => {
            let magnitude = mantissa as f32 / 16_777_216.0;
            f32::from_bits(sign | magnitude.to_bits())
        }
        31 => f32::from_bits(sign | (0xFF << 23) | (mantissa << 13)),
        _ => f32::from_bits(sign | ((exponent + (127 - 15)) << 23) | (mantissa << 13)),
    }
}
