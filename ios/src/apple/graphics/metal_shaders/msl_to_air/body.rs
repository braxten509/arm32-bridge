//! The one function being written: its blocks, instructions and values' types.
//!
//! Used by the other files of `msl_to_air`. Uses `bitcode_model`. Its values have numbers of their
//! own until `promote` gives them the ones that follow the module's.
//!
//! Main parts, in order: `Body`, its blocks and jumps, then one method for each instruction.

use std::collections::HashMap;

use super::super::bitcode_model::AirInstruction;

/// Where the numbers of a function's parameters and of its instructions' results start.
pub(super) const PARAMETER_IDS: usize = 1 << 30;
pub(super) const LOCAL_IDS: usize = 1 << 31;

/// The most instructions one shader may have; calls written out could otherwise grow without end.
pub(super) const MOST_INSTRUCTIONS: usize = 1 << 19;

/// The block where every variable is made, before the first statement.
const VARIABLES: usize = 0;

/// A spot in the function being written.
pub(super) struct Mark {
    blocks: usize,
    current: usize,
    length: usize,
    variables: usize,
    written: usize,
}

pub(super) struct Body {
    pub(super) blocks: Vec<Vec<AirInstruction>>,
    pub(super) current: usize,
    pub(super) value_types: HashMap<usize, usize>,
    /// The type each variable's memory holds, by its address.
    pub(super) variables: HashMap<usize, usize>,
    pub(super) parameter_types: Vec<usize>,
    next: usize,
    written: usize,
}

impl Body {
    pub(super) fn new() -> Self {
        Self {
            blocks: vec![Vec::new(), Vec::new()],
            current: 1,
            value_types: HashMap::new(),
            variables: HashMap::new(),
            parameter_types: Vec::new(),
            next: LOCAL_IDS,
            written: 0,
        }
    }

    /// Jumps from the variables' block to the first statement's, once all are made.
    pub(super) fn finish(&mut self) {
        self.blocks[VARIABLES].push(AirInstruction::Branch { target_block: 1 });
    }

    pub(super) fn parameter(&mut self, type_index: usize) -> usize {
        let id = PARAMETER_IDS + self.parameter_types.len();
        self.parameter_types.push(type_index);
        self.value_types.insert(id, type_index);
        id
    }

    pub(super) fn id(&mut self, type_index: usize) -> usize {
        let id = self.next;
        self.next += 1;
        self.value_types.insert(id, type_index);
        id
    }

    pub(super) fn too_large(&self) -> bool {
        self.written > MOST_INSTRUCTIONS || self.blocks.len() > MOST_INSTRUCTIONS / 8
    }

    /// How far the function is written, to take back what comes after.
    pub(super) fn mark(&self) -> Mark {
        Mark {
            blocks: self.blocks.len(),
            current: self.current,
            length: self.blocks[self.current].len(),
            variables: self.blocks[VARIABLES].len(),
            written: self.written,
        }
    }

    pub(super) fn rewind(&mut self, mark: Mark) {
        self.blocks.truncate(mark.blocks);
        self.blocks[mark.current].truncate(mark.length);
        for dropped in self.blocks[VARIABLES].drain(mark.variables..) {
            if let AirInstruction::Alloca { result_id, .. } = dropped {
                self.variables.remove(&result_id);
            }
        }
        self.current = mark.current;
        self.written = mark.written;
    }

    pub(super) fn new_block(&mut self) -> usize {
        self.blocks.push(Vec::new());
        self.blocks.len() - 1
    }

    pub(super) fn switch_to(&mut self, block: usize) {
        self.current = block;
    }

    pub(super) fn ended(&self) -> bool {
        matches!(
            self.blocks[self.current].last(),
            Some(
                AirInstruction::Branch { .. }
                    | AirInstruction::CondBranch { .. }
                    | AirInstruction::Switch { .. }
                    | AirInstruction::Return { .. }
                    | AirInstruction::Unreachable
            )
        )
    }

    pub(super) fn push(&mut self, instruction: AirInstruction) {
        if self.ended() {
            // What follows a jump is never run; it goes to a block of its own, dropped later.
            self.current = self.new_block();
        }
        self.written += 1;
        self.blocks[self.current].push(instruction);
    }

    /// Jumps to a block unless the current one already ended.
    pub(super) fn jump(&mut self, target_block: usize) {
        if !self.ended() {
            self.push(AirInstruction::Branch { target_block });
        }
    }

    pub(super) fn branch(&mut self, condition: usize, true_block: usize, false_block: usize) {
        self.push(AirInstruction::CondBranch {
            condition,
            true_block,
            false_block,
        });
    }

    pub(super) fn variable(&mut self, element_type: usize, pointer_type: usize, one: usize) -> usize {
        let result_id = self.id(pointer_type);
        self.variables.insert(result_id, element_type);
        self.blocks[VARIABLES].push(AirInstruction::Alloca {
            result_id,
            element_type,
            count: one,
        });
        result_id
    }

    pub(super) fn load(&mut self, type_index: usize, pointer: usize, alignment: u32) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::Load {
            result_id,
            pointer,
            alignment,
        });
        result_id
    }

    pub(super) fn store(&mut self, value: usize, pointer: usize, alignment: u32) {
        self.push(AirInstruction::Store {
            value,
            pointer,
            alignment,
        });
    }

    pub(super) fn binary(&mut self, type_index: usize, opcode: u64, left: usize, right: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::BinaryOp {
            result_id,
            opcode,
            left,
            right,
        });
        result_id
    }

    pub(super) fn negate(&mut self, type_index: usize, operand: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::Negate { result_id, operand });
        result_id
    }

    pub(super) fn cast(&mut self, type_index: usize, opcode: u64, operand: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::Cast {
            result_id,
            opcode,
            operand,
        });
        result_id
    }

    pub(super) fn compare(&mut self, type_index: usize, predicate: u64, left: usize, right: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::Compare {
            result_id,
            predicate,
            left,
            right,
        });
        result_id
    }

    pub(super) fn select(&mut self, type_index: usize, condition: usize, yes: usize, no: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::Select {
            result_id,
            condition,
            true_value: yes,
            false_value: no,
        });
        result_id
    }

    pub(super) fn element_pointer(
        &mut self,
        pointer_type: usize,
        source_type: usize,
        base: usize,
        indices: Vec<usize>,
    ) -> usize {
        let result_id = self.id(pointer_type);
        self.push(AirInstruction::GetElementPtr {
            result_id,
            source_type: Some(source_type),
            base,
            indices,
        });
        result_id
    }

    pub(super) fn extract(&mut self, type_index: usize, vector: usize, index: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::ExtractElement {
            result_id,
            vector,
            index,
        });
        result_id
    }

    pub(super) fn insert(&mut self, type_index: usize, vector: usize, element: usize, index: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::InsertElement {
            result_id,
            vector,
            element,
            index,
        });
        result_id
    }

    pub(super) fn shuffle(&mut self, type_index: usize, first: usize, second: usize, mask: usize) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::ShuffleVector {
            result_id,
            first,
            second,
            mask,
        });
        result_id
    }

    pub(super) fn extract_value(&mut self, type_index: usize, aggregate: usize, indices: Vec<u64>) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::ExtractValue {
            result_id,
            aggregate,
            indices,
        });
        result_id
    }

    pub(super) fn insert_value(
        &mut self,
        type_index: usize,
        aggregate: usize,
        element: usize,
        indices: Vec<u64>,
    ) -> usize {
        let result_id = self.id(type_index);
        self.push(AirInstruction::InsertValue {
            result_id,
            aggregate,
            element,
            indices,
        });
        result_id
    }

    pub(super) fn call(&mut self, result_type: Option<usize>, name: &str, arguments: Vec<usize>) -> Option<usize> {
        let result_id = result_type.map(|type_index| self.id(type_index));
        self.push(AirInstruction::Call {
            result_id,
            callee_name: name.to_string(),
            arguments,
            alignment: 0,
        });
        result_id
    }
}
