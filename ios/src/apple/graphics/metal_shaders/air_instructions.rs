//! Apple AIR SSA instructions and basic blocks as GLSL ES statements.
//!
//! Used by `air_to_glsl.rs` to generate the body of `main`: straight code for one block, a
//! `switch` loop for several, with PHI values copied on each edge. Uses `air_values`,
//! `air_memory`, `air_intrinsics`, `air_metadata`, `bitcode_model` and `glsl_shapes`.
//!
//! Main parts, in order: LLVM opcode constants, `emit_function_body`, the per-instruction
//! lowering, and helpers for operators, casts, comparisons, shuffles, edges and returns.

use super::air_intrinsics::emit_call;
use super::air_memory::{alloca, element_pointer, load, pointer, store};
use super::air_metadata::{Output, OutputRole};
use super::air_values::{Emitter, Operand};
use super::bitcode_model::{AirConstant, AirInstruction, AirType};
use super::glsl_shapes::{Scalar, Shape};

const BINOP_ADD: u64 = 0;
const BINOP_SUB: u64 = 1;
const BINOP_MUL: u64 = 2;
const BINOP_UDIV: u64 = 3;
const BINOP_SDIV: u64 = 4;
const BINOP_UREM: u64 = 5;
const BINOP_SREM: u64 = 6;
const BINOP_SHL: u64 = 7;
const BINOP_LSHR: u64 = 8;
const BINOP_ASHR: u64 = 9;
const BINOP_AND: u64 = 10;
const BINOP_OR: u64 = 11;
const BINOP_XOR: u64 = 12;

const CAST_TRUNC: u64 = 0;
const CAST_ZEXT: u64 = 1;
const CAST_SEXT: u64 = 2;
const CAST_FPTOUI: u64 = 3;
const CAST_FPTOSI: u64 = 4;
const CAST_UITOFP: u64 = 5;
const CAST_SITOFP: u64 = 6;
const CAST_FPTRUNC: u64 = 7;
const CAST_FPEXT: u64 = 8;
const CAST_BITCAST: u64 = 11;
const CAST_ADDRSPACE: u64 = 12;

const PREDICATE_ORDERED: u64 = 7;
const PREDICATE_UNORDERED: u64 = 8;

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
            let shape = emitter.value_shape(*result_id)?;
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

/// Builds a vector constructor by repeating an expression for each lane.
pub(crate) fn per_lane(constructor: &str, lanes: u32, lane_expression: impl Fn(u32) -> String) -> String {
    let items: Vec<String> = (0..lanes).map(lane_expression).collect();
    format!("{constructor}({})", items.join(", "))
}

/// Views an `int` scalar or vector expression as unsigned.
fn unsigned(shape: &Shape, value: &str) -> String {
    format!("{}({value})", Shape::of(Scalar::Uint, shape.lanes()).glsl())
}

fn binary(opcode: u64, shape: &Shape, left: &str, right: &str) -> Result<String, String> {
    let base = shape.base().ok_or_else(|| "arithmetic on a non-number".to_string())?;
    let lanes = shape.lanes();
    let infix = |operator: &str| format!("({left}) {operator} ({right})");
    if base == Scalar::Bool {
        let operator = match opcode {
            BINOP_AND => "&&",
            BINOP_OR => "||",
            BINOP_XOR => "^^",
            _ => return Err("unsupported boolean arithmetic".to_string()),
        };
        return Ok(if lanes == 1 {
            infix(operator)
        } else {
            per_lane(&shape.glsl(), lanes, |lane| {
                format!("({left})[{lane}] {operator} ({right})[{lane}]")
            })
        });
    }
    // Metal's remainder keeps the sign of the dividend, unlike GLSL's `mod`.
    let remainder =
        |dividend: &str, divisor: &str| format!("({dividend}) - ({divisor}) * (({dividend}) / ({divisor}))");
    if base.is_float() {
        return Ok(match opcode {
            BINOP_ADD => infix("+"),
            BINOP_SUB => infix("-"),
            BINOP_MUL => infix("*"),
            BINOP_SDIV => infix("/"),
            BINOP_SREM => format!("({left}) - ({right}) * trunc(({left}) / ({right}))"),
            _ => return Err("unsupported float arithmetic".to_string()),
        });
    }
    let as_signed = |value: String| format!("{}({value})", shape.glsl());
    Ok(match opcode {
        BINOP_ADD => infix("+"),
        BINOP_SUB => infix("-"),
        BINOP_MUL => infix("*"),
        BINOP_SDIV => infix("/"),
        BINOP_SREM => remainder(left, right),
        BINOP_UDIV => as_signed(format!("{} / {}", unsigned(shape, left), unsigned(shape, right))),
        BINOP_UREM => as_signed(remainder(&unsigned(shape, left), &unsigned(shape, right))),
        BINOP_SHL => infix("<<"),
        BINOP_ASHR => infix(">>"),
        BINOP_LSHR => as_signed(format!("{} >> ({right})", unsigned(shape, left))),
        BINOP_AND => infix("&"),
        BINOP_OR => infix("|"),
        BINOP_XOR => infix("^"),
        _ => return Err(format!("unsupported integer operation {opcode}")),
    })
}

fn cast(opcode: u64, source: &Shape, target: &Shape, value: &str) -> Result<String, String> {
    let (Some(from), Some(to)) = (source.base(), target.base()) else {
        return Err("conversion of a non-number".to_string());
    };
    let glsl = target.glsl();
    let convert = |inner: String| format!("{glsl}({inner})");
    let narrow_bits = |scalar: Scalar| match scalar.size() {
        1 => Some(24),
        2 => Some(16),
        _ => None,
    };
    Ok(match opcode {
        CAST_TRUNC if to == Scalar::Bool => {
            if target.lanes() == 1 {
                format!("(({value}) & 1) != 0")
            } else {
                per_lane(&glsl, target.lanes(), |lane| format!("(({value})[{lane}] & 1) != 0"))
            }
        }
        CAST_TRUNC => match narrow_bits(to) {
            Some(spare) => format!("(({value}) << {spare}) >> {spare}"),
            None => convert(value.to_string()),
        },
        CAST_ZEXT => match narrow_bits(from) {
            Some(spare) if from != Scalar::Bool => convert(format!("({value}) & {}", (1u32 << (32 - spare)) - 1)),
            _ => convert(value.to_string()),
        },
        // Sign extension of a boolean gives all ones.
        CAST_SEXT if from == Scalar::Bool => format!("-{}", convert(value.to_string())),
        CAST_SEXT | CAST_FPTOSI | CAST_SITOFP | CAST_FPTRUNC | CAST_FPEXT => convert(value.to_string()),
        CAST_FPTOUI => convert(format!("{}({value})", Shape::of(Scalar::Uint, source.lanes()).glsl())),
        CAST_UITOFP => convert(unsigned(source, value)),
        CAST_BITCAST | CAST_ADDRSPACE if source.glsl() == glsl => value.to_string(),
        CAST_BITCAST if source.lanes() == target.lanes() && from.size() == 4 && to.size() == 4 => {
            if from.is_float() {
                format!("floatBitsToInt({value})")
            } else {
                format!("intBitsToFloat({value})")
            }
        }
        _ => return Err(format!("unsupported conversion {} to {glsl}", source.glsl())),
    })
}

fn compare(predicate: u64, shape: &Shape, left: &str, right: &str) -> Result<String, String> {
    let lanes = shape.lanes();
    if predicate == PREDICATE_ORDERED || predicate == PREDICATE_UNORDERED {
        let test = |first: String, second: String| {
            if predicate == PREDICATE_ORDERED {
                format!("!(isnan({first}) || isnan({second}))")
            } else {
                format!("isnan({first}) || isnan({second})")
            }
        };
        return Ok(if lanes == 1 {
            test(left.to_string(), right.to_string())
        } else {
            per_lane(&format!("bvec{lanes}"), lanes, |lane| {
                test(format!("({left})[{lane}]"), format!("({right})[{lane}]"))
            })
        });
    }
    // Float predicates are 0..=15 (ordered and unordered pairs), integer ones 32..=41.
    let (operator, function, is_unsigned) = match predicate {
        0 => return Ok(Shape::of(Scalar::Bool, lanes).zero()),
        15 => return Ok(format!("{}(true)", Shape::of(Scalar::Bool, lanes).glsl())),
        1 | 9 | 32 => ("==", "equal", false),
        6 | 14 | 33 => ("!=", "notEqual", false),
        2 | 10 | 38 => (">", "greaterThan", false),
        3 | 11 | 39 => (">=", "greaterThanEqual", false),
        4 | 12 | 40 => ("<", "lessThan", false),
        5 | 13 | 41 => ("<=", "lessThanEqual", false),
        34 => (">", "greaterThan", true),
        35 => (">=", "greaterThanEqual", true),
        36 => ("<", "lessThan", true),
        37 => ("<=", "lessThanEqual", true),
        _ => return Err(format!("unsupported comparison {predicate}")),
    };
    let (left, right) = if is_unsigned {
        (unsigned(shape, left), unsigned(shape, right))
    } else {
        (left.to_string(), right.to_string())
    };
    if lanes == 1 {
        return Ok(format!("({left}) {operator} ({right})"));
    }
    if shape.base() == Some(Scalar::Bool) && !matches!(function, "equal" | "notEqual") {
        return Err("ordered comparison of booleans".to_string());
    }
    Ok(format!("{function}({left}, {right})"))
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
    for (output, part) in outputs.iter().zip(parts) {
        // A constructor converts between the signed values held here and the declared type.
        let typed = format!("{}({part})", output.shape.glsl());
        match &output.role {
            OutputRole::Position => {
                emitter.line(&format!("gl_Position = {typed};"));
                // Metal clips depth to 0..1, OpenGL to -1..1.
                emitter.line("gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;");
            }
            OutputRole::PointSize => emitter.line(&format!("gl_PointSize = {typed};")),
            OutputRole::Depth => emitter.line(&format!("gl_FragDepth = {typed};")),
            OutputRole::Color(location) => emitter.line(&format!("frag_color_{location} = {typed};")),
            OutputRole::Varying { name, .. } => emitter.line(&format!("{name} = {typed};")),
        }
    }
    Ok(())
}
