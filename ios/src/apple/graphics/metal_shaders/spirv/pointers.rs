//! What AIR pointers are in SPIR-V, and which memory each one can point into.
//!
//! Device and constant pointers are 64-bit addresses. Thread and threadgroup memory are arrays of
//! 32-bit words ("regions"), and a pointer into them is a 32-bit number: the region above, the
//! byte offset below. The library's constant globals are one more region, marked in a constant
//! pointer by its top bit.
//!
//! Used by `memory`, `instructions` and `translator`. Uses `types`, `constants` and
//! `bitcode_model`.
//!
//! Main parts, in order: `Region` and `PointerState`, the globals' places, `trace_pointers` (which
//! regions each value can point into), and element addresses (`getelementptr`).

use std::collections::{BTreeSet, HashMap, HashSet};

use super::constants::MOST_TABLE_BYTES;
use super::mesh::PAYLOAD_SPACE;
use super::opcodes::{op, storage};
use super::translator::{each_operand, result_of, Translator};
use super::types::{field_offset, size_of, CONSTANT_SPACE, DEVICE_SPACE, GROUP_SPACE, IMAGEBLOCK_SPACE, THREAD_SPACE};
use crate::apple::graphics::metal_shaders::bitcode_model::{
    AirConstant, AirFunction, AirGlobalValue, AirInstruction, AirType,
};

/// Bits of a thread or threadgroup pointer that hold the offset.
pub(super) const OFFSET_BITS: u32 = 22;
const MOST_REGIONS: usize = 1 << (32 - OFFSET_BITS);
/// Set in a constant pointer that points into the library's own constant tables.
pub(super) const TABLE_TAG: u64 = 1 << 63;
/// In a set of regions: the constant tables.
pub(super) const TABLE_REGION: u16 = u16::MAX;
/// In a set of regions: device or constant memory at a real address.
pub(super) const PHYSICAL_REGION: u16 = u16::MAX - 1;
const CAST_INTEGER_TO_POINTER: u64 = 10;

/// One array of words that pointers can point into.
#[derive(Clone, Copy, Debug)]
pub(super) struct Region {
    pub space: u32,
    /// The storage class of its variable.
    pub class: u32,
    pub variable: u32,
}

/// The regions, the globals' places and what each value can point into.
#[derive(Default)]
pub(super) struct PointerState {
    pub regions: Vec<Region>,
    /// The place of each global by value id: its region and byte offset.
    places: HashMap<usize, (u16, u64)>,
    /// The regions each value can point into.
    origins: HashMap<usize, BTreeSet<u16>>,
    /// The regions whose addresses are kept in memory or passed where they cannot be followed.
    escaped: BTreeSet<u16>,
    /// The regions of allocas, by the alloca's result.
    pub allocas: HashMap<usize, u16>,
    /// The initial contents of the constant tables.
    table: Vec<u8>,
    table_variable: u32,
    table_words: u32,
}

impl PointerState {
    /// Forgets what belongs to one function.
    pub fn leave_function(&mut self) {
        self.origins.clear();
        self.escaped.clear();
        self.allocas.clear();
    }

    pub fn set_origin(&mut self, value_id: usize, region: u16) {
        self.origins.entry(value_id).or_default().insert(region);
    }
}

impl Translator<'_> {
    /// Adds a region of `words` words; its variable is private unless it is threadgroup memory.
    pub(super) fn add_region(&mut self, space: u32, words: u32) -> Result<u16, String> {
        let length = self.builder.constant_u32(words.max(1));
        self.add_region_of_length(space, length)
    }

    pub(super) fn add_region_of_length(&mut self, space: u32, length: u32) -> Result<u16, String> {
        if self.pointers.regions.len() >= MOST_REGIONS - 2 {
            return Err("the shader has more separate variables than can be told apart".to_string());
        }
        let word = self.builder.type_u32();
        let array = self.builder.type_array_of_length(word, length);
        let class = match space {
            GROUP_SPACE => storage::WORKGROUP,
            PAYLOAD_SPACE => storage::TASK_PAYLOAD,
            _ => storage::PRIVATE,
        };
        let variable = self.builder.global(class, array, None);
        self.pointers.regions.push(Region { space, class, variable });
        Ok((self.pointers.regions.len() - 1) as u16)
    }

    /// Gives every global that the given functions name its place.
    pub(super) fn place_globals(&mut self, functions: &[&AirFunction]) -> Result<(), String> {
        let module = self.module;
        let mut named: HashSet<usize> = HashSet::new();
        for function in functions {
            let mut pending: Vec<usize> = Vec::new();
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                each_operand(instruction, |value| pending.push(value));
            }
            let mut seen = HashSet::new();
            while let Some(value) = pending.pop() {
                if !seen.insert(value) {
                    continue;
                }
                if let Some(AirGlobalValue::Global(_)) = module.global_values.get(value) {
                    named.insert(value);
                    if let Some(AirGlobalValue::Global(index)) = module.global_values.get(value) {
                        pending.extend(module.globals[*index].initializer);
                    }
                    continue;
                }
                match function.local_constants.get(&value).or_else(|| module.constant(value)) {
                    Some(AirConstant::Aggregate { elements, .. }) => pending.extend(elements),
                    Some(AirConstant::GetElementPtr { base, indices, .. }) => {
                        pending.push(*base);
                        pending.extend(indices);
                    }
                    Some(AirConstant::Cast { operand, .. }) => pending.push(*operand),
                    _ => {}
                }
            }
        }
        let mut named: Vec<usize> = named.into_iter().collect();
        named.sort_unstable();
        let mut in_table = Vec::new();
        let (mut shared, mut shared_places) = (0u64, Vec::new());
        for value_id in named {
            if self.textures.fixed_sampler_of.contains_key(&value_id) {
                continue;
            }
            let Some(AirGlobalValue::Global(index)) = module.global_values.get(value_id) else {
                continue;
            };
            let global = &module.globals[*index];
            let bytes = size_of(module, global.value_type).max(1);
            if bytes > MOST_TABLE_BYTES {
                return Err("a global is too large".to_string());
            }
            let place = |end: &mut u64| {
                let start = end.div_ceil(16) * 16;
                *end = start + bytes;
                start
            };
            match global.address_space {
                GROUP_SPACE => shared_places.push((value_id, place(&mut shared))),
                THREAD_SPACE => {
                    let region = self.add_region(THREAD_SPACE, words_for(bytes)?)?;
                    self.pointers.places.insert(value_id, (region, 0));
                }
                _ => {
                    let mut end = self.pointers.table.len() as u64;
                    let start = place(&mut end);
                    if end > MOST_TABLE_BYTES {
                        return Err("the shader's constant tables are too large".to_string());
                    }
                    self.pointers.table.resize(end as usize, 0);
                    self.pointers.places.insert(value_id, (TABLE_REGION, start));
                    in_table.push((value_id, start, global.initializer));
                }
            }
        }
        if !shared_places.is_empty() {
            let region = self.add_region(GROUP_SPACE, words_for(shared)?)?;
            for (value_id, start) in shared_places {
                self.pointers.places.insert(value_id, (region, start));
            }
        }
        if !in_table.is_empty() {
            self.fill_tables(&in_table)?;
        }
        Ok(())
    }

    /// Declares the constant tables with their contents.
    fn fill_tables(&mut self, globals: &[(usize, u64, Option<usize>)]) -> Result<(), String> {
        let mut bytes = std::mem::take(&mut self.pointers.table);
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        for &(value_id, start, initializer) in globals {
            if let Some(given) = self.function_constant_bytes(value_id)? {
                for (index, byte) in given.iter().enumerate() {
                    if let Some(place) = bytes.get_mut(start as usize + index) {
                        *place = *byte;
                    }
                }
            } else if let Some(initializer) = initializer {
                self.constant_bytes(initializer, start, &mut bytes, 0);
            }
        }
        let words: Vec<u32> = bytes
            .chunks_exact(4)
            .map(|chunk| {
                let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                self.builder.constant_u32(value)
            })
            .collect();
        let word = self.builder.type_u32();
        let array = self.builder.type_array(word, words.len() as u32);
        // An instruction holds at most 65535 words; longer tables start as zeros and are written.
        let initializer = (words.len() < 60_000).then(|| self.builder.constant_composite(array, &words));
        if initializer.is_none() {
            return Err("the shader's constant tables are too large".to_string());
        }
        self.pointers.table_variable = self.builder.global(storage::PRIVATE, array, initializer);
        self.pointers.table_words = words.len() as u32;
        Ok(())
    }

    pub(super) fn table_variable(&self) -> u32 {
        self.pointers.table_variable
    }

    /// The pointer to a global, as a number.
    pub(super) fn global_address(&self, value_id: usize) -> Option<u64> {
        let &(region, offset) = self.pointers.places.get(&value_id)?;
        Some(match region {
            TABLE_REGION => TABLE_TAG | offset,
            _ => (u64::from(region) << OFFSET_BITS) | offset,
        })
    }

    /// The type of a global's value when it is used as a pointer, which no table lists.
    pub(super) fn global_pointer_type(&self, value_id: usize) -> Option<usize> {
        let space = match self.module.global_values.get(value_id)? {
            AirGlobalValue::Global(index) => self.module.globals[*index].address_space,
            AirGlobalValue::Function(_) => THREAD_SPACE,
            _ => return None,
        };
        self.module.types.iter().position(
            |candidate| matches!(candidate, AirType::Pointer { address_space, .. } if *address_space == space),
        )
    }

    /// The SPIR-V value of a pointer to a global.
    pub(super) fn global_pointer(&mut self, value_id: usize, index: usize) -> Result<u32, String> {
        if let Some(&number) = self.textures.fixed_sampler_of.get(&value_id) {
            return Ok(self.fixed_sampler_handle(number));
        }
        let address = self
            .global_address(value_id)
            .ok_or_else(|| format!("global {index} has no place"))?;
        Ok(match self.module.globals[index].address_space {
            GROUP_SPACE | THREAD_SPACE => self.builder.constant_u32(address as u32),
            _ => self.builder.constant_u64(address),
        })
    }

    /// Follows which regions every pointer of the current function can point into.
    pub(super) fn trace_pointers(&mut self) -> Result<(), String> {
        let function = self.function;
        let module = self.module;
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let AirInstruction::Alloca {
                result_id,
                element_type,
                count,
            } = instruction
            {
                let count = self
                    .constant_integer(*count)
                    .ok_or("an array whose length is chosen as it runs")?;
                let bytes = size_of(module, *element_type).saturating_mul(count.max(1) as u64);
                if bytes > MOST_TABLE_BYTES {
                    return Err("a local array is too large".to_string());
                }
                let region = self.add_region(THREAD_SPACE, words_for(bytes)?)?;
                self.pointers.allocas.insert(*result_id, region);
                self.pointers.set_origin(*result_id, region);
            }
        }
        let mut changed = true;
        let mut rounds = 0;
        while changed {
            changed = false;
            rounds += 1;
            if rounds > 64 {
                return Err("the shader's pointers cannot be followed".to_string());
            }
            for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
                changed |= self.trace_one(instruction);
            }
        }
        Ok(())
    }

    /// The regions a value is already known to point into.
    fn origins(&self, value_id: usize) -> BTreeSet<u16> {
        if let Some(known) = self.pointers.origins.get(&value_id) {
            return known.clone();
        }
        if let Some(&(region, _)) = self.pointers.places.get(&value_id) {
            return BTreeSet::from([region]);
        }
        match self.find_constant(value_id) {
            Some(AirConstant::GetElementPtr { base, .. }) => self.origins(*base),
            Some(AirConstant::Cast { operand, .. }) => self.origins(*operand),
            _ => BTreeSet::new(),
        }
    }

    /// One instruction's part in following pointers; answers whether something new was learnt.
    fn trace_one(&mut self, instruction: &AirInstruction) -> bool {
        use AirInstruction::*;
        let mut found = BTreeSet::new();
        match instruction {
            Store { value, .. } => {
                let stored = self.origins(*value);
                return extend(&mut self.pointers.escaped, stored);
            }
            Load { .. } => found = self.pointers.escaped.clone(),
            Cast { opcode, operand, .. } => {
                if *opcode == CAST_INTEGER_TO_POINTER {
                    found = self.pointers.escaped.clone();
                }
                found.extend(self.origins(*operand));
            }
            Call { arguments, .. } | CallPointer { arguments, .. } => {
                for &argument in arguments {
                    found.extend(self.origins(argument));
                }
                let mut grew = extend(&mut self.pointers.escaped, found.clone());
                found.extend(self.pointers.escaped.iter().copied());
                if let Some(result) = result_of(instruction) {
                    grew |= extend(self.pointers.origins.entry(result).or_default(), found);
                }
                return grew;
            }
            Alloca { .. } => return false,
            Select {
                true_value,
                false_value,
                ..
            } => {
                found = self.origins(*true_value);
                found.extend(self.origins(*false_value));
            }
            GetElementPtr { base, .. } => found = self.origins(*base),
            other => each_operand(other, |value| found.extend(self.origins(value))),
        }
        match result_of(instruction) {
            Some(result) if !found.is_empty() => extend(self.pointers.origins.entry(result).or_default(), found),
            _ => false,
        }
    }

    /// The regions a pointer of the given address space may point into when it is read or written.
    pub(super) fn regions_of(&self, value_id: usize, space: u32) -> Vec<u16> {
        let known = self.origins(value_id);
        if space == DEVICE_SPACE || space == IMAGEBLOCK_SPACE {
            return vec![PHYSICAL_REGION];
        }
        if space == CONSTANT_SPACE {
            let table = known.contains(&TABLE_REGION);
            let physical = known.contains(&PHYSICAL_REGION) || !table;
            let mut found = Vec::new();
            if table {
                found.push(TABLE_REGION);
            }
            if physical {
                found.push(PHYSICAL_REGION);
            }
            return found;
        }
        let fits = |region: &u16| {
            self.pointers
                .regions
                .get(usize::from(*region))
                .is_some_and(|region| region.space == space)
        };
        let found: Vec<u16> = known.iter().copied().filter(fits).collect();
        if !found.is_empty() {
            return found;
        }
        (0..self.pointers.regions.len() as u16).filter(fits).collect()
    }

    /// The bytes an element address adds, when every index is a constant.
    pub(super) fn constant_offset(&self, source_type: Option<usize>, base: usize, indices: &[usize]) -> Option<u64> {
        let module = self.module;
        let mut current = source_type.or_else(|| self.pointee(base))?;
        let mut offset = 0u64;
        for (position, &index) in indices.iter().enumerate() {
            let number = self.constant_integer(index)?;
            if position == 0 {
                offset = offset.wrapping_add((number as u64).wrapping_mul(size_of(module, current)));
                continue;
            }
            let (step, inner) = member_of(module.type_at(current), module, current, number)?;
            offset = offset.wrapping_add(step);
            current = inner;
        }
        Some(offset)
    }

    /// What a typed pointer value points at.
    fn pointee(&self, value_id: usize) -> Option<usize> {
        match self.module.type_at(self.air_type(value_id).ok()?) {
            AirType::Pointer { pointee, .. } => *pointee,
            _ => None,
        }
    }

    /// The pointer that `getelementptr` gives.
    pub(super) fn element_address(
        &mut self,
        source_type: Option<usize>,
        base: usize,
        indices: &[usize],
    ) -> Result<u32, String> {
        let module = self.module;
        let mut current = source_type
            .or_else(|| self.pointee(base))
            .ok_or("an element address without a type")?;
        let pointer = self.value(base)?;
        let kind = self.builder.type_of(pointer);
        let mut fixed = 0u64;
        let mut moved = pointer;
        for (position, &index) in indices.iter().enumerate() {
            let known = self.constant_integer(index);
            let stride = if position == 0 {
                size_of(module, current)
            } else {
                match module.type_at(current) {
                    AirType::Struct { fields, .. } => {
                        let member = known.ok_or("a member chosen as it runs")? as usize;
                        fixed = fixed.wrapping_add(field_offset(module, current, member));
                        current = *fields.get(member).ok_or("a member out of range")?;
                        continue;
                    }
                    AirType::Array { element, .. } | AirType::Vector { element, .. } => {
                        current = *element;
                        size_of(module, current)
                    }
                    _ => return Err("an element address into something without elements".to_string()),
                }
            };
            match known {
                Some(number) => fixed = fixed.wrapping_add((number as u64).wrapping_mul(stride)),
                None => {
                    let type_index = self.air_type(index)?;
                    let value = self.value(index)?;
                    let width = self.builder.width_of(kind);
                    let wide = self.signed_to(value, type_index, width)?;
                    let factor = self.builder.constant_number(kind, stride);
                    let step = self.builder.value(op::INTEGER_MUL, kind, &[wide, factor]);
                    moved = self.builder.value(op::INTEGER_ADD, kind, &[moved, step]);
                }
            }
        }
        if fixed != 0 {
            let amount = self.builder.constant_number(kind, fixed);
            moved = self.builder.value(op::INTEGER_ADD, kind, &[moved, amount]);
        }
        Ok(moved)
    }
}

/// Adds the new regions; answers whether there were any.
fn extend(set: &mut BTreeSet<u16>, more: BTreeSet<u16>) -> bool {
    let before = set.len();
    set.extend(more);
    set.len() != before
}

fn words_for(bytes: u64) -> Result<u32, String> {
    let words = bytes.div_ceil(4).max(1);
    if words * 4 >= 1 << OFFSET_BITS {
        return Err("a variable is too large to point into".to_string());
    }
    Ok(words as u32)
}

/// The offset and type of one member or element.
fn member_of(
    kind: &AirType,
    module: &crate::apple::graphics::metal_shaders::bitcode_model::AirModule,
    type_index: usize,
    number: i64,
) -> Option<(u64, usize)> {
    match kind {
        AirType::Struct { fields, .. } => {
            let member = usize::try_from(number).ok()?;
            Some((field_offset(module, type_index, member), *fields.get(member)?))
        }
        AirType::Array { element, .. } | AirType::Vector { element, .. } => {
            Some(((number as u64).wrapping_mul(size_of(module, *element)), *element))
        }
        _ => None,
    }
}
