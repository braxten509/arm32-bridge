//! Shader reflection descriptions for Metal buffers, textures, samplers, and struct members.
//!
//! Used by `msl_to_glsl.rs`, `air_to_glsl.rs`, and the Metal runtime's `reflection.rs` to populate
//! `MTLComputePipelineReflection` and `MTLRenderPipelineReflection` objects.
//!
//! Uses `super::glsl_shapes::{Scalar, Shape, StructShape, TextureShape}` and `super::ResourceKind`.
//!
//! Main parts, in order: Metal enum constants, reflection data types, and shape/argument builders.

use super::glsl_shapes::{Scalar, Shape, StructShape, TextureShape};
use super::ResourceKind;

pub const DATA_TYPE_NONE: usize = 0;
pub const DATA_TYPE_STRUCT: usize = 1;
pub const DATA_TYPE_ARRAY: usize = 2;
pub const DATA_TYPE_FLOAT: usize = 3;
pub const DATA_TYPE_FLOAT2X2: usize = 7;
pub const DATA_TYPE_HALF: usize = 16;
pub const DATA_TYPE_HALF2X2: usize = 20;
pub const DATA_TYPE_INT: usize = 29;
pub const DATA_TYPE_UINT: usize = 33;
pub const DATA_TYPE_SHORT: usize = 37;
pub const DATA_TYPE_USHORT: usize = 41;
pub const DATA_TYPE_CHAR: usize = 45;
pub const DATA_TYPE_UCHAR: usize = 49;
pub const DATA_TYPE_BOOL: usize = 53;
pub const DATA_TYPE_POINTER: usize = 60;

pub const ACCESS_READ_ONLY: usize = 0;
pub const ACCESS_READ_WRITE: usize = 1;
pub const ACCESS_WRITE_ONLY: usize = 2;

const TEXTURE_TYPE_ONE_DIMENSIONAL: usize = 0;
const TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY: usize = 1;
const TEXTURE_TYPE_TWO_DIMENSIONAL: usize = 2;
const TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY: usize = 3;
const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE: usize = 4;
const TEXTURE_TYPE_CUBE: usize = 5;
const TEXTURE_TYPE_CUBE_ARRAY: usize = 6;
const TEXTURE_TYPE_THREE_DIMENSIONAL: usize = 7;

/// Reflected member inside a Metal buffer struct (`MTLStructMember`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflectedMember {
    pub name: String,
    pub offset: usize,
    pub data_type: usize,
    pub struct_type: Option<ReflectedStruct>,
    pub array_type: Option<ReflectedArray>,
}

/// Reflected struct layout (`MTLStructType`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflectedStruct {
    pub members: Vec<ReflectedMember>,
    pub byte_size: usize,
    pub alignment: usize,
}

/// Reflected fixed-size array layout (`MTLArrayType`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflectedArray {
    pub element_type: usize,
    pub array_length: usize,
    pub stride: usize,
    pub element_struct: Option<ReflectedStruct>,
    pub element_array: Option<Box<ReflectedArray>>,
}

/// Kind of reflected pipeline binding (`MTLArgumentType` / `MTLBindingType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectedArgumentKind {
    Buffer,
    ThreadgroupMemory,
    Texture,
    Sampler,
}

/// Complete reflection record for one entry-point argument (`MTLArgument` / `MTLBinding`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReflectedArgument {
    pub name: String,
    pub kind: ReflectedArgumentKind,
    pub access: usize,
    pub index: usize,
    pub active: bool,
    pub buffer_alignment: usize,
    pub buffer_data_size: usize,
    pub buffer_data_type: usize,
    pub buffer_struct: Option<ReflectedStruct>,
    pub buffer_array: Option<ReflectedArray>,
    pub texture_type: usize,
    pub texture_data_type: usize,
    pub is_depth_texture: bool,
    /// How many textures or samplers a list holds; 1 for a single one.
    pub array_length: usize,
}

/// Maps a Metal scalar and lane count (1..=4) to its `MTLDataType` code.
pub(crate) fn scalar_data_type(scalar: Scalar, lanes: u32) -> usize {
    let base = match scalar {
        Scalar::Float => DATA_TYPE_FLOAT,
        Scalar::Half => DATA_TYPE_HALF,
        Scalar::Int => DATA_TYPE_INT,
        Scalar::Uint => DATA_TYPE_UINT,
        Scalar::Short => DATA_TYPE_SHORT,
        Scalar::Ushort => DATA_TYPE_USHORT,
        Scalar::Char => DATA_TYPE_CHAR,
        Scalar::Uchar => DATA_TYPE_UCHAR,
        Scalar::Bool => DATA_TYPE_BOOL,
    };
    base + lanes.clamp(1, 4) as usize - 1
}

/// Converts a translated `Shape` into its `MTLDataType`, optional struct tree, and optional array tree.
pub(crate) fn reflect_shape(shape: &Shape) -> (usize, Option<ReflectedStruct>, Option<ReflectedArray>) {
    match shape {
        Shape::Scalar(scalar) => (scalar_data_type(*scalar, 1), None, None),
        Shape::Vector(scalar, lanes) | Shape::Packed(scalar, lanes) => (scalar_data_type(*scalar, *lanes), None, None),
        Shape::Matrix(scalar, columns, rows) => {
            let base = if *scalar == Scalar::Half {
                DATA_TYPE_HALF2X2
            } else {
                DATA_TYPE_FLOAT2X2
            };
            let offset = ((*columns).clamp(2, 4) as usize - 2) * 3 + ((*rows).clamp(2, 4) as usize - 2);
            (base + offset, None, None)
        }
        Shape::Array(element, count) => {
            let (element_type, element_struct, element_array) = reflect_shape(element);
            let array = ReflectedArray {
                element_type,
                array_length: *count as usize,
                stride: element.stride() as usize,
                element_struct,
                element_array: element_array.map(Box::new),
            };
            (DATA_TYPE_ARRAY, None, Some(array))
        }
        Shape::Struct(structure) => (DATA_TYPE_STRUCT, Some(reflect_struct(structure)), None),
    }
}

fn reflect_struct(structure: &StructShape) -> ReflectedStruct {
    let offsets = Shape::field_offsets(structure);
    let members = structure
        .fields
        .iter()
        .zip(offsets)
        .map(|((name, field_shape), offset)| {
            let (data_type, struct_type, array_type) = reflect_shape(field_shape);
            ReflectedMember {
                name: name.clone(),
                offset: offset as usize,
                data_type,
                struct_type,
                array_type,
            }
        })
        .collect();
    let wrapped = Shape::Struct(std::rc::Rc::new(StructShape {
        name: structure.name.clone(),
        fields: structure.fields.clone(),
        packed: structure.packed,
    }));
    ReflectedStruct {
        members,
        byte_size: wrapped.size() as usize,
        alignment: wrapped.alignment() as usize,
    }
}

/// Builds a `ReflectedArgument` for a buffer or threadgroup memory parameter.
pub(crate) fn reflect_buffer(
    name: String,
    index: u32,
    shared: bool,
    writable: bool,
    shape: Option<&Shape>,
    fallback_size: Option<u32>,
    fallback_alignment: Option<u32>,
) -> ReflectedArgument {
    let (data_type, structure, array, size, alignment) = match shape {
        Some(value) => {
            let (kind, structure, array) = reflect_shape(value);
            (
                kind,
                structure,
                array,
                value.size() as usize,
                value.alignment() as usize,
            )
        }
        None => (
            DATA_TYPE_NONE,
            None,
            None,
            fallback_size.unwrap_or(0) as usize,
            fallback_alignment.unwrap_or(4) as usize,
        ),
    };
    ReflectedArgument {
        name,
        kind: if shared {
            ReflectedArgumentKind::ThreadgroupMemory
        } else {
            ReflectedArgumentKind::Buffer
        },
        access: if writable { ACCESS_READ_WRITE } else { ACCESS_READ_ONLY },
        index: index as usize,
        active: true,
        buffer_alignment: alignment.max(1),
        buffer_data_size: size,
        buffer_data_type: data_type,
        buffer_struct: structure,
        buffer_array: array,
        texture_type: 0,
        texture_data_type: DATA_TYPE_NONE,
        is_depth_texture: false,
        array_length: 1,
    }
}

/// Builds a `ReflectedArgument` for a texture parameter.
pub(crate) fn reflect_texture(
    name: String,
    index: u32,
    texture: &TextureShape,
    array_length: usize,
) -> ReflectedArgument {
    let texture_type = match (&texture.kind, texture.one_row) {
        (ResourceKind::Texture2D, true) => TEXTURE_TYPE_ONE_DIMENSIONAL,
        (ResourceKind::Texture2DArray, true) => TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY,
        (ResourceKind::Texture2D, false) => TEXTURE_TYPE_TWO_DIMENSIONAL,
        (ResourceKind::Texture2DArray, false) => TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY,
        (ResourceKind::Texture2DSamples, _) => TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE,
        (ResourceKind::TextureCube, _) => TEXTURE_TYPE_CUBE,
        (ResourceKind::TextureCubeArray, _) => TEXTURE_TYPE_CUBE_ARRAY,
        (ResourceKind::Texture3D, _) => TEXTURE_TYPE_THREE_DIMENSIONAL,
        _ => TEXTURE_TYPE_TWO_DIMENSIONAL,
    };
    let access = if texture.read_write {
        ACCESS_READ_WRITE
    } else if texture.written {
        ACCESS_WRITE_ONLY
    } else {
        ACCESS_READ_ONLY
    };
    ReflectedArgument {
        name,
        kind: ReflectedArgumentKind::Texture,
        access,
        index: index as usize,
        active: true,
        buffer_alignment: 0,
        buffer_data_size: 0,
        buffer_data_type: DATA_TYPE_NONE,
        buffer_struct: None,
        buffer_array: None,
        texture_type,
        texture_data_type: scalar_data_type(texture.sample, 1),
        is_depth_texture: texture.depth,
        array_length,
    }
}

/// Builds a `ReflectedArgument` for a sampler parameter.
pub(crate) fn reflect_sampler(name: String, index: u32, array_length: usize) -> ReflectedArgument {
    ReflectedArgument {
        name,
        kind: ReflectedArgumentKind::Sampler,
        access: ACCESS_READ_ONLY,
        index: index as usize,
        active: true,
        buffer_alignment: 0,
        buffer_data_size: 0,
        buffer_data_type: DATA_TYPE_NONE,
        buffer_struct: None,
        buffer_array: None,
        texture_type: 0,
        texture_data_type: DATA_TYPE_NONE,
        is_depth_texture: false,
        array_length,
    }
}
