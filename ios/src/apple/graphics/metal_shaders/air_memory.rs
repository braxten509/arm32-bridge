//! AIR memory instructions: local arrays, globals, element pointers, loads and stores.
//!
//! Used by `air_instructions.rs` and `air_intrinsics.rs`. A pointer is either a path into a GLSL
//! variable or a byte position in a Metal buffer. Uses `air_metadata`, `air_operators`,
//! `air_values`, `bitcode_model`, `glsl_memory` and `glsl_shapes`.
//!
//! Main parts, in order: `alloca`, `pointer`, `element_pointer`, `load`, `store`, `store_text`, and private
//! helpers for globals and index steps.

use std::fmt::Write as _;

use super::air_metadata::function_constant;
use super::air_operators::same_bits;
use super::air_values::{literal_of_bytes, Emitter, Operand, Pointer};
use super::bitcode_model::{AirConstant, AirGlobalValue, AirType};
use super::glsl_shapes::Shape;

/// Address space of memory shared by one compute threadgroup.
pub(crate) const THREADGROUP_ADDRESS_SPACE: u32 = 3;

/// Declares the local variable behind an `alloca`.
pub(crate) fn alloca(emitter: &mut Emitter<'_>, id: usize, element_type: usize, count: usize) -> Result<(), String> {
    let element = emitter.shape(element_type)?;
    let count = emitter.constant_integer(count).unwrap_or(0);
    let shape = match u32::try_from(count) {
        Ok(1) => element,
        Ok(count @ 2..=4096) => Shape::Array(Box::new(element), count),
        _ => return Err("local array of unknown or unusable size".to_string()),
    };
    let path = format!("a{id}");
    emitter.local(&shape, &path);
    emitter
        .operands
        .insert(id, Operand::Pointer(Pointer::Variable { path, shape }));
    Ok(())
}

/// Finds what a pointer value points into.
pub(crate) fn pointer(emitter: &mut Emitter<'_>, value_id: usize) -> Result<Pointer, String> {
    if let Some(operand) = emitter.operands.get(&value_id) {
        return match operand {
            Operand::Pointer(pointer) => Ok(pointer.clone()),
            _ => Err("AIR uses a plain value as a pointer".to_string()),
        };
    }
    let module = emitter.module;
    if let Some(AirGlobalValue::Global(index)) = module.global_values.get(value_id) {
        return global(emitter, value_id, *index);
    }
    match emitter.find_constant(value_id) {
        Some(AirConstant::GetElementPtr {
            source_type,
            base,
            indices,
            ..
        }) => {
            let base = pointer(emitter, *base)?;
            step(emitter, base, *source_type, indices, None)
        }
        Some(AirConstant::Cast { operand, .. }) => pointer(emitter, *operand),
        _ => Err("AIR pointer comes from a source the translator does not support".to_string()),
    }
}

/// Lowers a `getelementptr` instruction.
pub(crate) fn element_pointer(
    emitter: &mut Emitter<'_>,
    id: usize,
    source_type: Option<usize>,
    base: usize,
    indices: &[usize],
) -> Result<(), String> {
    let base = pointer(emitter, base)?;
    let result = step(emitter, base, source_type, indices, Some(id))?;
    emitter.operands.insert(id, Operand::Pointer(result));
    Ok(())
}

/// Loads through `address` into result `id`, whose declared shape is `shape`.
pub(crate) fn load(emitter: &mut Emitter<'_>, address: usize, shape: &Shape) -> Result<String, String> {
    match pointer(emitter, address)? {
        Pointer::Buffer { buffer, offset, .. } => {
            touch(emitter, buffer, offset.constant, offset.dynamic.is_some(), shape);
            Ok(emitter.buffers[buffer].words.load(shape, &offset))
        }
        Pointer::Variable { path, shape: held } => {
            let (place, held) = variable_path(&path, &held, shape);
            same_bits(held, shape, &place).map_err(|_| read_as(held, shape))
        }
    }
}

/// Writes the value `value_id` through `address`.
pub(crate) fn store(emitter: &mut Emitter<'_>, address: usize, value_id: usize) -> Result<(), String> {
    let shape = emitter.value_shape(value_id)?;
    let value = emitter.value(value_id)?;
    store_text(emitter, address, &shape, &value)
}

/// Writes a GLSL expression of `shape` through `address`.
pub(crate) fn store_text(emitter: &mut Emitter<'_>, address: usize, shape: &Shape, value: &str) -> Result<(), String> {
    match pointer(emitter, address)? {
        Pointer::Buffer { buffer, offset, .. } => {
            if emitter.buffers[buffer].words.vectors {
                return Err("writing a buffer outside a compute shader is not supported".to_string());
            }
            touch(emitter, buffer, offset.constant, offset.dynamic.is_some(), shape);
            // The store may read the value several times, so it needs a name.
            let name = format!("w{}", emitter.body.len());
            emitter.local(shape, &name);
            emitter.line(&format!("{name} = {value};"));
            for statement in emitter.buffers[buffer].words.store(shape, &offset, &name) {
                emitter.line(&statement);
            }
        }
        Pointer::Variable { path, shape: held } => {
            let (place, held) = variable_path(&path, &held, shape);
            let value = same_bits(shape, held, value).map_err(|_| read_as(held, shape))?;
            emitter.line(&format!("{place} = {value};"));
        }
    }
    Ok(())
}

/// Records how far into a buffer the shader reaches.
fn touch(emitter: &mut Emitter<'_>, buffer: usize, start: u64, dynamic: bool, shape: &Shape) {
    let entry = &mut emitter.buffers[buffer];
    entry.used_bytes = entry.used_bytes.max(start.saturating_add(shape.size()));
    entry.indexed_at_run_time |= dynamic;
}

/// Picks the part of a variable that has the wanted shape, looking into first members; else the
/// innermost first part, which may hold the same bits as another type.
fn variable_path<'held>(path: &str, held: &'held Shape, wanted: &Shape) -> (String, &'held Shape) {
    match held {
        _ if held.glsl() == wanted.glsl() => (path.to_string(), held),
        Shape::Array(element, _) => variable_path(&format!("{path}[0]"), element, wanted),
        Shape::Struct(shape) => {
            let (name, field) = &shape.fields[0];
            variable_path(&format!("{path}.{name}"), field, wanted)
        }
        _ => (path.to_string(), held),
    }
}

fn read_as(held: &Shape, wanted: &Shape) -> String {
    format!("memory of type {} is read as {}", held.glsl(), wanted.glsl())
}

/// Declares a module global once and returns a pointer to it.
fn global(emitter: &mut Emitter<'_>, value_id: usize, index: usize) -> Result<Pointer, String> {
    let module = emitter.module;
    let global = module
        .globals
        .get(index)
        .ok_or_else(|| "AIR global is missing".to_string())?;
    let shape = emitter.shape(global.value_type)?;
    let path = format!("g{index}");
    if global.address_space == THREADGROUP_ADDRESS_SPACE {
        let _ = writeln!(emitter.globals, "shared {};", shape.declare(&path));
    } else if let Some(constant) = function_constant(module, value_id) {
        let bytes = emitter.constants.bytes(&constant).unwrap_or_default();
        let value = literal_of_bytes(&shape, bytes);
        let _ = writeln!(emitter.globals, "const {} = {value};", shape.declare(&path));
    } else {
        let value = match global.initializer {
            Some(initializer) => emitter.value(initializer)?,
            None => shape.zero(),
        };
        let kind = if global.is_constant { "const " } else { "" };
        emitter.needs_set_up |= !global.is_constant;
        let _ = writeln!(emitter.globals, "{kind}{} = {value};", shape.declare(&path));
    }
    let pointer = Pointer::Variable { path, shape };
    emitter.operands.insert(value_id, Operand::Pointer(pointer.clone()));
    Ok(pointer)
}

/// Applies element pointer indices to a pointer; `result` names the run-time offset, if any.
fn step(
    emitter: &mut Emitter<'_>,
    base: Pointer,
    source_type: Option<usize>,
    indices: &[usize],
    result: Option<usize>,
) -> Result<Pointer, String> {
    let Some((&first, rest)) = indices.split_first() else {
        return Ok(base);
    };
    match base {
        Pointer::Buffer {
            buffer,
            mut offset,
            pointee,
        } => {
            let mut current = source_type
                .or(pointee)
                .ok_or_else(|| "element pointer without an element type".to_string())?;
            let element = emitter.shape(current)?;
            let index = index_text(emitter, first)?;
            offset = offset.add_scaled(&index, element.stride());
            for &index_id in rest {
                let module = emitter.module;
                let (next, stride) = match module.type_at(current) {
                    AirType::Struct { fields, .. } => {
                        let field = constant_index(emitter, index_id)?;
                        let Shape::Struct(shape) = emitter.shape(current)? else {
                            return Err("element pointer into a non-struct".to_string());
                        };
                        let start = *Shape::field_offsets(&shape)
                            .get(field)
                            .ok_or_else(|| "struct member out of range".to_string())?;
                        offset = offset.add(start);
                        (fields[field], None)
                    }
                    AirType::Array { element, .. } => (*element, Some(emitter.shape(*element)?.stride())),
                    AirType::Vector { element, .. } => (*element, Some(emitter.shape(*element)?.size())),
                    _ => return Err("element pointer steps into a scalar".to_string()),
                };
                if let Some(stride) = stride {
                    let index = index_text(emitter, index_id)?;
                    offset = offset.add_scaled(&index, stride);
                }
                current = next;
            }
            // Name a run-time offset so later uses do not repeat the whole sum.
            if let (Some(dynamic), Some(id)) = (&offset.dynamic, result) {
                let name = format!("o{id}");
                emitter.local(&Shape::Scalar(super::glsl_shapes::Scalar::Int), &name);
                emitter.line(&format!("{name} = {dynamic};"));
                offset.dynamic = Some(name);
            }
            Ok(Pointer::Buffer {
                buffer,
                offset,
                pointee: Some(current),
            })
        }
        Pointer::Variable { mut path, mut shape } => {
            if emitter.constant_integer(first) != Some(0) {
                let Shape::Array(element, _) = &shape else {
                    return Err("pointer arithmetic on a local value is not supported".to_string());
                };
                // A local array used through a pointer to its first element.
                if !rest.is_empty() {
                    return Err("pointer arithmetic on a local value is not supported".to_string());
                }
                path = format!("{path}[{}]", index_text(emitter, first)?);
                shape = (**element).clone();
            }
            for &index_id in rest {
                (path, shape) = match shape {
                    Shape::Struct(fields) => {
                        let field = constant_index(emitter, index_id)?;
                        let (name, inner) = fields
                            .fields
                            .get(field)
                            .ok_or_else(|| "struct member out of range".to_string())?;
                        (format!("{path}.{name}"), inner.clone())
                    }
                    Shape::Array(element, _) => (format!("{path}[{}]", index_text(emitter, index_id)?), *element),
                    Shape::Vector(base, _) => (
                        format!("{path}[{}]", index_text(emitter, index_id)?),
                        Shape::Scalar(base),
                    ),
                    _ => return Err("element pointer steps into a scalar".to_string()),
                };
            }
            Ok(Pointer::Variable { path, shape })
        }
    }
}

fn constant_index(emitter: &Emitter<'_>, value_id: usize) -> Result<usize, String> {
    emitter
        .constant_integer(value_id)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| "struct member chosen at run time".to_string())
}

/// An index as a literal when constant, otherwise the variable holding it.
fn index_text(emitter: &mut Emitter<'_>, value_id: usize) -> Result<String, String> {
    match emitter.constant_integer(value_id) {
        Some(value) if value >= 0 => Ok(value.to_string()),
        _ => emitter.value(value_id),
    }
}
