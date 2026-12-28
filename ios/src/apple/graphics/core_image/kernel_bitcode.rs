//! Core Image `.metallib` AIR bitcode loader and CPU interpreter.
//!
//! Used by `super::custom_kernels` to list function names from `.metallib` archives and evaluate
//! precompiled Metal Core Image kernels directly on the processor. Uses `graphics::metal_shaders`
//! for container and bitcode decoding and `super::kernel_language` for runtime pixel values.
//!
//! Main parts, in order: `BitcodeKernel`, public `.metallib` loaders, and the AIR instruction
//! interpreter for arithmetic, vector ops, control flow, and CoreImage sampling intrinsics.

use std::collections::HashMap;
use std::sync::Arc;

use super::kernel_language::{BoundSampler, Value};
use super::shapes::FilterMode;
use crate::apple::graphics::metal_shaders::{
    decode_metallib_entry, list_metallib_names, AirConstant, AirFunction, AirGlobalValue, AirInstruction, AirModule,
};

const MAX_BLOCK_STEPS: usize = 2048;
/// Largest single `alloca` slot count allowed in an AIR kernel (4096 floats = 16 KiB).
const MAX_ALLOCA_SLOTS: usize = 4096;
/// Largest combined `alloca` storage across one AIR function (16384 floats = 64 KiB).
const MAX_TOTAL_ALLOCA_SLOTS: usize = 16_384;
/// Largest vector width allowed for dynamic lane writes.
const MAX_VECTOR_LANES: usize = 64;

/// Decoded AIR module and entry function ready for CPU execution.
#[derive(Clone)]
pub(super) struct BitcodeKernel {
    #[allow(dead_code)]
    pub(super) name: String,
    module: Arc<AirModule>,
    function_index: usize,
}

/// Lists all kernel function names inside a `.metallib` binary blob.
pub(super) fn names_in_metallib(bytes: &[u8]) -> Vec<String> {
    list_metallib_names(bytes).unwrap_or_default()
}

/// Resolves an `Alloca` count operand (LLVM value ID) into a bounded float slot count.
fn resolve_alloca_slots(module: &AirModule, function: &AirFunction, count_operand: usize) -> Result<usize, String> {
    let raw_count = match function.local_constants.get(&count_operand) {
        Some(AirConstant::Integer { value, .. }) => *value,
        _ => match module.global_values.get(count_operand) {
            Some(AirGlobalValue::Constant(AirConstant::Integer { value, .. })) => *value,
            _ => return Err("metallib alloca count is not a constant integer".to_string()),
        },
    };
    let elements = usize::try_from(raw_count).map_err(|_| "metallib alloca count is negative".to_string())?;
    if elements == 0 || elements > MAX_ALLOCA_SLOTS {
        return Err(format!("metallib alloca count {elements} out of bounds"));
    }
    Ok(elements.max(4))
}

/// Loads one named kernel from a `.metallib` archive for CPU evaluation.
pub(super) fn load_metallib_kernel(bytes: &[u8], name: &str) -> Result<BitcodeKernel, String> {
    let module = decode_metallib_entry(bytes, name)?;
    let function_index = module
        .functions
        .iter()
        .position(|function| !function.is_declaration && (function.name == name || function.name.contains(name)))
        .ok_or_else(|| format!("metallib function {name} has no body"))?;
    let function = &module.functions[function_index];
    let mut total_slots = 0usize;
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let AirInstruction::Alloca { count, .. } = instruction {
                let slots = resolve_alloca_slots(&module, function, *count)?;
                total_slots = total_slots
                    .checked_add(slots)
                    .filter(|&sum| sum <= MAX_TOTAL_ALLOCA_SLOTS)
                    .ok_or_else(|| "metallib total alloca size exceeds limit".to_string())?;
            }
        }
    }
    Ok(BitcodeKernel {
        name: name.to_string(),
        module: Arc::new(module),
        function_index,
    })
}

impl BitcodeKernel {
    /// Evaluates this compiled AIR function at `(coord[0], coord[1])`.
    pub(super) fn evaluate(&self, coord: [f32; 2], samplers: &[BoundSampler<'_>], arguments: &[Value]) -> Value {
        let Some(function) = self.module.functions.get(self.function_index) else {
            return Value::Vec4([0.0; 4]);
        };
        let mut values: HashMap<usize, Vec<f32>> = HashMap::new();
        let mut memory: HashMap<usize, Vec<f32>> = HashMap::new();
        let base_id = self.module.global_values.len();
        for (index, argument) in arguments.iter().enumerate() {
            values.insert(base_id + index, value_lanes(*argument));
        }
        let mut current_block = 0usize;
        let mut previous_block = 0usize;
        for _ in 0..MAX_BLOCK_STEPS {
            let Some(block) = function.blocks.get(current_block) else {
                break;
            };
            let mut next_block = None;
            for instruction in &block.instructions {
                match instruction {
                    AirInstruction::Phi { result_id, incoming } => {
                        let chosen = incoming
                            .iter()
                            .find(|&&(_, from_block)| from_block == previous_block)
                            .or_else(|| incoming.first())
                            .map(|&(value_id, _)| read_value(&self.module, function, &values, value_id))
                            .unwrap_or_else(|| vec![0.0]);
                        values.insert(*result_id, chosen);
                    }
                    AirInstruction::BinaryOp {
                        result_id,
                        opcode,
                        left,
                        right,
                    } => {
                        let left_lanes = read_value(&self.module, function, &values, *left);
                        let right_lanes = read_value(&self.module, function, &values, *right);
                        values.insert(*result_id, eval_binary(*opcode, &left_lanes, &right_lanes));
                    }
                    AirInstruction::Negate { result_id, operand } => {
                        let lanes: Vec<f32> = read_value(&self.module, function, &values, *operand)
                            .into_iter()
                            .map(|number| -number)
                            .collect();
                        values.insert(*result_id, lanes);
                    }
                    AirInstruction::Cast { result_id, operand, .. } => {
                        let lanes = read_value(&self.module, function, &values, *operand);
                        values.insert(*result_id, lanes);
                    }
                    AirInstruction::Compare {
                        result_id,
                        predicate,
                        left,
                        right,
                    } => {
                        let left_lanes = read_value(&self.module, function, &values, *left);
                        let right_lanes = read_value(&self.module, function, &values, *right);
                        values.insert(*result_id, eval_compare(*predicate, &left_lanes, &right_lanes));
                    }
                    AirInstruction::Select {
                        result_id,
                        condition,
                        true_value,
                        false_value,
                    } => {
                        let cond = read_value(&self.module, function, &values, *condition);
                        let when_true = read_value(&self.module, function, &values, *true_value);
                        let when_false = read_value(&self.module, function, &values, *false_value);
                        let width = when_true.len().max(when_false.len());
                        let mut picked = Vec::with_capacity(width);
                        for i in 0..width {
                            let flag = cond[i % cond.len()] != 0.0;
                            picked.push(if flag {
                                when_true[i % when_true.len()]
                            } else {
                                when_false[i % when_false.len()]
                            });
                        }
                        values.insert(*result_id, picked);
                    }
                    AirInstruction::Alloca { result_id, count, .. } => {
                        let Ok(slots) = resolve_alloca_slots(&self.module, function, *count) else {
                            return Value::Vec4([0.0; 4]);
                        };
                        memory.insert(*result_id, vec![0.0; slots]);
                        values.insert(*result_id, vec![*result_id as f32]);
                    }
                    AirInstruction::GetElementPtr { result_id, base, .. } => {
                        let base_lanes = read_value(&self.module, function, &values, *base);
                        values.insert(*result_id, base_lanes);
                    }
                    AirInstruction::Load { result_id, pointer, .. } => {
                        let slot = read_value(&self.module, function, &values, *pointer)
                            .first()
                            .copied()
                            .unwrap_or(0.0) as usize;
                        let loaded = memory.get(&slot).cloned().unwrap_or_else(|| vec![0.0; 4]);
                        values.insert(*result_id, loaded);
                    }
                    AirInstruction::Store { value, pointer, .. } => {
                        let slot = read_value(&self.module, function, &values, *pointer)
                            .first()
                            .copied()
                            .unwrap_or(0.0) as usize;
                        let stored = read_value(&self.module, function, &values, *value);
                        memory.insert(slot, stored);
                    }
                    AirInstruction::ExtractElement {
                        result_id,
                        vector,
                        index,
                    } => {
                        let lanes = read_value(&self.module, function, &values, *vector);
                        let lane = read_value(&self.module, function, &values, *index)
                            .first()
                            .copied()
                            .unwrap_or(0.0) as usize;
                        values.insert(*result_id, vec![lanes.get(lane).copied().unwrap_or(0.0)]);
                    }
                    AirInstruction::InsertElement {
                        result_id,
                        vector,
                        element,
                        index,
                    } => {
                        let mut lanes = read_value(&self.module, function, &values, *vector);
                        let item = read_value(&self.module, function, &values, *element)
                            .first()
                            .copied()
                            .unwrap_or(0.0);
                        let lane = read_value(&self.module, function, &values, *index)
                            .first()
                            .copied()
                            .unwrap_or(0.0);
                        if lane.is_finite() && lane >= 0.0 {
                            let lane = lane as usize;
                            if lane < MAX_VECTOR_LANES {
                                if lane >= lanes.len() {
                                    lanes.resize(lane + 1, 0.0);
                                }
                                lanes[lane] = item;
                            }
                        }
                        values.insert(*result_id, lanes);
                    }
                    AirInstruction::ShuffleVector {
                        result_id,
                        first,
                        second,
                        mask,
                    } => {
                        let one = read_value(&self.module, function, &values, *first);
                        let two = read_value(&self.module, function, &values, *second);
                        let mask_lanes = read_value(&self.module, function, &values, *mask);
                        let combined: Vec<f32> = one.into_iter().chain(two).collect();
                        let shuffled: Vec<f32> = mask_lanes
                            .into_iter()
                            .map(|lane| combined.get(lane.max(0.0) as usize).copied().unwrap_or(0.0))
                            .collect();
                        values.insert(*result_id, shuffled);
                    }
                    AirInstruction::ExtractValue {
                        result_id,
                        aggregate,
                        indices,
                    } => {
                        let lanes = read_value(&self.module, function, &values, *aggregate);
                        let lane = indices.first().copied().unwrap_or(0) as usize;
                        values.insert(*result_id, vec![lanes.get(lane).copied().unwrap_or(0.0)]);
                    }
                    AirInstruction::InsertValue {
                        result_id,
                        aggregate,
                        element,
                        indices,
                    } => {
                        let mut lanes = read_value(&self.module, function, &values, *aggregate);
                        let item = read_value(&self.module, function, &values, *element)
                            .first()
                            .copied()
                            .unwrap_or(0.0);
                        let lane = indices.first().copied().unwrap_or(0) as usize;
                        if lane < MAX_VECTOR_LANES {
                            if lane >= lanes.len() {
                                lanes.resize(lane + 1, 0.0);
                            }
                            lanes[lane] = item;
                        }
                        values.insert(*result_id, lanes);
                    }
                    AirInstruction::Call {
                        result_id,
                        callee_name,
                        arguments: call_args,
                        ..
                    } => {
                        let evaluated: Vec<Vec<f32>> = call_args
                            .iter()
                            .map(|&arg_id| read_value(&self.module, function, &values, arg_id))
                            .collect();
                        let out = eval_air_call(callee_name, &evaluated, coord, samplers);
                        if let Some(target_id) = result_id {
                            values.insert(*target_id, out);
                        }
                    }
                    AirInstruction::Branch { target_block } => {
                        next_block = Some(*target_block);
                        break;
                    }
                    AirInstruction::CondBranch {
                        condition,
                        true_block,
                        false_block,
                    } => {
                        let flag = read_value(&self.module, function, &values, *condition)
                            .first()
                            .copied()
                            .unwrap_or(0.0)
                            != 0.0;
                        next_block = Some(if flag { *true_block } else { *false_block });
                        break;
                    }
                    AirInstruction::Switch {
                        value,
                        default_block,
                        cases,
                    } => {
                        let test = read_value(&self.module, function, &values, *value)
                            .first()
                            .copied()
                            .unwrap_or(0.0) as i64;
                        let matched = cases.iter().find_map(|&(case_id, target)| {
                            let case_value = read_value(&self.module, function, &values, case_id)
                                .first()
                                .copied()
                                .unwrap_or(0.0) as i64;
                            (case_value == test).then_some(target)
                        });
                        next_block = Some(matched.unwrap_or(*default_block));
                        break;
                    }
                    AirInstruction::Return { value } => {
                        let lanes = value
                            .map(|id| read_value(&self.module, function, &values, id))
                            .unwrap_or_else(|| vec![0.0; 4]);
                        return match lanes.len() {
                            2 => Value::Vec2([lanes[0], lanes[1]]),
                            _ => Value::Vec4([
                                lanes.first().copied().unwrap_or(0.0),
                                lanes.get(1).copied().unwrap_or(0.0),
                                lanes.get(2).copied().unwrap_or(0.0),
                                lanes.get(3).copied().unwrap_or(1.0),
                            ]),
                        };
                    }
                    // Core Image kernels call no function tables.
                    AirInstruction::Unreachable | AirInstruction::CallPointer { .. } => return Value::Vec4([0.0; 4]),
                }
            }
            let Some(target) = next_block else { break };
            previous_block = current_block;
            current_block = target;
        }
        Value::Vec4([0.0; 4])
    }
}

fn value_lanes(value: Value) -> Vec<f32> {
    match value {
        Value::Float(number) => vec![number],
        Value::Vec2(items) => items.to_vec(),
        Value::Vec3(items) => items.to_vec(),
        Value::Vec4(items) => items.to_vec(),
        Value::Bool(flag) => vec![if flag { 1.0 } else { 0.0 }],
        Value::SamplerIndex(index) => vec![index as f32],
    }
}

fn read_value(
    module: &AirModule,
    function: &AirFunction,
    values: &HashMap<usize, Vec<f32>>,
    value_id: usize,
) -> Vec<f32> {
    if let Some(found) = values.get(&value_id) {
        return found.clone();
    }
    if let Some(constant) = function.local_constants.get(&value_id) {
        return constant_lanes(module, constant);
    }
    if let Some(AirGlobalValue::Constant(constant)) = module.global_values.get(value_id) {
        return constant_lanes(module, constant);
    }
    vec![0.0]
}

fn constant_lanes(module: &AirModule, constant: &AirConstant) -> Vec<f32> {
    match constant {
        AirConstant::Zero { .. } | AirConstant::Unsupported { .. } => vec![0.0; 4],
        AirConstant::Integer { value, .. } => vec![*value as f32],
        AirConstant::Float { value, .. } => vec![*value],
        AirConstant::Data { values, .. } => values.iter().map(|&bits| f32::from_bits(bits as u32)).collect(),
        AirConstant::Aggregate { elements, .. } => elements
            .iter()
            .flat_map(|&id| match module.global_values.get(id) {
                Some(AirGlobalValue::Constant(inner)) => constant_lanes(module, inner),
                _ => vec![0.0],
            })
            .collect(),
        AirConstant::Cast { operand, .. } => match module.global_values.get(*operand) {
            Some(AirGlobalValue::Constant(inner)) => constant_lanes(module, inner),
            _ => vec![0.0],
        },
        AirConstant::GetElementPtr { .. } => vec![0.0],
    }
}

fn eval_binary(opcode: u64, left: &[f32], right: &[f32]) -> Vec<f32> {
    let width = left.len().max(right.len()).max(1);
    (0..width)
        .map(|i| {
            let one = left[i % left.len()];
            let two = right[i % right.len()];
            match opcode {
                0 | 12 => one + two,
                1 | 13 => one - two,
                2 | 14 => one * two,
                3 | 4 | 5 | 15 => {
                    if two != 0.0 {
                        one / two
                    } else {
                        0.0
                    }
                }
                6 | 7 | 8 | 16 => {
                    if two != 0.0 {
                        one % two
                    } else {
                        0.0
                    }
                }
                _ => one + two,
            }
        })
        .collect()
}

fn eval_compare(predicate: u64, left: &[f32], right: &[f32]) -> Vec<f32> {
    let width = left.len().max(right.len()).max(1);
    (0..width)
        .map(|i| {
            let one = left[i % left.len()];
            let two = right[i % right.len()];
            let matched = match predicate {
                1 | 8 | 32 => (one - two).abs() < 1.0e-6,
                6 | 13 | 33 => (one - two).abs() >= 1.0e-6,
                2 | 9 | 34 | 38 => one > two,
                3 | 10 | 35 | 39 => one >= two,
                4 | 11 | 36 | 40 => one < two,
                5 | 12 | 37 | 41 => one <= two,
                _ => false,
            };
            if matched {
                1.0
            } else {
                0.0
            }
        })
        .collect()
}

fn eval_air_call(name: &str, arguments: &[Vec<f32>], coord: [f32; 2], samplers: &[BoundSampler<'_>]) -> Vec<f32> {
    if name.contains("coord") {
        return vec![coord[0], coord[1]];
    }
    if name.contains("sample") {
        let index = arguments
            .first()
            .and_then(|lanes| lanes.first())
            .copied()
            .unwrap_or(0.0) as usize;
        let point = arguments
            .get(1)
            .map(|lanes| {
                [
                    lanes.first().copied().unwrap_or(coord[0]),
                    lanes.get(1).copied().unwrap_or(coord[1]),
                ]
            })
            .unwrap_or(coord);
        if let Some(bound) = samplers.get(index) {
            let pixel = match bound.filter {
                FilterMode::Nearest => bound.raster.get(point[0].floor() as i64, point[1].floor() as i64),
                FilterMode::Linear => bound.raster.sample(point[0] as f64, point[1] as f64),
            };
            return pixel.to_vec();
        }
        return vec![0.0; 4];
    }
    let first = arguments.first().cloned().unwrap_or_else(|| vec![0.0]);
    if name.contains("fabs") || name.contains(".abs") {
        return first.into_iter().map(f32::abs).collect();
    }
    if name.contains("floor") {
        return first.into_iter().map(f32::floor).collect();
    }
    if name.contains("ceil") {
        return first.into_iter().map(f32::ceil).collect();
    }
    if name.contains("sqrt") {
        return first.into_iter().map(|number| number.max(0.0).sqrt()).collect();
    }
    if name.contains("sin") {
        return first.into_iter().map(f32::sin).collect();
    }
    if name.contains("cos") {
        return first.into_iter().map(f32::cos).collect();
    }
    if name.contains("fmin") || name.contains("min") {
        let second = arguments.get(1).cloned().unwrap_or_else(|| vec![0.0]);
        return (0..first.len().max(second.len()))
            .map(|i| first[i % first.len()].min(second[i % second.len()]))
            .collect();
    }
    if name.contains("fmax") || name.contains("max") {
        let second = arguments.get(1).cloned().unwrap_or_else(|| vec![0.0]);
        return (0..first.len().max(second.len()))
            .map(|i| first[i % first.len()].max(second[i % second.len()]))
            .collect();
    }
    if name.contains("clamp") {
        let low = arguments.get(1).cloned().unwrap_or_else(|| vec![0.0]);
        let high = arguments.get(2).cloned().unwrap_or_else(|| vec![1.0]);
        return (0..first.len())
            .map(|i| first[i].max(low[i % low.len()]).min(high[i % high.len()]))
            .collect();
    }
    if name.contains("fma") || name.contains("fmuladd") {
        let second = arguments.get(1).cloned().unwrap_or_else(|| vec![0.0]);
        let third = arguments.get(2).cloned().unwrap_or_else(|| vec![0.0]);
        return (0..first.len())
            .map(|i| first[i] * second[i % second.len()] + third[i % third.len()])
            .collect();
    }
    first
}
