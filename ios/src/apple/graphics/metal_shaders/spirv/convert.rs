//! `air.convert.*`, `air.pack.*` and `air.unpack.*`: numbers moved between kinds and pixel layouts.
//!
//! Used by `calls` and `operators`. Uses `operators` and `translator`. A float that does not fit
//! the whole number asked for gives the nearest end of its range, and not-a-number gives zero.
//!
//! Main parts, in order: `saturated_whole`, `convert`, `pack`, `unpack` and the sRGB curve.

use super::opcodes::{glsl, op};
use super::translator::Translator;
use super::types::{lanes_of, Number};

/// The largest value an `rgb9e5` pixel holds.
const MOST_SHARED_EXPONENT: f32 = 65408.0;
/// The largest values the 11 and 10 bit floats hold.
const MOST_ELEVEN_BITS: f32 = 65024.0;
const MOST_TEN_BITS: f32 = 64512.0;
/// Where the sRGB curve turns from a line into a power, on each side.
const SRGB_LINEAR_END: f64 = 0.003_130_8;
const SRGB_ENCODED_END: f64 = 0.040_45;

/// The widths of the channels of a packed whole-number layout, lowest first.
fn channel_widths(name: &str) -> Option<&'static [u32]> {
    Some(if name.contains("565") {
        &[5, 6, 5]
    } else if name.contains("5551") || name.contains("5a1") {
        &[5, 5, 5, 1]
    } else if name.contains("10a2") {
        &[10, 10, 10, 2]
    } else {
        return None;
    })
}

impl Translator<'_> {
    /// A float as a whole number of the target's width.
    pub(super) fn saturated_whole(&mut self, value: u32, target: Number, signed: bool) -> u32 {
        let value = self.as_f32(value);
        let from_type = self.builder.type_of(value);
        let scalar = self.number_type(target);
        let type_id = self.builder.like(from_type, scalar);
        let truth = self.truth_type(value);
        let bits = target.bits();
        let (low, end) = match signed {
            true => (-(2.0f64.powi(bits as i32 - 1)), 2.0f64.powi(bits as i32 - 1)),
            false => (0.0, 2.0f64.powi(bits as i32)),
        };
        let (low_value, end_value) = (self.every_float(from_type, low), self.every_float(from_type, end));
        let above = self
            .builder
            .value(op::FLOAT_ORDERED_GREATER_THAN_EQUAL, truth, &[value, end_value]);
        let below = self
            .builder
            .value(op::FLOAT_ORDERED_LESS_THAN, truth, &[value, low_value]);
        let inside = {
            let under = self
                .builder
                .value(op::FLOAT_ORDERED_LESS_THAN, truth, &[value, end_value]);
            let over = self
                .builder
                .value(op::FLOAT_ORDERED_GREATER_THAN_EQUAL, truth, &[value, low_value]);
            self.builder.value(op::LOGICAL_AND, truth, &[under, over])
        };
        // Only a number that fits is converted; the rest is chosen after.
        let zero = self.every_float(from_type, 0.0);
        let safe = self.builder.value(op::SELECT, from_type, &[inside, value, zero]);
        let code = if signed {
            op::CONVERT_FLOAT_TO_SIGNED
        } else {
            op::CONVERT_FLOAT_TO_UNSIGNED
        };
        let made = self.builder.value(code, type_id, &[safe]);
        let (most, least) = match signed {
            true => {
                let most = (1u64 << (bits - 1)) - 1;
                (most, !most)
            }
            false => (u64::MAX >> (64 - bits), 0),
        };
        let (most, least) = (self.every_lane(type_id, most), self.every_lane(type_id, least));
        let made = self.builder.value(op::SELECT, type_id, &[above, most, made]);
        let made = self.builder.value(op::SELECT, type_id, &[below, least, made]);
        self.cut(made, bits)
    }

    /// `air.convert.<to kind>.<to type>.<from kind>.<from type>[.<rounding>]`.
    pub(super) fn convert(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&argument)) = (result, arguments.first()) else {
            return Ok(());
        };
        let parts: Vec<&str> = name.split('.').collect();
        let to = parts.get(1).copied().unwrap_or("u");
        let from = parts.get(3).copied().unwrap_or("u");
        let source_type = self.air_type(argument)?;
        let target_type = self.air_type(result)?;
        let (source, lanes) = lanes_of(self.module, source_type).ok_or("a conversion of an aggregate")?;
        let (target, _) = lanes_of(self.module, target_type).ok_or("a conversion to an aggregate")?;
        let value = self.value(argument)?;
        let saturating = name.contains(".sat");
        let toward_zero = name.contains(".rtz");
        let value = self.lanewise(lanes, &[value], |translator, parts| {
            let value = parts[0];
            Ok(match (source.is_float(), target.is_float()) {
                (true, true) => {
                    let made = translator.float_resize(value, source, target);
                    match toward_zero && target.bytes() < source.bytes() {
                        true => translator.held_toward_zero(made, value, target),
                        false => made,
                    }
                }
                (true, false) if target == Number::Bool => {
                    let zero = translator.every_float(translator.builder.type_of(value), 0.0);
                    let truth = translator.truth_type(value);
                    translator
                        .builder
                        .value(op::FLOAT_UNORDERED_NOT_EQUAL, truth, &[value, zero])
                }
                (true, false) => translator.saturated_whole(value, target, to == "s"),
                (false, true) => translator.float_of_whole(value, source, target, from == "s"),
                (false, false) => {
                    translator.whole_of_whole(value, (source, from == "s"), (target, to == "s"), saturating)
                }
            })
        })?;
        self.define(result, value);
        Ok(())
    }

    /// A narrowed float that was rounded away from zero goes one step back.
    fn held_toward_zero(&mut self, made: u32, exact: u32, target: Number) -> u32 {
        let type_id = self.builder.type_of(made);
        let scalar = self.builder.scalar_of(type_id);
        let lanes = self.builder.lanes_of(type_id);
        let float = self.builder.type_f32();
        let parts: Vec<u32> = (0..lanes)
            .map(|lane| {
                let (one, source) = match lanes {
                    1 => (made, exact),
                    _ => {
                        let exact_scalar = self.builder.scalar_of(self.builder.type_of(exact));
                        (
                            self.extract(scalar, made, lane),
                            self.extract(exact_scalar, exact, lane),
                        )
                    }
                };
                let wide = self.as_f32(one);
                let size = self.builder.glsl(glsl::FLOAT_ABS, float, &[wide]);
                let source = self.as_f32(source);
                let limit = self.builder.glsl(glsl::FLOAT_ABS, float, &[source]);
                let boolean = self.builder.type_bool();
                let past = self
                    .builder
                    .value(op::FLOAT_ORDERED_GREATER_THAN, boolean, &[size, limit]);
                let bits = self.lane_bits(one, target);
                let word = self.builder.type_u32();
                let back = self.builder.constant_u32(1);
                let lower = self.builder.value(op::INTEGER_SUB, word, &[bits, back]);
                let chosen = self.builder.value(op::SELECT, word, &[past, lower, bits]);
                self.lane_from_bits(chosen, target)
            })
            .collect();
        match lanes {
            1 => parts[0],
            _ => self.construct(type_id, &parts),
        }
    }

    fn float_of_whole(&mut self, value: u32, source: Number, target: Number, signed: bool) -> u32 {
        let scalar = self.number_type(target);
        let from_type = self.builder.type_of(value);
        let type_id = self.builder.like(from_type, scalar);
        if source == Number::Bool {
            let one = self.every_float(type_id, if signed { -1.0 } else { 1.0 });
            let zero = self.every_float(type_id, 0.0);
            return self.builder.value(op::SELECT, type_id, &[value, one, zero]);
        }
        let made = match signed {
            true => {
                let wide = self.signed(value, source.bits());
                self.builder.value(op::CONVERT_SIGNED_TO_FLOAT, type_id, &[wide])
            }
            false => self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, type_id, &[value]),
        };
        self.rounded(made, target)
    }

    fn whole_of_whole(
        &mut self,
        value: u32,
        (source, source_signed): (Number, bool),
        (target, target_signed): (Number, bool),
        saturating: bool,
    ) -> u32 {
        let scalar = self.number_type(target);
        let from_type = self.builder.type_of(value);
        let type_id = self.builder.like(from_type, scalar);
        let width = self.builder.width_of(type_id);
        if source == Number::Bool {
            let one = self.every_lane(type_id, 1);
            let zero = self.every_lane(type_id, 0);
            return self.builder.value(op::SELECT, type_id, &[value, one, zero]);
        }
        if target == Number::Bool {
            let zero = self.every_lane(from_type, 0);
            return self.builder.value(op::INTEGER_NOT_EQUAL, type_id, &[value, zero]);
        }
        // Held in 64 bits, where every smaller number is exact.
        let long_scalar = self.builder.type_int(64, false);
        let long = self.builder.like(from_type, long_scalar);
        let mut wide = match source_signed {
            true => {
                let value = self.signed(value, source.bits());
                match self.builder.width_of(from_type) {
                    64 => value,
                    _ => self.builder.value(op::SIGNED_CONVERT, long, &[value]),
                }
            }
            false => self.resized(value, 64),
        };
        if saturating {
            let truth = self.truth_type(wide);
            let bits = target.bits();
            let (most, least) = match target_signed {
                true => {
                    let most = (1u64 << (bits - 1)) - 1;
                    (most, !most)
                }
                false => (u64::MAX >> (64 - bits), 0),
            };
            let (most_value, least_value) = (self.every_lane(long, most), self.every_lane(long, least));
            if source_signed {
                let under = self.builder.value(op::SIGNED_LESS_THAN, truth, &[wide, least_value]);
                wide = self.builder.value(op::SELECT, long, &[under, least_value, wide]);
            }
            let code = match source_signed {
                true => op::SIGNED_GREATER_THAN,
                false => op::UNSIGNED_GREATER_THAN,
            };
            // A signed source can never pass an unsigned 64-bit end.
            if !(source_signed && most == u64::MAX) {
                let over = self.builder.value(code, truth, &[wide, most_value]);
                wide = self.builder.value(op::SELECT, long, &[over, most_value, wide]);
            }
        }
        let moved = self.resized(wide, width);
        self.cut(moved, target.bits())
    }

    /// The lanes of a float vector as `f32`s.
    fn float_lanes(&mut self, value_id: usize) -> Result<Vec<u32>, String> {
        let type_index = self.air_type(value_id)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or("colours in an aggregate")?;
        let value = self.value(value_id)?;
        let scalar = self.number_type(number);
        Ok((0..lanes)
            .map(|lane| {
                let one = match lanes {
                    1 => value,
                    _ => self.extract(scalar, value, lane),
                };
                self.as_f32(one)
            })
            .collect())
    }

    /// `air.pack.<layout>`: float lanes into one whole number.
    pub(super) fn pack(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&argument)) = (result, arguments.first()) else {
            return Ok(());
        };
        let mut lanes = self.float_lanes(argument)?;
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        if name.contains(".srgb") {
            for lane in lanes.iter_mut().take(3) {
                *lane = self.as_srgb(*lane);
            }
        }
        let fixed = [
            ("unorm4x8", glsl::PACK_UNORM_4X8, 4),
            ("snorm4x8", glsl::PACK_SNORM_4X8, 4),
            ("unorm2x16", glsl::PACK_UNORM_2X16, 2),
            ("snorm2x16", glsl::PACK_SNORM_2X16, 2),
        ];
        let packed = if let Some(&(_, function, count)) = fixed.iter().find(|(layout, ..)| name.contains(layout)) {
            let vector = self.builder.type_vector(float, count);
            let color = self.construct(vector, lanes.get(..count as usize).ok_or("too few lanes")?);
            self.builder.glsl(function, word, &[color])
        } else if let Some(widths) = channel_widths(name) {
            let mut packed = self.builder.constant_u32(0);
            let mut at = 0;
            for (&width, &lane) in widths.iter().zip(&lanes) {
                let zero = self.builder.constant_f32(0.0);
                let one = self.builder.constant_f32(1.0);
                let held = self.builder.glsl(glsl::NUMBER_CLAMP, float, &[lane, zero, one]);
                let scale = self.builder.constant_f32(((1u32 << width) - 1) as f32);
                let scaled = self.builder.value(op::FLOAT_MUL, float, &[held, scale]);
                let whole = self.builder.glsl(glsl::ROUND_EVEN, float, &[scaled]);
                let whole = self.builder.value(op::CONVERT_FLOAT_TO_UNSIGNED, word, &[whole]);
                let shift = self.builder.constant_u32(at);
                let placed = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[whole, shift]);
                packed = self.builder.value(op::BITWISE_OR, word, &[packed, placed]);
                at += width;
            }
            packed
        } else if name.contains("9e5") {
            self.pack_shared_exponent(&lanes)?
        } else if name.contains("111110") || name.contains("11b10") {
            self.pack_small_floats(&lanes)?
        } else {
            return Err(format!("'{name}' is not supported"));
        };
        let type_index = self.air_type(result)?;
        let (number, _) = lanes_of(self.module, type_index).ok_or("a packed value of odd type")?;
        let type_id = self.number_type(number);
        let width = self.builder.width_of(type_id);
        let value = self.resized(packed, width);
        self.define(result, value);
        Ok(())
    }

    /// `air.unpack.<layout>`: one whole number into float lanes.
    pub(super) fn unpack(&mut self, result: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
        let (Some(result), Some(&argument)) = (result, arguments.first()) else {
            return Ok(());
        };
        let raw = self.value(argument)?;
        let raw = self.resized(raw, 32);
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let type_index = self.air_type(result)?;
        let (number, count) = lanes_of(self.module, type_index).ok_or("colours in an aggregate")?;
        let fixed = [
            ("unorm4x8", glsl::UNPACK_UNORM_4X8, 4),
            ("snorm4x8", glsl::UNPACK_SNORM_4X8, 4),
            ("unorm2x16", glsl::UNPACK_UNORM_2X16, 2),
            ("snorm2x16", glsl::UNPACK_SNORM_2X16, 2),
        ];
        let mut lanes: Vec<u32> =
            if let Some(&(_, function, size)) = fixed.iter().find(|(layout, ..)| name.contains(layout)) {
                let vector = self.builder.type_vector(float, size);
                let color = self.builder.glsl(function, vector, &[raw]);
                (0..size).map(|lane| self.extract(float, color, lane)).collect()
            } else if let Some(widths) = channel_widths(name) {
                let mut at = 0;
                widths
                    .iter()
                    .map(|&width| {
                        let shift = self.builder.constant_u32(at);
                        let size = self.builder.constant_u32(width);
                        at += width;
                        let part = self
                            .builder
                            .value(op::BIT_FIELD_UNSIGNED_EXTRACT, word, &[raw, shift, size]);
                        let part = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[part]);
                        let scale = self.builder.constant_f32(((1u32 << width) - 1) as f32);
                        self.builder.value(op::FLOAT_DIV, float, &[part, scale])
                    })
                    .collect()
            } else if name.contains("9e5") {
                self.unpack_shared_exponent(raw)
            } else if name.contains("111110") || name.contains("11b10") {
                self.unpack_small_floats(raw)
            } else {
                return Err(format!("'{name}' is not supported"));
            };
        if name.contains(".srgb") {
            for lane in lanes.iter_mut().take(3) {
                *lane = self.of_srgb(*lane);
            }
        }
        let parts: Vec<u32> = (0..count as usize)
            .map(|lane| {
                let one = lanes
                    .get(lane)
                    .copied()
                    .unwrap_or_else(|| self.builder.constant_f32(1.0));
                self.float_resize(one, Number::Float, number)
            })
            .collect();
        let value = match count {
            1 => parts[0],
            _ => {
                let type_id = self.lanes_type(number, count);
                self.construct(type_id, &parts)
            }
        };
        self.define(result, value);
        Ok(())
    }

    fn as_srgb(&mut self, linear: u32) -> u32 {
        let float = self.builder.type_f32();
        let boolean = self.builder.type_bool();
        let slope = self.builder.constant_f32(12.92);
        let line = self.builder.value(op::FLOAT_MUL, float, &[linear, slope]);
        let exponent = self.builder.constant_f32(1.0 / 2.4);
        let power = self.builder.glsl(glsl::POW, float, &[linear, exponent]);
        let scale = self.builder.constant_f32(1.055);
        let scaled = self.builder.value(op::FLOAT_MUL, float, &[power, scale]);
        let lift = self.builder.constant_f32(0.055);
        let curve = self.builder.value(op::FLOAT_SUB, float, &[scaled, lift]);
        let end = self.every_float(float, SRGB_LINEAR_END);
        let low = self
            .builder
            .value(op::FLOAT_ORDERED_LESS_THAN_EQUAL, boolean, &[linear, end]);
        self.builder.value(op::SELECT, float, &[low, line, curve])
    }

    fn of_srgb(&mut self, encoded: u32) -> u32 {
        let float = self.builder.type_f32();
        let boolean = self.builder.type_bool();
        let slope = self.builder.constant_f32(12.92);
        let line = self.builder.value(op::FLOAT_DIV, float, &[encoded, slope]);
        let lift = self.builder.constant_f32(0.055);
        let lifted = self.builder.value(op::FLOAT_ADD, float, &[encoded, lift]);
        let scale = self.builder.constant_f32(1.055);
        let scaled = self.builder.value(op::FLOAT_DIV, float, &[lifted, scale]);
        let exponent = self.builder.constant_f32(2.4);
        let curve = self.builder.glsl(glsl::POW, float, &[scaled, exponent]);
        let end = self.every_float(float, SRGB_ENCODED_END);
        let low = self
            .builder
            .value(op::FLOAT_ORDERED_LESS_THAN_EQUAL, boolean, &[encoded, end]);
        self.builder.value(op::SELECT, float, &[low, line, curve])
    }

    fn held_from_zero(&mut self, value: u32, most: f32) -> u32 {
        let float = self.builder.type_f32();
        let zero = self.builder.constant_f32(0.0);
        let most = self.builder.constant_f32(most);
        self.builder.glsl(glsl::NUMBER_CLAMP, float, &[value, zero, most])
    }

    fn pack_shared_exponent(&mut self, lanes: &[u32]) -> Result<u32, String> {
        let [red, green, blue, ..] = lanes else {
            return Err("an rgb9e5 value needs three lanes".to_string());
        };
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let signed = self.builder.type_int(32, true);
        let held: Vec<u32> = [*red, *green, *blue]
            .iter()
            .map(|&lane| self.held_from_zero(lane, MOST_SHARED_EXPONENT))
            .collect();
        let pair = self.builder.glsl(glsl::NUMBER_MAX, float, &[held[0], held[1]]);
        let largest = self.builder.glsl(glsl::NUMBER_MAX, float, &[pair, held[2]]);
        // The exponent of the largest channel, at least the smallest the layout has.
        let bits = self.bitcast(word, largest);
        let twenty_three = self.builder.constant_u32(23);
        let raw = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[bits, twenty_three]);
        let raw = self.bitcast(signed, raw);
        // The biased exponent of `f32` less 127, plus 1, plus the layout's bias of 15.
        let bias = self.builder.constant_i32(111);
        let exponent = self.builder.value(op::INTEGER_SUB, signed, &[raw, bias]);
        let zero = self.builder.constant_i32(0);
        let exponent = self.builder.glsl(glsl::SIGNED_MAX, signed, &[exponent, zero]);
        let scale_of = |translator: &mut Self, exponent: u32| {
            let twenty_four = translator.builder.constant_i32(24);
            let power = translator
                .builder
                .value(op::INTEGER_SUB, signed, &[exponent, twenty_four]);
            let one = translator.builder.constant_f32(1.0);
            translator.builder.glsl(glsl::LDEXP, float, &[one, power])
        };
        let round = |translator: &mut Self, lane: u32, scale: u32| {
            let scaled = translator.builder.value(op::FLOAT_DIV, float, &[lane, scale]);
            let half = translator.builder.constant_f32(0.5);
            let raised = translator.builder.value(op::FLOAT_ADD, float, &[scaled, half]);
            translator.builder.value(op::CONVERT_FLOAT_TO_UNSIGNED, word, &[raised])
        };
        let scale = scale_of(self, exponent);
        let top = round(self, largest, scale);
        // Rounding up to 512 needs the next exponent.
        let boolean = self.builder.type_bool();
        let limit = self.builder.constant_u32(512);
        let full = self.builder.value(op::INTEGER_EQUAL, boolean, &[top, limit]);
        let one = self.builder.constant_i32(1);
        let next = self.builder.value(op::INTEGER_ADD, signed, &[exponent, one]);
        let exponent = self.builder.value(op::SELECT, signed, &[full, next, exponent]);
        let scale = scale_of(self, exponent);
        let exponent = self.bitcast(word, exponent);
        let top_shift = self.builder.constant_u32(27);
        let mut packed = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[exponent, top_shift]);
        for (place, &lane) in held.iter().enumerate() {
            let mantissa = round(self, lane, scale);
            let shift = self.builder.constant_u32(place as u32 * 9);
            let placed = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[mantissa, shift]);
            packed = self.builder.value(op::BITWISE_OR, word, &[packed, placed]);
        }
        Ok(packed)
    }

    fn unpack_shared_exponent(&mut self, raw: u32) -> Vec<u32> {
        let float = self.builder.type_f32();
        let word = self.builder.type_u32();
        let signed = self.builder.type_int(32, true);
        let shift = self.builder.constant_u32(27);
        let exponent = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[raw, shift]);
        let exponent = self.bitcast(signed, exponent);
        let bias = self.builder.constant_i32(24);
        let power = self.builder.value(op::INTEGER_SUB, signed, &[exponent, bias]);
        let one = self.builder.constant_f32(1.0);
        let scale = self.builder.glsl(glsl::LDEXP, float, &[one, power]);
        (0..3)
            .map(|place| {
                let shift = self.builder.constant_u32(place * 9);
                let size = self.builder.constant_u32(9);
                let mantissa = self
                    .builder
                    .value(op::BIT_FIELD_UNSIGNED_EXTRACT, word, &[raw, shift, size]);
                let mantissa = self.builder.value(op::CONVERT_UNSIGNED_TO_FLOAT, float, &[mantissa]);
                self.builder.value(op::FLOAT_MUL, float, &[mantissa, scale])
            })
            .collect()
    }

    /// Two 11-bit floats and a 10-bit one, which are halves without a sign and with less mantissa.
    fn pack_small_floats(&mut self, lanes: &[u32]) -> Result<u32, String> {
        if lanes.len() < 3 {
            return Err("an rg11b10 value needs three lanes".to_string());
        }
        let word = self.builder.type_u32();
        let mut packed = self.builder.constant_u32(0);
        for (place, (dropped, most, at)) in [
            (4, MOST_ELEVEN_BITS, 0),
            (4, MOST_ELEVEN_BITS, 11),
            (5, MOST_TEN_BITS, 22),
        ]
        .into_iter()
        .enumerate()
        {
            let held = self.held_from_zero(lanes[place], most);
            let half = self.pack_half(held);
            let round = self.builder.constant_u32(1 << (dropped - 1));
            let raised = self.builder.value(op::INTEGER_ADD, word, &[half, round]);
            let dropped = self.builder.constant_u32(dropped);
            let small = self.builder.value(op::SHIFT_RIGHT_LOGICAL, word, &[raised, dropped]);
            let at = self.builder.constant_u32(at);
            let placed = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[small, at]);
            packed = self.builder.value(op::BITWISE_OR, word, &[packed, placed]);
        }
        Ok(packed)
    }

    fn unpack_small_floats(&mut self, raw: u32) -> Vec<u32> {
        let word = self.builder.type_u32();
        [(0, 11, 4), (11, 11, 4), (22, 10, 5)]
            .into_iter()
            .map(|(at, size, added)| {
                let (at, size) = (self.builder.constant_u32(at), self.builder.constant_u32(size));
                let small = self
                    .builder
                    .value(op::BIT_FIELD_UNSIGNED_EXTRACT, word, &[raw, at, size]);
                let added = self.builder.constant_u32(added);
                let half = self.builder.value(op::SHIFT_LEFT_LOGICAL, word, &[small, added]);
                self.unpack_half(half)
            })
            .collect()
    }
}
