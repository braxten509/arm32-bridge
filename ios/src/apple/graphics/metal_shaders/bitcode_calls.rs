//! The call records of a function body, by name and through a computed address.
//!
//! Used by `bitcode_functions`, whose operand reader and function being decoded it takes. Uses
//! `bitcode_attributes` and `bitcode_model`.
//!
//! Main parts, in order: a call of a named function, then one through a value.

use super::bitcode_attributes::copy_alignment;
use super::bitcode_functions::{Body, Operands};
use super::bitcode_model::{AirGlobalValue, AirInstruction, AirType};

const CALL_EXPLICIT_TYPE_BIT: u64 = 15;
const CALL_FAST_MATH_BIT: u64 = 17;

/// One call, of a function named in the record or of one a value holds.
pub(super) fn decode_call(operands: &mut Operands<'_>, body: &mut Body<'_>) -> Result<(), String> {
    let attributes = operands.raw()?;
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
        return decode_computed_call(callee, explicit_type, operands, body);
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
    let alignment = match callee_name.starts_with("llvm.mem") {
        true => copy_alignment(&body.module.parameter_alignments, attributes, &callee_name),
        false => 0,
    };
    body.push(AirInstruction::Call {
        result_id,
        callee_name,
        arguments,
        alignment,
    })
}

/// A call whose function is a value, which only a record that names its type can be read.
fn decode_computed_call(
    pointer: usize,
    explicit_type: Option<usize>,
    operands: &mut Operands<'_>,
    body: &mut Body<'_>,
) -> Result<(), String> {
    let Some(AirType::Function {
        return_type,
        parameters,
        ..
    }) = explicit_type.map(|type_index| body.module.type_at(type_index))
    else {
        return Err("LLVM call through a computed address has no type".to_string());
    };
    let (return_type, count) = (*return_type, parameters.len());
    let mut arguments = Vec::with_capacity(count);
    for _ in 0..count {
        arguments.push(operands.value()?);
    }
    let result_id = match body.module.type_at(return_type) {
        AirType::Void => None,
        _ => Some(body.define(return_type)),
    };
    body.push(AirInstruction::CallPointer {
        result_id,
        pointer,
        arguments,
    })
}
