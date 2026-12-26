//! Apple AIR SSA instructions and basic blocks as GLSL ES statements.
//!
//! Used by `air_to_glsl.rs` to generate the body of `main`: straight code for one block, a
//! `switch` loop for several, with PHI values copied on each edge. Uses `air_values`,
//! `air_held`, `air_memory`, `air_intrinsics`, `air_metadata`, `bitcode_model` and `glsl_shapes`.
//!
//! Main parts, in order: `emit_function_body`, the per-instruction lowering (`air_operators.rs`
//! has the operators), and helpers for shuffles, struct members, edges and returns.

use super::air_held::load_held;
use super::air_intrinsics::emit_call;
use super::air_memory::{alloca, element_pointer, load, pointer, store};
use super::air_metadata::{Output, OutputRole};
use super::air_operators::{binary, cast, compare, per_lane};
use super::air_values::{Emitter, Operand};
use super::bitcode_model::{AirConstant, AirInstruction, AirType};
use super::glsl_shapes::Shape;

/// Writes the body of `main` for the function held by the emitter.
pub(crate) fn emit_function_body(emitter: &mut Emitter<'_>, outputs: &[Output]) -> Result<(), String> {
    let function = emitter.function;
    declare_results(emitter)?;
    if let [block] = function.blocks.as_slice() {
        for instruction in &block.instructions {
            emit_instruction(emitter, outputs, instruction, 0)?;
        }
        return Ok(());
    }
    emitter.line("int block_index = 0;");
    emitter.line("while (true) {");
    emitter.indent += 1;
    emitter.line("switch (block_index) {");
    for (block_index, block) in function.blocks.iter().enumerate() {
        emitter.indent += 1;
        emitter.line(&format!("case {block_index}: {{"));
        emitter.indent += 1;
        for instruction in &block.instructions {
            emit_instruction(emitter, outputs, instruction, block_index)?;
        }
        emitter.line("break;");
        emitter.indent -= 1;
        emitter.line("}");
        emitter.indent -= 1;
    }
    emitter.line("}");
    emitter.indent -= 1;
    emitter.line("}");
    Ok(())
}

/// Declares every plain result up front, so blocks can use each other's values.
fn declare_results(emitter: &mut Emitter<'_>) -> Result<(), String> {
    let function = emitter.function;
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(id) = result_id(instruction) else {
            continue;
        };
        let type_index = emitter.value_type(id)?;
        if matches!(emitter.module.type_at(type_index), AirType::Pointer { .. }) {
            continue;
        }
        let shape = emitter.shape(type_index)?;
        let name = format!("v{id}");
        emitter.local(&shape, &name);
        emitter.operands.insert(id, Operand::Value(name));
    }
    Ok(())
}

fn result_id(instruction: &AirInstruction) -> Option<usize> {
    match instruction {
        AirInstruction::BinaryOp { result_id, .. }
        | AirInstruction::Negate { result_id, .. }
        | AirInstruction::Cast { result_id, .. }
        | AirInstruction::Compare { result_id, .. }
        | AirInstruction::Select { result_id, .. }
        | AirInstruction::Load { result_id, .. }
        | AirInstruction::ExtractElement { result_id, .. }
        | AirInstruction::InsertElement { result_id, .. }
        | AirInstruction::ShuffleVector { result_id, .. }
        | AirInstruction::ExtractValue { result_id, .. }
        | AirInstruction::InsertValue { result_id, .. }
        | AirInstruction::Phi { result_id, .. } => Some(*result_id),
        AirInstruction::Call { result_id, .. } => *result_id,
        _ => None,
    }
}

fn assign(emitter: &mut Emitter<'_>, id: usize, expression: &str) {
    emitter.line(&format!("v{id} = {expression};"));
}

fn emit_instruction(
    emitter: &mut Emitter<'_>,
    outputs: &[Output],
    instruction: &AirInstruction,
    block_index: usize,
) -> Result<(), String> {
    match instruction {
        AirInstruction::BinaryOp {
            result_id,
            opcode,
            left,
            right,
        } => {
            let shape = emitter.value_shape(*left)?;
            let left = emitter.value(*left)?;
            let right = emitter.value(*right)?;
            let expression = binary(*opcode, &shape, &left, &right)?;
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::Negate { result_id, operand } => {
            let value = emitter.value(*operand)?;
            assign(emitter, *result_id, &format!("-({value})"));
        }
        AirInstruction::Cast {
            result_id,
            opcode,
            operand,
        } => {
            let type_index = emitter.value_type(*result_id)?;
            if let AirType::Pointer { pointee, .. } = emitter.module.type_at(type_index) {
                let pointee = *pointee;
                // A texture seen as another kind, as a depth one is, or a sampler.
                if let Some(same @ (Operand::Texture { .. } | Operand::Sampler(_))) = emitter.operands.get(operand) {
                    let same = same.clone();
                    emitter.operands.insert(*result_id, same);
                    return Ok(());
                }
                let mut result = pointer(emitter, *operand)?;
                if let super::air_values::Pointer::Buffer { pointee: held, .. } = &mut result {
                    *held = pointee.or(*held);
                }
                emitter.operands.insert(*result_id, Operand::Pointer(result));
                return Ok(());
            }
            let source = emitter.value_shape(*operand)?;
            let target = emitter.shape(type_index)?;
            let value = emitter.value(*operand)?;
            let expression = cast(*opcode, &source, &target, &value)?;
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::Compare {
            result_id,
            predicate,
            left,
            right,
        } => {
            let shape = emitter.value_shape(*left)?;
            let left = emitter.value(*left)?;
            let right = emitter.value(*right)?;
            let expression = compare(*predicate, &shape, &left, &right)?;
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::Select {
            result_id,
            condition,
            true_value,
            false_value,
        } => {
            let lanes = emitter.value_shape(*condition)?.lanes();
            let shape = emitter.value_shape(*true_value)?;
            let condition = emitter.value(*condition)?;
            let when_true = emitter.value(*true_value)?;
            let when_false = emitter.value(*false_value)?;
            let expression = if lanes == 1 {
                format!("({condition}) ? ({when_true}) : ({when_false})")
            } else {
                per_lane(&shape.glsl(), lanes, |lane| {
                    format!("({condition})[{lane}] ? ({when_true})[{lane}] : ({when_false})[{lane}]")
                })
            };
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::GetElementPtr {
            result_id,
            source_type,
            base,
            indices,
        } => element_pointer(emitter, *result_id, *source_type, *base, indices)?,
        AirInstruction::Alloca {
            result_id,
            element_type,
            count,
        } => alloca(emitter, *result_id, *element_type, *count)?,
        AirInstruction::Load {
            result_id,
            pointer: address,
        } => {
            let type_index = emitter.value_type(*result_id)?;
            if matches!(emitter.module.type_at(type_index), AirType::Pointer { .. }) {
                return load_held(emitter, *result_id, *address);
            }
            let shape = emitter.shape(type_index)?;
            let expression = load(emitter, *address, &shape)?;
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::Store {
            value,
            pointer: address,
        } => store(emitter, *address, *value)?,
        AirInstruction::ExtractElement {
            result_id,
            vector,
            index,
        } => {
            let lanes = emitter.value_shape(*vector)?.lanes();
            let value = emitter.value(*vector)?;
            if lanes == 1 {
                assign(emitter, *result_id, &value);
            } else {
                let index = emitter.value(*index)?;
                assign(emitter, *result_id, &format!("({value})[{index}]"));
            }
        }
        AirInstruction::InsertElement {
            result_id,
            vector,
            element,
            index,
        } => {
            let lanes = emitter.value_shape(*vector)?.lanes();
            let value = emitter.value(*vector)?;
            let element = emitter.value(*element)?;
            if lanes == 1 {
                assign(emitter, *result_id, &element);
            } else {
                let index = emitter.value(*index)?;
                assign(emitter, *result_id, &value);
                emitter.line(&format!("v{result_id}[{index}] = {element};"));
            }
        }
        AirInstruction::ShuffleVector {
            result_id,
            first,
            second,
            mask,
        } => {
            let expression = shuffle(emitter, *result_id, *first, *second, *mask)?;
            assign(emitter, *result_id, &expression);
        }
        AirInstruction::ExtractValue {
            result_id,
            aggregate,
            indices,
        } => {
            let shape = emitter.value_shape(*aggregate)?;
            let value = emitter.value(*aggregate)?;
            let path = member_path(&shape, indices)?;
            assign(emitter, *result_id, &format!("{value}{path}"));
        }
        AirInstruction::InsertValue {
            result_id,
            aggregate,
            element,
            indices,
        } => {
            let shape = emitter.value_shape(*aggregate)?;
            let value = emitter.value(*aggregate)?;
            let element = emitter.value(*element)?;
            let path = member_path(&shape, indices)?;
            assign(emitter, *result_id, &value);
            emitter.line(&format!("v{result_id}{path} = {element};"));
        }
        AirInstruction::Call {
            result_id,
            callee_name,
            arguments,
        } => emit_call(emitter, *result_id, callee_name, arguments)?,
        AirInstruction::Phi { .. } => {}
        AirInstruction::Branch { target_block } => jump(emitter, block_index, *target_block)?,
        AirInstruction::CondBranch {
            condition,
            true_block,
            false_block,
        } => {
            let condition = emitter.value(*condition)?;
            emitter.line(&format!("if ({condition}) {{"));
            emitter.indent += 1;
            jump(emitter, block_index, *true_block)?;
            emitter.indent -= 1;
            emitter.line("} else {");
            emitter.indent += 1;
            jump(emitter, block_index, *false_block)?;
            emitter.indent -= 1;
            emitter.line("}");
        }
        AirInstruction::Switch {
            value,
            default_block,
            cases,
        } => {
            let value = emitter.value(*value)?;
            let mut keyword = "if";
            for &(case_id, target) in cases {
                let case = emitter
                    .constant_integer(case_id)
                    .ok_or_else(|| "switch case is not a constant".to_string())?;
                emitter.line(&format!("{keyword} (int({value}) == {}) {{", case as i32));
                emitter.indent += 1;
                jump(emitter, block_index, target)?;
                emitter.indent -= 1;
                keyword = "} else if";
            }
            if cases.is_empty() {
                jump(emitter, block_index, *default_block)?;
            } else {
                emitter.line("} else {");
                emitter.indent += 1;
                jump(emitter, block_index, *default_block)?;
                emitter.indent -= 1;
                emitter.line("}");
            }
        }
        AirInstruction::Return { value } => {
            if let Some(value) = value {
                emit_outputs(emitter, outputs, *value)?;
            }
            emitter.line("return;");
        }
        AirInstruction::Unreachable => emitter.line("return;"),
    }
    Ok(())
}

fn shuffle(
    emitter: &mut Emitter<'_>,
    result_id: usize,
    first: usize,
    second: usize,
    mask: usize,
) -> Result<String, String> {
    let first_lanes = emitter.value_shape(first)?.lanes() as usize;
    let shape = emitter.value_shape(result_id)?;
    let first = emitter.value(first)?;
    let second = emitter.value(second)?;
    // A missing lane (`undef`) may hold anything; use lane 0.
    let lanes: Vec<usize> = match emitter.find_constant(mask) {
        Some(AirConstant::Zero { .. }) => vec![0; shape.lanes() as usize],
        Some(AirConstant::Data { values, .. }) => values.iter().map(|&value| value as usize).collect(),
        Some(AirConstant::Aggregate { elements, .. }) => elements
            .iter()
            .map(|&element| emitter.constant_integer(element).unwrap_or(0).max(0) as usize)
            .collect(),
        _ => return Err("shuffle mask is not a constant".to_string()),
    };
    let pick = |lane: usize| {
        let (source, lane) = if lane < first_lanes {
            (&first, lane)
        } else {
            (&second, lane - first_lanes)
        };
        if first_lanes == 1 {
            source.clone()
        } else {
            format!("({source})[{}]", lane.min(first_lanes - 1))
        }
    };
    let items: Vec<String> = lanes.iter().map(|&lane| pick(lane)).collect();
    Ok(format!("{}({})", shape.glsl(), items.join(", ")))
}

/// The `.f1[2]` suffix that LLVM aggregate indices name.
fn member_path(shape: &Shape, indices: &[u64]) -> Result<String, String> {
    let mut path = String::new();
    let mut current = shape.clone();
    for &index in indices {
        current = match current {
            Shape::Struct(fields) => {
                let (name, inner) = fields
                    .fields
                    .get(index as usize)
                    .ok_or_else(|| "struct member out of range".to_string())?;
                path.push('.');
                path.push_str(name);
                inner.clone()
            }
            Shape::Array(element, count) if index < u64::from(count) => {
                path.push_str(&format!("[{index}]"));
                *element
            }
            _ => return Err("aggregate index out of range".to_string()),
        };
    }
    Ok(path)
}

/// Copies the PHI values of the edge and selects the next block.
fn jump(emitter: &mut Emitter<'_>, from_block: usize, target_block: usize) -> Result<(), String> {
    let function = emitter.function;
    let block = function
        .blocks
        .get(target_block)
        .ok_or_else(|| "branch to a missing block".to_string())?;
    let mut copies = Vec::new();
    for instruction in &block.instructions {
        if let AirInstruction::Phi { result_id, incoming } = instruction {
            if let Some(&(value, _)) = incoming.iter().find(|(_, source)| *source == from_block) {
                copies.push((*result_id, emitter.value(value)?));
            }
        }
    }
    // PHI values change all at once, so several copies go through temporaries.
    if copies.len() > 1 {
        for (id, value) in &mut copies {
            let shape = emitter.value_shape(*id)?;
            let name = format!("p{id}_{}", emitter.body.len());
            emitter.local(&shape, &name);
            emitter.line(&format!("{name} = {value};"));
            *value = name;
        }
    }
    for (id, value) in copies {
        assign(emitter, id, &value);
    }
    emitter.line(&format!("block_index = {target_block};"));
    Ok(())
}

fn emit_outputs(emitter: &mut Emitter<'_>, outputs: &[Output], returned: usize) -> Result<(), String> {
    let shape = emitter.value_shape(returned)?;
    let value = emitter.value(returned)?;
    let position = outputs
        .iter()
        .position(|output| matches!(output.role, OutputRole::Position));
    let parts: Vec<String> = match &shape {
        Shape::Struct(fields) => fields
            .fields
            .iter()
            .map(|(name, _)| format!("{value}.{name}"))
            .collect(),
        _ => vec![value],
    };
    if parts.len() != outputs.len() {
        return Err("shader result does not match its described outputs".to_string());
    }
    let depth = position.map(|index| format!("({}).w", parts[index]));
    for (output, part) in outputs.iter().zip(parts.iter()) {
        // A constructor converts between the signed values held here and the declared type.
        let typed = format!("{}({part})", output.shape.glsl());
        match &output.role {
            OutputRole::Position => {
                emitter.line(&format!("gl_Position = {typed};"));
                // Metal clips depth to 0..1, OpenGL to -1..1.
                emitter.line("gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;");
            }
            OutputRole::PointSize => emitter.line(&format!("gl_PointSize = {typed};")),
            OutputRole::SampleMask => emitter.line(&format!("gl_SampleMask[0] = int({part});")),
            OutputRole::ClipDistance => match &output.shape {
                Shape::Array(_, count) => {
                    for place in 0..*count {
                        emitter.line(&format!("gl_ClipDistance[{place}] = {part}[{place}];"));
                    }
                }
                _ => emitter.line(&format!("gl_ClipDistance[0] = {part};")),
            },
            OutputRole::Depth => emitter.line(&format!("gl_FragDepth = {typed};")),
            OutputRole::Color(location) if emitter.read_colors.contains(location) => {
                let lanes = ["x", "xy", "xyz", "xyzw"][(output.shape.lanes().clamp(1, 4) - 1) as usize];
                emitter.line(&format!("frag_color_{location}.{lanes} = {typed};"));
            }
            OutputRole::Color(location) => emitter.line(&format!("frag_color_{location} = {typed};")),
            // GLSL ES always corrects for distance; this and the fragment shader undo it.
            OutputRole::Varying {
                name, straight: true, ..
            } => match &depth {
                Some(depth) => emitter.line(&format!("{name} = {typed} * {depth};")),
                None => emitter.line(&format!("{name} = {typed};")),
            },
            OutputRole::Varying { name, .. } => emitter.line(&format!("{name} = {typed};")),
        }
    }
    Ok(())
}
