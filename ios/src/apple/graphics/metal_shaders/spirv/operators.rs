//! LLVM's arithmetic, comparisons and conversions as SPIR-V instructions.
//!
//! Used by `instructions`, `pointers` and the builtin files. Uses `translator`, `types` and
//! `memory`. A whole number narrower than its register is kept with the bits above it zero, so
//! signed operations widen their operands first and results are cut back. A `half` or `bfloat`
//! held in 32 bits is rounded after every operation.
//!
//! Main parts, in order: widening and cutting, `binary`, `compare`, `cast` and `reinterpret`.

use super::opcodes::op;
use super::translator::Translator;
use super::types::{lanes_of, Number};

/// The number LLVM gives the pointer-to-integer and bit casts.
const CAST_TRUNCATE: u64 = 0;
const CAST_ZERO_EXTEND: u64 = 1;
const CAST_SIGN_EXTEND: u64 = 2;
const CAST_FLOAT_TO_UNSIGNED: u64 = 3;
const CAST_FLOAT_TO_SIGNED: u64 = 4;
const CAST_UNSIGNED_TO_FLOAT: u64 = 5;
const CAST_SIGNED_TO_FLOAT: u64 = 6;
const CAST_FLOAT_EXTEND: u64 = 8;
const CAST_POINTER_TO_INTEGER: u64 = 9;
const CAST_INTEGER_TO_POINTER: u64 = 10;

impl Translator<'_> {
    /// A constant of a number type in every lane of `type_id`.
    pub(super) fn every_lane(&mut self, type_id: u32, bits: u64) -> u32 {
        let scalar = self.builder.scalar_of(type_id);
        let one = self.builder.constant_number(scalar, bits);
        match self.builder.lanes_of(type_id) {
            1 => one,
            lanes => self.builder.constant_composite(type_id, &vec![one; lanes as usize]),
        }
    }

    /// A float constant in every lane of a float type.
    pub(super) fn every_float(&mut self, type_id: u32, value: f64) -> u32 {
        let bits = match self.builder.width_of(type_id) {
            16 => u64::from(super::constants::half_bits(value as f32)),
            _ => u64::from((value as f32).to_bits()),
        };
        self.every_lane(type_id, bits)
    }

    /// The bits above `bits` set to zero, when the register is wider.
    pub(super) fn cut(&mut self, value: u32, bits: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let width = self.builder.width_of(type_id);
        if bits >= width || bits == 0 {
            return value;
        }
        let mask = self.every_lane(type_id, (1u64 << bits) - 1);
        self.builder.value(op::BITWISE_AND, type_id, &[value, mask])
    }

    /// The same number read as signed: its top bit of `bits` carried to the register's top.
    pub(super) fn signed(&mut self, value: u32, bits: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let width = self.builder.width_of(type_id);
        if bits >= width || bits == 0 {
            return value;
        }
        let shift = self.every_lane(type_id, u64::from(width - bits));
        let high = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[value, shift]);
        self.builder.value(op::SHIFT_RIGHT_ARITHMETIC, type_id, &[high, shift])
    }

    /// A whole number moved to a register of `width` bits; new bits are zero.
    pub(super) fn resized(&mut self, value: u32, width: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        if self.builder.width_of(type_id) == width {
            return value;
        }
        let scalar = self.builder.type_int(width, false);
        let target = self.builder.like(type_id, scalar);
        self.builder.value(op::UNSIGNED_CONVERT, target, &[value])
    }

    /// A value of an AIR whole-number type as a signed number of `width` bits.
    pub(super) fn signed_to(&mut self, value: u32, type_index: usize, width: u32) -> Result<u32, String> {
        let (number, _) = lanes_of(self.module, type_index).ok_or("an index that is no number")?;
        let wide = self.signed(value, number.bits());
        let type_id = self.builder.type_of(wide);
        if self.builder.width_of(type_id) == width {
            return Ok(wide);
        }
        let scalar = self.builder.type_int(width, false);
        let target = self.builder.like(type_id, scalar);
        Ok(self.builder.value(op::SIGNED_CONVERT, target, &[wide]))
    }

    /// Rounds a result to the precision of its kind, when its register is finer.
    pub(super) fn rounded(&mut self, value: u32, number: Number) -> u32 {
        let type_id = self.builder.type_of(value);
        match number {
            Number::Half if self.builder.width_of(type_id) == 32 => {
                self.builder.value(op::QUANTIZE_TO_HALF, type_id, &[value])
            }
            Number::BFloat => {
                let lanes = self.builder.lanes_of(type_id);
                let float = self.builder.scalar_of(type_id);
                let word = self.builder.type_u32();
                let parts: Vec<u32> = (0..lanes)
                    .map(|lane| {
                        let one = match lanes {
                            1 => value,
                            _ => self.extract(float, value, lane),
                        };
                        let bits = self.bfloat_bits(one);
                        let sixteen = self.builder.constant_u32(16);
                        let high = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[bits, sixteen]);
                        self.bitcast(float, high)
                    })
                    .collect();
                match lanes {
                    1 => parts[0],
                    _ => self.construct(type_id, &parts),
                }
            }
            _ => value,
        }
    }

    /// Applies `each` to whole vectors when SPIR-V has them, else lane by lane.
    pub(super) fn lanewise(
        &mut self,
        lanes: u32,
        operands: &[u32],
        each: impl Fn(&mut Self, &[u32]) -> Result<u32, String>,
    ) -> Result<u32, String> {
        if lanes <= 4 {
            return each(self, operands);
        }
        let mut results = Vec::with_capacity(lanes as usize);
        for lane in 0..lanes {
            let parts: Vec<u32> = operands
                .iter()
                .map(|&operand| {
                    let type_id = self.builder.type_of(operand);
                    match self.builder.shape_of(type_id) {
                        (op::TYPE_ARRAY, shape) => {
                            let element = shape[0];
                            self.extract(element, operand, lane)
                        }
                        _ => operand,
                    }
                })
                .collect();
            results.push(each(self, &parts)?);
        }
        let element = results.first().map(|&first| self.builder.type_of(first));
        let element = element.ok_or("a vector without lanes")?;
        let type_id = self.builder.type_array(element, lanes);
        Ok(self.construct(type_id, &results))
    }

    pub(super) fn binary(&mut self, opcode: u64, number: Number, left: u32, right: u32) -> Result<u32, String> {
        let type_id = self.builder.type_of(left);
        if number.is_float() {
            let code = match opcode {
                0 => op::FLOAT_ADD,
                1 => op::FLOAT_SUB,
                2 => op::FLOAT_MUL,
                4 => op::FLOAT_DIV,
                6 => op::FLOAT_REM,
                _ => return Err(format!("float operation {opcode} is not supported")),
            };
            let value = self.builder.value(code, type_id, &[left, right]);
            return Ok(self.rounded(value, number));
        }
        if number == Number::Bool {
            let code = match opcode {
                2 | 10 => op::LOGICAL_AND,
                11 => op::LOGICAL_OR,
                0 | 1 | 12 => op::LOGICAL_NOT_EQUAL,
                _ => return Err(format!("yes-or-no operation {opcode} is not supported")),
            };
            return Ok(self.builder.value(code, type_id, &[left, right]));
        }
        let bits = number.bits();
        let (code, signed_left, signed_right) = match opcode {
            0 => (op::INTEGER_ADD, false, false),
            1 => (op::INTEGER_SUB, false, false),
            2 => (op::INTEGER_MUL, false, false),
            3 => (op::UNSIGNED_DIV, false, false),
            4 => (op::SIGNED_DIV, true, true),
            5 => (op::UNSIGNED_MOD, false, false),
            6 => (op::SIGNED_REM, true, true),
            7 => (op::SHIFT_LEFT_LOGICAL, false, false),
            8 => (op::SHIFT_RIGHT_LOGICAL, false, false),
            9 => (op::SHIFT_RIGHT_ARITHMETIC, true, false),
            10 => (op::BITWISE_AND, false, false),
            11 => (op::BITWISE_OR, false, false),
            12 => (op::BITWISE_XOR, false, false),
            _ => return Err(format!("whole-number operation {opcode} is not supported")),
        };
        let left = if signed_left { self.signed(left, bits) } else { left };
        let right = if signed_right { self.signed(right, bits) } else { right };
        let value = self.builder.value(code, type_id, &[left, right]);
        Ok(self.cut(value, bits))
    }

    /// The type of a yes-or-no result with as many lanes as `value`.
    pub(super) fn truth_type(&mut self, value: u32) -> u32 {
        let boolean = self.builder.type_bool();
        let type_id = self.builder.type_of(value);
        self.builder.like(type_id, boolean)
    }

    pub(super) fn compare(&mut self, predicate: u64, number: Number, left: u32, right: u32) -> Result<u32, String> {
        let result = self.truth_type(left);
        if number.is_float() {
            let code = match predicate {
                0 | 15 => {
                    let value = self.builder.constant_bool(predicate == 15);
                    return Ok(self.splat(result, value));
                }
                1 => op::FLOAT_ORDERED_EQUAL,
                2 => op::FLOAT_ORDERED_GREATER_THAN,
                3 => op::FLOAT_ORDERED_GREATER_THAN_EQUAL,
                4 => op::FLOAT_ORDERED_LESS_THAN,
                5 => op::FLOAT_ORDERED_LESS_THAN_EQUAL,
                6 => op::FLOAT_ORDERED_NOT_EQUAL,
                7 | 8 => {
                    let first = self.builder.value(op::IS_NAN, result, &[left]);
                    let second = self.builder.value(op::IS_NAN, result, &[right]);
                    let either = self.builder.value(op::LOGICAL_OR, result, &[first, second]);
                    return Ok(match predicate {
                        8 => either,
                        _ => self.builder.value(op::LOGICAL_NOT, result, &[either]),
                    });
                }
                9 => op::FLOAT_UNORDERED_EQUAL,
                10 => op::FLOAT_UNORDERED_GREATER_THAN,
                11 => op::FLOAT_UNORDERED_GREATER_THAN_EQUAL,
                12 => op::FLOAT_UNORDERED_LESS_THAN,
                13 => op::FLOAT_UNORDERED_LESS_THAN_EQUAL,
                14 => op::FLOAT_UNORDERED_NOT_EQUAL,
                _ => return Err(format!("float comparison {predicate} is not supported")),
            };
            return Ok(self.builder.value(code, result, &[left, right]));
        }
        if number == Number::Bool {
            let code = match predicate {
                32 => op::LOGICAL_EQUAL,
                33 => op::LOGICAL_NOT_EQUAL,
                _ => return Err("yes-or-no values are only compared for equality".to_string()),
            };
            return Ok(self.builder.value(code, result, &[left, right]));
        }
        let (code, signed) = match predicate {
            32 => (op::INTEGER_EQUAL, false),
            33 => (op::INTEGER_NOT_EQUAL, false),
            34 => (op::UNSIGNED_GREATER_THAN, false),
            35 => (op::UNSIGNED_GREATER_THAN_EQUAL, false),
            36 => (op::UNSIGNED_LESS_THAN, false),
            37 => (op::UNSIGNED_LESS_THAN_EQUAL, false),
            38 => (op::SIGNED_GREATER_THAN, true),
            39 => (op::SIGNED_GREATER_THAN_EQUAL, true),
            40 => (op::SIGNED_LESS_THAN, true),
            41 => (op::SIGNED_LESS_THAN_EQUAL, true),
            _ => return Err(format!("comparison {predicate} is not supported")),
        };
        let (left, right) = match signed {
            true => (self.signed(left, number.bits()), self.signed(right, number.bits())),
            false => (left, right),
        };
        Ok(self.builder.value(code, result, &[left, right]))
    }

    /// A cast between AIR types, as LLVM numbers them.
    pub(super) fn cast(&mut self, opcode: u64, value: u32, from: usize, to: usize) -> Result<u32, String> {
        match opcode {
            CAST_TRUNCATE..=CAST_FLOAT_EXTEND => {}
            CAST_POINTER_TO_INTEGER | CAST_INTEGER_TO_POINTER => {
                let target = self.value_type_of(to)?;
                let width = self.builder.width_of(target);
                let moved = self.resized(value, width);
                let (number, _) = lanes_of(self.module, to).ok_or("a cast to an aggregate")?;
                return Ok(self.cut(moved, number.bits()));
            }
            _ => return self.reinterpret(value, from, to),
        }
        let (source, lanes) = lanes_of(self.module, from).ok_or("a cast from an aggregate")?;
        let (target, _) = lanes_of(self.module, to).ok_or("a cast to an aggregate")?;
        self.lanewise(lanes, &[value], |translator, parts| {
            translator.cast_lanes(opcode, parts[0], source, target)
        })
    }

    fn cast_lanes(&mut self, opcode: u64, value: u32, source: Number, target: Number) -> Result<u32, String> {
        let scalar = self.number_type(target);
        let from_type = self.builder.type_of(value);
        let type_id = self.builder.like(from_type, scalar);
        Ok(match opcode {
            CAST_TRUNCATE if target == Number::Bool => {
                let low = self.cut(value, 1);
                let zero = self.every_lane(from_type, 0);
                self.builder.value(op::INTEGER_NOT_EQUAL, type_id, &[low, zero])
            }
            CAST_TRUNCATE | CAST_ZERO_EXTEND | CAST_SIGN_EXTEND if source == Number::Bool => {
                let ones = if opcode == CAST_SIGN_EXTEND { u64::MAX } else { 1 };
                let width = self.builder.width_of(type_id);
                let bits = target.bits().min(width);
                let ones = ones & (u64::MAX >> (64 - bits));
                let one = self.every_lane(type_id, ones);
                let zero = self.every_lane(type_id, 0);
                self.builder.value(op::SELECT, type_id, &[value, one, zero])
            }
            CAST_TRUNCATE | CAST_ZERO_EXTEND => {
                let width = self.builder.width_of(type_id);
                let moved = self.resized(value, width);
                self.cut(moved, target.bits())
            }
            CAST_SIGN_EXTEND => {
                let wide = self.signed(value, source.bits());
                let width = self.builder.width_of(type_id);
                let moved = if self.builder.width_of(from_type) == width {
                    wide
                } else {
                    self.builder.value(op::SIGNED_CONVERT, type_id, &[wide])
                };
                self.cut(moved, target.bits())
            }
            CAST_FLOAT_TO_UNSIGNED | CAST_FLOAT_TO_SIGNED if target == Number::Bool => {
                let zero = self.every_float(from_type, 0.0);
                self.builder.value(op::FLOAT_ORDERED_NOT_EQUAL, type_id, &[value, zero])
            }
            CAST_FLOAT_TO_UNSIGNED => self.saturated_whole(value, target, false),
            CAST_FLOAT_TO_SIGNED => self.saturated_whole(value, target, true),
            CAST_UNSIGNED_TO_FLOAT | CAST_SIGNED_TO_FLOAT if source == Number::Bool => {
                let one = if opcode == CAST_SIGNED_TO_FLOAT { -1.0 } else { 1.0 };
                let one = self.every_float(type_id, one);
                let zero = self.every_float(type_id, 0.0);
                self.builder.value(op::SELECT, type_id, &[value, one, zero])
            }
            CAST_UNSIGNED_TO_FLOAT => {
                let made = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, type_id, &[value]);
                self.rounded(made, target)
            }
            CAST_SIGNED_TO_FLOAT => {
                let wide = self.signed(value, source.bits());
                let made = self.builder.value(op::CONVERT_SIGNED_TO_FLOAT, type_id, &[wide]);
                self.rounded(made, target)
            }
            _ => self.float_resize(value, source, target),
        })
    }

    /// A float of one kind as another.
    pub(super) fn float_resize(&mut self, value: u32, source: Number, target: Number) -> u32 {
        let scalar = self.number_type(target);
        let from_type = self.builder.type_of(value);
        let type_id = self.builder.like(from_type, scalar);
        let moved = if type_id == from_type {
            value
        } else {
            self.builder.value(op::FLOAT_CONVERT, type_id, &[value])
        };
        if source == target {
            moved
        } else {
            self.rounded(moved, target)
        }
    }

    /// A float value as `f32`, whatever register its kind has.
    pub(super) fn as_f32(&mut self, value: u32) -> u32 {
        let from_type = self.builder.type_of(value);
        if self.builder.width_of(from_type) == 32 {
            return value;
        }
        let float = self.builder.type_f32();
        let type_id = self.builder.like(from_type, float);
        self.builder.value(op::FLOAT_CONVERT, type_id, &[value])
    }

    /// The bits of one lane as a whole number: `u64` for 64-bit kinds, else `u32`.
    pub(super) fn lane_bits(&mut self, value: u32, number: Number) -> u32 {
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
            other if other.bits() > 32 => value,
            _ => self.resized(value, 32),
        }
    }

    /// One lane of a kind from its bits.
    pub(super) fn lane_from_bits(&mut self, bits: u32, number: Number) -> u32 {
        let type_id = self.number_type(number);
        match number {
            Number::Bool => {
                let zero = self.builder.constant_u32(0);
                self.builder.value(op::INTEGER_NOT_EQUAL, type_id, &[bits, zero])
            }
            Number::Half => {
                let value = self.unpack_half(bits);
                match self.builder.width_of(type_id) {
                    32 => value,
                    _ => self.builder.value(op::FLOAT_CONVERT, type_id, &[value]),
                }
            }
            Number::BFloat => {
                let word = self.builder.type_u32();
                let sixteen = self.builder.constant_u32(16);
                let high = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[bits, sixteen]);
                self.bitcast(type_id, high)
            }
            Number::Float => self.bitcast(type_id, bits),
            other if other.bits() > 32 => bits,
            other => {
                let width = self.builder.width_of(type_id);
                let moved = self.resized(bits, width);
                self.cut(moved, other.bits())
            }
        }
    }

    /// A bit cast between scalars and vectors of the same size.
    pub(super) fn reinterpret(&mut self, value: u32, from: usize, to: usize) -> Result<u32, String> {
        let module = self.module;
        let (Some((source, count)), Some((target, wanted))) = (lanes_of(module, from), lanes_of(module, to)) else {
            return Ok(value);
        };
        if source == target && count == wanted {
            return Ok(value);
        }
        if matches!((source, target), (Number::Pointer(_), Number::Pointer(_))) {
            let type_id = self.value_type_of(to)?;
            let width = self.builder.width_of(type_id);
            return Ok(self.resized(value, width));
        }
        let (word, long) = (self.builder.type_u32(), self.builder.type_int(64, false));
        let scalar = self.number_type(source);
        let (from_bits, to_bits) = (source.bits(), target.bits());
        let lanes: Vec<u32> = (0..count)
            .map(|lane| {
                let one = match count {
                    1 => value,
                    _ => self.extract(scalar, value, lane),
                };
                self.lane_bits(one, source)
            })
            .collect();
        let mut results = Vec::with_capacity(wanted as usize);
        for index in 0..wanted {
            let start = index * to_bits;
            let kind = if to_bits > 32 || from_bits > 32 { long } else { word };
            let width = self.builder.width_of(kind);
            let mut gathered: Option<u32> = None;
            let mut position = start;
            while position < start + to_bits {
                let lane = position / from_bits;
                let within = position % from_bits;
                let taken = (from_bits - within).min(start + to_bits - position);
                let mut part = self.resized(*lanes.get(lane as usize).ok_or("a bit cast of odd size")?, width);
                if within != 0 {
                    let by = self.every_lane(kind, u64::from(within));
                    part = self.builder.value(op::SHIFT_RIGHT_LOGICAL, kind, &[part, by]);
                }
                part = self.cut(part, taken);
                if position != start {
                    let by = self.every_lane(kind, u64::from(position - start));
                    part = self.builder.value(op::SHIFT_LEFT_LOGICAL, kind, &[part, by]);
                }
                gathered = Some(match gathered {
                    None => part,
                    Some(before) => self.builder.value(op::BITWISE_OR, kind, &[before, part]),
                });
                position += taken;
            }
            let mut bits = gathered.ok_or("a bit cast of odd size")?;
            if to_bits <= 32 && width == 64 {
                bits = self.resized(bits, 32);
            }
            results.push(self.lane_from_bits(bits, target));
        }
        Ok(match wanted {
            1 => results[0],
            _ => {
                let type_id = self.lanes_type(target, wanted);
                self.construct(type_id, &results)
            }
        })
    }
}
