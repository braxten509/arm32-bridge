//! LLVM Bitcode `FUNCTION_BLOCK` instruction and basic-block decoder for Apple AIR.
//!
//! Used by `bitcode.rs` to decode each defined function's local constants and SSA instructions
//! into `AirBasicBlock` sequences. An instruction it cannot read is an error, because skipping one
//! would shift every later value number. Uses `bitcode`, `bitcode_model`, and `bitcode_reader`.
//!
//! Main parts, in order: `FUNC_CODE_*` constants, `decode_function_body`, the operand reader, and
//! private decoders for each instruction family.

use super::bitcode::{decode_constant_record, decode_signed_vbr, CONSTANTS_BLOCK_ID};
use super::bitcode_model::{AirBasicBlock, AirGlobalValue, AirInstruction, AirModule, AirType};
use super::bitcode_reader::{BitstreamBlock, BitstreamRecord};

const FUNC_CODE_DECLAREBLOCKS: u64 = 1;
const FUNC_CODE_INST_BINOP: u64 = 2;
const FUNC_CODE_INST_CAST: u64 = 3;
const FUNC_CODE_INST_GEP_OLD: u64 = 4;
const FUNC_CODE_INST_SELECT: u64 = 5;
const FUNC_CODE_INST_EXTRACTELT: u64 = 6;
const FUNC_CODE_INST_INSERTELT: u64 = 7;
const FUNC_CODE_INST_SHUFFLEVEC: u64 = 8;
const FUNC_CODE_INST_CMP: u64 = 9;
const FUNC_CODE_INST_RET: u64 = 10;
const FUNC_CODE_INST_BR: u64 = 11;
const FUNC_CODE_INST_SWITCH: u64 = 12;
const FUNC_CODE_INST_UNREACHABLE: u64 = 15;
const FUNC_CODE_INST_PHI: u64 = 16;
const FUNC_CODE_INST_ALLOCA: u64 = 19;
const FUNC_CODE_INST_LOAD: u64 = 20;
const FUNC_CODE_INST_STORE_OLD: u64 = 24;
const FUNC_CODE_INST_EXTRACTVAL: u64 = 26;
const FUNC_CODE_INST_INSERTVAL: u64 = 27;
const FUNC_CODE_INST_CMP2: u64 = 28;
const FUNC_CODE_INST_VSELECT: u64 = 29;
const FUNC_CODE_INST_INBOUNDS_GEP_OLD: u64 = 30;
const FUNC_CODE_DEBUG_LOC_AGAIN: u64 = 33;
const FUNC_CODE_INST_CALL: u64 = 34;
const FUNC_CODE_DEBUG_LOC: u64 = 35;
const FUNC_CODE_INST_FENCE: u64 = 36;
const FUNC_CODE_INST_GEP: u64 = 43;
const FUNC_CODE_INST_STORE: u64 = 44;
const FUNC_CODE_OPERAND_BUNDLE: u64 = 55;
const FUNC_CODE_INST_UNOP: u64 = 56;
const FUNC_CODE_INST_FREEZE: u64 = 58;
const FUNC_CODE_BLOCKADDR_USERS: u64 = 60;
const FUNC_CODE_DEBUG_RECORD_FIRST: u64 = 61;
const FUNC_CODE_DEBUG_RECORD_LAST: u64 = 64;

const CAST_BITCAST: u64 = 11;
const CALL_EXPLICIT_TYPE_BIT: u64 = 15;
const CALL_FAST_MATH_BIT: u64 = 17;
/// Set on an alloca whose first operand is the element type itself.
const ALLOCA_EXPLICIT_TYPE_BIT: u64 = 6;
const MAX_BASIC_BLOCKS: usize = 16_384;

/// Walks one record's operands, turning relative value numbers into absolute ones.
struct Operands<'a> {
    values: &'a [u64],
    cursor: usize,
    next_value_id: usize,
    relative: bool,
}

impl Operands<'_> {
    fn raw(&mut self) -> Result<u64, String> {
        let value = self
            .values
            .get(self.cursor)
            .copied()
            .ok_or_else(|| "LLVM instruction record is too short".to_string())?;
        self.cursor += 1;
        Ok(value)
    }

    fn remaining(&self) -> usize {
        self.values.len() - self.cursor
    }

    fn absolute(&self, raw: u64) -> usize {
        if self.relative {
            // Forward references wrap around in 32 bits.
            (self.next_value_id as u32).wrapping_sub(raw as u32) as usize
        } else {
            raw as usize
        }
    }

    /// An operand whose type is already known from its neighbours.
    fn value(&mut self) -> Result<usize, String> {
        let raw = self.raw()?;
        Ok(self.absolute(raw))
    }

    /// An operand that carries its type when it refers forward.
    fn typed(&mut self, function: &mut Body<'_>) -> Result<usize, String> {
        let id = self.value()?;
        if id >= self.next_value_id {
            let type_index = self.raw()? as usize;
            function.module.functions[function.index]
                .value_types
                .insert(id, type_index);
        }
        Ok(id)
    }
}

/// The function being decoded.
struct Body<'a> {
    module: &'a mut AirModule,
    index: usize,
    next_value_id: usize,
    blocks: Vec<AirBasicBlock>,
    current_block: usize,
}

impl Body<'_> {
    fn type_of(&self, value_id: usize) -> usize {
        if let Some(&type_index) = self.module.functions[self.index].value_types.get(&value_id) {
            return type_index;
        }
        match self.module.global_values.get(value_id) {
            Some(AirGlobalValue::Constant(constant)) => constant.type_index(),
            _ => usize::MAX,
        }
    }

    /// Takes the next value number for a result of the given type.
    fn define(&mut self, type_index: usize) -> usize {
        let id = self.next_value_id;
        self.next_value_id += 1;
        self.module.functions[self.index].value_types.insert(id, type_index);
        id
    }

    fn push(&mut self, instruction: AirInstruction) -> Result<(), String> {
        self.blocks
            .get_mut(self.current_block)
            .ok_or_else(|| "LLVM function has more blocks than it declared".to_string())?
            .instructions
            .push(instruction);
        Ok(())
    }

    fn terminate(&mut self, instruction: AirInstruction) -> Result<(), String> {
        self.push(instruction)?;
        self.current_block += 1;
        Ok(())
    }

    fn pointee(&self, pointer_type: usize) -> Option<usize> {
        match self.module.type_at(pointer_type) {
            AirType::Pointer { pointee, .. } => *pointee,
            _ => None,
        }
    }

    fn element(&self, type_index: usize) -> usize {
        match self.module.type_at(type_index) {
            AirType::Vector { element, .. } | AirType::Array { element, .. } => *element,
            _ => usize::MAX,
        }
    }

    fn lanes(&self, type_index: usize) -> Option<u32> {
        match self.module.type_at(type_index) {
            AirType::Vector { count, .. } => Some(*count),
            _ => None,
        }
    }

    fn member(&self, type_index: usize, index: u64) -> usize {
        match self.module.type_at(type_index) {
            AirType::Struct { fields, .. } => fields.get(index as usize).copied().unwrap_or(usize::MAX),
            _ => self.element(type_index),
        }
    }
}

/// Decodes one `FUNCTION_BLOCK` into basic blocks and local constants on `module`.
pub(crate) fn decode_function_body(
    block: &BitstreamBlock,
    function_index: usize,
    use_relative_ids: bool,
    module: &mut AirModule,
) -> Result<(), String> {
    let mut next_value_id = module.global_values.len();
    for index in 0..module.functions[function_index].parameter_types.len() {
        let type_index = module.functions[function_index].parameter_types[index];
        module.functions[function_index]
            .value_types
            .insert(next_value_id, type_index);
        next_value_id += 1;
    }
    for subblock in block
        .subblocks
        .iter()
        .filter(|item| item.block_id == CONSTANTS_BLOCK_ID)
    {
        let mut current_type = 0usize;
        for record in &subblock.records {
            if let Some(constant) = decode_constant_record(record, &mut current_type, module) {
                let function = &mut module.functions[function_index];
                function.value_types.insert(next_value_id, constant.type_index());
                function.local_constants.insert(next_value_id, constant);
                next_value_id += 1;
            }
        }
    }

    let mut body = Body {
        module,
        index: function_index,
        next_value_id,
        blocks: Vec::new(),
        current_block: 0,
    };
    for record in &block.records {
        decode_record(record, use_relative_ids, &mut body)?;
    }
    let blocks = std::mem::take(&mut body.blocks);
    module.functions[function_index].blocks = blocks;
    Ok(())
}

fn decode_record(record: &BitstreamRecord, relative: bool, body: &mut Body<'_>) -> Result<(), String> {
    let mut operands = Operands {
        values: &record.operands,
        cursor: 0,
        next_value_id: body.next_value_id,
        relative,
    };
    match record.code {
        FUNC_CODE_DECLAREBLOCKS => {
            let count = operands.raw()? as usize;
            if count > MAX_BASIC_BLOCKS {
                return Err(format!("LLVM function declares {count} blocks, past the limit"));
            }
            body.blocks = vec![AirBasicBlock::default(); count];
        }
        FUNC_CODE_DEBUG_LOC
        | FUNC_CODE_DEBUG_LOC_AGAIN
        | FUNC_CODE_INST_FENCE
        | FUNC_CODE_OPERAND_BUNDLE
        | FUNC_CODE_BLOCKADDR_USERS
        | FUNC_CODE_DEBUG_RECORD_FIRST..=FUNC_CODE_DEBUG_RECORD_LAST => {}
        FUNC_CODE_INST_BINOP
        | FUNC_CODE_INST_UNOP
        | FUNC_CODE_INST_CAST
        | FUNC_CODE_INST_FREEZE
        | FUNC_CODE_INST_CMP
        | FUNC_CODE_INST_CMP2
        | FUNC_CODE_INST_SELECT
        | FUNC_CODE_INST_VSELECT => decode_arithmetic(record.code, &mut operands, body)?,
        FUNC_CODE_INST_GEP
        | FUNC_CODE_INST_GEP_OLD
        | FUNC_CODE_INST_INBOUNDS_GEP_OLD
        | FUNC_CODE_INST_ALLOCA
        | FUNC_CODE_INST_LOAD
        | FUNC_CODE_INST_STORE
        | FUNC_CODE_INST_STORE_OLD => decode_memory(record.code, &mut operands, body)?,
        FUNC_CODE_INST_EXTRACTELT
        | FUNC_CODE_INST_INSERTELT
        | FUNC_CODE_INST_SHUFFLEVEC
        | FUNC_CODE_INST_EXTRACTVAL
        | FUNC_CODE_INST_INSERTVAL => decode_aggregate(record.code, &mut operands, body)?,
        FUNC_CODE_INST_CALL => decode_call(&mut operands, body)?,
        FUNC_CODE_INST_PHI
        | FUNC_CODE_INST_RET
        | FUNC_CODE_INST_BR
        | FUNC_CODE_INST_SWITCH
        | FUNC_CODE_INST_UNREACHABLE => decode_control(record.code, &mut operands, body)?,
        other => return Err(format!("unsupported LLVM instruction code {other}")),
    }
    Ok(())
}

fn decode_arithmetic(code: u64, operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    let first = operands.typed(body)?;
    let first_type = body.type_of(first);
    let instruction = match code {
        FUNC_CODE_INST_BINOP => {
            let right = operands.value()?;
            let opcode = operands.raw()?;
            AirInstruction::BinaryOp {
                result_id: body.define(first_type),
                opcode,
                left: first,
                right,
            }
        }
        FUNC_CODE_INST_UNOP => AirInstruction::Negate {
            result_id: body.define(first_type),
            operand: first,
        },
        FUNC_CODE_INST_CAST => {
            let target = operands.raw()? as usize;
            let opcode = operands.raw()?;
            AirInstruction::Cast {
                result_id: body.define(target),
                opcode,
                operand: first,
            }
        }
        FUNC_CODE_INST_FREEZE => AirInstruction::Cast {
            result_id: body.define(first_type),
            opcode: CAST_BITCAST,
            operand: first,
        },
        FUNC_CODE_INST_CMP | FUNC_CODE_INST_CMP2 => {
            let right = operands.value()?;
            let predicate = operands.raw()?;
            let boolean = body.module.type_index_of(AirType::Integer(1));
            let result_type = match body.lanes(first_type) {
                Some(count) => body.module.type_index_of(AirType::Vector {
                    element: boolean,
                    count,
                }),
                None => boolean,
            };
            AirInstruction::Compare {
                result_id: body.define(result_type),
                predicate,
                left: first,
                right,
            }
        }
        _ => {
            let false_value = operands.value()?;
            let condition = if code == FUNC_CODE_INST_VSELECT {
                operands.typed(body)?
            } else {
                operands.value()?
            };
            AirInstruction::Select {
                result_id: body.define(first_type),
                condition,
                true_value: first,
                false_value,
            }
        }
    };
    body.push(instruction)
}

fn decode_memory(code: u64, operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    let instruction = match code {
        FUNC_CODE_INST_ALLOCA => {
            let declared = operands.raw()? as usize;
            let _count_type = operands.raw()?;
            let count = operands.raw()? as usize;
            let flags = operands.raw()?;
            let element_type = if (flags >> ALLOCA_EXPLICIT_TYPE_BIT) & 1 != 0 {
                declared
            } else {
                body.pointee(declared).unwrap_or(declared)
            };
            let pointer_type = body.module.type_index_of(AirType::Pointer {
                pointee: Some(element_type),
                address_space: 0,
            });
            AirInstruction::Alloca {
                result_id: body.define(pointer_type),
                element_type,
                count,
            }
        }
        FUNC_CODE_INST_LOAD => {
            let pointer = operands.typed(body)?;
            let result_type = if operands.remaining() == 3 {
                operands.raw()? as usize
            } else {
                body.pointee(body.type_of(pointer))
                    .ok_or_else(|| "LLVM load has no result type".to_string())?
            };
            AirInstruction::Load {
                result_id: body.define(result_type),
                pointer,
            }
        }
        FUNC_CODE_INST_STORE => {
            let pointer = operands.typed(body)?;
            let value = operands.typed(body)?;
            AirInstruction::Store { value, pointer }
        }
        FUNC_CODE_INST_STORE_OLD => {
            let pointer = operands.typed(body)?;
            let value = operands.value()?;
            AirInstruction::Store { value, pointer }
        }
        _ => {
            let source_type = if code == FUNC_CODE_INST_GEP {
                let _in_bounds = operands.raw()?;
                Some(operands.raw()? as usize)
            } else {
                None
            };
            let base = operands.typed(body)?;
            let mut indices = Vec::new();
            while operands.remaining() > 0 {
                indices.push(operands.typed(body)?);
            }
            let base_type = body.type_of(base);
            let address_space = match body.module.type_at(base_type) {
                AirType::Pointer { address_space, .. } => *address_space,
                _ => 0,
            };
            // Follow the indices to find what the new pointer points at.
            let mut reached = source_type.or_else(|| body.pointee(base_type));
            for &index in indices.iter().skip(1) {
                let constant = body.module.functions[body.index]
                    .local_constants
                    .get(&index)
                    .or_else(|| body.module.constant(index));
                let field = match constant {
                    Some(super::bitcode_model::AirConstant::Integer { value, .. }) => *value as u64,
                    _ => 0,
                };
                reached = reached.map(|type_index| body.member(type_index, field));
            }
            let typed_pointers = body.pointee(base_type).is_some();
            let result_type = body.module.type_index_of(AirType::Pointer {
                pointee: reached.filter(|_| typed_pointers),
                address_space,
            });
            AirInstruction::GetElementPtr {
                result_id: body.define(result_type),
                source_type,
                base,
                indices,
            }
        }
    };
    body.push(instruction)
}

fn decode_aggregate(code: u64, operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    let first = operands.typed(body)?;
    let first_type = body.type_of(first);
    let instruction = match code {
        FUNC_CODE_INST_EXTRACTELT => {
            let index = operands.typed(body)?;
            AirInstruction::ExtractElement {
                result_id: body.define(body.element(first_type)),
                vector: first,
                index,
            }
        }
        FUNC_CODE_INST_INSERTELT => {
            let element = operands.value()?;
            let index = operands.typed(body)?;
            AirInstruction::InsertElement {
                result_id: body.define(first_type),
                vector: first,
                element,
                index,
            }
        }
        FUNC_CODE_INST_SHUFFLEVEC => {
            let second = operands.value()?;
            let mask = operands.typed(body)?;
            let count = body
                .lanes(body.type_of(mask))
                .ok_or_else(|| "LLVM shuffle mask is not a vector".to_string())?;
            let element = body.element(first_type);
            let result_type = body.module.type_index_of(AirType::Vector { element, count });
            AirInstruction::ShuffleVector {
                result_id: body.define(result_type),
                first,
                second,
                mask,
            }
        }
        FUNC_CODE_INST_EXTRACTVAL => {
            let indices: Vec<u64> = operands.values[operands.cursor..].to_vec();
            let result_type = indices
                .iter()
                .fold(first_type, |type_index, &index| body.member(type_index, index));
            AirInstruction::ExtractValue {
                result_id: body.define(result_type),
                aggregate: first,
                indices,
            }
        }
        _ => {
            let element = operands.typed(body)?;
            let indices: Vec<u64> = operands.values[operands.cursor..].to_vec();
            AirInstruction::InsertValue {
                result_id: body.define(first_type),
                aggregate: first,
                element,
                indices,
            }
        }
    };
    body.push(instruction)
}

fn decode_call(operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    let _attributes = operands.raw()?;
    let flags = operands.raw()?;
    if (flags >> CALL_FAST_MATH_BIT) & 1 != 0 {
        let _fast_math_flags = operands.raw()?;
    }
    let explicit_type = if (flags >> CALL_EXPLICIT_TYPE_BIT) & 1 != 0 {
        Some(operands.raw()? as usize)
    } else {
        None
    };
    let callee = operands.typed(body)?;
    let Some(AirGlobalValue::Function(target_index)) = body.module.global_values.get(callee) else {
        return Err("LLVM call through a computed address is not supported".to_string());
    };
    let target = &body.module.functions[*target_index];
    let callee_name = target.name.clone();
    let (mut return_type, mut parameters, mut variadic) = (target.return_type, target.parameter_types.clone(), false);
    if let Some(AirType::Function {
        return_type: declared_return,
        parameters: declared,
        variadic: declared_variadic,
    }) = explicit_type.map(|type_index| body.module.type_at(type_index))
    {
        (return_type, parameters, variadic) = (*declared_return, declared.clone(), *declared_variadic);
    }
    let mut arguments = Vec::new();
    for _ in &parameters {
        arguments.push(operands.value()?);
    }
    while variadic && operands.remaining() > 0 {
        arguments.push(operands.typed(body)?);
    }
    let result_id = if matches!(body.module.type_at(return_type), AirType::Void) {
        None
    } else {
        Some(body.define(return_type))
    };
    body.push(AirInstruction::Call {
        result_id,
        callee_name,
        arguments,
    })
}

fn decode_control(code: u64, operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    match code {
        FUNC_CODE_INST_PHI => {
            let type_index = operands.raw()? as usize;
            let mut incoming = Vec::new();
            // A trailing odd operand holds fast-math flags.
            while operands.remaining() >= 2 {
                let raw = operands.raw()?;
                let value = if operands.relative {
                    (operands.next_value_id as i64).wrapping_sub(decode_signed_vbr(raw)) as u32 as usize
                } else {
                    raw as usize
                };
                incoming.push((value, operands.raw()? as usize));
            }
            let result_id = body.define(type_index);
            body.push(AirInstruction::Phi { result_id, incoming })
        }
        FUNC_CODE_INST_RET => {
            let value = if operands.remaining() == 0 {
                None
            } else {
                Some(operands.typed(body)?)
            };
            body.terminate(AirInstruction::Return { value })
        }
        FUNC_CODE_INST_BR => {
            let true_block = operands.raw()? as usize;
            if operands.remaining() == 0 {
                return body.terminate(AirInstruction::Branch {
                    target_block: true_block,
                });
            }
            let false_block = operands.raw()? as usize;
            let condition = operands.value()?;
            body.terminate(AirInstruction::CondBranch {
                condition,
                true_block,
                false_block,
            })
        }
        FUNC_CODE_INST_SWITCH => {
            let _condition_type = operands.raw()?;
            let value = operands.value()?;
            let default_block = operands.raw()? as usize;
            let mut cases = Vec::new();
            while operands.remaining() >= 2 {
                cases.push((operands.raw()? as usize, operands.raw()? as usize));
            }
            body.terminate(AirInstruction::Switch {
                value,
                default_block,
                cases,
            })
        }
        _ => body.terminate(AirInstruction::Unreachable),
    }
}
