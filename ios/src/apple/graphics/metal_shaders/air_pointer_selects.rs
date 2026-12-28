//! Turns loads and stores through one of two pointers into ones that name a single pointer.
//!
//! Used by `air_to_glsl`. Uses `bitcode_model` and `air_inline`'s list of an instruction's values.
//!
//! GLSL has no pointers to choose between, while Apple's compiler makes such a choice of
//! `a[c ? 2 : 0]` or `c ? a[i] : b[i]`. Only the address the shader chose may be touched.
//!
//! Two addresses that step the same way from the same base become one, with the steps chosen. Any
//! other pair becomes two blocks, of which the chosen one runs.
//!
//! Main parts, in order: `without_pointer_selects`, addresses of one base, then the blocks.

use std::collections::HashMap;

use super::air_inline::each_value;
use super::bitcode_model::{AirBasicBlock, AirConstant, AirFunction, AirInstruction, AirModule, AirType};

/// Numbers for the values added here, above any a module uses.
const ADDED_IDS: usize = 1 << 40;
/// How many choices a pointer may be made through, one inside another.
const DEEPEST: u32 = 4;

/// The condition and the two pointers of a choice.
type Choice = (usize, usize, usize);

/// A copy of the module with the entry's accesses through chosen pointers rewritten; `None` when it
/// has none, which is the usual case.
pub(super) fn without_pointer_selects(module: &AirModule, entry: &str) -> Option<AirModule> {
    let at = module
        .functions
        .iter()
        .position(|function| !function.is_declaration && function.name == entry)?;
    let function = &module.functions[at];
    let choices = pointer_choices(module, function);
    let mut instructions = function.blocks.iter().flat_map(|block| &block.instructions);
    if !instructions.any(|instruction| pointer_of(instruction).is_some_and(|pointer| choices.contains_key(&pointer))) {
        return None;
    }
    let mut changed = module.clone();
    let mut next = ADDED_IDS;
    let choices = one_base(module, &mut changed.functions[at], choices, &mut next);
    if !choices.is_empty() {
        split_blocks(&mut changed.functions[at], &choices, &mut next);
    }
    Some(changed)
}

fn pointer_of(instruction: &AirInstruction) -> Option<usize> {
    match instruction {
        AirInstruction::Load { pointer, .. } | AirInstruction::Store { pointer, .. } => Some(*pointer),
        _ => None,
    }
}

/// Every choice between pointers, by its result.
fn pointer_choices(module: &AirModule, function: &AirFunction) -> HashMap<usize, Choice> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match *instruction {
            AirInstruction::Select {
                result_id,
                condition,
                true_value,
                false_value,
            } => {
                let kind = *function.value_types.get(&result_id)?;
                matches!(module.types.get(kind), Some(AirType::Pointer { .. }))
                    .then_some((result_id, (condition, true_value, false_value)))
            }
            _ => None,
        })
        .collect()
}

/// An address as a step from a base.
#[derive(Clone)]
struct Steps {
    source_type: Option<usize>,
    base: usize,
    indices: Vec<usize>,
}

/// Rewrites the choices between two such addresses of one base, and gives back the others.
fn one_base(
    module: &AirModule,
    function: &mut AirFunction,
    mut choices: HashMap<usize, Choice>,
    next: &mut usize,
) -> HashMap<usize, Choice> {
    let mut addresses: HashMap<usize, Steps> = HashMap::new();
    for block in &mut function.blocks {
        let mut made = Vec::with_capacity(block.instructions.len());
        for instruction in block.instructions.drain(..) {
            match &instruction {
                AirInstruction::GetElementPtr {
                    result_id,
                    source_type,
                    base,
                    indices,
                } => {
                    let steps = Steps {
                        source_type: *source_type,
                        base: *base,
                        indices: indices.clone(),
                    };
                    addresses.insert(*result_id, steps);
                }
                AirInstruction::Select { result_id, .. } => {
                    let result_id = *result_id;
                    let merged = choices.get(&result_id).and_then(|&(condition, one, two)| {
                        let (one, two) = (addresses.get(&one)?, addresses.get(&two)?);
                        let types = &mut function.value_types;
                        merged_steps(module, types, condition, one, two, next, &mut made)
                    });
                    if let Some(steps) = merged {
                        made.push(AirInstruction::GetElementPtr {
                            result_id,
                            source_type: steps.source_type,
                            base: steps.base,
                            indices: steps.indices.clone(),
                        });
                        addresses.insert(result_id, steps);
                        choices.remove(&result_id);
                        continue;
                    }
                }
                _ => {}
            }
            made.push(instruction);
        }
        block.instructions = made;
    }
    choices
}

/// One address for two that differ only in indices GLSL can choose, adding the choices to `made`.
fn merged_steps(
    module: &AirModule,
    value_types: &mut HashMap<usize, usize>,
    condition: usize,
    one: &Steps,
    two: &Steps,
    next: &mut usize,
    made: &mut Vec<AirInstruction>,
) -> Option<Steps> {
    let type_of = |types: &HashMap<usize, usize>, value: usize| {
        types
            .get(&value)
            .copied()
            .or_else(|| module.constant(value).map(AirConstant::type_index))
    };
    let number = |value: usize| match module.constant(value) {
        Some(AirConstant::Integer { value, .. }) => Some(*value),
        Some(AirConstant::Zero { .. }) => Some(0),
        _ => None,
    };
    if one.base != two.base || one.source_type != two.source_type || one.indices.len() != two.indices.len() {
        return None;
    }
    // Which positions differ, checked before anything is added: a struct's member cannot be chosen.
    let mut kind = one.source_type;
    let mut differing = Vec::new();
    for (position, (&first, &second)) in one.indices.iter().zip(&two.indices).enumerate() {
        let same = first == second || number(first).is_some_and(|value| number(second) == Some(value));
        if !same {
            if type_of(value_types, first)? != type_of(value_types, second)? {
                return None;
            }
            differing.push(position);
        }
        if position == 0 {
            continue;
        }
        kind = match module.type_at(kind?) {
            AirType::Struct { fields, .. } if same => fields.get(usize::try_from(number(first)?).ok()?).copied(),
            AirType::Array { element, .. } | AirType::Vector { element, .. } => Some(*element),
            _ => return None,
        };
    }
    let mut steps = one.clone();
    for position in differing {
        let (first, second) = (one.indices[position], two.indices[position]);
        value_types.insert(*next, type_of(value_types, first)?);
        made.push(AirInstruction::Select {
            result_id: *next,
            condition,
            true_value: first,
            false_value: second,
        });
        steps.indices[position] = *next;
        *next += 1;
    }
    Some(steps)
}

/// The blocks being added to one function while its accesses are split.
struct Splitter<'a> {
    choices: &'a HashMap<usize, Choice>,
    blocks: Vec<AirBasicBlock>,
    value_types: &'a mut HashMap<usize, usize>,
    next: &'a mut usize,
}

/// Puts every load and store through a choice into the two blocks of the condition.
fn split_blocks(function: &mut AirFunction, choices: &HashMap<usize, Choice>, next: &mut usize) {
    let mut splitter = Splitter {
        choices,
        blocks: std::mem::take(&mut function.blocks),
        value_types: &mut function.value_types,
        next,
    };
    // Where each split block's last jump now comes from.
    let mut ends: HashMap<usize, usize> = HashMap::new();
    for start in 0..splitter.blocks.len() {
        let mut current = start;
        for instruction in std::mem::take(&mut splitter.blocks[start].instructions) {
            current = splitter.access(instruction, current, 0);
        }
        if current != start {
            ends.insert(start, current);
        }
    }
    let mut blocks = splitter.blocks;
    for instruction in blocks.iter_mut().flat_map(|block| &mut block.instructions) {
        // The phis made here name the new blocks already, which no old block's number matches.
        if let AirInstruction::Phi { incoming, .. } = instruction {
            for (_, source) in incoming {
                *source = ends.get(source).copied().unwrap_or(*source);
            }
        }
    }
    function.blocks = blocks;
    drop_unused(function, choices);
}

/// A choice nothing looks at any more goes, and then the ones only it looked at.
fn drop_unused(function: &mut AirFunction, choices: &HashMap<usize, Choice>) {
    loop {
        let mut named: HashMap<usize, u32> = HashMap::new();
        for instruction in function.blocks.iter_mut().flat_map(|block| &mut block.instructions) {
            each_value(instruction, |id| *named.entry(*id).or_default() += 1);
        }
        let mut dropped = false;
        for block in &mut function.blocks {
            block.instructions.retain(|instruction| {
                // Counted once, it is named by its own result only.
                let unused = matches!(instruction, AirInstruction::Select { result_id, .. }
                    if choices.contains_key(result_id) && named.get(result_id) == Some(&1));
                dropped |= unused;
                !unused
            });
        }
        if !dropped {
            return;
        }
    }
}

impl Splitter<'_> {
    fn new_block(&mut self) -> usize {
        self.blocks.push(AirBasicBlock::default());
        self.blocks.len() - 1
    }

    fn push(&mut self, block: usize, instruction: AirInstruction) {
        self.blocks[block].instructions.push(instruction);
    }

    /// Writes an instruction at the end of `block`; gives the block what follows goes to.
    fn access(&mut self, instruction: AirInstruction, block: usize, depth: u32) -> usize {
        let choice = pointer_of(&instruction).and_then(|pointer| self.choices.get(&pointer).copied());
        let Some((condition, true_pointer, false_pointer)) = choice.filter(|_| depth < DEEPEST) else {
            self.push(block, instruction);
            return block;
        };
        let (true_block, false_block, join) = (self.new_block(), self.new_block(), self.new_block());
        self.push(
            block,
            AirInstruction::CondBranch {
                condition,
                true_block,
                false_block,
            },
        );
        let mut incoming = Vec::new();
        for (pointer, side) in [(true_pointer, true_block), (false_pointer, false_block)] {
            let mut taken = instruction.clone();
            match &mut taken {
                AirInstruction::Load {
                    result_id, pointer: at, ..
                } => {
                    let kind = self.value_types.get(result_id).copied();
                    *result_id = *self.next;
                    *self.next += 1;
                    *at = pointer;
                    if let Some(kind) = kind {
                        self.value_types.insert(*result_id, kind);
                    }
                }
                AirInstruction::Store { pointer: at, .. } => *at = pointer,
                _ => {}
            }
            let loaded = match &taken {
                AirInstruction::Load { result_id, .. } => Some(*result_id),
                _ => None,
            };
            let end = self.access(taken, side, depth + 1);
            self.push(end, AirInstruction::Branch { target_block: join });
            incoming.extend(loaded.map(|value| (value, end)));
        }
        if let AirInstruction::Load { result_id, .. } = instruction {
            self.push(join, AirInstruction::Phi { result_id, incoming });
        }
        join
    }
}
