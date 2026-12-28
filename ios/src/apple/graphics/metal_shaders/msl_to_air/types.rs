//! Metal's types as the lowering of source text knows them, and their layout in memory.
//!
//! Used by every file of `msl_to_air`. Uses nothing else. The layout is Metal's: a vector of three
//! takes the room of four, a packed vector takes its numbers' room only, a matrix is its columns.
//!
//! Main parts, in order: `Scalar`, `Type` with its names and layout, textures, and structs.

use std::rc::Rc;

/// The largest number of elements an array or struct may have when it is taken apart.
pub(super) const MOST_ELEMENTS: u64 = 1 << 20;

/// One number's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Scalar {
    Bool,
    Char,
    Uchar,
    Short,
    Ushort,
    Int,
    Uint,
    Long,
    Ulong,
    Half,
    Bfloat,
    Float,
}

impl Scalar {
    pub(super) fn is_float(self) -> bool {
        matches!(self, Self::Half | Self::Bfloat | Self::Float)
    }

    pub(super) fn is_signed(self) -> bool {
        matches!(self, Self::Char | Self::Short | Self::Int | Self::Long) || self.is_float()
    }

    pub(super) fn is_integer(self) -> bool {
        !self.is_float() && self != Self::Bool
    }

    pub(super) fn bits(self) -> u32 {
        match self {
            Self::Bool => 1,
            Self::Char | Self::Uchar => 8,
            Self::Short | Self::Ushort | Self::Half | Self::Bfloat => 16,
            Self::Int | Self::Uint | Self::Float => 32,
            Self::Long | Self::Ulong => 64,
        }
    }

    pub(super) fn bytes(self) -> u64 {
        u64::from(self.bits().max(8) / 8)
    }

    /// The type C arithmetic raises this one to.
    pub(super) fn promoted(self) -> Self {
        match self {
            Self::Bool | Self::Char | Self::Uchar | Self::Short | Self::Ushort => Self::Int,
            other => other,
        }
    }

    /// The kind two numbers meet in, as in C with Metal's small types.
    pub(super) fn meeting(self, other: Self) -> Self {
        if self == other {
            return self.promoted_alone();
        }
        let rank = |scalar: Self| match scalar {
            Self::Float => 12,
            Self::Bfloat => 11,
            Self::Half => 10,
            Self::Ulong => 9,
            Self::Long => 8,
            Self::Uint => 7,
            Self::Int => 6,
            _ => 0,
        };
        let (first, second) = (self.promoted(), other.promoted());
        match rank(first) >= rank(second) {
            true => first,
            false => second,
        }
    }

    /// Two numbers of one kind stay that kind, except the small whole ones.
    fn promoted_alone(self) -> Self {
        match self {
            Self::Half | Self::Bfloat => self,
            other => other.promoted(),
        }
    }

    /// The name in an `air.*` builtin, as `f32` or `i16`.
    pub(super) fn builtin_name(self) -> &'static str {
        match self {
            Self::Bool => "i1",
            Self::Char | Self::Uchar => "i8",
            Self::Short | Self::Ushort => "i16",
            Self::Int | Self::Uint => "i32",
            Self::Long | Self::Ulong => "i64",
            Self::Half => "f16",
            Self::Bfloat => "bf16",
            Self::Float => "f32",
        }
    }

    pub(super) fn metal_name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Char => "char",
            Self::Uchar => "uchar",
            Self::Short => "short",
            Self::Ushort => "ushort",
            Self::Int => "int",
            Self::Uint => "uint",
            Self::Long => "long",
            Self::Ulong => "ulong",
            Self::Half => "half",
            Self::Bfloat => "bfloat",
            Self::Float => "float",
        }
    }

    /// The letter C++ name mangling gives the type, which names a shader's values between stages.
    pub(super) fn mangled(self) -> &'static str {
        match self {
            Self::Bool => "b",
            Self::Char => "c",
            Self::Uchar => "h",
            Self::Short => "s",
            Self::Ushort => "t",
            Self::Int => "i",
            Self::Uint => "j",
            Self::Long => "l",
            Self::Ulong => "m",
            Self::Half => "Dh",
            Self::Bfloat => "Db16_",
            Self::Float => "f",
        }
    }

    pub(super) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => Self::Bool,
            "char" | "int8_t" => Self::Char,
            "uchar" | "uint8_t" | "uchar_t" => Self::Uchar,
            "short" | "int16_t" => Self::Short,
            "ushort" | "uint16_t" => Self::Ushort,
            "int" | "int32_t" | "signed" => Self::Int,
            "uint" | "uint32_t" | "unsigned" => Self::Uint,
            "long" | "int64_t" | "ptrdiff_t" => Self::Long,
            "ulong" | "uint64_t" | "size_t" | "uintptr_t" | "simd_vote" | "simd_vote::vote_t" | "vote_t" => Self::Ulong,
            "half" | "float16_t" => Self::Half,
            "bfloat" => Self::Bfloat,
            "float" | "float32_t" => Self::Float,
            _ => return None,
        })
    }
}

/// The kinds of texture, by the part of the builtins' names they have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum TextureKind {
    One,
    OneArray,
    Two,
    TwoArray,
    TwoMultisampled,
    TwoMultisampledArray,
    Three,
    Cube,
    CubeArray,
    Buffer,
}

impl TextureKind {
    /// How many numbers name a place in one layer.
    pub(super) fn coordinates(self) -> u32 {
        match self {
            Self::One | Self::OneArray | Self::Buffer => 1,
            Self::Two | Self::TwoArray | Self::TwoMultisampled | Self::TwoMultisampledArray => 2,
            Self::Three | Self::Cube | Self::CubeArray => 3,
        }
    }

    pub(super) fn arrayed(self) -> bool {
        matches!(
            self,
            Self::OneArray | Self::TwoArray | Self::TwoMultisampledArray | Self::CubeArray
        )
    }

    pub(super) fn multisampled(self) -> bool {
        matches!(self, Self::TwoMultisampled | Self::TwoMultisampledArray)
    }

    /// The name as the builtins have it, after `texture_` or `depth_`.
    pub(super) fn builtin_name(self) -> &'static str {
        match self {
            Self::One => "1d",
            Self::OneArray => "1d_array",
            Self::Two => "2d",
            Self::TwoArray => "2d_array",
            Self::TwoMultisampled => "2d_ms",
            Self::TwoMultisampledArray => "2d_ms_array",
            Self::Three => "3d",
            Self::Cube => "cube",
            Self::CubeArray => "cube_array",
            Self::Buffer => "buffer_1d",
        }
    }
}

/// What a shader may do with a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Access {
    Sample,
    Read,
    Write,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TextureType {
    pub(super) kind: TextureKind,
    pub(super) depth: bool,
    /// The kind of number a texel has.
    pub(super) texel: Scalar,
    pub(super) access: Access,
}

impl TextureType {
    /// The texture type a name such as `texture2d_array` stands for.
    pub(super) fn named(name: &str) -> Option<(TextureKind, bool)> {
        let (rest, depth) = match name.strip_prefix("depth") {
            Some(rest) => (rest, true),
            None => (name.strip_prefix("texture")?, false),
        };
        let kind = match rest {
            "1d" => TextureKind::One,
            "1d_array" => TextureKind::OneArray,
            "2d" => TextureKind::Two,
            "2d_array" => TextureKind::TwoArray,
            "2d_ms" => TextureKind::TwoMultisampled,
            "2d_ms_array" => TextureKind::TwoMultisampledArray,
            "3d" => TextureKind::Three,
            "cube" => TextureKind::Cube,
            "cube_array" => TextureKind::CubeArray,
            "_buffer" => TextureKind::Buffer,
            _ => return None,
        };
        Some((kind, depth))
    }

    /// The name Apple's compiler writes, as `texture2d<float, sample>`.
    pub(super) fn metal_name(&self) -> String {
        let family = if self.depth { "depth" } else { "texture" };
        let shape = match self.kind {
            TextureKind::Buffer => "_buffer".to_string(),
            kind => kind.builtin_name().to_string(),
        };
        let access = match self.access {
            Access::Sample => "sample",
            Access::Read => "read",
            Access::Write => "write",
            Access::ReadWrite => "read_write",
        };
        format!("{family}{shape}<{}, {access}>", self.texel.metal_name())
    }
}

/// One member of a struct.
#[derive(Clone, Debug)]
pub(super) struct Field {
    pub(super) name: String,
    pub(super) value_type: Type,
    pub(super) attributes: Vec<super::super::msl_types::MslAttribute>,
}

#[derive(Debug)]
pub(super) struct StructType {
    pub(super) name: String,
    pub(super) fields: Vec<Field>,
}

impl PartialEq for StructType {
    fn eq(&self, other: &Self) -> bool {
        // Two instances of one template have one name, so their members are looked at too.
        self.name == other.name
            && self.fields.len() == other.fields.len()
            && self
                .fields
                .iter()
                .zip(&other.fields)
                .all(|(one, two)| one.value_type == two.value_type)
    }
}

impl StructType {
    pub(super) fn field(&self, name: &str) -> Option<(usize, &Field)> {
        self.fields.iter().enumerate().find(|(_, field)| field.name == name)
    }

    /// Where each member starts, and the struct's size with its end padded.
    pub(super) fn layout(&self) -> (Vec<u64>, u64) {
        let mut offsets = Vec::with_capacity(self.fields.len());
        let (mut at, mut widest) = (0u64, 1u64);
        for field in &self.fields {
            let align = field.value_type.align();
            widest = widest.max(align);
            at = at.next_multiple_of(align);
            offsets.push(at);
            at = at.saturating_add(field.value_type.size());
        }
        // C++ gives a struct with nothing in it one byte.
        (
            offsets,
            at.next_multiple_of(widest).max(u64::from(self.fields.is_empty())),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    Void,
    Scalar(Scalar),
    Vector(Scalar, u32),
    Packed(Scalar, u32),
    /// Columns, then rows.
    Matrix(Scalar, u32, u32),
    Array(Rc<Type>, u64),
    Struct(Rc<StructType>),
    /// What it points at, and the AIR address space.
    Pointer(Rc<Type>, u32),
    Atomic(Scalar),
    Texture(Rc<TextureType>),
    Sampler,
    /// A type the shader only hands on, such as `visible_function_table<float(float)>`.
    Opaque(Rc<str>, Rc<[Type]>),
}

/// AIR's address spaces.
pub(super) const THREAD: u32 = 0;
pub(super) const DEVICE: u32 = 1;
pub(super) const CONSTANT: u32 = 2;
pub(super) const THREADGROUP: u32 = 3;

impl Type {
    pub(super) fn vector(scalar: Scalar, count: u32) -> Self {
        match count {
            1 => Self::Scalar(scalar),
            count => Self::Vector(scalar, count),
        }
    }

    pub(super) fn pointer(to: Type, space: u32) -> Self {
        Self::Pointer(Rc::new(to), space)
    }

    /// The number kind and count of a scalar or vector, packed or not.
    pub(super) fn numbers(&self) -> Option<(Scalar, u32)> {
        match self {
            Self::Scalar(scalar) | Self::Atomic(scalar) => Some((*scalar, 1)),
            Self::Vector(scalar, count) | Self::Packed(scalar, count) => Some((*scalar, *count)),
            _ => None,
        }
    }

    /// The type a value of this has outside memory: a packed vector is a vector there.
    pub(super) fn loaded(&self) -> Type {
        match self {
            Self::Packed(scalar, count) => Self::Vector(*scalar, *count),
            Self::Atomic(scalar) => Self::Scalar(*scalar),
            other => other.clone(),
        }
    }

    pub(super) fn size(&self) -> u64 {
        match self {
            Self::Void => 0,
            Self::Scalar(scalar) | Self::Atomic(scalar) => scalar.bytes(),
            Self::Vector(scalar, count) => scalar.bytes() * u64::from(count.next_power_of_two()),
            Self::Packed(scalar, count) => scalar.bytes() * u64::from(*count),
            Self::Matrix(scalar, columns, rows) => u64::from(*columns) * Self::Vector(*scalar, *rows).size(),
            Self::Array(element, count) => element.size().saturating_mul(*count),
            Self::Struct(fields) => fields.layout().1,
            Self::Pointer(..) | Self::Texture(_) | Self::Sampler | Self::Opaque(..) => 8,
        }
    }

    pub(super) fn align(&self) -> u64 {
        match self {
            Self::Void => 1,
            Self::Packed(scalar, _) => scalar.bytes(),
            Self::Matrix(scalar, _, rows) => Self::Vector(*scalar, *rows).size(),
            Self::Array(element, _) => element.align(),
            Self::Struct(fields) => fields
                .fields
                .iter()
                .map(|field| field.value_type.align())
                .max()
                .unwrap_or(1),
            other => other.size().max(1),
        }
    }

    /// Whether a buffer of this holds pointers, textures or samplers, as argument buffers do.
    pub(super) fn holds_resources(&self) -> bool {
        match self {
            Self::Pointer(..) | Self::Texture(_) | Self::Sampler | Self::Opaque(..) => true,
            Self::Array(element, _) => element.holds_resources(),
            Self::Struct(fields) => fields.fields.iter().any(|field| field.value_type.holds_resources()),
            _ => false,
        }
    }

    /// The name Apple's compiler writes in a module's descriptions.
    pub(super) fn metal_name(&self) -> String {
        match self {
            Self::Void => "void".to_string(),
            Self::Scalar(scalar) => scalar.metal_name().to_string(),
            Self::Atomic(_) => "metal::_atomic".to_string(),
            Self::Vector(scalar, count) => format!("{}{count}", scalar.metal_name()),
            Self::Packed(scalar, count) => format!("packed_{}{count}", scalar.metal_name()),
            Self::Matrix(scalar, columns, rows) => format!("{}{columns}x{rows}", scalar.metal_name()),
            Self::Array(element, count) => format!("array<{}, {count}>", element.metal_name()),
            Self::Struct(fields) => fields.name.clone(),
            Self::Pointer(to, _) => to.metal_name(),
            Self::Texture(texture) => texture.metal_name(),
            Self::Sampler => "sampler".to_string(),
            Self::Opaque(name, _) => name.to_string(),
        }
    }
}
