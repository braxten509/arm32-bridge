//! One AIR instruction at a time.
//!
//! Used by `control_emit`. Uses `operators`, `memory`, `pointers`, `calls` and `function_tables`.
//!
//! Main parts, in order: `instruction`, vectors, shuffles and members.

use super::opcodes::op;
use super::translator::Translator;
use super::types::lanes_of;
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirInstruction, AirType};

impl Translator<'_> {
    pub(super) fn instruction(&mut self, instruction: &AirInstruction) -> Result<(), String> {
        use AirInstruction::*;
        match instruction {
            BinaryOp {
                result_id,
                opcode,
                left,
                right,
            } => {
                let type_index = self.air_type(*left)?;
                let (number, lanes) = lanes_of(self.module, type_index).ok_or("arithmetic on an aggregate")?;
                let (left, right) = (self.value(*left)?, self.value(*right)?);
                let value = self.lanewise(lanes, &[left, right], |translator, parts| {
                    translator.binary(*opcode, number, parts[0], parts[1])
                })?;
                self.define(*result_id, value);
            }
            Negate { result_id, operand } => {
                let type_index = self.air_type(*operand)?;
                let (_, lanes) = lanes_of(self.module, type_index).ok_or("arithmetic on an aggregate")?;
                let operand = self.value(*operand)?;
                let value = self.lanewise(lanes, &[operand], |translator, parts| {
                    let type_id = translator.builder.type_of(parts[0]);
                    Ok(translator.builder.value(op::FLOAT_NEGATE, type_id, &[parts[0]]))
                })?;
                self.define(*result_id, value);
            }
            Cast {
                result_id,
                opcode,
                operand,
            } => {
                let (from, to) = (self.air_type(*operand)?, self.air_type(*result_id)?);
                // A texture seen as another kind of pointer is the same place.
                let value = self.value(*operand)?;
                let value = self.cast(*opcode, value, from, to)?;
                self.keep_texture(*operand, *result_id);
                self.define(*result_id, value);
            }
            Compare {
                result_id,
                predicate,
                left,
                right,
            } => {
                let type_index = self.air_type(*left)?;
                let (number, lanes) = lanes_of(self.module, type_index).ok_or("a comparison of aggregates")?;
                let (left, right) = (self.value(*left)?, self.value(*right)?);
                let value = self.lanewise(lanes, &[left, right], |translator, parts| {
                    translator.compare(*predicate, number, parts[0], parts[1])
                })?;
                self.define(*result_id, value);
            }
            Select {
                result_id,
                condition,
                true_value,
                false_value,
            } => self.select(*result_id, *condition, *true_value, *false_value)?,
            GetElementPtr {
                result_id,
                source_type,
                base,
                indices,
            } => {
                let value = self.element_address(*source_type, *base, indices)?;
                self.keep_texture(*base, *result_id);
                self.define(*result_id, value);
            }
            Alloca { result_id, .. } => {
                let region = *self.pointers.allocas.get(result_id).ok_or("a local without a place")?;
                let address = u32::from(region) << super::pointers::OFFSET_BITS;
                let value = self.builder.constant_u32(address);
                self.define(*result_id, value);
            }
            Load {
                result_id,
                pointer,
                alignment,
            } => {
                let type_index = self.air_type(*result_id)?;
                let value = self.load_aligned(*pointer, type_index, *alignment)?;
                self.note_loaded(*result_id, *pointer);
                self.define(*result_id, value);
            }
            Store {
                value,
                pointer,
                alignment,
            } => {
                let type_index = self.air_type(*value)?;
                let value = self.value(*value)?;
                self.store_aligned(*pointer, type_index, value, *alignment)?;
            }
            ExtractElement {
                result_id,
                vector,
                index,
            } => {
                let value = self.extract_element(*result_id, *vector, *index)?;
                self.define(*result_id, value);
            }
            InsertElement {
                result_id,
                vector,
                element,
                index,
            } => {
                let value = self.insert_element(*vector, *element, *index)?;
                self.define(*result_id, value);
            }
            ShuffleVector {
                result_id,
                first,
                second,
                mask,
            } => {
                let value = self.shuffle(*result_id, *first, *second, *mask)?;
                self.define(*result_id, value);
            }
            ExtractValue {
                result_id,
                aggregate,
                indices,
            } => {
                let type_index = self.air_type(*result_id)?;
                let type_id = self.value_type_of(type_index)?;
                let aggregate = self.value(*aggregate)?;
                let mut operands = vec![aggregate];
                operands.extend(indices.iter().map(|&index| index as u32));
                let value = self.builder.value(op::COMPOSITE_EXTRACT, type_id, &operands);
                self.define(*result_id, value);
            }
            InsertValue {
                result_id,
                aggregate,
                element,
                indices,
            } => {
                let (aggregate, element) = (self.value(*aggregate)?, self.value(*element)?);
                let type_id = self.builder.type_of(aggregate);
                let mut operands = vec![element, aggregate];
                operands.extend(indices.iter().map(|&index| index as u32));
                let value = self.builder.value(op::COMPOSITE_INSERT, type_id, &operands);
                self.define(*result_id, value);
            }
            Call {
                result_id,
                callee_name,
                arguments,
                alignment: 0,
            } => self.call(*result_id, callee_name, arguments)?,
            // Only a copy or fill of memory states an alignment.
            Call {
                callee_name,
                arguments,
                alignment,
                ..
            } => self.copy_call(callee_name, arguments, *alignment)?,
            CallPointer {
                result_id,
                pointer,
                arguments,
            } => self.call_pointer(*result_id, *pointer, arguments)?,
            // Phis take their values where the ways into their block start.
            Phi { .. } => {}
            Branch { .. } | CondBranch { .. } | Switch { .. } | Return { .. } | Unreachable => {
                return Err("a block that ends in its middle".to_string());
            }
        }
        Ok(())
    }

    fn select(
        &mut self,
        result_id: usize,
        condition: usize,
        true_value: usize,
        false_value: usize,
    ) -> Result<(), String> {
        let condition_type = self.air_type(condition)?;
        let (_, lanes) = lanes_of(self.module, condition_type).ok_or("a choice by an aggregate")?;
        let condition = self.value(condition)?;
        let (yes, no) = (self.value(true_value)?, self.value(false_value)?);
        let type_id = self.builder.type_of(yes);
        let value = if lanes <= 4 {
            self.builder.value(op::SELECT, type_id, &[condition, yes, no])
        } else {
            self.lanewise(lanes, &[condition, yes, no], |translator, parts| {
                let type_id = translator.builder.type_of(parts[1]);
                Ok(translator
                    .builder
                    .value(op::SELECT, type_id, &[parts[0], parts[1], parts[2]]))
            })?
        };
        self.keep_texture(true_value, result_id);
        self.define(result_id, value);
        Ok(())
    }

    /// The index as a `u32`.
    pub(super) fn index_value(&mut self, index: usize) -> Result<u32, String> {
        let value = self.value(index)?;
        Ok(self.resized(value, 32))
    }

    fn extract_element(&mut self, result_id: usize, vector: usize, index: usize) -> Result<u32, String> {
        let type_index = self.air_type(result_id)?;
        let type_id = self.value_type_of(type_index)?;
        let vector_type = self.air_type(vector)?;
        let (_, lanes) = lanes_of(self.module, vector_type).ok_or("a lane of something else")?;
        let value = self.value(vector)?;
        if lanes == 1 {
            return Ok(value);
        }
        if let Some(index) = self.constant_integer(index) {
            return Ok(self.extract(type_id, value, (index as u32).min(lanes - 1)));
        }
        let index = self.index_value(index)?;
        if lanes <= 4 {
            return Ok(self.builder.value(op::VECTOR_EXTRACT_DYNAMIC, type_id, &[value, index]));
        }
        let holder = self.builder.type_of(value);
        let kept = self.builder.local(holder);
        self.builder.effect(op::STORE, &[kept, value]);
        let pointer_type = self.builder.type_pointer(super::opcodes::storage::FUNCTION, type_id);
        let pointer = self.builder.value(op::ACCESS_CHAIN, pointer_type, &[kept, index]);
        Ok(self.builder.value(op::LOAD, type_id, &[pointer]))
    }

    fn insert_element(&mut self, vector: usize, element: usize, index: usize) -> Result<u32, String> {
        let vector_type = self.air_type(vector)?;
        let (_, lanes) = lanes_of(self.module, vector_type).ok_or("a lane of something else")?;
        let element = self.value(element)?;
        if lanes == 1 {
            return Ok(element);
        }
        let value = self.value(vector)?;
        let type_id = self.builder.type_of(value);
        if let Some(index) = self.constant_integer(index) {
            let index = (index as u32).min(lanes - 1);
            return Ok(self
                .builder
                .value(op::COMPOSITE_INSERT, type_id, &[element, value, index]));
        }
        let index = self.index_value(index)?;
        if lanes <= 4 {
            let operands = [value, element, index];
            return Ok(self.builder.value(op::VECTOR_INSERT_DYNAMIC, type_id, &operands));
        }
        let kept = self.builder.local(type_id);
        self.builder.effect(op::STORE, &[kept, value]);
        let element_type = self.builder.type_of(element);
        let pointer_type = self
            .builder
            .type_pointer(super::opcodes::storage::FUNCTION, element_type);
        let pointer = self.builder.value(op::ACCESS_CHAIN, pointer_type, &[kept, index]);
        self.builder.effect(op::STORE, &[pointer, element]);
        Ok(self.builder.value(op::LOAD, type_id, &[kept]))
    }

    /// The lanes a shuffle mask picks; an `undef` one picks lane 0.
    fn mask_lanes(&self, mask: usize, count: u32) -> Result<Vec<u32>, String> {
        Ok(match self.find_constant(mask) {
            Some(AirConstant::Zero { .. }) => vec![0; count as usize],
            Some(AirConstant::Data { values, .. }) => values.iter().map(|&value| value as u32).collect(),
            Some(AirConstant::Aggregate { elements, .. }) => elements
                .iter()
                .map(|&element| self.constant_integer(element).unwrap_or(0).max(0) as u32)
                .collect(),
            _ => return Err("a shuffle mask that is no constant".to_string()),
        })
    }

    fn shuffle(&mut self, result_id: usize, first: usize, second: usize, mask: usize) -> Result<u32, String> {
        let result_type = self.air_type(result_id)?;
        let AirType::Vector { .. } = self.module.type_at(result_type) else {
            return Err("a shuffle that gives no vector".to_string());
        };
        let (_, count) = lanes_of(self.module, result_type).ok_or("a shuffle into too long a vector")?;
        let first_type = self.air_type(first)?;
        let (number, first_lanes) = lanes_of(self.module, first_type).ok_or("a shuffle of an aggregate")?;
        let picks = self.mask_lanes(mask, count)?;
        let (first, second) = (self.value(first)?, self.value(second)?);
        let type_id = self.value_type_of(result_type)?;
        if (2..=4).contains(&count) && (2..=4).contains(&first_lanes) {
            let mut operands = vec![first, second];
            operands.extend(picks.iter().map(|&pick| pick.min(first_lanes * 2 - 1)));
            return Ok(self.builder.value(op::VECTOR_SHUFFLE, type_id, &operands));
        }
        let scalar = self.number_type(number);
        let parts: Vec<u32> = picks
            .iter()
            .map(|&pick| {
                let (source, lane) = if pick < first_lanes {
                    (first, pick)
                } else {
                    (second, pick - first_lanes)
                };
                match first_lanes {
                    1 => source,
                    _ => self.extract(scalar, source, lane.min(first_lanes - 1)),
                }
            })
            .collect();
        Ok(match count {
            1 => parts[0],
            _ => self.construct(type_id, &parts),
        })
    }
}
