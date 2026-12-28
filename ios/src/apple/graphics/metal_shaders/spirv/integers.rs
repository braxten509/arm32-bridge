//! Metal's functions of whole numbers: saturating and high-part arithmetic, and work on bits.
//!
//! Used by `calls`. Uses `operators` and `translator`. A number narrower than its register is kept
//! with the bits above it zero; a signed function widens its operands first and cuts its answer.
//! SPIR-V counts and extracts bits in 32-bit registers only, so 64-bit numbers go in two halves.
//!
//! Main parts, in order: `whole_math`, saturation and high parts, and the functions on bits.

use super::opcodes::{glsl, op};
use super::translator::Translator;
use super::types::{lanes_of, Number};

/// What is known of the numbers a function works on.
#[derive(Clone, Copy)]
struct Kind {
    bits: u32,
    signed: bool,
}

impl Translator<'_> {
    /// A math function of whole numbers. `false` when `head` names none of them.
    pub(super) fn whole_math(
        &mut self,
        result: Option<usize>,
        head: &str,
        signed: bool,
        arguments: &[usize],
    ) -> Result<bool, String> {
        let Some(&first) = arguments.first() else {
            return Ok(false);
        };
        let type_index = self.air_type(first)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or_else(|| format!("'{head}' of an aggregate"))?;
        let kind = Kind {
            bits: number.bits(),
            signed,
        };
        let values = arguments
            .iter()
            .map(|&argument| self.value(argument))
            .collect::<Result<Vec<_>, _>>()?;
        let made = if lanes <= 4 {
            self.whole_function(head, kind, &values)?
        } else {
            let scalar = self.number_type(number);
            let mut answers = Vec::with_capacity(lanes as usize);
            for lane in 0..lanes {
                let parts: Vec<u32> = values.iter().map(|&value| self.extract(scalar, value, lane)).collect();
                match self.whole_function(head, kind, &parts)? {
                    Some(answer) => answers.push(answer),
                    None => return Ok(false),
                }
            }
            let element = self.builder.type_of(answers[0]);
            let type_id = self.builder.type_array(element, lanes);
            Some(self.construct(type_id, &answers))
        };
        let Some(value) = made else {
            return Ok(false);
        };
        if let Some(result) = result {
            self.define(result, value);
        }
        Ok(true)
    }

    fn whole_function(&mut self, head: &str, kind: Kind, values: &[u32]) -> Result<Option<u32>, String> {
        let value = |index: usize| -> Result<u32, String> {
            values
                .get(index)
                .copied()
                .ok_or_else(|| format!("'{head}' has too few arguments"))
        };
        let first = value(0)?;
        if self.builder.is_bool(self.builder.type_of(first)) {
            return Ok(None);
        }
        let made = match head {
            "abs" if !kind.signed => first,
            "abs" => {
                let wide = self.signed(first, kind.bits);
                let type_id = self.builder.type_of(wide);
                let made = self.builder.glsl(glsl::SIGNED_ABS, type_id, &[wide]);
                self.cut(made, kind.bits)
            }
            "min" | "smin" | "umin" => self.ordered(kind, false, first, value(1)?),
            "max" | "smax" | "umax" => self.ordered(kind, true, first, value(1)?),
            "min3" => {
                let pair = self.ordered(kind, false, first, value(1)?);
                self.ordered(kind, false, pair, value(2)?)
            }
            "max3" => {
                let pair = self.ordered(kind, true, first, value(1)?);
                self.ordered(kind, true, pair, value(2)?)
            }
            "median3" => {
                let low = self.ordered(kind, false, first, value(1)?);
                let high = self.ordered(kind, true, first, value(1)?);
                let under = self.ordered(kind, false, high, value(2)?);
                self.ordered(kind, true, low, under)
            }
            "clamp" => {
                let raised = self.ordered(kind, true, first, value(1)?);
                self.ordered(kind, false, raised, value(2)?)
            }
            "abs_diff" => {
                let second = value(1)?;
                let high = self.ordered(kind, true, first, second);
                let low = self.ordered(kind, false, first, second);
                let type_id = self.builder.type_of(first);
                let made = self.builder.value(op::INTEGER_SUB, type_id, &[high, low]);
                self.cut(made, kind.bits)
            }
            "add_sat" => self.saturated(kind, false, first, value(1)?),
            "sub_sat" => self.saturated(kind, true, first, value(1)?),
            "mad_sat" => self.saturated_product(kind, first, value(1)?, value(2)?),
            "mul_hi" => self.high_part(kind, first, value(1)?),
            "mad_hi" => {
                let high = self.high_part(kind, first, value(1)?);
                self.added(kind, high, value(2)?)
            }
            "mul24" => self.product(kind, first, value(1)?),
            "mad24" => {
                let product = self.product(kind, first, value(1)?);
                self.added(kind, product, value(2)?)
            }
            "hadd" => self.halved_sum(kind, false, first, value(1)?),
            "rhadd" => self.halved_sum(kind, true, first, value(1)?),
            "popcount" | "ctpop" => self.bit_count(kind, first),
            "clz" | "ctlz" => self.leading_zeros(kind, first),
            "ctz" | "cttz" => self.trailing_zeros(kind, first),
            "reverse_bits" | "bitreverse" => self.reversed(kind, first),
            "rotate" => self.funnel(kind, first, first, value(1)?, true),
            "fshl" => self.funnel(kind, first, value(1)?, value(2)?, true),
            "fshr" => self.funnel(kind, first, value(1)?, value(2)?, false),
            "bswap" => self.swapped_bytes(kind, first),
            "extract_bits" => self.extracted(kind, first, value(1)?, value(2)?),
            "insert_bits" => self.inserted(kind, first, value(1)?, value(2)?, value(3)?),
            _ => return Ok(None),
        };
        Ok(Some(made))
    }

    fn ordered(&mut self, kind: Kind, larger: bool, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        let (left, right) = match kind.signed {
            true => (self.signed(left, kind.bits), self.signed(right, kind.bits)),
            false => (left, right),
        };
        let function = match (kind.signed, larger) {
            (true, true) => glsl::SIGNED_MAX,
            (true, false) => glsl::SIGNED_MIN,
            (false, true) => glsl::UNSIGNED_MAX,
            (false, false) => glsl::UNSIGNED_MIN,
        };
        let made = self.builder.glsl(function, type_id, &[left, right]);
        self.cut(made, kind.bits)
    }

    fn added(&mut self, kind: Kind, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        let made = self.builder.value(op::INTEGER_ADD, type_id, &[left, right]);
        self.cut(made, kind.bits)
    }

    fn product(&mut self, kind: Kind, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        let made = self.builder.value(op::INTEGER_MUL, type_id, &[left, right]);
        self.cut(made, kind.bits)
    }

    /// Where a test of the sign bit holds: the number is below zero.
    fn below_zero(&mut self, value: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let zero = self.every_lane(type_id, 0);
        let truth = self.truth_type(value);
        self.builder.value(op::SIGNED_LESS_THAN, truth, &[value, zero])
    }

    /// The largest and smallest signed numbers of `bits`, as register bits.
    fn signed_limits(&mut self, type_id: u32, bits: u32) -> (u32, u32) {
        let most = (1u64 << (bits - 1)) - 1;
        let width = self.builder.width_of(type_id);
        let least = (!most) & (u64::MAX >> (64 - width.max(bits)));
        (self.every_lane(type_id, most), self.every_lane(type_id, least))
    }

    /// `add_sat` and `sub_sat`.
    fn saturated(&mut self, kind: Kind, minus: bool, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        let truth = self.truth_type(left);
        let code = if minus { op::INTEGER_SUB } else { op::INTEGER_ADD };
        if !kind.signed {
            let made = self.builder.value(code, type_id, &[left, right]);
            let made = self.cut(made, kind.bits);
            let (test, one, other, limit) = match minus {
                // Below zero when the second is larger.
                true => (op::UNSIGNED_LESS_THAN, left, right, 0),
                // Past the top when the sum wrapped to under an operand.
                false => (op::UNSIGNED_LESS_THAN, made, left, u64::MAX >> (64 - kind.bits)),
            };
            let over = self.builder.value(test, truth, &[one, other]);
            let limit = self.every_lane(type_id, limit);
            return self.builder.value(op::SELECT, type_id, &[over, limit, made]);
        }
        let (left, right) = (self.signed(left, kind.bits), self.signed(right, kind.bits));
        let made = self.builder.value(code, type_id, &[left, right]);
        // The answer's sign bit, read at the kind's own width.
        let wrapped = self.signed(made, kind.bits);
        let (most, least) = self.signed_limits(type_id, kind.bits);
        let over = if kind.bits < self.builder.width_of(type_id) {
            let above = self.builder.value(op::SIGNED_GREATER_THAN, truth, &[made, most]);
            let under = self.builder.value(op::SIGNED_LESS_THAN, truth, &[made, least]);
            let raised = self.builder.value(op::SELECT, type_id, &[under, least, made]);
            let held = self.builder.value(op::SELECT, type_id, &[above, most, raised]);
            return self.cut(held, kind.bits);
        } else {
            // Operands whose signs allow it, with an answer of the other sign.
            let first = self.builder.value(op::BITWISE_XOR, type_id, &[left, wrapped]);
            let second = match minus {
                true => self.builder.value(op::BITWISE_XOR, type_id, &[left, right]),
                false => self.builder.value(op::BITWISE_XOR, type_id, &[right, wrapped]),
            };
            let both = self.builder.value(op::BITWISE_AND, type_id, &[first, second]);
            self.below_zero(both)
        };
        let negative = self.below_zero(left);
        let limit = self.builder.value(op::SELECT, type_id, &[negative, least, most]);
        self.builder.value(op::SELECT, type_id, &[over, limit, made])
    }

    /// A number in a 64-bit register of the same lanes, keeping its value.
    fn widened(&mut self, kind: Kind, value: u32) -> u32 {
        if kind.signed {
            let value = self.signed(value, kind.bits);
            let type_id = self.builder.type_of(value);
            let long = self.builder.type_int(64, false);
            let target = self.builder.like(type_id, long);
            match self.builder.width_of(type_id) {
                64 => value,
                _ => self.builder.value(op::SIGNED_CONVERT, target, &[value]),
            }
        } else {
            self.resized(value, 64)
        }
    }

    fn saturated_product(&mut self, kind: Kind, left: u32, right: u32, added: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        if kind.bits <= 32 {
            // The whole answer fits in 64 bits.
            let (left, right) = (self.widened(kind, left), self.widened(kind, right));
            let added = self.widened(kind, added);
            let long = self.builder.type_of(left);
            let product = self.builder.value(op::INTEGER_MUL, long, &[left, right]);
            let sum = self.builder.value(op::INTEGER_ADD, long, &[product, added]);
            let wide_kind = Kind {
                bits: 64,
                signed: kind.signed,
            };
            let (most, least) = match kind.signed {
                true => {
                    let most = (1u64 << (kind.bits - 1)) - 1;
                    (most, !most)
                }
                false => (u64::MAX >> (64 - kind.bits), 0),
            };
            let (most, least) = (self.every_lane(long, most), self.every_lane(long, least));
            let held = self.ordered(wide_kind, false, sum, most);
            let held = match kind.signed {
                true => self.ordered(wide_kind, true, held, least),
                false => held,
            };
            let width = self.builder.width_of(type_id);
            let narrow = self.resized(held, width);
            return self.cut(narrow, kind.bits);
        }
        let high = self.high_part(kind, left, right);
        let low = self.builder.value(op::INTEGER_MUL, type_id, &[left, right]);
        let sum = self.builder.value(op::INTEGER_ADD, type_id, &[low, added]);
        let truth = self.truth_type(left);
        let carried = self.builder.value(op::UNSIGNED_LESS_THAN, truth, &[sum, low]);
        let zero = self.every_lane(type_id, 0);
        let one = self.every_lane(type_id, 1);
        let ones = self.every_lane(type_id, u64::MAX);
        let carry = self.builder.value(op::SELECT, type_id, &[carried, one, zero]);
        let mut top = self.builder.value(op::INTEGER_ADD, type_id, &[high, carry]);
        if !kind.signed {
            let over = self.builder.value(op::INTEGER_NOT_EQUAL, truth, &[top, zero]);
            return self.builder.value(op::SELECT, type_id, &[over, ones, sum]);
        }
        let extended = {
            let negative = self.below_zero(added);
            self.builder.value(op::SELECT, type_id, &[negative, ones, zero])
        };
        top = self.builder.value(op::INTEGER_ADD, type_id, &[top, extended]);
        let negative = self.below_zero(sum);
        let fitting = self.builder.value(op::SELECT, type_id, &[negative, ones, zero]);
        let over = self.builder.value(op::INTEGER_NOT_EQUAL, truth, &[top, fitting]);
        let (most, least) = self.signed_limits(type_id, kind.bits);
        let under = self.below_zero(top);
        let limit = self.builder.value(op::SELECT, type_id, &[under, least, most]);
        self.builder.value(op::SELECT, type_id, &[over, limit, sum])
    }

    /// The upper half of the double-width product.
    fn high_part(&mut self, kind: Kind, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        if kind.bits <= 32 {
            let (left, right) = (self.widened(kind, left), self.widened(kind, right));
            let long = self.builder.type_of(left);
            let product = self.builder.value(op::INTEGER_MUL, long, &[left, right]);
            let shift = self.every_lane(long, u64::from(kind.bits));
            let high = self.builder.value(op::SHIFT_RIGHT_LOGICAL, long, &[product, shift]);
            let width = self.builder.width_of(type_id);
            let narrow = self.resized(high, width);
            return self.cut(narrow, kind.bits);
        }
        // Four products of the halves, added with their carries.
        let half = self.every_lane(type_id, 32);
        let mask = self.every_lane(type_id, u64::from(u32::MAX));
        let parts = |translator: &mut Self, value: u32| {
            let low = translator.builder.value(op::BITWISE_AND, type_id, &[value, mask]);
            let high = translator
                .builder
                .value(op::SHIFT_RIGHT_LOGICAL, type_id, &[value, half]);
            (low, high)
        };
        let (left_low, left_high) = parts(self, left);
        let (right_low, right_high) = parts(self, right);
        let multiply = |translator: &mut Self, one: u32, other: u32| {
            translator.builder.value(op::INTEGER_MUL, type_id, &[one, other])
        };
        let lowest = multiply(self, left_low, right_low);
        let first = multiply(self, left_high, right_low);
        let second = multiply(self, left_low, right_high);
        let highest = multiply(self, left_high, right_high);
        let add = |translator: &mut Self, one: u32, other: u32| {
            translator.builder.value(op::INTEGER_ADD, type_id, &[one, other])
        };
        let (_, lowest_high) = parts(self, lowest);
        let (first_low, first_high) = parts(self, first);
        let (second_low, second_high) = parts(self, second);
        let middle = add(self, lowest_high, first_low);
        let middle = add(self, middle, second_low);
        let (_, carried) = parts(self, middle);
        let high = add(self, highest, first_high);
        let high = add(self, high, second_high);
        let mut high = add(self, high, carried);
        if kind.signed {
            // The unsigned product counts a negative operand 2^64 too high.
            for (negative_one, other) in [(left, right), (right, left)] {
                let negative = self.below_zero(negative_one);
                let zero = self.every_lane(type_id, 0);
                let excess = self.builder.value(op::SELECT, type_id, &[negative, other, zero]);
                high = self.builder.value(op::INTEGER_SUB, type_id, &[high, excess]);
            }
        }
        high
    }

    /// `(a + b) / 2` rounded down, or up, without losing the carry.
    fn halved_sum(&mut self, kind: Kind, up: bool, left: u32, right: u32) -> u32 {
        let type_id = self.builder.type_of(left);
        let one = self.every_lane(type_id, 1);
        let (left, right) = match kind.signed {
            true => (self.signed(left, kind.bits), self.signed(right, kind.bits)),
            false => (left, right),
        };
        let shift = match kind.signed {
            true => op::SHIFT_RIGHT_ARITHMETIC,
            false => op::SHIFT_RIGHT_LOGICAL,
        };
        let first = self.builder.value(shift, type_id, &[left, one]);
        let second = self.builder.value(shift, type_id, &[right, one]);
        let code = if up { op::BITWISE_OR } else { op::BITWISE_AND };
        let both = self.builder.value(code, type_id, &[left, right]);
        let extra = self.builder.value(op::BITWISE_AND, type_id, &[both, one]);
        let sum = self.builder.value(op::INTEGER_ADD, type_id, &[first, second]);
        let sum = self.builder.value(op::INTEGER_ADD, type_id, &[sum, extra]);
        self.cut(sum, kind.bits)
    }

    /// The two 32-bit halves of a 64-bit number, low first.
    fn halves(&mut self, value: u32) -> (u32, u32) {
        let type_id = self.builder.type_of(value);
        let word = self.builder.type_u32();
        let narrow = self.builder.like(type_id, word);
        let thirty_two = self.every_lane(type_id, 32);
        let high = self
            .builder
            .value(op::SHIFT_RIGHT_LOGICAL, type_id, &[value, thirty_two]);
        let low = self.builder.value(op::UNSIGNED_CONVERT, narrow, &[value]);
        let high = self.builder.value(op::UNSIGNED_CONVERT, narrow, &[high]);
        (low, high)
    }

    fn joined(&mut self, low: u32, high: u32) -> u32 {
        let (low, high) = (self.resized(low, 64), self.resized(high, 64));
        let type_id = self.builder.type_of(low);
        let thirty_two = self.every_lane(type_id, 32);
        let raised = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[high, thirty_two]);
        self.builder.value(op::BITWISE_OR, type_id, &[low, raised])
    }

    /// A 32-bit count moved back to the register the number came in.
    fn counted(&mut self, count: u32, like: u32) -> u32 {
        let width = self.builder.width_of(self.builder.type_of(like));
        self.resized(count, width)
    }

    fn bit_count(&mut self, kind: Kind, value: u32) -> u32 {
        let count = |translator: &mut Self, part: u32| {
            let type_id = translator.builder.type_of(part);
            translator.builder.value(op::BIT_COUNT, type_id, &[part])
        };
        let total = if kind.bits > 32 {
            let (low, high) = self.halves(value);
            let (low, high) = (count(self, low), count(self, high));
            let type_id = self.builder.type_of(low);
            self.builder.value(op::INTEGER_ADD, type_id, &[low, high])
        } else {
            let wide = self.resized(value, 32);
            count(self, wide)
        };
        self.counted(total, value)
    }

    /// The place of the highest or lowest one bit of a 32-bit register, or `none` when zero.
    fn found_bit(&mut self, function: u32, value: u32, none: u32) -> (u32, u32) {
        let type_id = self.builder.type_of(value);
        let place = self.builder.glsl(function, type_id, &[value]);
        let zero = self.every_lane(type_id, 0);
        let truth = self.truth_type(value);
        let empty = self.builder.value(op::INTEGER_EQUAL, truth, &[value, zero]);
        let none = self.every_lane(type_id, u64::from(none));
        (empty, self.builder.value(op::SELECT, type_id, &[empty, none, place]))
    }

    fn leading_zeros(&mut self, kind: Kind, value: u32) -> u32 {
        // Zeros above the highest one, in a part of `bits`.
        let of_part = |translator: &mut Self, part: u32, bits: u32| {
            let type_id = translator.builder.type_of(part);
            let place = translator.builder.glsl(glsl::FIND_UNSIGNED_MSB, type_id, &[part]);
            let zero = translator.every_lane(type_id, 0);
            let truth = translator.truth_type(part);
            let empty = translator.builder.value(op::INTEGER_EQUAL, truth, &[part, zero]);
            let top = translator.every_lane(type_id, u64::from(bits - 1));
            let above = translator.builder.value(op::INTEGER_SUB, type_id, &[top, place]);
            let all = translator.every_lane(type_id, u64::from(bits));
            let count = translator.builder.value(op::SELECT, type_id, &[empty, all, above]);
            (empty, count)
        };
        let count = if kind.bits > 32 {
            let (low, high) = self.halves(value);
            let (empty, high_count) = of_part(self, high, 32);
            let (_, low_count) = of_part(self, low, 32);
            let type_id = self.builder.type_of(low_count);
            let thirty_two = self.every_lane(type_id, 32);
            let both = self.builder.value(op::INTEGER_ADD, type_id, &[thirty_two, low_count]);
            self.builder.value(op::SELECT, type_id, &[empty, both, high_count])
        } else {
            let wide = self.resized(value, 32);
            of_part(self, wide, kind.bits).1
        };
        self.counted(count, value)
    }

    fn trailing_zeros(&mut self, kind: Kind, value: u32) -> u32 {
        let count = if kind.bits > 32 {
            let (low, high) = self.halves(value);
            let (empty, low_count) = self.found_bit(glsl::FIND_INTEGER_LSB, low, 32);
            let (_, high_count) = self.found_bit(glsl::FIND_INTEGER_LSB, high, 32);
            let type_id = self.builder.type_of(low_count);
            let thirty_two = self.every_lane(type_id, 32);
            let both = self.builder.value(op::INTEGER_ADD, type_id, &[thirty_two, high_count]);
            self.builder.value(op::SELECT, type_id, &[empty, both, low_count])
        } else {
            let wide = self.resized(value, 32);
            self.found_bit(glsl::FIND_INTEGER_LSB, wide, kind.bits).1
        };
        self.counted(count, value)
    }

    fn reversed(&mut self, kind: Kind, value: u32) -> u32 {
        let reverse = |translator: &mut Self, part: u32| {
            let type_id = translator.builder.type_of(part);
            translator.builder.value(op::BIT_REVERSE, type_id, &[part])
        };
        if kind.bits > 32 {
            let (low, high) = self.halves(value);
            let (low, high) = (reverse(self, low), reverse(self, high));
            return self.joined(high, low);
        }
        let wide = self.resized(value, 32);
        let mut turned = reverse(self, wide);
        if kind.bits < 32 {
            let type_id = self.builder.type_of(turned);
            let shift = self.every_lane(type_id, u64::from(32 - kind.bits));
            turned = self.builder.value(op::SHIFT_RIGHT_LOGICAL, type_id, &[turned, shift]);
        }
        self.counted(turned, value)
    }

    /// The bits of `high` and `low` side by side, moved by `by`, and one register of them taken.
    fn funnel(&mut self, kind: Kind, high: u32, low: u32, by: u32, left: bool) -> u32 {
        let type_id = self.builder.type_of(high);
        let mask = self.every_lane(type_id, u64::from(kind.bits - 1));
        let by = self.builder.value(op::BITWISE_AND, type_id, &[by, mask]);
        let bits = self.every_lane(type_id, u64::from(kind.bits));
        let rest = self.builder.value(op::INTEGER_SUB, type_id, &[bits, by]);
        let rest = self.builder.value(op::BITWISE_AND, type_id, &[rest, mask]);
        let (up, down) = match left {
            true => (by, rest),
            false => (rest, by),
        };
        let raised = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[high, up]);
        let lowered = self.builder.value(op::SHIFT_RIGHT_LOGICAL, type_id, &[low, down]);
        let joined = self.builder.value(op::BITWISE_OR, type_id, &[raised, lowered]);
        // A move by nothing keeps one side whole.
        let zero = self.every_lane(type_id, 0);
        let truth = self.truth_type(by);
        let still = self.builder.value(op::INTEGER_EQUAL, truth, &[by, zero]);
        let kept = if left { high } else { low };
        let made = self.builder.value(op::SELECT, type_id, &[still, kept, joined]);
        self.cut(made, kind.bits)
    }

    fn swapped_bytes(&mut self, kind: Kind, value: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let mut answer = self.every_lane(type_id, 0);
        let bytes = kind.bits / 8;
        for byte in 0..bytes {
            let from = self.every_lane(type_id, u64::from(byte * 8));
            let to = self.every_lane(type_id, u64::from((bytes - 1 - byte) * 8));
            let mask = self.every_lane(type_id, 0xff);
            let moved = self.builder.value(op::SHIFT_RIGHT_LOGICAL, type_id, &[value, from]);
            let moved = self.builder.value(op::BITWISE_AND, type_id, &[moved, mask]);
            let moved = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[moved, to]);
            answer = self.builder.value(op::BITWISE_OR, type_id, &[answer, moved]);
        }
        answer
    }

    /// A one bit in each of the `count` lowest places.
    fn low_ones(&mut self, type_id: u32, count: u32) -> u32 {
        let width = self.builder.width_of(type_id);
        let one = self.every_lane(type_id, 1);
        let shifted = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[one, count]);
        let below = self.builder.value(op::INTEGER_SUB, type_id, &[shifted, one]);
        let all = self.every_lane(type_id, u64::MAX);
        let width = self.every_lane(type_id, u64::from(width));
        let truth = self.truth_type(count);
        let whole = self
            .builder
            .value(op::UNSIGNED_GREATER_THAN_EQUAL, truth, &[count, width]);
        self.builder.value(op::SELECT, type_id, &[whole, all, below])
    }

    /// A place or count argument in the same register and lanes as the number.
    fn matched(&mut self, value: u32, like: u32) -> u32 {
        let width = self.builder.width_of(self.builder.type_of(like));
        let value = self.resized(value, width);
        let type_id = self.builder.type_of(like);
        self.splat(type_id, value)
    }

    fn extracted(&mut self, kind: Kind, value: u32, offset: u32, count: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let (offset, count) = (self.matched(offset, value), self.matched(count, value));
        let width = self.builder.width_of(type_id);
        let moved = self.builder.value(op::SHIFT_RIGHT_LOGICAL, type_id, &[value, offset]);
        let ones = self.low_ones(type_id, count);
        let mut taken = self.builder.value(op::BITWISE_AND, type_id, &[moved, ones]);
        if kind.signed {
            // The highest bit taken is the sign.
            let all = self.every_lane(type_id, u64::from(width));
            let up = self.builder.value(op::INTEGER_SUB, type_id, &[all, count]);
            let limit = self.every_lane(type_id, u64::from(width - 1));
            let up = self.builder.value(op::BITWISE_AND, type_id, &[up, limit]);
            let raised = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[taken, up]);
            taken = self.builder.value(op::SHIFT_RIGHT_ARITHMETIC, type_id, &[raised, up]);
        }
        self.cut(taken, kind.bits)
    }

    fn inserted(&mut self, kind: Kind, base: u32, insert: u32, offset: u32, count: u32) -> u32 {
        let type_id = self.builder.type_of(base);
        let (offset, count) = (self.matched(offset, base), self.matched(count, base));
        let ones = self.low_ones(type_id, count);
        let mask = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[ones, offset]);
        let outside = self.builder.value(op::NOT, type_id, &[mask]);
        let kept = self.builder.value(op::BITWISE_AND, type_id, &[base, outside]);
        let moved = self.builder.value(op::SHIFT_LEFT_LOGICAL, type_id, &[insert, offset]);
        let placed = self.builder.value(op::BITWISE_AND, type_id, &[moved, mask]);
        let joined = self.builder.value(op::BITWISE_OR, type_id, &[kept, placed]);
        self.cut(joined, kind.bits)
    }

    /// The number kind a function's arguments have.
    pub(super) fn argument_number(&self, value_id: usize) -> Option<Number> {
        let type_index = self.air_type(value_id).ok()?;
        lanes_of(self.module, type_index).map(|(number, _)| number)
    }
}
