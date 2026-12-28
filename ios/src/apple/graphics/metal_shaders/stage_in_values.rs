//! The AIR instructions that read one stage-input attribute out of a buffer and convert it.
//!
//! Used by `stage_in_fetch`. Uses `bitcode_model`, the GL type numbers a vertex format is taken
//! apart into, and `stage_in`'s attribute.
//!
//! Main parts, in order: the instruction writer, the bits of a component, what they stand for, then
//! the change to the type the shader asked for.

use std::collections::HashMap;

use super::bitcode_model::{AirConstant, AirInstruction, AirModule, AirType};
use super::stage_in::StageAttribute;

pub(super) const ADD: u64 = 0;
pub(super) const MULTIPLY: u64 = 2;
pub(super) const DIVIDE: u64 = 3;
const DIVIDE_FLOAT: u64 = 4;
const SHIFT_LEFT: u64 = 7;
const SHIFT_RIGHT: u64 = 8;
const SHIFT_RIGHT_SIGNED: u64 = 9;
const AND: u64 = 10;
pub(super) const OR: u64 = 11;

pub(super) const TRUNCATE: u64 = 0;
pub(super) const ZERO_EXTEND: u64 = 1;
const FLOAT_TO_UNSIGNED: u64 = 3;
const FLOAT_TO_SIGNED: u64 = 4;
const UNSIGNED_TO_FLOAT: u64 = 5;
const SIGNED_TO_FLOAT: u64 = 6;
const FLOAT_TRUNCATE: u64 = 7;
const BITCAST: u64 = 11;

pub(super) const EQUAL: u64 = 32;
pub(super) const UNSIGNED_LESS: u64 = 36;
pub(super) const SUBTRACT: u64 = 1;
const FLOAT_LESS: u64 = 4;

const GL_BYTE: u32 = 0x1400;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_SHORT: u32 = 0x1402;
const GL_UNSIGNED_SHORT: u32 = 0x1403;
const GL_INT: u32 = 0x1404;
const GL_UNSIGNED_INT: u32 = 0x1405;
const GL_FLOAT: u32 = 0x1406;
const GL_HALF_FLOAT: u32 = 0x140B;
const GL_INT_2_10_10_10: u32 = 0x8D9F;
const GL_UNSIGNED_INT_2_10_10_10: u32 = 0x8368;

/// What a number read from a buffer is, before it becomes the shader's type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
    Float,
    Signed,
    Unsigned,
}

/// Instructions being written, with the values and constants they bring.
pub(super) struct Code<'a> {
    pub(super) module: &'a mut AirModule,
    pub(super) value_types: HashMap<usize, usize>,
    pub(super) constants: HashMap<usize, AirConstant>,
    known: HashMap<(usize, u64), usize>,
    pub(super) made: Vec<AirInstruction>,
    next: usize,
}

impl<'a> Code<'a> {
    /// Writes values numbered from `next` on.
    pub(super) fn new(module: &'a mut AirModule, next: usize) -> Self {
        Self {
            module,
            value_types: HashMap::new(),
            constants: HashMap::new(),
            known: HashMap::new(),
            made: Vec::new(),
            next,
        }
    }

    pub(super) fn kind(&mut self, wanted: AirType) -> usize {
        self.module.type_index_of(wanted)
    }

    pub(super) fn word(&mut self) -> usize {
        self.kind(AirType::Integer(32))
    }

    fn float_type(&mut self) -> usize {
        self.kind(AirType::Float)
    }

    fn fresh(&mut self, kind: usize) -> usize {
        let id = self.next;
        self.next += 1;
        self.value_types.insert(id, kind);
        id
    }

    fn constant(&mut self, kind: usize, bits: u64, made: AirConstant) -> usize {
        if let Some(&id) = self.known.get(&(kind, bits)) {
            return id;
        }
        let id = self.next;
        self.next += 1;
        self.known.insert((kind, bits), id);
        self.constants.insert(id, made);
        self.value_types.insert(id, kind);
        id
    }

    /// A whole number of the given type.
    pub(super) fn whole(&mut self, type_index: usize, value: i64) -> usize {
        self.constant(type_index, value as u64, AirConstant::Integer { type_index, value })
    }

    /// A 32-bit whole number.
    pub(super) fn number(&mut self, value: i64) -> usize {
        let word = self.word();
        self.whole(word, value)
    }

    fn float(&mut self, value: f32) -> usize {
        let type_index = self.float_type();
        let made = AirConstant::Float { type_index, value };
        self.constant(type_index, u64::from(value.to_bits()), made)
    }

    /// The value of the type that is zero in every part.
    pub(super) fn zero(&mut self, type_index: usize) -> usize {
        // Kept apart from the numbers: no scalar constant has these bits and a vector's type.
        self.constant(type_index, u64::MAX, AirConstant::Zero { type_index })
    }

    fn type_of(&self, value: usize) -> usize {
        self.value_types.get(&value).copied().unwrap_or(0)
    }

    pub(super) fn binary(&mut self, opcode: u64, left: usize, right: usize) -> usize {
        let kind = self.type_of(left);
        let result_id = self.fresh(kind);
        self.made.push(AirInstruction::BinaryOp {
            result_id,
            opcode,
            left,
            right,
        });
        result_id
    }

    pub(super) fn cast(&mut self, opcode: u64, operand: usize, to: usize) -> usize {
        let result_id = self.fresh(to);
        self.made.push(AirInstruction::Cast {
            result_id,
            opcode,
            operand,
        });
        result_id
    }

    pub(super) fn compare(&mut self, predicate: u64, left: usize, right: usize) -> usize {
        let bit = self.kind(AirType::Integer(1));
        let result_id = self.fresh(bit);
        self.made.push(AirInstruction::Compare {
            result_id,
            predicate,
            left,
            right,
        });
        result_id
    }

    pub(super) fn select(&mut self, condition: usize, true_value: usize, false_value: usize) -> usize {
        let kind = self.type_of(true_value);
        let result_id = self.fresh(kind);
        self.made.push(AirInstruction::Select {
            result_id,
            condition,
            true_value,
            false_value,
        });
        result_id
    }

    /// Reads the element `index` places behind `base`, a pointer to elements of `element`.
    pub(super) fn read(&mut self, base: usize, element: usize, index: usize) -> usize {
        let pointer_type = self.type_of(base);
        let pointer = self.fresh(pointer_type);
        self.made.push(AirInstruction::GetElementPtr {
            result_id: pointer,
            source_type: Some(element),
            base,
            indices: vec![index],
        });
        let result_id = self.fresh(element);
        let alignment = match self.module.type_at(element) {
            AirType::Integer(bits) => bits / 8,
            _ => 4,
        };
        self.made.push(AirInstruction::Load {
            result_id,
            pointer,
            alignment,
        });
        result_id
    }

    pub(super) fn extract(&mut self, vector: usize, element: usize, place: i64) -> usize {
        let index = self.number(place);
        let result_id = self.fresh(element);
        self.made.push(AirInstruction::ExtractElement {
            result_id,
            vector,
            index,
        });
        result_id
    }

    /// The value of type `target`, a number or a vector, with `parts` as its components.
    pub(super) fn gather(&mut self, target: usize, parts: &[usize]) -> usize {
        if !matches!(self.module.type_at(target), AirType::Vector { .. }) {
            return parts[0];
        }
        let mut vector = self.zero(target);
        for (place, &element) in parts.iter().enumerate() {
            let index = self.number(place as i64);
            let result_id = self.fresh(target);
            self.made.push(AirInstruction::InsertElement {
                result_id,
                vector,
                element,
                index,
            });
            vector = result_id;
        }
        vector
    }

    /// The type of one component of `target` and how many it has.
    pub(super) fn parts_of(&self, target: usize) -> (usize, u32) {
        match self.module.type_at(target) {
            AirType::Vector { element, count } => (*element, *count),
            _ => (target, 1),
        }
    }
}

/// Where an attribute's bytes are: a buffer of words or of bytes, and the place in it.
///
/// `inside` says whether the thread's element lies within the buffer. Where it does not, every read
/// goes to the buffer's first place and gives zero, so nothing is read past the buffer's end.
#[derive(Clone, Copy)]
pub(super) enum Source {
    /// The attribute starts at byte `4 * first + lead` of a buffer of words.
    Words {
        buffer: usize,
        first: usize,
        lead: u32,
        inside: usize,
    },
    /// The attribute starts at byte `address` of a buffer of bytes.
    Bytes {
        buffer: usize,
        address: usize,
        inside: usize,
    },
}

/// Bytes of one component, and whether all of them share one word.
pub(super) fn component_bytes(element: u32) -> (u32, bool) {
    match element {
        GL_BYTE | GL_UNSIGNED_BYTE => (1, false),
        GL_SHORT | GL_UNSIGNED_SHORT | GL_HALF_FLOAT => (2, false),
        GL_INT_2_10_10_10 | GL_UNSIGNED_INT_2_10_10_10 => (4, true),
        _ => (4, false),
    }
}

/// A `size`-byte number at `offset` bytes into the attribute, in the low bits of a word.
fn raw(code: &mut Code<'_>, source: Source, offset: u32, size: u32) -> usize {
    let none = code.number(0);
    match source {
        Source::Words {
            buffer,
            first,
            lead,
            inside,
        } => {
            let element = code.word();
            let at = lead + offset;
            let word = code.number(i64::from(at / 4));
            let index = code.binary(ADD, first, word);
            let index = code.select(inside, index, none);
            let mut read = code.read(buffer, element, index);
            if !at.is_multiple_of(4) {
                let shift = code.number(i64::from(at % 4 * 8));
                read = code.binary(SHIFT_RIGHT, read, shift);
            }
            code.select(inside, read, none)
        }
        Source::Bytes {
            buffer,
            address,
            inside,
        } => {
            let byte = code.kind(AirType::Integer(8));
            let word = code.word();
            let mut whole = none;
            for place in 0..size {
                let step = code.number(i64::from(offset + place));
                let at = code.binary(ADD, address, step);
                let at = code.select(inside, at, none);
                let read = code.read(buffer, byte, at);
                let mut wide = code.cast(ZERO_EXTEND, read, word);
                if place > 0 {
                    let shift = code.number(i64::from(place * 8));
                    wide = code.binary(SHIFT_LEFT, wide, shift);
                    wide = code.binary(OR, whole, wide);
                }
                whole = wide;
            }
            code.select(inside, whole, none)
        }
    }
}

/// The `bits` bits of `value` from `from` up, with zeros or their sign above them.
fn field(code: &mut Code<'_>, value: usize, from: u32, bits: u32, signed: bool) -> usize {
    if bits == 32 {
        return value;
    }
    if signed {
        let up = code.number(i64::from(32 - from - bits));
        let down = code.number(i64::from(32 - bits));
        let high = code.binary(SHIFT_LEFT, value, up);
        return code.binary(SHIFT_RIGHT_SIGNED, high, down);
    }
    let mut low = value;
    if from > 0 {
        let shift = code.number(i64::from(from));
        low = code.binary(SHIFT_RIGHT, value, shift);
    }
    let mask = code.number((1i64 << bits) - 1);
    code.binary(AND, low, mask)
}

/// A whole number of `bits` bits as a float of -1 to 1 or 0 to 1.
fn normalized(code: &mut Code<'_>, value: usize, bits: u32, signed: bool) -> usize {
    let to = code.float_type();
    let how = if signed { SIGNED_TO_FLOAT } else { UNSIGNED_TO_FLOAT };
    let wide = code.cast(how, value, to);
    let largest = (1u64 << (bits - u32::from(signed))) - 1;
    let largest = code.float(largest as f32);
    let scaled = code.binary(DIVIDE_FLOAT, wide, largest);
    if !signed {
        return scaled;
    }
    // The most negative number stands for -1 too.
    let least = code.float(-1.0);
    let under = code.compare(FLOAT_LESS, scaled, least);
    code.select(under, least, scaled)
}

/// A half float's bits as a float, worked out in whole numbers so that no chip needs 16 bits.
fn half(code: &mut Code<'_>, bits: usize) -> usize {
    let word = code.word();
    let float = code.float_type();
    let sign_mask = code.number(0x8000);
    let sign = code.binary(AND, bits, sign_mask);
    let sixteen = code.number(16);
    let sign = code.binary(SHIFT_LEFT, sign, sixteen);
    let exponent = field(code, bits, 10, 5, false);
    let mantissa = field(code, bits, 0, 10, false);
    let thirteen = code.number(13);
    let placed = code.binary(SHIFT_LEFT, mantissa, thirteen);
    let bias = code.number(127 - 15);
    let biased = code.binary(ADD, exponent, bias);
    let twenty_three = code.number(23);
    let raised = code.binary(SHIFT_LEFT, biased, twenty_three);
    let normal = code.binary(OR, raised, placed);
    let all_ones = code.number(0x7f80_0000);
    let endless = code.binary(OR, all_ones, placed);
    // Without an exponent the number is the mantissa in steps of 2^-24.
    let small = code.cast(UNSIGNED_TO_FLOAT, mantissa, float);
    let step = code.float(1.0 / 16_777_216.0);
    let small = code.binary(MULTIPLY, small, step);
    let small = code.cast(BITCAST, small, word);
    let none = code.number(0);
    let most = code.number(31);
    let is_small = code.compare(EQUAL, exponent, none);
    let is_endless = code.compare(EQUAL, exponent, most);
    let value = code.select(is_small, small, normal);
    let value = code.select(is_endless, endless, value);
    let value = code.binary(OR, value, sign);
    code.cast(BITCAST, value, float)
}

/// Component `place` of an attribute, as the number it stands for.
fn stored(code: &mut Code<'_>, attribute: &StageAttribute, source: Source, place: u32) -> (usize, Number) {
    let element = attribute.element;
    let signed = matches!(element, GL_BYTE | GL_SHORT | GL_INT | GL_INT_2_10_10_10);
    let whole = if signed { Number::Signed } else { Number::Unsigned };
    let (size, packed) = component_bytes(element);
    let (value, bits) = if packed {
        let word = raw(code, source, 0, size);
        let bits = if place == 3 { 2 } else { 10 };
        (field(code, word, place * 10, bits, signed), bits)
    } else {
        let value = raw(code, source, place * size, size);
        match element {
            GL_FLOAT => {
                let float = code.float_type();
                return (code.cast(BITCAST, value, float), Number::Float);
            }
            GL_HALF_FLOAT => return (half(code, value), Number::Float),
            GL_UNSIGNED_INT | GL_INT => return (value, whole),
            _ => (field(code, value, 0, size * 8, signed), size * 8),
        }
    };
    if attribute.normalized {
        (normalized(code, value, bits, signed), Number::Float)
    } else {
        (value, whole)
    }
}

/// A number as one component of type `target`.
fn changed(code: &mut Code<'_>, value: usize, number: Number, target: usize, unsigned_target: bool) -> usize {
    let float = code.float_type();
    let word = code.word();
    match code.module.type_at(target).clone() {
        AirType::Float | AirType::Half => {
            let wide = match number {
                Number::Float => value,
                Number::Signed => code.cast(SIGNED_TO_FLOAT, value, float),
                Number::Unsigned => code.cast(UNSIGNED_TO_FLOAT, value, float),
            };
            if target == float {
                wide
            } else {
                code.cast(FLOAT_TRUNCATE, wide, target)
            }
        }
        _ => {
            let whole = match number {
                Number::Float if unsigned_target => code.cast(FLOAT_TO_UNSIGNED, value, word),
                Number::Float => code.cast(FLOAT_TO_SIGNED, value, word),
                _ => value,
            };
            if target == word {
                whole
            } else {
                code.cast(TRUNCATE, whole, target)
            }
        }
    }
}

/// The value of type `target` an attribute's bytes give.
///
/// Components the format does not have are 0, 0, 0 and 1, as Metal fills them.
pub(super) fn fetch(
    code: &mut Code<'_>,
    attribute: &StageAttribute,
    source: Source,
    target: usize,
    unsigned_target: bool,
) -> usize {
    let (element, count) = code.parts_of(target);
    let parts: Vec<usize> = (0..count)
        .map(|place| {
            if place >= attribute.components {
                let fill = i64::from(place == 3);
                return match code.module.type_at(element) {
                    AirType::Float | AirType::Half => {
                        let one = code.float(fill as f32);
                        changed(code, one, Number::Float, element, unsigned_target)
                    }
                    _ => code.whole(element, fill),
                };
            }
            let from = match place {
                0 | 2 if attribute.blue_first => 2 - place,
                _ => place,
            };
            let (value, number) = stored(code, attribute, source, from);
            changed(code, value, number, element, unsigned_target)
        })
        .collect();
    code.gather(target, &parts)
}
