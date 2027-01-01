//! State of one AIR function being turned into GLSL: values, types, constants and text so far.
//!
//! Used by the `air_instructions`, `air_memory`, `air_intrinsics` and `air_to_glsl` modules.
//! Every SSA result becomes a variable declared at the top of `main`, so it stays visible across
//! the basic-block switch. Uses `bitcode_model`, `glsl_shapes` and `glsl_memory`.
//!
//! Main parts, in order: `Operand`, `Pointer`, `Buffer`, `Emitter` with its type, value and
//! constant lookups, and private constant formatting.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

use super::air_metadata::function_constant;
use super::air_samplers::TextureUse;
use super::bitcode_model::{AirConstant, AirFunction, AirGlobalValue, AirModule, AirType};
use super::glsl_memory::{Offset, Words};
use super::glsl_shapes::{float_literal, int_literal, struct_declaration, Scalar, Shape, StructShape, TextureShape};
use super::{ArgumentLayout, ConstantValues, HeldResource, ResourceBinding, ShaderStage};

/// Deepest nesting of types or constants that is followed before giving up.
const MAX_DEPTH: usize = 16;
/// Largest array the translator spells out.
const MAX_ARRAY_LENGTH: u64 = 4096;
/// Largest byte size of an array, which bounds the text a load of it can grow to.
const MAX_ARRAY_BYTES: u64 = 65_536;

/// What one LLVM value ID stands for in the GLSL.
#[derive(Clone, Debug)]
pub(crate) enum Operand {
    Value(String),
    Pointer(Pointer),
    /// A sampler argument, by its Metal index.
    Sampler(u32),
    Texture {
        name: String,
        texture: TextureShape,
        metal_index: u32,
    },
    /// One of several things from an argument buffer, by how far into it the shader looks.
    Choice {
        moved: String,
        options: Vec<(u64, Operand)>,
    },
}

/// A pointer, which GLSL lacks, kept as what it points into.
#[derive(Clone, Debug)]
pub(crate) enum Pointer {
    /// A GLSL variable or a member of one.
    Variable { path: String, shape: Shape },
    /// A byte position in a Metal buffer, with the pointed-at type when known.
    Buffer {
        buffer: usize,
        offset: Offset,
        pointee: Option<usize>,
    },
}

/// One Metal buffer argument and how much of it the shader reaches.
#[derive(Clone, Debug)]
pub(crate) struct Buffer {
    pub(crate) metal_index: u32,
    pub(crate) words: Words,
    pub(crate) used_bytes: u64,
    pub(crate) indexed_at_run_time: bool,
    /// Memory one compute threadgroup shares, which the game sizes or fixes in the shader type.
    pub(crate) shared: bool,
    /// Fixed byte size from `air.buffer_size` when all uses of a shared slot have a known size.
    pub(crate) fixed_bytes: Option<u64>,
    /// What it holds when it is an argument buffer.
    pub(crate) layout: Option<ArgumentLayout>,
}

/// The function being translated and the GLSL produced for it.
pub(crate) struct Emitter<'a> {
    pub(crate) module: &'a AirModule,
    pub(crate) function: &'a AirFunction,
    pub(crate) stage: ShaderStage,
    pub(crate) operands: HashMap<usize, Operand>,
    pub(crate) buffers: Vec<Buffer>,
    pub(crate) texture_uses: Vec<TextureUse>,
    /// What the shader takes out of argument buffers.
    pub(crate) held: Vec<HeldResource>,
    /// The pictures a kernel writes, in the order of their places.
    pub(crate) written: Vec<ResourceBinding>,
    /// The values the game gave for the library's constants.
    pub(crate) constants: &'a ConstantValues,
    /// Set when the shader reads a value the library computes before `main`.
    pub(crate) needs_set_up: bool,
    /// The color targets it reads back, which are declared with all four lanes.
    pub(crate) read_colors: Vec<u32>,
    /// Struct types in the order they must be declared, by LLVM type index.
    structs: Vec<(usize, Rc<StructShape>)>,
    pub(crate) globals: String,
    pub(crate) locals: String,
    pub(crate) body: String,
    pub(crate) indent: usize,
}

impl<'a> Emitter<'a> {
    pub(crate) fn new(
        module: &'a AirModule,
        function: &'a AirFunction,
        stage: ShaderStage,
        constants: &'a ConstantValues,
    ) -> Self {
        Self {
            module,
            function,
            stage,
            operands: HashMap::new(),
            buffers: Vec::new(),
            texture_uses: Vec::new(),
            held: Vec::new(),
            written: Vec::new(),
            constants,
            needs_set_up: false,
            read_colors: Vec::new(),
            structs: Vec::new(),
            globals: String::new(),
            locals: String::new(),
            body: String::new(),
            indent: 1,
        }
    }

    /// Turns to another function of the module, keeping what is declared; gives back the text so far.
    pub(crate) fn turn_to(&mut self, function: &'a AirFunction) -> (String, String) {
        self.function = function;
        let globals = self.module.global_values.len();
        self.operands.retain(|&id, _| id < globals);
        (std::mem::take(&mut self.locals), std::mem::take(&mut self.body))
    }

    /// The global value a constant pointer leads to, by value ID.
    pub(crate) fn global_behind(&self, value_id: usize) -> Option<usize> {
        let mut current = value_id;
        for _ in 0..MAX_DEPTH {
            if let Some(AirGlobalValue::Global(_)) = self.module.global_values.get(current) {
                return Some(current);
            }
            current = match self.find_constant(current)? {
                AirConstant::Cast { operand, .. } => *operand,
                AirConstant::GetElementPtr { base, .. } => *base,
                _ => return None,
            };
        }
        None
    }

    /// Whether the game gave a value for the constant behind a pointer.
    pub(crate) fn has_constant(&self, value_id: usize) -> bool {
        self.global_behind(value_id)
            .and_then(|global| function_constant(self.module, global))
            .is_some_and(|constant| self.constants.bytes(&constant).is_some())
    }

    /// Appends one indented line to the body of `main`.
    pub(crate) fn line(&mut self, text: &str) {
        let _ = writeln!(self.body, "{:width$}{text}", "", width = self.indent * 4);
    }

    /// Declares a variable at the top of `main`.
    pub(crate) fn local(&mut self, shape: &Shape, name: &str) {
        let _ = writeln!(self.locals, "    {};", shape.declare(name));
    }

    pub(crate) fn struct_declarations(&self) -> String {
        self.structs
            .iter()
            .map(|(_, shape)| struct_declaration(shape))
            .collect()
    }

    pub(crate) fn value_type(&self, value_id: usize) -> Result<usize, String> {
        if let Some(&type_index) = self.function.value_types.get(&value_id) {
            return Ok(type_index);
        }
        self.module
            .constant(value_id)
            .map(AirConstant::type_index)
            .ok_or_else(|| format!("AIR value {value_id} has no type"))
    }

    pub(crate) fn shape(&mut self, type_index: usize) -> Result<Shape, String> {
        self.shape_within(type_index, 0)
    }

    pub(crate) fn value_shape(&mut self, value_id: usize) -> Result<Shape, String> {
        let type_index = self.value_type(value_id)?;
        self.shape(type_index)
    }

    fn shape_within(&mut self, type_index: usize, depth: usize) -> Result<Shape, String> {
        if depth > MAX_DEPTH {
            return Err("AIR type nests too deeply".to_string());
        }
        let module = self.module;
        Ok(match module.type_at(type_index) {
            AirType::Half | AirType::BFloat => Shape::Scalar(Scalar::Half),
            AirType::Float => Shape::Scalar(Scalar::Float),
            AirType::Integer(1) => Shape::Scalar(Scalar::Bool),
            AirType::Integer(8) => Shape::Scalar(Scalar::Char),
            AirType::Integer(16) => Shape::Scalar(Scalar::Short),
            // 64-bit integers only appear as indices, which fit in 32 bits.
            AirType::Integer(32 | 64) => Shape::Scalar(Scalar::Int),
            AirType::Vector { element, count } if (1..=4).contains(count) => {
                match self.shape_within(*element, depth + 1)? {
                    Shape::Scalar(base) => Shape::of(base, *count),
                    _ => return Err("AIR vector of non-scalars".to_string()),
                }
            }
            // A place in an argument buffer, whose 8 bytes the shader never sees as numbers.
            AirType::Pointer { .. } => Shape::Vector(Scalar::Int, 2),
            AirType::Array { element, count } if (1..=MAX_ARRAY_LENGTH).contains(count) => {
                let element = self.shape_within(*element, depth + 1)?;
                if element.stride().saturating_mul(*count) > MAX_ARRAY_BYTES {
                    return Err("AIR array is too large".to_string());
                }
                Shape::Array(Box::new(element), *count as u32)
            }
            AirType::Struct { fields, packed } => {
                if let Some((_, shape)) = self.structs.iter().find(|(index, _)| *index == type_index) {
                    return Ok(Shape::Struct(shape.clone()));
                }
                let mut shapes = Vec::with_capacity(fields.len());
                for (position, &field) in fields.iter().enumerate() {
                    shapes.push((format!("f{position}"), self.shape_within(field, depth + 1)?));
                }
                if shapes.is_empty() {
                    return Err("empty structs are not supported".to_string());
                }
                let shape = Rc::new(StructShape {
                    name: format!("S{type_index}"),
                    fields: shapes,
                    packed: *packed,
                });
                self.structs.push((type_index, shape.clone()));
                Shape::Struct(shape)
            }
            other => return Err(format!("AIR type {other:?} is not supported")),
        })
    }

    /// The GLSL expression for a value that is not a pointer, texture or sampler.
    pub(crate) fn value(&mut self, value_id: usize) -> Result<String, String> {
        if let Some(operand) = self.operands.get(&value_id) {
            return match operand {
                Operand::Value(text) => Ok(text.clone()),
                _ => Err("AIR uses a pointer or texture as a plain value".to_string()),
            };
        }
        self.constant_value(value_id, 0)
    }

    /// The integer behind a constant value ID.
    pub(crate) fn constant_integer(&self, value_id: usize) -> Option<i64> {
        match self.find_constant(value_id)? {
            AirConstant::Integer { value, .. } => Some(*value),
            AirConstant::Zero { .. } => Some(0),
            _ => None,
        }
    }

    pub(crate) fn find_constant(&self, value_id: usize) -> Option<&'a AirConstant> {
        let function: &'a AirFunction = self.function;
        let module: &'a AirModule = self.module;
        function
            .local_constants
            .get(&value_id)
            .or_else(|| module.constant(value_id))
    }

    fn constant_value(&mut self, value_id: usize, depth: usize) -> Result<String, String> {
        if depth > MAX_DEPTH {
            return Err("AIR constant nests too deeply".to_string());
        }
        let constant = self
            .find_constant(value_id)
            .ok_or_else(|| format!("AIR value {value_id} is used before it is defined"))?;
        let shape = self.shape(constant.type_index())?;
        match constant {
            AirConstant::Zero { .. } => Ok(shape.zero()),
            AirConstant::Integer { value, .. } => Ok(splat(&shape, scalar_literal(&shape, *value as u64))),
            AirConstant::Float { value, .. } => Ok(splat(&shape, float_literal(*value))),
            AirConstant::Aggregate { elements, .. } => {
                let mut items = Vec::with_capacity(elements.len());
                for &element in elements {
                    items.push(self.constant_value(element, depth + 1)?);
                }
                Ok(format!("{}({})", shape.glsl(), items.join(", ")))
            }
            AirConstant::Data { values, .. } => {
                let element = match &shape {
                    Shape::Array(element, _) => (**element).clone(),
                    other => Shape::Scalar(other.base().ok_or_else(|| "AIR data of odd shape".to_string())?),
                };
                let items: Vec<String> = values.iter().map(|&bits| scalar_literal(&element, bits)).collect();
                Ok(format!("{}({})", shape.glsl(), items.join(", ")))
            }
            _ => Err("AIR constant expression is not supported".to_string()),
        }
    }
}

/// Spells raw bytes, as a game hands them over, as a value of `shape`; missing ones are zero.
pub(crate) fn literal_of_bytes(shape: &Shape, bytes: &[u8]) -> String {
    let size = shape.base().map_or(0, |base| base.size() as usize);
    let lane = |index: usize| {
        let start = index * size;
        let bits = bytes.get(start..start + size).unwrap_or_default();
        let bits = bits.iter().rev().fold(0u64, |bits, &byte| bits << 8 | u64::from(byte));
        scalar_literal(shape, bits)
    };
    if shape.lanes() == 1 {
        return lane(0);
    }
    let items: Vec<String> = (0..shape.lanes() as usize).map(lane).collect();
    format!("{}({})", shape.glsl(), items.join(", "))
}

/// Fills every lane of a vector shape with one literal.
fn splat(shape: &Shape, literal: String) -> String {
    if shape.lanes() > 1 {
        format!("{}({literal})", shape.glsl())
    } else {
        literal
    }
}

/// Spells a raw element bit pattern as a literal of the scalar shape.
fn scalar_literal(shape: &Shape, bits: u64) -> String {
    match shape.base() {
        Some(Scalar::Float) => float_literal(f32::from_bits(bits as u32)),
        Some(Scalar::Half) => float_literal(half_to_float(bits as u16)),
        Some(Scalar::Bool) => (if bits & 1 != 0 { "true" } else { "false" }).to_string(),
        Some(Scalar::Char) => int_literal(i32::from(bits as u8 as i8)),
        Some(Scalar::Short) => int_literal(i32::from(bits as u16 as i16)),
        Some(Scalar::Uchar | Scalar::Ushort | Scalar::Uint) => format!("{}u", bits as u32),
        _ => int_literal(bits as u32 as i32),
    }
}

fn half_to_float(bits: u16) -> f32 {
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
