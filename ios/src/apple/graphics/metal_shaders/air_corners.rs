//! Finds the vertex outputs that can differ between the corners of one triangle.
//!
//! Used by `air_to_glsl`. Uses `air_metadata` (what arguments and outputs mean) and
//! `bitcode_model`.
//!
//! Main parts, in order: `outputs_by_corner`, `Trace` (which values come from the vertex), and the
//! operands of an instruction.
//!
//! A value that is not blended is taken from a triangle's first corner in Metal and from its last
//! in OpenGL ES. That only matters when the corners differ, which most such values (the number of
//! the instance, for one) never do; the drawing code turns triangles around only when they may.

use std::collections::HashSet;

use super::air_metadata::{AirEntryInterface, OutputRole, ParameterSemantic};
use super::bitcode_model::{AirFunction, AirInstruction, AirModule};

/// More rounds than any shader needs for a value to reach every place it goes to.
const MOST_ROUNDS: usize = 64;

/// The names of the varyings whose value may differ from corner to corner.
pub(crate) fn outputs_by_corner(
    module: &AirModule,
    function: &AirFunction,
    interface: &AirEntryInterface,
) -> Vec<String> {
    let mut trace = Trace {
        by_corner: HashSet::new(),
        function,
        whole: false,
    };
    let first_id = module.global_values.len();
    for (index, parameter) in interface.parameters.iter().enumerate() {
        let is_by_corner = match parameter {
            ParameterSemantic::VertexAttribute { .. } => true,
            ParameterSemantic::Builtin { glsl, .. } => *glsl == "gl_VertexID",
            _ => false,
        };
        if is_by_corner {
            trace.by_corner.insert(first_id + index);
        }
    }
    trace.follow();
    let differs = trace.returned(interface.outputs.len());
    let outputs = interface.outputs.iter().zip(differs);
    outputs
        .filter_map(|(output, differs)| match &output.role {
            OutputRole::Varying { name, .. } if differs => Some(name.clone()),
            _ => None,
        })
        .collect()
}

struct Trace<'a> {
    /// The values that come from the vertex in some way.
    by_corner: HashSet<usize>,
    function: &'a AirFunction,
    /// The way through the code itself depends on the vertex, so anything may.
    whole: bool,
}

impl Trace<'_> {
    /// Passes the mark on from operands to results until nothing new is marked.
    fn follow(&mut self) {
        for _ in 0..MOST_ROUNDS {
            let before = self.by_corner.len();
            for instruction in self.function.blocks.iter().flat_map(|block| &block.instructions) {
                self.mark(instruction);
            }
            if self.by_corner.len() == before || self.whole {
                return;
            }
        }
        self.whole = true;
    }

    fn mark(&mut self, instruction: &AirInstruction) {
        let has = |id: &usize| self.by_corner.contains(id);
        match instruction {
            AirInstruction::Store { value, pointer, .. } => {
                // What is written into memory marks the whole memory.
                if has(value) || has(pointer) {
                    let root = self.memory_of(*pointer);
                    self.by_corner.insert(root);
                }
            }
            AirInstruction::CondBranch { condition, .. } => self.whole |= has(condition),
            AirInstruction::Switch { value, .. } => self.whole |= has(value),
            AirInstruction::Load { result_id, pointer, .. } => {
                if has(pointer) || has(&self.memory_of(*pointer)) {
                    self.by_corner.insert(*result_id);
                }
            }
            other => {
                let (result, operands) = parts_of(other);
                if matches!(other, AirInstruction::Call { .. }) && operands.iter().any(has) {
                    // A call may also answer into memory it is given (`sincos`).
                    let memory = operands.iter().map(|&operand| self.memory_of(operand));
                    let memory: Vec<usize> = memory.filter(|&root| self.is_local(root)).collect();
                    self.by_corner.extend(memory);
                }
                let has = |id: &usize| self.by_corner.contains(id);
                if let Some(result) = result.filter(|_| operands.iter().any(has)) {
                    self.by_corner.insert(result);
                }
            }
        }
    }

    /// The memory a pointer points into.
    fn memory_of(&self, pointer: usize) -> usize {
        let mut root = pointer;
        for _ in 0..MOST_ROUNDS {
            match self.made_by(root) {
                Some(AirInstruction::GetElementPtr { base, .. }) => root = *base,
                Some(AirInstruction::Cast { operand, .. }) => root = *operand,
                _ => break,
            }
        }
        root
    }

    fn is_local(&self, id: usize) -> bool {
        matches!(self.made_by(id), Some(AirInstruction::Alloca { .. }))
    }

    fn made_by(&self, id: usize) -> Option<&AirInstruction> {
        let mut instructions = self.function.blocks.iter().flat_map(|block| &block.instructions);
        instructions.find(|instruction| parts_of(instruction).0 == Some(id))
    }

    /// Which of the `count` returned values may differ between corners.
    fn returned(&self, count: usize) -> Vec<bool> {
        let mut differs = vec![self.whole; count];
        for instruction in self.function.blocks.iter().flat_map(|block| &block.instructions) {
            let AirInstruction::Return { value: Some(value) } = instruction else {
                continue;
            };
            let mut rest = *value;
            let mut settled = vec![false; count];
            // The answer is put together one value at a time; the last one put in counts.
            while let Some(AirInstruction::InsertValue {
                aggregate,
                element,
                indices,
                ..
            }) = self.made_by(rest)
            {
                if let Some(place) = indices
                    .first()
                    .map(|&index| index as usize)
                    .filter(|&place| place < count)
                {
                    let is_part = indices.len() > 1;
                    if !settled[place] {
                        differs[place] |= self.by_corner.contains(element);
                        settled[place] = !is_part;
                    }
                }
                rest = *aggregate;
            }
            if self.by_corner.contains(&rest) {
                let open = differs.iter_mut().zip(&settled).filter(|(_, settled)| !**settled);
                open.for_each(|(differs, _)| *differs = true);
            }
        }
        differs
    }
}

/// The value an instruction makes, and the values it makes it from.
fn parts_of(instruction: &AirInstruction) -> (Option<usize>, Vec<usize>) {
    match instruction {
        AirInstruction::BinaryOp {
            result_id, left, right, ..
        }
        | AirInstruction::Compare {
            result_id, left, right, ..
        } => (Some(*result_id), vec![*left, *right]),
        AirInstruction::Negate { result_id, operand } | AirInstruction::Cast { result_id, operand, .. } => {
            (Some(*result_id), vec![*operand])
        }
        AirInstruction::Select {
            result_id,
            condition,
            true_value,
            false_value,
        } => (Some(*result_id), vec![*condition, *true_value, *false_value]),
        AirInstruction::GetElementPtr {
            result_id,
            base,
            indices,
            ..
        } => (
            Some(*result_id),
            std::iter::once(*base).chain(indices.iter().copied()).collect(),
        ),
        AirInstruction::Alloca { result_id, .. } => (Some(*result_id), Vec::new()),
        AirInstruction::Load { result_id, pointer, .. } => (Some(*result_id), vec![*pointer]),
        AirInstruction::ExtractElement {
            result_id,
            vector,
            index,
        } => (Some(*result_id), vec![*vector, *index]),
        AirInstruction::InsertElement {
            result_id,
            vector,
            element,
            index,
        } => (Some(*result_id), vec![*vector, *element, *index]),
        AirInstruction::ShuffleVector {
            result_id,
            first,
            second,
            ..
        } => (Some(*result_id), vec![*first, *second]),
        AirInstruction::ExtractValue {
            result_id, aggregate, ..
        } => (Some(*result_id), vec![*aggregate]),
        AirInstruction::InsertValue {
            result_id,
            aggregate,
            element,
            ..
        } => (Some(*result_id), vec![*aggregate, *element]),
        AirInstruction::Call {
            result_id, arguments, ..
        } => (*result_id, arguments.clone()),
        AirInstruction::Phi { result_id, incoming } => {
            (Some(*result_id), incoming.iter().map(|&(value, _)| value).collect())
        }
        AirInstruction::CallPointer {
            result_id,
            pointer,
            arguments,
        } => (
            *result_id,
            std::iter::once(*pointer).chain(arguments.iter().copied()).collect(),
        ),
        AirInstruction::Store { .. }
        | AirInstruction::Branch { .. }
        | AirInstruction::CondBranch { .. }
        | AirInstruction::Switch { .. }
        | AirInstruction::Return { .. }
        | AirInstruction::Unreachable => (None, Vec::new()),
    }
}
