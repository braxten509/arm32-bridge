//! The values each instruction reads, and the one it gives.
//!
//! Used by `split`, `promote` and `assemble`. Uses `bitcode_model`. Constants that stand in an
//! instruction, such as a shuffle's mask, are values like any other.
//!
//! Main parts, in order: `operands`, `result_of`, and the blocks a jump names.

use super::super::bitcode_model::AirInstruction;

pub(super) fn operands(instruction: &mut AirInstruction) -> Vec<&mut usize> {
    use AirInstruction as I;
    match instruction {
        I::BinaryOp { left, right, .. } | I::Compare { left, right, .. } => vec![left, right],
        I::Negate { operand, .. } | I::Cast { operand, .. } => vec![operand],
        I::Select {
            condition,
            true_value,
            false_value,
            ..
        } => vec![condition, true_value, false_value],
        I::GetElementPtr { base, indices, .. } => std::iter::once(base).chain(indices).collect(),
        I::Alloca { count, .. } => vec![count],
        I::Load { pointer, .. } => vec![pointer],
        I::Store { value, pointer, .. } => vec![value, pointer],
        I::ExtractElement { vector, index, .. } => vec![vector, index],
        I::InsertElement {
            vector, element, index, ..
        } => vec![vector, element, index],
        I::ShuffleVector {
            first, second, mask, ..
        } => vec![first, second, mask],
        I::ExtractValue { aggregate, .. } => vec![aggregate],
        I::InsertValue { aggregate, element, .. } => vec![aggregate, element],
        I::Call { arguments, .. } => arguments.iter_mut().collect(),
        I::Phi { incoming, .. } => incoming.iter_mut().map(|(value, _)| value).collect(),
        I::CallPointer { pointer, arguments, .. } => std::iter::once(pointer).chain(arguments).collect(),
        I::CondBranch { condition, .. } => vec![condition],
        I::Switch { value, cases, .. } => std::iter::once(value)
            .chain(cases.iter_mut().map(|(case, _)| case))
            .collect(),
        I::Return { value } => value.iter_mut().collect(),
        I::Branch { .. } | I::Unreachable => Vec::new(),
    }
}

pub(super) fn result_of(instruction: &mut AirInstruction) -> Option<&mut usize> {
    use AirInstruction as I;
    match instruction {
        I::BinaryOp { result_id, .. }
        | I::Negate { result_id, .. }
        | I::Cast { result_id, .. }
        | I::Compare { result_id, .. }
        | I::Select { result_id, .. }
        | I::GetElementPtr { result_id, .. }
        | I::Alloca { result_id, .. }
        | I::Load { result_id, .. }
        | I::ExtractElement { result_id, .. }
        | I::InsertElement { result_id, .. }
        | I::ShuffleVector { result_id, .. }
        | I::ExtractValue { result_id, .. }
        | I::InsertValue { result_id, .. }
        | I::Phi { result_id, .. } => Some(result_id),
        I::Call { result_id, .. } | I::CallPointer { result_id, .. } => result_id.as_mut(),
        _ => None,
    }
}

/// The blocks an instruction may jump to.
pub(super) fn targets(instruction: &mut AirInstruction) -> Vec<&mut usize> {
    use AirInstruction as I;
    match instruction {
        I::Branch { target_block } => vec![target_block],
        I::CondBranch {
            true_block,
            false_block,
            ..
        } => vec![true_block, false_block],
        I::Switch {
            default_block, cases, ..
        } => std::iter::once(default_block)
            .chain(cases.iter_mut().map(|(_, block)| block))
            .collect(),
        _ => Vec::new(),
    }
}
