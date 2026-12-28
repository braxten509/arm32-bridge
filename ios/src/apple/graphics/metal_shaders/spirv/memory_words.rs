//! The single accesses of 1 to 8 bytes: whole words, parts of a word, and the narrow floats.
//!
//! Used by `memory` and `atomics`. Uses `memory`'s `Place`, `translator` and `module_builder`.
//!
//! Main parts, in order: typed loads and stores of real memory, the half and bfloat bits, the
//! word that holds a place, then bytes read from it and written into it.

use super::memory::{Place, SCOPE_DEVICE, SCOPE_WORKGROUP};
use super::opcodes::{glsl, op, storage};
use super::translator::Translator;

const MEMORY_ALIGNED: u32 = 0x2;
const MEMORY_VOLATILE: u32 = 0x1;

impl Translator<'_> {
    pub(super) fn load_typed(&mut self, address: u32, type_id: u32, alignment: u32, volatile: bool) -> u32 {
        let pointer_type = self.builder.type_pointer(storage::PHYSICAL_STORAGE_BUFFER, type_id);
        let pointer = self
            .builder
            .value(op::CONVERT_UNSIGNED_TO_POINTER, pointer_type, &[address]);
        let flags = MEMORY_ALIGNED | if volatile { MEMORY_VOLATILE } else { 0 };
        self.builder.value(op::LOAD, type_id, &[pointer, flags, alignment])
    }

    pub(super) fn store_typed(&mut self, address: u32, value: u32, alignment: u32, volatile: bool) {
        let type_id = self.builder.type_of(value);
        let pointer_type = self.builder.type_pointer(storage::PHYSICAL_STORAGE_BUFFER, type_id);
        let pointer = self
            .builder
            .value(op::CONVERT_UNSIGNED_TO_POINTER, pointer_type, &[address]);
        let flags = MEMORY_ALIGNED | if volatile { MEMORY_VOLATILE } else { 0 };
        self.builder.effect(op::STORE, &[pointer, value, flags, alignment]);
    }

    /// A half's 16 bits as an `f32`.
    pub(super) fn unpack_half(&mut self, raw: u32) -> u32 {
        let float = self.builder.type_f32();
        let pair = self.builder.type_vector(float, 2);
        let both = self.builder.glsl(glsl::UNPACK_HALF_2X16, pair, &[raw]);
        self.extract(float, both, 0)
    }

    /// The 16 bits of the half nearest to an `f32`.
    pub(super) fn pack_half(&mut self, value: u32) -> u32 {
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let pair = self.builder.type_vector(float, 2);
        let zero = self.builder.constant_f32(0.0);
        let both = self.construct(pair, &[value, zero]);
        let packed = self.builder.glsl(glsl::PACK_HALF_2X16, word, &[both]);
        let mask = self.builder.constant_u32(0xFFFF);
        self.builder.value(op::BITWISE_AND, word, &[packed, mask])
    }

    /// The 16 bits of the bfloat nearest to an `f32`, ties to even.
    pub(super) fn bfloat_bits(&mut self, value: u32) -> u32 {
        let word = self.builder.type_u32();
        let bits = self.bitcast(word, value);
        let sixteen = self.builder.constant_u32(16);
        let below = self.builder.constant_u32(0x7FFF);
        let one = self.builder.constant_u32(1);
        let odd = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[bits, sixteen]);
        let odd = self.builder.value(op::BITWISE_AND, word, &[odd, one]);
        let sum = self.builder.value(op::INTEGER_ADD, word, &[bits, below]);
        let sum = self.builder.value(op::INTEGER_ADD, word, &[sum, odd]);
        self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[sum, sixteen])
    }

    /// A pointer to the 32-bit word that holds the place.
    pub(super) fn word_pointer(&mut self, place: Place) -> u32 {
        let word = self.builder.type_u32();
        match place {
            Place::Physical(address) => {
                let wide = self.builder.type_of(address);
                let keep = self.builder.constant_u64(!3);
                let aligned = self.builder.value(op::BITWISE_AND, wide, &[address, keep]);
                let pointer_type = self.builder.type_pointer(storage::PHYSICAL_STORAGE_BUFFER, word);
                self.builder
                    .value(op::CONVERT_UNSIGNED_TO_POINTER, pointer_type, &[aligned])
            }
            Place::Words {
                variable,
                offset,
                class,
            } => {
                let two = self.builder.constant_u32(2);
                let index = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[offset, two]);
                let pointer_type = self.builder.type_pointer(class, word);
                self.builder.value(op::ACCESS_CHAIN, pointer_type, &[variable, index])
            }
        }
    }

    /// The bit position of the place inside its word.
    fn shift_in_word(&mut self, place: Place) -> u32 {
        let word = self.builder.type_u32();
        let low = match place {
            Place::Physical(address) => self.builder.value(op::UNSIGNED_CONVERT, word, &[address]),
            Place::Words { offset, .. } => offset,
        };
        let three = self.builder.constant_u32(3);
        let within = self.builder.value(op::BITWISE_AND, word, &[low, three]);
        self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[within, three])
    }

    fn load_word(&mut self, place: Place, volatile: bool) -> u32 {
        let word = self.builder.type_u32();
        let pointer = self.word_pointer(place);
        match place {
            Place::Physical(_) => {
                let flags = MEMORY_ALIGNED | if volatile { MEMORY_VOLATILE } else { 0 };
                self.builder.value(op::LOAD, word, &[pointer, flags, 4])
            }
            Place::Words { .. } => self.builder.value(op::LOAD, word, &[pointer]),
        }
    }

    /// 1, 2 or 4 bytes as a `u32`, or 8 as a `u64`.
    pub(super) fn load_bits(&mut self, place: Place, bytes: u64, volatile: bool) -> u32 {
        let word = self.builder.type_u32();
        match bytes {
            4 => self.load_word(place, volatile),
            8 => {
                let pair = self.builder.type_vector(word, 2);
                let long = self.builder.type_int(64, false);
                let both = match place {
                    Place::Physical(address) => self.load_typed(address, pair, 4, volatile),
                    Place::Words { .. } => {
                        let low = self.load_word(place, volatile);
                        let next = self.advanced(place, 4);
                        let high = self.load_word(next, volatile);
                        self.construct(pair, &[low, high])
                    }
                };
                self.bitcast(long, both)
            }
            _ => {
                let narrow_storage = if bytes == 1 {
                    self.options.storage8
                } else {
                    self.options.storage16
                };
                if let (Place::Physical(address), true) = (place, narrow_storage) {
                    self.note_storage(bytes);
                    let small = self.builder.type_stored(false, bytes as u32 * 8);
                    let value = self.load_typed(address, small, bytes as u32, volatile);
                    return self.builder.value(op::UNSIGNED_CONVERT, word, &[value]);
                }
                let whole = self.load_word(place, volatile);
                let shift = self.shift_in_word(place);
                let count = self.builder.constant_u32(bytes as u32 * 8);
                self.builder
                    .value(op::BIT_FIELD_UNSIGNED_EXTRACT, word, &[whole, shift, count])
            }
        }
    }

    fn store_word(&mut self, place: Place, value: u32, volatile: bool) {
        let pointer = self.word_pointer(place);
        match place {
            Place::Physical(_) => {
                let flags = MEMORY_ALIGNED | if volatile { MEMORY_VOLATILE } else { 0 };
                self.builder.effect(op::STORE, &[pointer, value, flags, 4]);
            }
            Place::Words { .. } => self.builder.effect(op::STORE, &[pointer, value]),
        }
    }

    pub(super) fn store_bits(&mut self, place: Place, bytes: u64, raw: u32, volatile: bool) {
        let word = self.builder.type_u32();
        match bytes {
            4 => self.store_word(place, raw, volatile),
            8 => {
                let pair = self.builder.type_vector(word, 2);
                let both = self.bitcast(pair, raw);
                match place {
                    Place::Physical(address) => self.store_typed(address, both, 4, volatile),
                    Place::Words { .. } => {
                        let low = self.extract(word, both, 0);
                        self.store_word(place, low, volatile);
                        let next = self.advanced(place, 4);
                        let high = self.extract(word, both, 1);
                        self.store_word(next, high, volatile);
                    }
                }
            }
            _ => {
                let narrow_storage = if bytes == 1 {
                    self.options.storage8
                } else {
                    self.options.storage16
                };
                if let (Place::Physical(address), true) = (place, narrow_storage) {
                    self.note_storage(bytes);
                    let small = self.builder.type_stored(false, bytes as u32 * 8);
                    let value = self.builder.value(op::UNSIGNED_CONVERT, small, &[raw]);
                    self.store_typed(address, value, bytes as u32, volatile);
                    return;
                }
                self.store_part(place, bytes, raw);
            }
        }
    }

    /// 2, 4 or 8 bytes put together from pieces of 1 or 2, each at an address its size divides:
    /// a number that starts inside one word and ends in the next is read from both.
    pub(super) fn load_pieces(&mut self, place: Place, bytes: u64, piece: u64, volatile: bool) -> u32 {
        let word = self.builder.type_u32();
        let mut words = Vec::with_capacity(2);
        for start in (0..bytes).step_by(4) {
            let mut together = self.builder.constant_u32(0);
            for within in (0..(bytes - start).min(4)).step_by(piece as usize) {
                let at = self.advanced(place, start + within);
                let part = self.load_bits(at, piece, volatile);
                let shift = self.builder.constant_u32(within as u32 * 8);
                let moved = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[part, shift]);
                together = self.builder.value(op::BITWISE_OR, word, &[together, moved]);
            }
            words.push(together);
        }
        match words[..] {
            [only] => only,
            _ => {
                let pair = self.builder.type_vector(word, 2);
                let long = self.builder.type_int(64, false);
                let both = self.construct(pair, &words);
                self.bitcast(long, both)
            }
        }
    }

    /// The same number written piece by piece.
    pub(super) fn store_pieces(&mut self, place: Place, bytes: u64, piece: u64, raw: u32, volatile: bool) {
        let word = self.builder.type_u32();
        let pair = self.builder.type_vector(word, 2);
        let both = (bytes == 8).then(|| self.bitcast(pair, raw));
        for start in (0..bytes).step_by(4) {
            let whole = match both {
                Some(both) => self.extract(word, both, start as u32 / 4),
                None => raw,
            };
            for within in (0..(bytes - start).min(4)).step_by(piece as usize) {
                let shift = self.builder.constant_u32(within as u32 * 8);
                let part = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[whole, shift]);
                let mask = self.builder.constant_u32(if piece == 1 { 0xFF } else { 0xFFFF });
                let part = self.builder.value(op::BITWISE_AND, word, &[part, mask]);
                let at = self.advanced(place, start + within);
                self.store_bits(at, piece, part, volatile);
            }
        }
    }

    /// 1 or 2 bytes into a word that other threads may be writing the rest of.
    fn store_part(&mut self, place: Place, bytes: u64, raw: u32) {
        let word = self.builder.type_u32();
        let shift = self.shift_in_word(place);
        let mask = self.builder.constant_u32(if bytes == 1 { 0xFF } else { 0xFFFF });
        let mask = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[mask, shift]);
        let keep = self.builder.value(op::NOT, word, &[mask]);
        let moved = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[raw, shift]);
        let moved = self.builder.value(op::BITWISE_AND, word, &[moved, mask]);
        let pointer = self.word_pointer(place);
        match place {
            // Only threadgroup memory has other threads writing the rest of the word.
            Place::Words { class, .. } if class != storage::WORKGROUP => {
                let old = self.builder.value(op::LOAD, word, &[pointer]);
                let rest = self.builder.value(op::BITWISE_AND, word, &[old, keep]);
                let new = self.builder.value(op::BITWISE_OR, word, &[rest, moved]);
                self.builder.effect(op::STORE, &[pointer, new]);
            }
            _ => {
                let scope = match place {
                    Place::Physical(_) => SCOPE_DEVICE,
                    Place::Words { .. } => SCOPE_WORKGROUP,
                };
                let scope = self.builder.constant_u32(scope);
                let relaxed = self.builder.constant_u32(0);
                self.builder
                    .value(op::ATOMIC_AND, word, &[pointer, scope, relaxed, keep]);
                self.builder
                    .value(op::ATOMIC_OR, word, &[pointer, scope, relaxed, moved]);
            }
        }
    }
}
