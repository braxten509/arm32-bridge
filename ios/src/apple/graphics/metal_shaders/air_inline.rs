//! Puts the body of a shader's own helper functions in place of the calls to them.
//!
//! Used by `bitcode.rs` once a module is decoded. Apple's compiler does this itself for most
//! shaders, but keeps a call to a big helper used often; the translator knows only one function.
//! Uses `air_intrinsics` and `bitcode_model`.
//!
//! Main parts, in order: `inline_calls`, finding the next call, putting one body in its place, and
//! giving a copied body numbers of its own.

use std::collections::HashMap;

use super::air_intrinsics::gives_two_values;
use super::bitcode_model::{AirBasicBlock, AirConstant, AirFunction, AirInstruction, AirModule};

/// Past this a shader grows without end; the call stays and the translation says so.
const MOST_INSTRUCTIONS: usize = 100_000;

/// Puts helpers' bodies in place of their calls, in every function of the module.
pub(crate) fn inline_calls(module: &mut AirModule) {
    let defined: HashMap<String, usize> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| !function.is_declaration && !function.blocks.is_empty())
        .map(|(index, function)| (function.name.clone(), index))
        .collect();
    let first_own = module.global_values.len();
    let mut progress = vec![Progress::Waits; module.functions.len()];
    for index in 0..module.functions.len() {
        finish(&mut module.functions, &defined, first_own, index, &mut progress);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Waits,
    Runs,
    Done,
}

/// Handles the helpers a function calls first, then the function. One that calls itself stays.
fn finish(
    functions: &mut [AirFunction],
    defined: &HashMap<String, usize>,
    first_own: usize,
    index: usize,
    progress: &mut [Progress],
) {
    if progress[index] != Progress::Waits {
        return;
    }
    progress[index] = Progress::Runs;
    let called: Vec<usize> = functions[index]
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| callee_of(instruction, defined))
        .collect();
    for &callee in &called {
        finish(functions, defined, first_own, callee, progress);
    }
    let mut start = (0, 0);
    while !called.is_empty() && size_of(&functions[index]) < MOST_INSTRUCTIONS {
        let Some((block, place, callee)) = next_call(&functions[index], defined, progress, start) else {
            break;
        };
        let helper = functions[callee].clone();
        start = put_in_place(&mut functions[index], helper, first_own, block, place);
    }
    progress[index] = Progress::Done;
}

fn size_of(function: &AirFunction) -> usize {
    function.blocks.iter().map(|block| block.instructions.len()).sum()
}

fn callee_of(instruction: &AirInstruction, defined: &HashMap<String, usize>) -> Option<usize> {
    match instruction {
        // Functions with two answers are known by name, whoever wrote them.
        AirInstruction::Call { callee_name, .. } if !gives_two_values(callee_name) => defined.get(callee_name).copied(),
        _ => None,
    }
}

/// The next call to a finished helper from this block and place on.
fn next_call(
    function: &AirFunction,
    defined: &HashMap<String, usize>,
    progress: &[Progress],
    start: (usize, usize),
) -> Option<(usize, usize, usize)> {
    let blocks = function.blocks.iter().enumerate().skip(start.0);
    blocks
        .flat_map(|(index, block)| {
            let skipped = if index == start.0 { start.1 } else { 0 };
            let instructions = block.instructions.iter().enumerate().skip(skipped);
            instructions.map(move |(place, instruction)| (index, place, instruction))
        })
        .find_map(|(index, place, instruction)| {
            let callee = callee_of(instruction, defined)?;
            (progress[callee] == Progress::Done).then_some((index, place, callee))
        })
}

/// Replaces one call by the helper's body; answers where the rest of the caller goes on.
fn put_in_place(
    caller: &mut AirFunction,
    mut helper: AirFunction,
    first_own: usize,
    block: usize,
    place: usize,
) -> (usize, usize) {
    let AirInstruction::Call {
        result_id, arguments, ..
    } = caller.blocks[block].instructions[place].clone()
    else {
        return (block, place + 1);
    };
    let first_new = caller.value_types.keys().max().map_or(first_own, |last| last + 1);
    let renumbered = |id: usize| match id.checked_sub(first_own) {
        None => id,
        Some(own) => arguments.get(own).copied().unwrap_or(first_new + own),
    };
    adopt_values(caller, &helper, renumbered);
    for instruction in helper.blocks.iter_mut().flat_map(|part| &mut part.instructions) {
        each_value(instruction, |id| *id = renumbered(*id));
    }
    let mut rest = caller.blocks[block].instructions.split_off(place);
    rest.remove(0);
    if let [only] = helper.blocks.as_mut_slice() {
        // Without branches the body just takes the place of the call.
        let answer = match only.instructions.pop() {
            Some(AirInstruction::Return { value }) => value,
            _ => None,
        };
        let goes_on = place + only.instructions.len();
        let whole = &mut caller.blocks[block].instructions;
        whole.append(&mut only.instructions);
        whole.append(&mut rest);
        if let (Some(result), Some(answer)) = (result_id, answer) {
            replace_value(caller, result, answer);
        }
        return (block, goes_on);
    }
    let added = helper.blocks.len() + 1;
    let after = block + added;
    // The blocks behind the call move back, and what came from this block now comes from its rest.
    for part in &mut caller.blocks {
        for instruction in &mut part.instructions {
            each_target(instruction, |target| *target += if *target > block { added } else { 0 });
            each_origin(instruction, |origin| {
                *origin += if *origin >= block { added } else { 0 }
            });
        }
    }
    for instruction in &mut rest {
        each_target(instruction, |target| *target += if *target > block { added } else { 0 });
    }
    caller.blocks[block].instructions.push(AirInstruction::Branch {
        target_block: block + 1,
    });
    let mut answers = Vec::new();
    for (index, part) in helper.blocks.iter_mut().enumerate() {
        for instruction in &mut part.instructions {
            each_target(instruction, |target| *target += block + 1);
            each_origin(instruction, |origin| *origin += block + 1);
            if let AirInstruction::Return { value } = instruction {
                answers.extend(value.map(|value| (value, block + 1 + index)));
                *instruction = AirInstruction::Branch { target_block: after };
            }
        }
    }
    let mut continued = AirBasicBlock::default();
    match (result_id, answers.as_slice()) {
        (Some(result), &[(answer, _)]) => {
            replace_value(caller, result, answer);
            for instruction in &mut rest {
                each_value(instruction, |id| *id = if *id == result { answer } else { *id });
            }
        }
        (Some(result_id), _) if !answers.is_empty() => continued.instructions.push(AirInstruction::Phi {
            result_id,
            incoming: answers,
        }),
        _ => {}
    }
    continued.instructions.append(&mut rest);
    let behind = caller.blocks.split_off(block + 1);
    caller.blocks.append(&mut helper.blocks);
    caller.blocks.push(continued);
    caller.blocks.extend(behind);
    (after, 0)
}

/// Gives the caller the helper's constants and the types of its values, under their new numbers.
fn adopt_values(caller: &mut AirFunction, helper: &AirFunction, renumbered: impl Fn(usize) -> usize) {
    for (&id, &type_index) in &helper.value_types {
        caller.value_types.entry(renumbered(id)).or_insert(type_index);
    }
    for (&id, constant) in &helper.local_constants {
        let mut constant = constant.clone();
        match &mut constant {
            AirConstant::Aggregate { elements, .. } => elements.iter_mut().for_each(|item| *item = renumbered(*item)),
            AirConstant::GetElementPtr { base, indices, .. } => {
                *base = renumbered(*base);
                indices.iter_mut().for_each(|item| *item = renumbered(*item));
            }
            AirConstant::Cast { operand, .. } => *operand = renumbered(*operand),
            _ => {}
        }
        caller.local_constants.insert(renumbered(id), constant);
    }
}

fn replace_value(function: &mut AirFunction, old: usize, new: usize) {
    for instruction in function.blocks.iter_mut().flat_map(|block| &mut block.instructions) {
        each_value(instruction, |id| *id = if *id == old { new } else { *id });
    }
}

/// Every value an instruction names, its own result among them.
pub(super) fn each_value(instruction: &mut AirInstruction, mut work: impl FnMut(&mut usize)) {
    use AirInstruction::*;
    match instruction {
        BinaryOp {
            result_id, left, right, ..
        }
        | Compare {
            result_id, left, right, ..
        } => [result_id, left, right].into_iter().for_each(work),
        Negate { result_id, operand } | Cast { result_id, operand, .. } => {
            [result_id, operand].into_iter().for_each(work)
        }
        Select {
            result_id,
            condition,
            true_value,
            false_value,
        } => [result_id, condition, true_value, false_value]
            .into_iter()
            .for_each(work),
        GetElementPtr {
            result_id,
            base,
            indices,
            ..
        } => [result_id, base].into_iter().chain(indices).for_each(work),
        Alloca { result_id, count, .. } => [result_id, count].into_iter().for_each(work),
        Load { result_id, pointer, .. } => [result_id, pointer].into_iter().for_each(work),
        Store { value, pointer, .. } => [value, pointer].into_iter().for_each(work),
        ExtractElement {
            result_id,
            vector,
            index,
        } => [result_id, vector, index].into_iter().for_each(work),
        InsertElement {
            result_id,
            vector,
            element,
            index,
        } => [result_id, vector, element, index].into_iter().for_each(work),
        ShuffleVector {
            result_id,
            first,
            second,
            mask,
        } => [result_id, first, second, mask].into_iter().for_each(work),
        ExtractValue {
            result_id, aggregate, ..
        } => [result_id, aggregate].into_iter().for_each(work),
        InsertValue {
            result_id,
            aggregate,
            element,
            ..
        } => [result_id, aggregate, element].into_iter().for_each(work),
        Call {
            result_id, arguments, ..
        } => result_id.iter_mut().chain(arguments).for_each(work),
        CallPointer {
            result_id,
            pointer,
            arguments,
        } => result_id.iter_mut().chain([pointer]).chain(arguments).for_each(work),
        Phi { result_id, incoming } => {
            work(result_id);
            incoming.iter_mut().for_each(|(value, _)| work(value));
        }
        CondBranch { condition, .. } => work(condition),
        Switch { value, cases, .. } => {
            work(value);
            cases.iter_mut().for_each(|(case, _)| work(case));
        }
        Return { value } => value.iter_mut().for_each(work),
        Branch { .. } | Unreachable => {}
    }
}

/// Every block an instruction jumps to.
fn each_target(instruction: &mut AirInstruction, mut work: impl FnMut(&mut usize)) {
    match instruction {
        AirInstruction::Branch { target_block } => work(target_block),
        AirInstruction::CondBranch {
            true_block,
            false_block,
            ..
        } => {
            work(true_block);
            work(false_block);
        }
        AirInstruction::Switch {
            default_block, cases, ..
        } => {
            work(default_block);
            cases.iter_mut().for_each(|(_, target)| work(target));
        }
        _ => {}
    }
}

/// Every block a value chosen by where the shader came from may come from.
fn each_origin(instruction: &mut AirInstruction, mut work: impl FnMut(&mut usize)) {
    if let AirInstruction::Phi { incoming, .. } = instruction {
        incoming.iter_mut().for_each(|(_, origin)| work(origin));
    }
}
