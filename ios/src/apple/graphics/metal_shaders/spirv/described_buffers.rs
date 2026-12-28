//! What reflection says lies in a buffer, read from the buffer's description.
//!
//! Used by `arguments`. Uses the folder's metadata reader and reflection types. A description
//! names every member as the shader wrote it, which the LLVM type of the pointer does not.
//!
//! Main parts, in order: `describe_buffer`, a struct's members and one member's kind.

use super::super::air_metadata::Description;
use super::super::bitcode_model::AirModule;
use super::super::glsl_shapes::{Scalar, Shape};
use super::super::reflection::{reflect_shape, ReflectedArgument, ReflectedArray, ReflectedMember, ReflectedStruct};
use super::super::{DATA_TYPE_ARRAY, DATA_TYPE_NONE, DATA_TYPE_POINTER, DATA_TYPE_STRUCT};

/// `MTLDataTypeTexture` and `MTLDataTypeSampler`, for what an argument buffer holds.
const DATA_TYPE_TEXTURE: usize = 58;
const DATA_TYPE_SAMPLER: usize = 59;
/// How deep structs within structs are read.
const DEEPEST: u32 = 8;
/// The most members one struct is reported with.
const MOST_MEMBERS: usize = 1024;

/// Says what the buffer holds where its description does: a struct by its members, or a plain
/// value the pointer's type did not tell.
pub(super) fn describe_buffer(module: &AirModule, description: &Description<'_>, argument: &mut ReflectedArgument) {
    let size = description.integer_after("air.arg_type_size");
    let types = description.position_of("air.struct_type_info");
    if let Some(node) = types.and_then(|at| description.node_at(at + 1)) {
        let Some((members, alignment)) = read_members(module, node, 0) else {
            return;
        };
        let byte_size = size.map_or(argument.buffer_data_size, |size| size as usize);
        let alignment = description
            .integer_after("air.arg_type_align_size")
            .map_or(alignment, |alignment| alignment as usize);
        argument.buffer_data_type = DATA_TYPE_STRUCT;
        argument.buffer_data_size = byte_size;
        argument.buffer_alignment = alignment.max(1);
        argument.buffer_struct = Some(ReflectedStruct {
            members,
            byte_size,
            alignment,
        });
        argument.buffer_array = None;
        return;
    }
    // The name tells an unsigned number from a signed one, which the pointer's type does not.
    let name = description
        .position_of("air.arg_type_name")
        .and_then(|at| description.string_at(at + 1));
    let shape = name.and_then(|name| match name {
        "void" => Some(Shape::Scalar(Scalar::Char)),
        other => Shape::parse(other),
    });
    if let Some(shape) = shape {
        let (data_type, structure, array) = reflect_shape(&shape);
        argument.buffer_data_type = data_type;
        argument.buffer_struct = structure;
        argument.buffer_array = array;
    }
}

/// The members of one struct and the alignment they ask of it.
///
/// The list repeats offset, size, count, type, name and, in an argument buffer, what the member
/// is as an argument. A member that is a struct has its own list just before it.
fn read_members(module: &AirModule, node: usize, depth: u32) -> Option<(Vec<ReflectedMember>, usize)> {
    let items = module.metadata_tuple(node).filter(|_| depth <= DEEPEST)?;
    let list = Description { module, items };
    let mut members = Vec::new();
    let mut alignment = 1;
    let mut inside = None;
    let mut at = 0;
    while at < items.len() && members.len() < MOST_MEMBERS {
        if list.string_at(at) == Some("air.struct_type_info") {
            inside = list.node_at(at + 1);
            at += 2;
            continue;
        }
        let number = |index: usize| list.integer_at(index).and_then(|value| usize::try_from(value).ok());
        let (offset, bytes, count) = (number(at)?, number(at + 1)?, number(at + 2)?);
        let type_name = list.string_at(at + 3).unwrap_or_default();
        let name = list.string_at(at + 4).unwrap_or_default().to_string();
        at += 5;
        let held = match list.string_at(at) == Some("air.indirect_argument") {
            true => {
                let said = list.node_at(at + 1).and_then(|node| module.metadata_tuple(node));
                at += 2;
                said.and_then(|items| held_kind(&Description { module, items }))
            }
            false => None,
        };
        let (mut data_type, mut structure, mut array) = match (inside.take(), held) {
            (Some(node), _) => {
                let (inner, inner_alignment) = read_members(module, node, depth + 1)?;
                alignment = alignment.max(inner_alignment);
                let inner = ReflectedStruct {
                    members: inner,
                    byte_size: bytes,
                    alignment: inner_alignment,
                };
                (DATA_TYPE_STRUCT, Some(inner), None)
            }
            (None, Some(kind)) => {
                alignment = alignment.max(8);
                (kind, None, None)
            }
            (None, None) => match Shape::parse(type_name) {
                Some(shape) => {
                    alignment = alignment.max(shape.alignment() as usize);
                    reflect_shape(&shape)
                }
                None => (DATA_TYPE_NONE, None, None),
            },
        };
        if count > 0 {
            array = Some(ReflectedArray {
                element_type: data_type,
                array_length: count,
                stride: bytes,
                element_struct: structure.take(),
                element_array: array.take().map(Box::new),
            });
            data_type = DATA_TYPE_ARRAY;
        }
        members.push(ReflectedMember {
            name,
            offset,
            data_type,
            struct_type: structure,
            array_type: array,
        });
    }
    Some((members, alignment))
}

/// The data type of what an argument buffer holds by number: a texture, sampler or pointer.
fn held_kind(member: &Description<'_>) -> Option<usize> {
    if member.has("air.texture") {
        Some(DATA_TYPE_TEXTURE)
    } else if member.has("air.sampler") {
        Some(DATA_TYPE_SAMPLER)
    } else if member.has("air.buffer") || member.has("air.indirect_buffer") {
        Some(DATA_TYPE_POINTER)
    } else {
        None
    }
}
