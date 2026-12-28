//! What each AIR type is in SPIR-V, and how Metal lays it out in memory.
//!
//! Used by every part of the translator that makes values or reads memory. Uses `module_builder`,
//! `translator` and `bitcode_model`.
//!
//! Main parts, in order: `Number`, the kind of one lane; sizes, alignments and member offsets as
//! Metal's data layout has them; the SPIR-V type that holds a value of an AIR type; and zeros.

use super::translator::Translator;
use crate::apple::graphics::metal_shaders::bitcode_model::{AirModule, AirType};

/// Deepest nesting of types that is followed.
const DEEPEST: usize = 32;
/// The most lanes of a vector that is taken apart lane by lane; Metal's own have four.
const MOST_LANES: u32 = 1024;
/// The most values, members and members' members that one load or store is written out as.
const MOST_PARTS: u64 = 1 << 16;
/// Bytes a pointer takes in memory, in every address space.
pub(super) const POINTER_BYTES: u64 = 8;
pub(super) const DEVICE_SPACE: u32 = 1;
pub(super) const CONSTANT_SPACE: u32 = 2;
pub(super) const GROUP_SPACE: u32 = 3;
pub(super) const THREAD_SPACE: u32 = 0;
/// Tile memory a shader lays out itself, which lies in a buffer here.
pub(super) const IMAGEBLOCK_SPACE: u32 = 4;

/// The kind of one lane of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Number {
    Bool,
    /// A whole number of this many bits.
    Whole(u32),
    Half,
    BFloat,
    Float,
    /// An address: 64 bits for device and constant memory, else 32.
    Pointer(u32),
}

impl Number {
    pub fn is_float(self) -> bool {
        matches!(self, Number::Half | Number::BFloat | Number::Float)
    }

    /// Bits in the value itself.
    pub fn bits(self) -> u32 {
        match self {
            Number::Bool => 1,
            Number::Whole(bits) => bits,
            Number::Half | Number::BFloat => 16,
            Number::Float => 32,
            Number::Pointer(DEVICE_SPACE | CONSTANT_SPACE | IMAGEBLOCK_SPACE) => 64,
            Number::Pointer(_) => 32,
        }
    }

    /// Bytes it takes in memory.
    pub fn bytes(self) -> u64 {
        match self {
            Number::Bool => 1,
            Number::Pointer(_) => POINTER_BYTES,
            other => u64::from(other.bits().div_ceil(8).next_power_of_two()),
        }
    }
}

/// The kind of a scalar type.
pub(super) fn number_of(module: &AirModule, type_index: usize) -> Option<Number> {
    Some(match module.type_at(type_index) {
        AirType::Integer(1) => Number::Bool,
        AirType::Integer(bits) if *bits <= 64 => Number::Whole(*bits),
        AirType::Half => Number::Half,
        AirType::BFloat => Number::BFloat,
        AirType::Float | AirType::Double => Number::Float,
        AirType::Pointer { address_space, .. } => Number::Pointer(*address_space),
        // Textures, samplers and the like are places, held as device addresses are.
        AirType::Opaque(_) => Number::Whole(64),
        _ => return None,
    })
}

/// The kind of each lane of a scalar or vector type, and how many there are.
pub(super) fn lanes_of(module: &AirModule, type_index: usize) -> Option<(Number, u32)> {
    match module.type_at(type_index) {
        AirType::Vector { element, count } => (*count <= MOST_LANES).then_some((number_of(module, *element)?, *count)),
        _ => Some((number_of(module, type_index)?, 1)),
    }
}

/// Sizes stop at the largest number rather than wrap, so that a too large one is seen as such.
fn rounded(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment.max(1)).saturating_mul(alignment.max(1))
}

/// The bytes a value of this type takes, with the padding behind it.
pub(super) fn size_of(module: &AirModule, type_index: usize) -> u64 {
    size_within(module, type_index, 0)
}

fn size_within(module: &AirModule, type_index: usize, depth: usize) -> u64 {
    if depth > DEEPEST {
        return 0;
    }
    match module.type_at(type_index) {
        AirType::Vector { element, count } => size_within(module, *element, depth + 1)
            .saturating_mul(u64::from(*count))
            .clamp(1, 1 << 62)
            .next_power_of_two(),
        AirType::Array { element, count } => size_within(module, *element, depth + 1).saturating_mul(*count),
        AirType::Struct { fields, packed } => {
            let mut end = 0;
            for &field in fields {
                if !packed {
                    end = rounded(end, align_within(module, field, depth + 1));
                }
                end = end.saturating_add(size_within(module, field, depth + 1));
            }
            rounded(end, align_within(module, type_index, depth + 1))
        }
        _ => number_of(module, type_index).map_or(0, Number::bytes),
    }
}

pub(super) fn align_of(module: &AirModule, type_index: usize) -> u64 {
    align_within(module, type_index, 0)
}

fn align_within(module: &AirModule, type_index: usize, depth: usize) -> u64 {
    if depth > DEEPEST {
        return 1;
    }
    match module.type_at(type_index) {
        AirType::Vector { .. } => size_within(module, type_index, depth + 1),
        AirType::Array { element, .. } => align_within(module, *element, depth + 1),
        AirType::Struct { packed: true, .. } => 1,
        AirType::Struct { fields, .. } => fields
            .iter()
            .map(|&field| align_within(module, field, depth + 1))
            .max()
            .unwrap_or(1),
        _ => number_of(module, type_index).map_or(1, Number::bytes),
    }
}

/// Where member `index` of a struct starts.
pub(super) fn field_offset(module: &AirModule, type_index: usize, index: usize) -> u64 {
    let AirType::Struct { fields, packed } = module.type_at(type_index) else {
        return 0;
    };
    let mut end = 0;
    for (position, &field) in fields.iter().enumerate() {
        if !packed {
            end = rounded(end, align_of(module, field));
        }
        if position == index {
            break;
        }
        end = end.saturating_add(size_of(module, field));
    }
    end
}

/// Member `index` of an aggregate or vector: its type and where it starts.
pub(super) fn member(module: &AirModule, type_index: usize, index: usize) -> Option<(usize, u64)> {
    match module.type_at(type_index) {
        AirType::Struct { fields, .. } => {
            let &field = fields.get(index)?;
            Some((field, field_offset(module, type_index, index)))
        }
        AirType::Array { element, .. } | AirType::Vector { element, .. } => {
            let stride = size_of(module, *element);
            Some((*element, (index as u64).saturating_mul(stride)))
        }
        _ => None,
    }
}

/// The members of an aggregate, for one `few_parts` has let through.
pub(super) fn members(module: &AirModule, type_index: usize) -> Option<Vec<(usize, u64)>> {
    let count = match module.type_at(type_index) {
        AirType::Struct { fields, .. } => fields.len(),
        AirType::Array { count, .. } => usize::try_from(*count).ok()?,
        _ => return None,
    };
    (0..count).map(|index| member(module, type_index, index)).collect()
}

/// Whether a value of this type is small enough to be moved part by part.
///
/// It is asked before anything is made as long as the type says: a damaged file can name an array
/// of any length, or arrays of arrays whose parts together pass any memory.
pub(super) fn few_parts(module: &AirModule, type_index: usize) -> bool {
    let mut left = MOST_PARTS;
    count_parts(module, type_index, 0, &mut left)
}

/// Takes the parts of a type from `left`, answering false once they pass it.
fn count_parts(module: &AirModule, type_index: usize, depth: usize, left: &mut u64) -> bool {
    let Some(rest) = left.checked_sub(1).filter(|_| depth <= DEEPEST) else {
        return false;
    };
    *left = rest;
    match module.type_at(type_index) {
        AirType::Struct { fields, .. } => {
            let mut fields = fields.iter();
            fields.all(|&field| count_parts(module, field, depth + 1, left))
        }
        AirType::Array { element, count } => {
            let before = *left;
            if *count == 0 {
                return true;
            }
            if !count_parts(module, *element, depth + 1, left) {
                return false;
            }
            // The other elements take as much as the first did.
            let others = (before - *left).checked_mul(*count - 1);
            let rest = others.and_then(|others| left.checked_sub(others));
            rest.map(|rest| *left = rest).is_some()
        }
        _ => true,
    }
}

impl Translator<'_> {
    /// The SPIR-V type one lane of this kind is held in.
    pub(super) fn number_type(&mut self, number: Number) -> u32 {
        match number {
            Number::Bool => self.builder.type_bool(),
            Number::Whole(bits) => {
                let width = self.register_width(bits);
                self.builder.type_int(width, false)
            }
            Number::Half if self.options.float16 => {
                self.needs.insert(super::SpirvNeeds::FLOAT16);
                self.builder.type_float(16)
            }
            Number::Half | Number::BFloat | Number::Float => self.builder.type_f32(),
            Number::Pointer(DEVICE_SPACE | CONSTANT_SPACE | IMAGEBLOCK_SPACE) => self.builder.type_int(64, false),
            Number::Pointer(_) => self.builder.type_u32(),
        }
    }

    /// The width of the register that holds a whole number of `bits` bits.
    pub(super) fn register_width(&mut self, bits: u32) -> u32 {
        match bits {
            8 if self.options.int8 => {
                self.needs.insert(super::SpirvNeeds::INT8);
                8
            }
            16 if self.options.int16 => {
                self.needs.insert(super::SpirvNeeds::INT16);
                16
            }
            0..=32 => 32,
            _ => 64,
        }
    }

    /// The type of `count` lanes of a kind: a vector when SPIR-V has one, else an array.
    pub(super) fn lanes_type(&mut self, number: Number, count: u32) -> u32 {
        let scalar = self.number_type(number);
        match count {
            0 | 1 => scalar,
            2..=4 => self.builder.type_vector(scalar, count),
            _ => self.builder.type_array(scalar, count),
        }
    }

    /// The SPIR-V type that holds a value of an AIR type.
    pub(super) fn value_type_of(&mut self, type_index: usize) -> Result<u32, String> {
        self.make_type(type_index, 0)
    }

    fn make_type(&mut self, type_index: usize, depth: usize) -> Result<u32, String> {
        // Every type is made once, however often others name it.
        if let Some(&known) = self.type_cache.get(&type_index) {
            return Ok(known);
        }
        if depth > DEEPEST {
            return Err("AIR type nests too deeply".to_string());
        }
        let module = self.module;
        let made = match module.type_at(type_index) {
            AirType::Vector { element, count } => {
                let number = number_of(module, *element).ok_or("a vector of something other than numbers")?;
                self.lanes_type(number, *count)
            }
            AirType::Array { element, count } => {
                let element = self.make_type(*element, depth + 1)?;
                let count = u32::try_from(*count).map_err(|_| "an array is too long")?;
                if count == 0 {
                    self.builder.type_u32()
                } else {
                    self.builder.type_array(element, count)
                }
            }
            AirType::Struct { fields, .. } => {
                let mut parts = Vec::with_capacity(fields.len());
                for &field in fields {
                    parts.push(self.make_type(field, depth + 1)?);
                }
                self.builder.type_struct(&parts)
            }
            AirType::Void => self.builder.type_void(),
            other => {
                let number =
                    number_of(module, type_index).ok_or_else(|| format!("AIR type {other:?} is not supported"))?;
                self.number_type(number)
            }
        };
        self.type_cache.insert(type_index, made);
        Ok(made)
    }

    /// Zero of a SPIR-V type.
    pub(super) fn zero(&mut self, type_id: u32) -> u32 {
        if self.builder.is_bool(type_id) && self.builder.lanes_of(type_id) == 1 {
            return self.builder.constant_bool(false);
        }
        self.builder.constant_null(type_id)
    }
}
