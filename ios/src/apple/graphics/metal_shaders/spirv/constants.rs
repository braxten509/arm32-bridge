//! AIR constants as SPIR-V values, and the bytes of the library's global variables.
//!
//! Used by `translator` for every constant operand and by `pointers` for the initial contents of
//! constant tables. Uses `types`, `module_builder` and `bitcode_model`.
//!
//! Main parts, in order: a value from a constant; numbers of each kind (`number_bits` for half and
//! bfloat); and `constant_bytes`, the memory image of a constant.

use super::function_tables::referred_name;
use super::translator::Translator;
use super::types::{lanes_of, member, number_of, size_of, Number};
use crate::apple::graphics::metal_shaders::bitcode_model::{AirConstant, AirGlobalValue, AirType};
use crate::apple::graphics::metal_shaders::function_number;

const DEEPEST: usize = 24;
/// The most bytes of constants one shader may carry.
pub(super) const MOST_TABLE_BYTES: u64 = 1 << 22;

/// The bits of a half that is nearest to `value`.
pub(super) fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let mantissa = bits & 0x007F_FFFF;
    if exponent == 0xFF {
        return sign | 0x7C00 | if mantissa == 0 { 0 } else { 0x200 };
    }
    let exponent = exponent - 127 + 15;
    if exponent >= 31 {
        return sign | 0x7C00;
    }
    let (shifted, shift) = if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        (mantissa | 0x0080_0000, (14 - exponent) as u32)
    } else {
        (mantissa | ((exponent as u32) << 23), 13)
    };
    let kept = shifted >> shift;
    let dropped = shifted & ((1 << shift) - 1);
    let halfway = 1u32 << (shift - 1);
    let up = dropped > halfway || (dropped == halfway && kept & 1 != 0);
    sign | (kept + u32::from(up)) as u16
}

/// The bits a float constant of the given kind has in memory.
fn float_bits(number: Number, value: f32) -> u64 {
    match number {
        Number::Half => u64::from(half_bits(value)),
        Number::BFloat => u64::from(value.to_bits() >> 16),
        _ => u64::from(value.to_bits()),
    }
}

impl Translator<'_> {
    /// One lane of a given kind, from its bits in memory.
    pub(super) fn number_constant(&mut self, number: Number, bits: u64) -> u32 {
        let type_id = self.number_type(number);
        match number {
            Number::Bool => self.builder.constant_bool(bits & 1 != 0),
            Number::Half if self.options.float16 => self.builder.constant_number(type_id, bits),
            Number::Half => {
                let value = half_value(bits as u16);
                self.builder.constant_f32(value)
            }
            Number::BFloat => self.builder.constant_f32(f32::from_bits((bits as u32) << 16)),
            _ => self.builder.constant_number(type_id, bits),
        }
    }

    /// Lanes of the same kind put together as their vector or array.
    fn lanes_constant(&mut self, number: Number, parts: &[u32]) -> u32 {
        if parts.len() == 1 {
            return parts[0];
        }
        let type_id = self.lanes_type(number, parts.len() as u32);
        self.builder.constant_composite(type_id, parts)
    }

    /// The SPIR-V value of the constant behind `value_id`.
    pub(super) fn constant(&mut self, value_id: usize, depth: usize) -> Result<u32, String> {
        if depth > DEEPEST {
            return Err("AIR constant nests too deeply".to_string());
        }
        let module = self.module;
        let Some(constant) = self.find_constant(value_id) else {
            return match module.global_values.get(value_id) {
                Some(AirGlobalValue::Global(index)) => self.global_pointer(value_id, *index),
                // A function's address is its number.
                Some(AirGlobalValue::Function(index)) => {
                    let name = module.functions.get(*index).map(|function| function.name.as_str());
                    let name = referred_name(name.unwrap_or_default());
                    Ok(self.builder.constant_u32(function_number(name)))
                }
                _ => Err(format!("AIR value {value_id} is used before it is defined")),
            };
        };
        let type_index = constant.type_index();
        let type_id = self.value_type_of(type_index)?;
        match constant {
            AirConstant::Zero { .. } => Ok(self.zero(type_id)),
            AirConstant::Integer { value, .. } => {
                let (number, count) = lanes_of(module, type_index).ok_or("a number of odd type")?;
                let part = self.number_constant(number, *value as u64);
                Ok(self.lanes_constant(number, &vec![part; count as usize]))
            }
            AirConstant::Float { value, .. } => {
                let (number, count) = lanes_of(module, type_index).ok_or("a number of odd type")?;
                let part = self.number_constant(number, float_bits(number, *value));
                Ok(self.lanes_constant(number, &vec![part; count as usize]))
            }
            AirConstant::Data { values, .. } => {
                let element = match module.type_at(type_index) {
                    AirType::Vector { element, .. } | AirType::Array { element, .. } => *element,
                    _ => return Err("AIR data of odd shape".to_string()),
                };
                let number = number_of(module, element).ok_or("AIR data of odd shape")?;
                let parts: Vec<u32> = values.iter().map(|&bits| self.number_constant(number, bits)).collect();
                Ok(self.builder.constant_composite(type_id, &parts))
            }
            AirConstant::Aggregate { elements, .. } => {
                let mut parts = Vec::with_capacity(elements.len());
                for &element in elements {
                    parts.push(self.constant(element, depth + 1)?);
                }
                Ok(self.builder.constant_composite(type_id, &parts))
            }
            AirConstant::Cast { operand, .. } => {
                let value = self.constant(*operand, depth + 1)?;
                let from = self.air_type(*operand)?;
                self.reinterpret(value, from, type_index)
            }
            AirConstant::GetElementPtr {
                source_type,
                base,
                indices,
                ..
            } => self.element_address(*source_type, *base, indices),
            AirConstant::Unsupported { .. } => Err("AIR constant expression is not supported".to_string()),
        }
    }

    /// The memory image of a constant, written into `bytes` at `at`.
    pub(super) fn constant_bytes(&mut self, value_id: usize, at: u64, bytes: &mut [u8], depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let module = self.module;
        let Some(constant) = self.find_constant(value_id) else {
            // The address of a function, which is its number, or of another global.
            if let Some(AirGlobalValue::Function(index)) = module.global_values.get(value_id) {
                let name = module.functions.get(*index).map(|function| function.name.as_str());
                let number = function_number(referred_name(name.unwrap_or_default()));
                put(bytes, at, u64::from(number), 8);
            } else if let Some(address) = self.global_address(value_id) {
                put(bytes, at, address, 8);
            }
            return;
        };
        let type_index = constant.type_index();
        match constant {
            AirConstant::Zero { .. } | AirConstant::Unsupported { .. } => {}
            AirConstant::Integer { value, .. } => {
                self.scalar_bytes(type_index, *value as u64, at, bytes);
            }
            AirConstant::Float { value, .. } => {
                if let Some((number, _)) = lanes_of(module, type_index) {
                    self.scalar_bytes(type_index, float_bits(number, *value), at, bytes);
                }
            }
            AirConstant::Data { values, .. } => {
                let element = match module.type_at(type_index) {
                    AirType::Vector { element, .. } | AirType::Array { element, .. } => *element,
                    _ => type_index,
                };
                let stride = size_of(module, element);
                for (index, &bits) in values.iter().enumerate() {
                    put(bytes, at + index as u64 * stride, bits, stride);
                }
            }
            AirConstant::Aggregate { elements, .. } => {
                for (index, &element) in elements.iter().enumerate() {
                    if let Some((_, offset)) = member(module, type_index, index) {
                        self.constant_bytes(element, at + offset, bytes, depth + 1);
                    }
                }
            }
            AirConstant::Cast { operand, .. } => self.constant_bytes(*operand, at, bytes, depth + 1),
            AirConstant::GetElementPtr {
                source_type,
                base,
                indices,
                ..
            } => {
                let offset = self.constant_offset(*source_type, *base, indices);
                if let (Some(address), Some(offset)) = (self.global_address(*base), offset) {
                    put(bytes, at, address.wrapping_add(offset), 8);
                }
            }
        }
    }

    /// A number (or the same number in every lane) into the memory image.
    fn scalar_bytes(&self, type_index: usize, bits: u64, at: u64, bytes: &mut [u8]) {
        let Some((number, count)) = lanes_of(self.module, type_index) else {
            return;
        };
        for lane in 0..u64::from(count) {
            put(bytes, at + lane * number.bytes(), bits, number.bytes());
        }
    }
}

/// Writes the low `count` bytes of `bits` at `at`, as far as they fit.
fn put(bytes: &mut [u8], at: u64, bits: u64, count: u64) {
    let source = bits.to_le_bytes();
    for index in 0..count.min(8) {
        if let Some(byte) = bytes.get_mut((at + index) as usize) {
            *byte = source[index as usize];
        }
    }
}

fn half_value(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1F);
    let mantissa = f32::from(bits & 0x03FF);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}
