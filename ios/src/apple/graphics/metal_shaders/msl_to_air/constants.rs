//! Names a program or the standard library gives outside any function.
//!
//! Used by `expressions`. Uses `value`, `convert` and `resolve`. A function constant has the value
//! the game gave, or zeros. A constant table becomes one variable of constant memory.
//!
//! Main parts, in order: `program_value`, function constants, and the library's named numbers.

use std::collections::HashMap;

use super::super::msl_types::AddressSpace;
use super::resolve::plain_name;
use super::types::{Scalar, Type, CONSTANT};
use super::value::{Lowerer, Operand, Place, Value};

/// How many of the program's constants may wait on one another.
const MOST_CHAINED: usize = 64;

/// The standard library's numbers, without the `_F` or `_H` that says which float.
const NAMED_NUMBERS: &[(&str, f64)] = &[
    ("M_E", std::f64::consts::E),
    ("M_LOG2E", std::f64::consts::LOG2_E),
    ("M_LOG10E", std::f64::consts::LOG10_E),
    ("M_LN2", std::f64::consts::LN_2),
    ("M_LN10", std::f64::consts::LN_10),
    ("M_PI", std::f64::consts::PI),
    ("M_PI_2", std::f64::consts::FRAC_PI_2),
    ("M_PI_4", std::f64::consts::FRAC_PI_4),
    ("M_1_PI", std::f64::consts::FRAC_1_PI),
    ("M_2_PI", std::f64::consts::FRAC_2_PI),
    ("M_2_SQRTPI", std::f64::consts::FRAC_2_SQRT_PI),
    ("M_SQRT2", std::f64::consts::SQRT_2),
    ("M_SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
];

impl Lowerer<'_> {
    /// What a name the program declares outside its functions stands for.
    pub(super) fn program_value(&mut self, name: &str) -> Result<Option<Operand>, String> {
        let program = self.program;
        if let Some(constant) = program.constants.iter().find(|item| item.constant.name == name) {
            let written = constant.value_type.clone();
            let names = Default::default();
            let kind = self.types.resolve(&written, AddressSpace::None, &names)?;
            let value = self.given_value(&kind, constant.given.as_deref())?;
            return Ok(Some(Operand::Value(value)));
        }
        if let Some(sampler) = program.samplers.iter().find(|item| item.name == name) {
            let value = self.written_sampler(sampler.settings);
            return Ok(Some(Operand::Value(value)));
        }
        if let Some(known) = self.globals.get(name) {
            return Ok(Some(Operand::Place(known.clone())));
        }
        if let Some(value) = self.finished.get(name) {
            return Ok(Some(Operand::Value(value.clone())));
        }
        let Some(global) = program.globals.iter().rev().find(|item| item.name == name) else {
            return Ok(None);
        };
        let written = global.value_type.clone();
        let names = Default::default();
        let kind = self.types.resolve(&written, AddressSpace::Constant, &names)?;
        // The value is worked out with the program's names only, not the function's.
        let scopes = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
        let template_names = std::mem::take(&mut self.names);
        if self.evaluating.iter().any(|item| item == name) {
            return Err(format!("the constant '{name}' is defined by itself"));
        }
        if self.evaluating.len() >= MOST_CHAINED {
            return Err(format!("too many constants lead to '{name}'"));
        }
        self.evaluating.push(name.to_string());
        let value = match &global.initializer {
            Some(initializer) => self.initial(initializer, &kind).map(Some),
            None => Ok(None),
        };
        self.evaluating.pop();
        self.scopes = scopes;
        self.names = template_names;
        let value = value?;
        if let Some(value) = &value {
            if matches!(kind, Type::Scalar(_) | Type::Vector(..) | Type::Matrix(..)) {
                // One made by instructions belongs to the place that ran them.
                if self.builder.module.constant(value.id).is_some() {
                    self.finished.insert(name.to_string(), value.clone());
                }
                return Ok(Some(Operand::Value(value.clone())));
            }
        }
        let memory = self.builder.memory_type(&kind);
        let initializer = value.as_ref().map(|value| value.id);
        if initializer.is_some_and(|id| self.builder.module.constant(id).is_none()) {
            // A value made as the shader runs is kept by the thread.
            let room = self.variable(&kind);
            if let Some(value) = value {
                self.store_place(&room, &value)?;
            }
            return Ok(Some(Operand::Place(room)));
        }
        let address = self.builder.global(memory, CONSTANT, initializer);
        let place = Place::new(address, kind, CONSTANT);
        self.globals.insert(name.to_string(), place.clone());
        Ok(Some(Operand::Place(place)))
    }

    /// The value the game gave a function constant of a type, as the bytes it gave.
    pub(super) fn given_value(&mut self, kind: &Type, bytes: Option<&[u8]>) -> Result<Value, String> {
        let Some((scalar, count)) = kind.numbers() else {
            return Err(format!("a function constant of '{}'", kind.metal_name()));
        };
        let size = scalar.bytes() as usize;
        let mut parts = Vec::with_capacity(count as usize);
        for lane in 0..count as usize {
            let mut whole = [0u8; 8];
            if let Some(given) = bytes.and_then(|bytes| bytes.get(lane * size..(lane + 1) * size)) {
                whole[..size].copy_from_slice(given);
            }
            let bits = u64::from_le_bytes(whole);
            let value = match scalar {
                Scalar::Half => self.float_constant(scalar, half_value(bits as u16)),
                Scalar::Bfloat => self.float_constant(scalar, f32::from_bits((bits as u32) << 16)),
                Scalar::Float => self.float_constant(scalar, f32::from_bits(bits as u32)),
                Scalar::Bool => self.int_constant(scalar, i64::from(bits != 0)),
                _ => self.int_constant(scalar, bits as i64),
            };
            parts.push(value.id);
        }
        Ok(self.gather_lanes(scalar, &parts))
    }

    /// `M_PI_F`, `FLT_MAX`, `mem_flags::mem_device` and the like.
    pub(super) fn library_constant(&mut self, name: &str) -> Option<Value> {
        let name = plain_name(name);
        let flag = match name {
            "mem_flags::mem_none" => Some(0),
            "mem_flags::mem_device" => Some(1),
            "mem_flags::mem_threadgroup" => Some(2),
            "mem_flags::mem_texture" => Some(4),
            "mem_flags::mem_threadgroup_imageblock" => Some(8),
            "memory_order_relaxed" | "memory_order::relaxed" => Some(0),
            "memory_order_acquire" | "memory_order::acquire" => Some(2),
            "memory_order_release" | "memory_order::release" => Some(3),
            "memory_order_acq_rel" | "memory_order::acq_rel" => Some(4),
            "memory_order_seq_cst" | "memory_order::seq_cst" => Some(5),
            "thread_scope_thread" | "thread_scope::thread" => Some(0),
            "thread_scope_threadgroup" | "thread_scope::threadgroup" => Some(1),
            "thread_scope_device" | "thread_scope::device" => Some(2),
            "thread_scope_simdgroup" | "thread_scope::simdgroup" => Some(4),
            "component::x" => Some(0),
            "component::y" => Some(1),
            "component::z" => Some(2),
            "component::w" => Some(3),
            "INT_MAX" => Some(i64::from(i32::MAX)),
            "INT_MIN" => Some(i64::from(i32::MIN)),
            "SHRT_MAX" => Some(i64::from(i16::MAX)),
            "SHRT_MIN" => Some(i64::from(i16::MIN)),
            "CHAR_MAX" | "SCHAR_MAX" => Some(i64::from(i8::MAX)),
            "CHAR_MIN" | "SCHAR_MIN" => Some(i64::from(i8::MIN)),
            "USHRT_MAX" => Some(i64::from(u16::MAX)),
            "UCHAR_MAX" => Some(i64::from(u8::MAX)),
            _ => None,
        };
        if let Some(flag) = flag {
            return Some(self.int_constant(Scalar::Int, flag));
        }
        match name {
            "UINT_MAX" => return Some(self.int_constant(Scalar::Uint, i64::from(u32::MAX))),
            "LONG_MAX" => return Some(self.int_constant(Scalar::Long, i64::MAX)),
            "LONG_MIN" => return Some(self.int_constant(Scalar::Long, i64::MIN)),
            "ULONG_MAX" => return Some(self.int_constant(Scalar::Ulong, -1)),
            "INFINITY" | "HUGE_VALF" => return Some(self.float_constant(Scalar::Float, f32::INFINITY)),
            "HUGE_VALH" => return Some(self.float_constant(Scalar::Half, f32::INFINITY)),
            "NAN" => return Some(self.float_constant(Scalar::Float, f32::NAN)),
            "MAXFLOAT" | "FLT_MAX" => return Some(self.float_constant(Scalar::Float, f32::MAX)),
            "FLT_MIN" => return Some(self.float_constant(Scalar::Float, f32::MIN_POSITIVE)),
            "FLT_EPSILON" => return Some(self.float_constant(Scalar::Float, f32::EPSILON)),
            "MAXHALF" | "HALF_MAX" => return Some(self.float_constant(Scalar::Half, 65504.0)),
            "HALF_MIN" => return Some(self.float_constant(Scalar::Half, 6.103_515_6e-5)),
            "HALF_EPSILON" => return Some(self.float_constant(Scalar::Half, 9.765_625e-4)),
            _ => {}
        }
        let (base, scalar) = match (name.strip_suffix("_F"), name.strip_suffix("_H")) {
            (Some(base), _) => (base, Scalar::Float),
            (_, Some(base)) => (base, Scalar::Half),
            _ => return None,
        };
        let &(_, number) = NAMED_NUMBERS.iter().find(|(known, _)| *known == base)?;
        Some(self.float_constant(scalar, number as f32))
    }
}

/// The number a 16-bit float's bits stand for.
pub(super) fn half_value(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = u32::from(bits >> 10 & 0x1f);
    let fraction = u32::from(bits & 0x3ff);
    let magnitude = match exponent {
        0 => return f32::from_bits(sign | (fraction as f32 * (1.0 / 16_777_216.0)).to_bits()),
        31 => 0x7f80_0000 | fraction << 13,
        _ => (exponent + 112) << 23 | fraction << 13,
    };
    f32::from_bits(sign | magnitude)
}
