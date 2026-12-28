//! Reading and writing memory through AIR pointers, at Metal's byte offsets.
//!
//! Used by `instructions` for `load` and `store`, by `calls` for memory copies and by `atomics`
//! for the word an operation works on. Uses `pointers`, `types`, `constants` and `module_builder`.
//!
//! Main parts, in order: `Place` (one memory and an offset in it), picking the place behind a
//! pointer, loading a value, storing one, single numbers, and copies. The words and bytes
//! themselves are in `memory_words`.

use super::opcodes::{capability, op, storage};
use super::pointers::{OFFSET_BITS, PHYSICAL_REGION, TABLE_REGION};
use super::translator::Translator;
use super::types::{align_of, few_parts, lanes_of, members, Number, DEVICE_SPACE, IMAGEBLOCK_SPACE};
use super::SpirvNeeds;
use crate::apple::graphics::metal_shaders::bitcode_model::AirType;

/// Longest copy written out access by access; longer ones become a loop.
const MOST_UNROLLED: u64 = 64;
pub(super) const SCOPE_DEVICE: u32 = 1;
pub(super) const SCOPE_WORKGROUP: u32 = 2;

/// How a load or store is made.
#[derive(Clone, Copy)]
struct Accessing {
    /// Bytes the address is known to be a multiple of; 0 for as its type asks.
    alignment: u64,
    volatile: bool,
}

impl Accessing {
    /// The same access of an aggregate, whose members need the aggregate's alignment spelled out.
    fn of_aggregate(self, natural: u64) -> Self {
        let alignment = match self.alignment {
            0 => natural,
            given => given,
        };
        Self { alignment, ..self }
    }

    /// The same access `offset` bytes further on.
    fn further(self, offset: u64) -> Self {
        let alignment = match (self.alignment, offset) {
            (0, _) | (_, 0) => self.alignment,
            (known, offset) => known.min(1 << offset.trailing_zeros()),
        };
        Self { alignment, ..self }
    }

    /// Whether a number of `bytes` may be reached in one go: words are the most ever asked for.
    fn takes(self, bytes: u64) -> bool {
        self.alignment == 0 || self.alignment >= bytes.min(4)
    }

    /// The bytes of each piece a number is put together from when it may not.
    fn piece(self) -> u64 {
        match self.alignment {
            2 | 6 => 2,
            _ => 1,
        }
    }
}

/// The bytes of a number that are read or written; a thread pointer's high half is not.
fn bytes_in_memory(number: Number) -> u64 {
    match number {
        Number::Pointer(space) if Number::Pointer(space).bits() == 32 => 4,
        other => other.bytes(),
    }
}

/// What is done with the memory behind a pointer.
pub(super) type Access<'a> = dyn FnMut(&mut Translator<'_>, Place) -> Result<Option<u32>, String> + 'a;

/// A memory and where in it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Place {
    /// A 64-bit address.
    Physical(u32),
    /// A region's array of words and a 32-bit byte offset, in the storage class of its variable.
    Words { variable: u32, offset: u32, class: u32 },
}

impl Translator<'_> {
    /// The address space of a pointer value.
    pub(super) fn space_of(&self, pointer_id: usize) -> Result<u32, String> {
        match self.module.type_at(self.air_type(pointer_id)?) {
            AirType::Pointer { address_space, .. } => Ok(*address_space),
            _ => Ok(DEVICE_SPACE),
        }
    }

    /// Runs `access` on the memory behind a pointer. A pointer that can reach several memories is
    /// told apart as the shader runs; `result` is the type each arm then gives.
    pub(super) fn access(
        &mut self,
        pointer_id: usize,
        result: Option<u32>,
        access: &mut Access<'_>,
    ) -> Result<Option<u32>, String> {
        let space = self.space_of(pointer_id)?;
        let address = self.value(pointer_id)?;
        let regions = self.regions_of(pointer_id, space);
        if regions.is_empty() {
            return Err("a pointer into nothing".to_string());
        }
        self.access_regions(address, &regions, result, access)
    }

    fn access_regions(
        &mut self,
        address: u32,
        regions: &[u16],
        result: Option<u32>,
        access: &mut Access<'_>,
    ) -> Result<Option<u32>, String> {
        let (first, rest) = (regions[0], &regions[1..]);
        if rest.is_empty() {
            let place = self.place_in(address, first)?;
            return access(self, place);
        }
        // Which of them it is: constant tables are marked by the top bit, regions by their number.
        let boolean = self.builder.type_bool();
        let word = self.builder.type_u32();
        let condition = if first == TABLE_REGION {
            let wide = self.builder.type_of(address);
            let shift = self.builder.constant_u32(63);
            let top = self.builder.value(op::SHIFT_RIGHT_LOGICAL, wide, &[address, shift]);
            let zero = self.builder.constant_u64(0);
            self.builder.value(op::INTEGER_NOT_EQUAL, boolean, &[top, zero])
        } else {
            let address = self.low_word(address);
            let shift = self.builder.constant_u32(OFFSET_BITS);
            let region = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[address, shift]);
            let wanted = self.builder.constant_u32(u32::from(first));
            self.builder.value(op::INTEGER_EQUAL, boolean, &[region, wanted])
        };
        match result {
            Some(type_id) => {
                // Both arms need the closure in turn, so the second is made by recursion.
                let (yes, no, merge) = (self.builder.id(), self.builder.id(), self.builder.id());
                self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
                self.builder.terminate(op::BRANCH_CONDITIONAL, &[condition, yes, no]);
                self.builder.label(yes);
                let place = self.place_in(address, first)?;
                let one = access(self, place)?.ok_or("an access without a value")?;
                let one_from = self.builder.current_label();
                self.builder.branch(merge);
                self.builder.label(no);
                let other = self
                    .access_regions(address, rest, result, access)?
                    .ok_or("an access without a value")?;
                let other_from = self.builder.current_label();
                self.builder.branch(merge);
                self.builder.label(merge);
                Ok(Some(self.builder.value(
                    op::PHI,
                    type_id,
                    &[one, one_from, other, other_from],
                )))
            }
            None => {
                let (yes, no, merge) = (self.builder.id(), self.builder.id(), self.builder.id());
                self.builder.effect(op::SELECTION_MERGE, &[merge, 0]);
                self.builder.terminate(op::BRANCH_CONDITIONAL, &[condition, yes, no]);
                self.builder.label(yes);
                let place = self.place_in(address, first)?;
                access(self, place)?;
                self.builder.branch(merge);
                self.builder.label(no);
                self.access_regions(address, rest, result, access)?;
                self.builder.branch(merge);
                self.builder.label(merge);
                Ok(None)
            }
        }
    }

    /// The region number and offset of a pointer, which a 64-bit one keeps in its low half.
    fn low_word(&mut self, address: u32) -> u32 {
        match self.builder.width_of(self.builder.type_of(address)) {
            32 => address,
            _ => {
                let word = self.builder.type_u32();
                self.builder.value(op::UNSIGNED_CONVERT, word, &[address])
            }
        }
    }

    fn place_in(&mut self, address: u32, region: u16) -> Result<Place, String> {
        let word = self.builder.type_u32();
        Ok(match region {
            PHYSICAL_REGION => Place::Physical(address),
            TABLE_REGION => {
                let offset = self.low_word(address);
                Place::Words {
                    variable: self.table_variable(),
                    offset,
                    class: storage::PRIVATE,
                }
            }
            number => {
                let region = *self
                    .pointers
                    .regions
                    .get(usize::from(number))
                    .ok_or("a pointer into a region that is not there")?;
                let mask = self.builder.constant_u32((1 << OFFSET_BITS) - 1);
                let low = self.low_word(address);
                let offset = self.builder.value(op::BITWISE_AND, word, &[low, mask]);
                Place::Words {
                    variable: region.variable,
                    offset,
                    class: region.class,
                }
            }
        })
    }

    /// The place `bytes` further on.
    pub(super) fn advanced(&mut self, place: Place, bytes: u64) -> Place {
        if bytes == 0 {
            return place;
        }
        match place {
            Place::Physical(address) => {
                let wide = self.builder.type_of(address);
                let amount = self.builder.constant_u64(bytes);
                Place::Physical(self.builder.value(op::INTEGER_ADD, wide, &[address, amount]))
            }
            Place::Words {
                variable,
                offset,
                class,
            } => {
                let word = self.builder.type_u32();
                let amount = self.builder.constant_u32(bytes as u32);
                Place::Words {
                    variable,
                    offset: self.builder.value(op::INTEGER_ADD, word, &[offset, amount]),
                    class,
                }
            }
        }
    }

    pub(super) fn load(&mut self, pointer_id: usize, type_index: usize, volatile: bool) -> Result<u32, String> {
        let how = Accessing { alignment: 0, volatile };
        self.load_how(pointer_id, type_index, how)
    }

    /// A load whose address is only known to be a multiple of `alignment` bytes (0: as the type).
    pub(super) fn load_aligned(&mut self, pointer_id: usize, type_index: usize, alignment: u32) -> Result<u32, String> {
        let how = Accessing {
            alignment: u64::from(alignment),
            volatile: false,
        };
        self.load_how(pointer_id, type_index, how)
    }

    fn load_how(&mut self, pointer_id: usize, type_index: usize, how: Accessing) -> Result<u32, String> {
        let type_id = self.value_type_of(type_index)?;
        let loaded = self.access(pointer_id, Some(type_id), &mut |translator, place| {
            translator.load_at(place, type_index, how).map(Some)
        })?;
        loaded.ok_or_else(|| "a load without a value".to_string())
    }

    pub(super) fn store(
        &mut self,
        pointer_id: usize,
        type_index: usize,
        value: u32,
        volatile: bool,
    ) -> Result<(), String> {
        let how = Accessing { alignment: 0, volatile };
        self.store_how(pointer_id, type_index, value, how)
    }

    /// A store whose address is only known to be a multiple of `alignment` bytes (0: as the type).
    pub(super) fn store_aligned(
        &mut self,
        pointer_id: usize,
        type_index: usize,
        value: u32,
        alignment: u32,
    ) -> Result<(), String> {
        let how = Accessing {
            alignment: u64::from(alignment),
            volatile: false,
        };
        self.store_how(pointer_id, type_index, value, how)
    }

    fn store_how(&mut self, pointer_id: usize, type_index: usize, value: u32, how: Accessing) -> Result<(), String> {
        if matches!(self.space_of(pointer_id)?, DEVICE_SPACE | IMAGEBLOCK_SPACE) {
            self.writes_buffers = true;
        }
        self.access(pointer_id, None, &mut |translator, place| {
            translator.store_at(place, type_index, value, how)?;
            Ok(None)
        })?;
        Ok(())
    }

    /// Whether lanes of this kind are loaded from real memory as they are.
    fn stored_directly(&self, number: Number) -> bool {
        match number {
            Number::Float | Number::Whole(32) => true,
            Number::Half => self.options.float16 && self.options.storage16,
            Number::Whole(16) => self.options.int16 && self.options.storage16,
            _ => false,
        }
    }

    fn load_at(&mut self, place: Place, type_index: usize, how: Accessing) -> Result<u32, String> {
        let module = self.module;
        match module.type_at(type_index) {
            AirType::Struct { .. } | AirType::Array { .. } => {
                if !few_parts(module, type_index) {
                    return Err("an aggregate loaded whole is too large".to_string());
                }
                let type_id = self.value_type_of(type_index)?;
                let parts = members(module, type_index).ok_or("an aggregate without members")?;
                if parts.is_empty() {
                    return Ok(self.zero(type_id));
                }
                let how = how.of_aggregate(align_of(module, type_index));
                let mut values = Vec::with_capacity(parts.len());
                for (member, offset) in parts {
                    let at = self.advanced(place, offset);
                    values.push(self.load_at(at, member, how.further(offset))?);
                }
                Ok(self.construct(type_id, &values))
            }
            _ => {
                let (number, count) = lanes_of(module, type_index).ok_or("a load of an unknown kind")?;
                if count == 1 {
                    return self.load_part(place, number, how);
                }
                if let (Place::Physical(address), true, 2..=4) = (place, self.stored_directly(number), count) {
                    if how.takes(number.bytes()) {
                        self.note_storage(number.bytes());
                        let type_id = self.lanes_type(number, count);
                        return Ok(self.load_typed(address, type_id, number.bytes() as u32, how.volatile));
                    }
                }
                let mut values = Vec::with_capacity(count as usize);
                for lane in 0..u64::from(count) {
                    let at = self.advanced(place, lane * number.bytes());
                    values.push(self.load_part(at, number, how.further(lane * number.bytes()))?);
                }
                let type_id = self.lanes_type(number, count);
                Ok(self.construct(type_id, &values))
            }
        }
    }

    fn store_at(&mut self, place: Place, type_index: usize, value: u32, how: Accessing) -> Result<(), String> {
        let module = self.module;
        match module.type_at(type_index) {
            AirType::Struct { .. } | AirType::Array { .. } => {
                if !few_parts(module, type_index) {
                    return Err("an aggregate stored whole is too large".to_string());
                }
                let parts = members(module, type_index).ok_or("an aggregate without members")?;
                let how = how.of_aggregate(align_of(module, type_index));
                for (index, (member, offset)) in parts.into_iter().enumerate() {
                    let type_id = self.value_type_of(member)?;
                    let part = self.extract(type_id, value, index as u32);
                    let at = self.advanced(place, offset);
                    self.store_at(at, member, part, how.further(offset))?;
                }
            }
            _ => {
                let (number, count) = lanes_of(module, type_index).ok_or("a store of an unknown kind")?;
                if count == 1 {
                    return self.store_part_of(place, number, value, how);
                }
                if let (Place::Physical(address), true, 2..=4) = (place, self.stored_directly(number), count) {
                    if how.takes(number.bytes()) {
                        self.note_storage(number.bytes());
                        self.store_typed(address, value, number.bytes() as u32, how.volatile);
                        return Ok(());
                    }
                }
                let scalar = self.number_type(number);
                for lane in 0..count {
                    let part = self.extract(scalar, value, lane);
                    let offset = u64::from(lane) * number.bytes();
                    let at = self.advanced(place, offset);
                    self.store_part_of(at, number, part, how.further(offset))?;
                }
            }
        }
        Ok(())
    }

    /// One number of a larger access, whole where its alignment allows, else put together.
    fn load_part(&mut self, place: Place, number: Number, how: Accessing) -> Result<u32, String> {
        let bytes = bytes_in_memory(number);
        if how.takes(bytes) {
            return self.load_number(place, number, how.volatile);
        }
        let raw = self.load_pieces(place, bytes, how.piece(), how.volatile);
        Ok(self.number_from_bits(number, raw))
    }

    fn store_part_of(&mut self, place: Place, number: Number, value: u32, how: Accessing) -> Result<(), String> {
        let bytes = bytes_in_memory(number);
        if how.takes(bytes) {
            return self.store_number(place, number, value, how.volatile);
        }
        let raw = self.bits_of_number(number, value);
        self.store_pieces(place, bytes, how.piece(), raw, how.volatile);
        Ok(())
    }

    pub(super) fn note_storage(&mut self, bytes: u64) {
        match bytes {
            1 => {
                self.builder.capability(capability::STORAGE_BUFFER_8_BIT);
                self.needs.insert(SpirvNeeds::STORAGE_8);
            }
            2 => {
                self.builder.capability(capability::STORAGE_BUFFER_16_BIT);
                self.needs.insert(SpirvNeeds::STORAGE_16);
            }
            _ => {}
        }
    }

    /// One number from memory, as the register that holds its kind.
    pub(super) fn load_number(&mut self, place: Place, number: Number, volatile: bool) -> Result<u32, String> {
        if let Place::Physical(address) = place {
            if self.stored_directly(number) {
                self.note_storage(number.bytes());
                let type_id = self.number_type(number);
                return Ok(self.load_typed(address, type_id, number.bytes() as u32, volatile));
            }
        }
        let raw = self.load_bits(place, bytes_in_memory(number), volatile);
        Ok(self.number_from_bits(number, raw))
    }

    /// The value of a kind that has these bits in memory.
    fn number_from_bits(&mut self, number: Number, raw: u32) -> u32 {
        let word = self.builder.type_u32();
        let type_id = self.number_type(number);
        match number {
            Number::Bool => {
                let zero = self.builder.constant_u32(0);
                self.builder.value(op::INTEGER_NOT_EQUAL, type_id, &[raw, zero])
            }
            Number::Half => {
                let value = self.unpack_half(raw);
                match self.options.float16 {
                    true => self.builder.value(op::FLOAT_CONVERT, type_id, &[value]),
                    false => value,
                }
            }
            Number::BFloat => {
                let shift = self.builder.constant_u32(16);
                let high = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[raw, shift]);
                self.bitcast(type_id, high)
            }
            Number::Float => self.bitcast(type_id, raw),
            Number::Whole(bits) if bits <= 32 => {
                let raw = match bits {
                    8 | 16 | 32 => raw,
                    bits => {
                        let mask = self.builder.constant_u32((1u64 << bits).wrapping_sub(1) as u32);
                        self.builder.value(op::BITWISE_AND, word, &[raw, mask])
                    }
                };
                match self.builder.width_of(type_id) {
                    32 => raw,
                    _ => self.builder.value(op::UNSIGNED_CONVERT, type_id, &[raw]),
                }
            }
            _ => raw,
        }
    }

    /// The bits of one number in memory.
    pub(super) fn store_number(
        &mut self,
        place: Place,
        number: Number,
        value: u32,
        volatile: bool,
    ) -> Result<(), String> {
        if let Place::Physical(address) = place {
            if self.stored_directly(number) {
                self.note_storage(number.bytes());
                self.store_typed(address, value, number.bytes() as u32, volatile);
                return Ok(());
            }
        }
        let raw = self.bits_of_number(number, value);
        self.store_bits(place, number.bytes(), raw, volatile);
        Ok(())
    }

    /// What a value of a kind is as bits: a `u32`, or a `u64` for the eight-byte kinds.
    fn bits_of_number(&mut self, number: Number, value: u32) -> u32 {
        let word = self.builder.type_u32();
        match number {
            Number::Bool => {
                let (one, zero) = (self.builder.constant_u32(1), self.builder.constant_u32(0));
                self.builder.value(op::SELECT, word, &[value, one, zero])
            }
            Number::Half => {
                let value = self.as_f32(value);
                self.pack_half(value)
            }
            Number::BFloat => self.bfloat_bits(value),
            Number::Float => self.bitcast(word, value),
            Number::Pointer(space) if Number::Pointer(space).bits() == 32 => {
                let long = self.builder.type_int(64, false);
                self.builder.value(op::UNSIGNED_CONVERT, long, &[value])
            }
            Number::Whole(bits) if bits <= 32 => {
                let width = self.builder.width_of(self.builder.type_of(value));
                match width {
                    32 => value,
                    _ => self.builder.value(op::UNSIGNED_CONVERT, word, &[value]),
                }
            }
            _ => value,
        }
    }

    /// `memcpy` (with `from`) or `memset` (with a byte) of a length that may be chosen as it runs.
    pub(super) fn copy_memory(
        &mut self,
        to: usize,
        from: Option<usize>,
        byte: Option<usize>,
        length: usize,
        alignment: u32,
    ) -> Result<(), String> {
        if self.space_of(to)? == DEVICE_SPACE {
            self.writes_buffers = true;
        }
        let known = self.constant_integer(length).map(|length| length.max(0) as u64);
        let unit: u64 = match known {
            Some(length) if length % 4 == 0 => 4,
            Some(length) if length % 2 == 0 => 2,
            _ => 1,
        };
        // No unit may be larger than what both pointers are multiples of.
        let unit = unit.min(1 << alignment.max(1).trailing_zeros().min(2));
        let number = Number::Whole(unit as u32 * 8);
        let fill = match byte {
            Some(byte) => {
                let value = self.value(byte)?;
                let word = self.builder.type_u32();
                let wide = match self.builder.width_of(self.builder.type_of(value)) {
                    32 => value,
                    _ => self.builder.value(op::UNSIGNED_CONVERT, word, &[value]),
                };
                let repeat = self.builder.constant_u32(match unit {
                    4 => 0x0101_0101,
                    2 => 0x0101,
                    _ => 1,
                });
                let filled = self.builder.value(op::INTEGER_MUL, word, &[wide, repeat]);
                Some(match self.number_type(number) {
                    type_id if self.builder.width_of(type_id) == 32 => filled,
                    type_id => self.builder.value(op::UNSIGNED_CONVERT, type_id, &[filled]),
                })
            }
            None => None,
        };
        let one = |translator: &mut Self, offset: u32| -> Result<(), String> {
            let value = match (fill, from) {
                (Some(value), _) => value,
                (None, Some(from)) => {
                    let type_id = translator.number_type(number);
                    let loaded = translator.access(from, Some(type_id), &mut |translator, place| {
                        let at = translator.moved(place, offset);
                        translator.load_number(at, number, false).map(Some)
                    })?;
                    loaded.ok_or("a copy without a value")?
                }
                (None, None) => return Err("a memory fill without a byte".to_string()),
            };
            translator.access(to, None, &mut |translator, place| {
                let at = translator.moved(place, offset);
                translator.store_number(at, number, value, false)?;
                Ok(None)
            })?;
            Ok(())
        };
        match known {
            Some(length) if length / unit <= MOST_UNROLLED => {
                for index in 0..length / unit {
                    let offset = self.builder.constant_u32((index * unit) as u32);
                    one(self, offset)?;
                }
            }
            _ => {
                let word = self.builder.type_u32();
                let total = self.value(length)?;
                let total = match self.builder.width_of(self.builder.type_of(total)) {
                    32 => total,
                    _ => self.builder.value(op::UNSIGNED_CONVERT, word, &[total]),
                };
                let step = self.builder.constant_u32(unit as u32);
                self.counted_loop(total, step, one)?;
            }
        }
        Ok(())
    }

    /// The place `offset` bytes on, for an offset made as the shader runs.
    pub(super) fn moved(&mut self, place: Place, offset: u32) -> Place {
        match place {
            Place::Physical(address) => {
                let wide = self.builder.type_of(address);
                let offset = self.builder.value(op::UNSIGNED_CONVERT, wide, &[offset]);
                Place::Physical(self.builder.value(op::INTEGER_ADD, wide, &[address, offset]))
            }
            Place::Words {
                variable,
                offset: start,
                class,
            } => {
                let word = self.builder.type_u32();
                Place::Words {
                    variable,
                    offset: self.builder.value(op::INTEGER_ADD, word, &[start, offset]),
                    class,
                }
            }
        }
    }

    /// `for (at = 0; at < total; at += step) body(at)`.
    pub(super) fn counted_loop(
        &mut self,
        total: u32,
        step: u32,
        body: impl Fn(&mut Self, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        let word = self.builder.type_u32();
        let boolean = self.builder.type_bool();
        let counter = self.builder.local(word);
        let zero = self.builder.constant_u32(0);
        self.builder.effect(op::STORE, &[counter, zero]);
        let [header, test, inside, next, merge] = [(); 5].map(|()| self.builder.id());
        self.builder.branch(header);
        self.builder.label(header);
        self.builder.effect(op::LOOP_MERGE, &[merge, next, 0]);
        self.builder.branch(test);
        self.builder.label(test);
        let at = self.builder.value(op::LOAD, word, &[counter]);
        let more = self.builder.value(op::UNSIGNED_LESS_THAN, boolean, &[at, total]);
        self.builder.terminate(op::BRANCH_CONDITIONAL, &[more, inside, merge]);
        self.builder.label(inside);
        body(self, at)?;
        self.builder.branch(next);
        self.builder.label(next);
        let at = self.builder.value(op::LOAD, word, &[counter]);
        let further = self.builder.value(op::INTEGER_ADD, word, &[at, step]);
        self.builder.effect(op::STORE, &[counter, further]);
        self.builder.branch(header);
        self.builder.label(merge);
        Ok(())
    }
}
