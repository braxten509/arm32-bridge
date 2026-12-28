//! Metal's `simdgroup_matrix` of 8 by 8: loaded, stored, filled and multiplied by each thread.
//!
//! Used by `calls`. Uses `memory`, `operators` and `translator`. A matrix is its 64 elements,
//! column after column, which every thread holds whole, so no thread has to talk to another.
//!
//! Main parts, in order: `matrix`, then loading and storing, then the product.

use super::memory::Place;
use super::opcodes::op;
use super::translator::Translator;
use super::types::{lanes_of, Number};

const SIDE: u32 = 8;
const ELEMENTS: u32 = SIDE * SIDE;

impl Translator<'_> {
    /// `air.simdgroup_matrix_8x8_<operation>`.
    pub(super) fn matrix(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        if name.contains("_load") {
            let (Some(result), [pointer, _, strides, origin]) = (result, arguments) else {
                return Err(format!("'{name}' has unknown arguments"));
            };
            let type_index = self.air_type(result)?;
            let (number, _) = lanes_of(self.module, type_index).ok_or("a matrix of aggregates")?;
            let value = self.load_matrix(*pointer, number, *strides, *origin)?;
            self.define(result, value);
        } else if name.contains("_store") {
            let [value, pointer, _, strides, origin] = arguments else {
                return Err(format!("'{name}' has unknown arguments"));
            };
            self.store_matrix(*value, *pointer, *strides, *origin)?;
        } else if name.contains("_multiply") {
            let (Some(result), [left, right, rest @ ..]) = (result, arguments) else {
                return Err(format!("'{name}' has unknown arguments"));
            };
            let value = self.multiply_matrices(*left, *right, rest.first().copied())?;
            self.define(result, value);
        } else if name.contains("_init_filled") {
            let (Some(result), Some(&filled)) = (result, arguments.first()) else {
                return Ok(());
            };
            let filled = self.value(filled)?;
            let type_index = self.air_type(result)?;
            let type_id = self.value_type_of(type_index)?;
            let parts = vec![filled; ELEMENTS as usize];
            let value = self.construct(type_id, &parts);
            self.define(result, value);
        } else {
            return Err(format!("'{name}' is not supported"));
        }
        Ok(())
    }

    /// The byte offset of every element from the pointer, in matrix order.
    fn element_offsets(&mut self, number: Number, strides: usize, origin: usize) -> Result<Vec<u32>, String> {
        let word = self.builder.type_u32();
        let mut pair = |value_id: usize| -> Result<(u32, u32), String> {
            let value = self.value(value_id)?;
            let scalar = self.builder.scalar_of(self.builder.type_of(value));
            let first = self.extract(scalar, value, 0);
            let second = self.extract(scalar, value, 1);
            Ok((self.resized(first, 32), self.resized(second, 32)))
        };
        let (along, down) = pair(strides)?;
        let (left, top) = pair(origin)?;
        let bytes = self.builder.constant_u32(number.bytes() as u32);
        Ok((0..ELEMENTS)
            .map(|element| {
                let column = self.builder.constant_u32(element / SIDE);
                let row = self.builder.constant_u32(element % SIDE);
                let column = self.builder.value(op::INTEGER_ADD, word, &[left, column]);
                let row = self.builder.value(op::INTEGER_ADD, word, &[top, row]);
                let column = self.builder.value(op::INTEGER_MUL, word, &[column, along]);
                let row = self.builder.value(op::INTEGER_MUL, word, &[row, down]);
                let place = self.builder.value(op::INTEGER_ADD, word, &[column, row]);
                self.builder.value(op::INTEGER_MUL, word, &[place, bytes])
            })
            .collect())
    }

    fn load_matrix(&mut self, pointer: usize, number: Number, strides: usize, origin: usize) -> Result<u32, String> {
        let offsets = self.element_offsets(number, strides, origin)?;
        let type_id = self.lanes_type(number, ELEMENTS);
        let loaded = self.access(pointer, Some(type_id), &mut |translator, place: Place| {
            let mut parts = Vec::with_capacity(offsets.len());
            for &offset in &offsets {
                let at = translator.moved(place, offset);
                parts.push(translator.load_number(at, number, false)?);
            }
            Ok(Some(translator.construct(type_id, &parts)))
        })?;
        loaded.ok_or_else(|| "a load without a value".to_string())
    }

    fn matrix_elements(&mut self, value_id: usize) -> Result<(Number, Vec<u32>), String> {
        let type_index = self.air_type(value_id)?;
        let (number, _) = lanes_of(self.module, type_index).ok_or("a matrix of aggregates")?;
        let value = self.value(value_id)?;
        let scalar = self.number_type(number);
        let parts = (0..ELEMENTS)
            .map(|element| self.extract(scalar, value, element))
            .collect();
        Ok((number, parts))
    }

    fn store_matrix(&mut self, value: usize, pointer: usize, strides: usize, origin: usize) -> Result<(), String> {
        let (number, parts) = self.matrix_elements(value)?;
        let offsets = self.element_offsets(number, strides, origin)?;
        self.writes_buffers |= self.space_of(pointer)? == super::types::DEVICE_SPACE;
        self.access(pointer, None, &mut |translator, place: Place| {
            for (&offset, &part) in offsets.iter().zip(&parts) {
                let at = translator.moved(place, offset);
                translator.store_number(at, number, part, false)?;
            }
            Ok(None)
        })?;
        Ok(())
    }

    /// `left * right`, plus `added` when given.
    fn multiply_matrices(&mut self, left: usize, right: usize, added: Option<usize>) -> Result<u32, String> {
        let (number, left) = self.matrix_elements(left)?;
        let (_, right) = self.matrix_elements(right)?;
        let added = match added {
            Some(added) => Some(self.matrix_elements(added)?.1),
            None => None,
        };
        let scalar = self.number_type(number);
        let (multiply, add) = match number.is_float() {
            true => (op::FLOAT_MUL, op::FLOAT_ADD),
            false => (op::INTEGER_MUL, op::INTEGER_ADD),
        };
        let parts: Vec<u32> = (0..ELEMENTS)
            .map(|element| {
                let (column, row) = (element / SIDE, element % SIDE);
                let mut sum = added.as_ref().map(|added| added[element as usize]);
                for inner in 0..SIDE {
                    let first = left[(inner * SIDE + row) as usize];
                    let second = right[(column * SIDE + inner) as usize];
                    let product = self.builder.value(multiply, scalar, &[first, second]);
                    let next = match sum {
                        Some(sum) => self.builder.value(add, scalar, &[sum, product]),
                        None => product,
                    };
                    sum = Some(self.rounded(next, number));
                }
                sum.unwrap_or_default()
            })
            .collect();
        let type_id = self.lanes_type(number, ELEMENTS);
        Ok(self.construct(type_id, &parts))
    }
}
