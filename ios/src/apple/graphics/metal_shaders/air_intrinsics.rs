//! Apple `air.*` and `llvm.*` intrinsic calls as GLSL ES expressions and statements.
//!
//! Used by `air_instructions.rs` for every call. A call it does not know is an error, so no shader
//! is emitted with a function GLSL lacks. Uses `air_values`, `air_held`, `air_memory`,
//! `air_math`, `air_samplers` and `glsl_shapes`.
//!
//! Main parts, in order: `emit_call`, helpers for texture arguments and colors, and private
//! lowerings for texture reads and writes, and atomics.

use super::air_held::with_choice;
use super::air_math::{convert, math, split_number};
use super::air_memory::{load, pointer, store_text};
use super::air_samplers::{gather, level_count, sample, texture_uniform};
use super::air_values::{Emitter, Operand, Pointer};
use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::{ResourceKind, SamplerChoice, ShaderStage};

/// Stands for the sampler that a read of single pixels is given.
const READ_SAMPLER: u32 = u32::MAX;
/// The most words of unknown kind that one copy may move.
const MOST_COPIED_WORDS: u32 = 1024;

/// Whether it is a function with two answers, which come under several names, as in
/// `___metal_frexp_float_pthreadint32`.
pub(crate) fn gives_two_values(name: &str) -> bool {
    ["sincos", "modf", "frexp"]
        .iter()
        .any(|function| name.contains(function))
}

/// Lowers one call; `result_id` is the value it defines, if any.
pub(crate) fn emit_call(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    callee_name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let chosen = with_choice(emitter, arguments, |emitter| {
        emit_call(emitter, result_id, callee_name, arguments)
    });
    if let Some(result) = chosen {
        return result;
    }
    let name = callee_name.trim_start_matches('\u{1}');
    if [
        "llvm.lifetime.",
        "llvm.dbg.",
        "llvm.assume",
        "llvm.experimental.noalias",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
    {
        return Ok(());
    }
    if name == "air.get_read_sampler" {
        // Newer compilers hand it to every read of a pixel, which needs none.
        let id = result_id.ok_or("a sampler nobody takes")?;
        emitter.operands.insert(id, Operand::Sampler(READ_SAMPLER));
        return Ok(());
    }
    if name.starts_with("llvm.memcpy.") || name.starts_with("llvm.memmove.") {
        return copy_memory(emitter, arguments);
    }
    if name.starts_with("llvm.memset.") {
        return clear_memory(emitter, arguments);
    }
    if gives_two_values(name) {
        return two_values(emitter, result_id, name, arguments);
    }
    let Some(rest) = name.strip_prefix("air.").or_else(|| name.strip_prefix("llvm.")) else {
        return Err(format!("call to '{name}' is not supported"));
    };
    if rest.starts_with("discard_fragment") {
        emitter.line("discard;");
    } else if rest.starts_with("wg.barrier") || rest.starts_with("simdgroup.barrier") {
        emitter.line("memoryBarrierShared();");
        emitter.line("barrier();");
    } else if rest.starts_with("atomic.fence") && emitter.stage == ShaderStage::Compute {
        emitter.line("memoryBarrier();");
    } else if rest.starts_with("simd_is_helper_thread") {
        assign_color(emitter, result_id, "gl_HelperInvocation")?;
    } else if rest.starts_with("sample_") {
        sample(emitter, result_id, rest, arguments)?;
    } else if rest.starts_with("gather_") {
        gather(emitter, result_id, rest, arguments)?;
    } else if rest.starts_with("get_num_mip_levels_") {
        let texture = arguments
            .first()
            .copied()
            .ok_or("a texture question without a texture")?;
        let count = level_count(emitter, texture)?;
        assign_color(emitter, result_id, &count)?;
    } else if rest.starts_with("is_function_constant_defined") {
        let constant = arguments.first().copied().ok_or("a question about no constant")?;
        let is_set = emitter.has_constant(constant);
        assign_color(emitter, result_id, &is_set.to_string())?;
    } else if [
        "read_",
        "write_",
        "get_width_",
        "get_height_",
        "get_depth_",
        "get_array_size_",
    ]
    .iter()
    .any(|prefix| rest.starts_with(prefix))
    {
        texture_access(emitter, result_id, rest, arguments)?;
    } else if rest.starts_with("atomic.") {
        atomic(emitter, result_id, rest, arguments)?;
    } else {
        let id = result_id.ok_or_else(|| format!("call to '{name}' is not supported"))?;
        let mut values = Vec::with_capacity(arguments.len());
        for &argument in arguments {
            values.push(emitter.value(argument)?);
        }
        let shape = emitter.value_shape(id)?;
        let source = match arguments.first() {
            Some(&argument) => emitter.value_shape(argument)?,
            None => shape.clone(),
        };
        let expression = if rest.starts_with("convert.") {
            let value = values.first().ok_or("conversion without a value")?;
            convert(rest, &source, &shape, value)?
        } else {
            math(&mut emitter.globals, rest, &source, &values)
                .ok_or_else(|| format!("function '{name}' is not supported"))?
        };
        emitter.line(&format!("v{id} = {expression};"));
    }
    Ok(())
}

/// A function that answers one value and stores another through its second argument.
fn two_values(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let [number, place] = arguments else {
        return Err(format!("'{name}' needs a number and a place"));
    };
    let shape = emitter.value_shape(*number)?;
    let value = emitter.value(*number)?;
    let (answer, second) =
        split_number(name, &shape, &value).ok_or_else(|| format!("function '{name}' is not supported"))?;
    // `frexp` stores a whole number, the others the kind they were given: a `half` fills two bytes.
    let second_shape = if name.contains("frexp") {
        Shape::of(Scalar::Int, shape.lanes())
    } else {
        shape
    };
    store_text(emitter, *place, &second_shape, &second)?;
    if let Some(id) = result_id {
        emitter.line(&format!("v{id} = {answer};"));
    }
    Ok(())
}

/// The GLSL name, kind and Metal index of a texture argument.
pub(crate) fn texture_of(emitter: &Emitter<'_>, value_id: usize) -> Result<(String, TextureShape, u32), String> {
    match emitter.operands.get(&value_id) {
        Some(Operand::Texture {
            name,
            texture,
            metal_index,
        }) => Ok((name.clone(), texture.clone(), *metal_index)),
        _ => Err("texture call without a texture argument".to_string()),
    }
}

/// Stores a sampled or read color, which newer AIR wraps in a struct with a residency flag.
pub(crate) fn assign_color(emitter: &mut Emitter<'_>, id: Option<usize>, color: &str) -> Result<(), String> {
    let Some(id) = id else {
        return Ok(());
    };
    match emitter.value_shape(id)? {
        Shape::Struct(fields) => {
            let (name, field) = &fields.fields[0];
            emitter.line(&format!("v{id}.{name} = {}({color});", field.glsl()));
            for (name, field) in fields.fields.iter().skip(1) {
                emitter.line(&format!("v{id}.{name} = {};", field.zero()));
            }
        }
        shape => emitter.line(&format!("v{id} = {}({color});", shape.glsl())),
    }
    Ok(())
}

fn texture_access(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let mut values = Vec::new();
    let first = arguments
        .first()
        .copied()
        .ok_or_else(|| format!("'{name}' has no texture"))?;
    let (mut texture_name, mut texture, _) = texture_of(emitter, first)?;
    texture.depth |= name.contains("_depth_");
    if !texture.written {
        (texture_name, _) = texture_uniform(emitter, first, SamplerChoice::Unsampled, false)?;
    }
    let mut rest = arguments[1..].to_vec();
    let has_sampler = |id: &usize| matches!(emitter.operands.get(id), Some(Operand::Sampler(READ_SAMPLER)));
    if rest.first().is_some_and(has_sampler) {
        // The newer form also says a channel for depth, and moves the place by an offset.
        rest.remove(0);
        if texture.depth {
            rest.remove(0);
        }
        let offset = 1 + usize::from(texture.kind == ResourceKind::Texture2DArray);
        if rest
            .get(offset)
            .is_some_and(|&id| emitter.constant_integer(id) == Some(0))
            && rest.len() > offset + 2
        {
            rest.remove(offset);
        }
    }
    for &argument in &rest {
        values.push(emitter.value(argument)?);
    }
    let value = |index: usize| values.get(index).cloned().unwrap_or_else(|| "0".to_string());
    let layered = texture.kind == ResourceKind::Texture2DArray;
    let lanes = texture.coordinate_lanes();
    if texture.kind == ResourceKind::TextureCube && !name.starts_with("get_") {
        return Err("reading or writing cube texture pixels is not supported".to_string());
    }
    if name.starts_with("get_") {
        let axis = if name.starts_with("get_width") {
            "x"
        } else if name.starts_with("get_height") {
            "y"
        } else {
            "z"
        };
        let size = if texture.written {
            format!("imageSize({texture_name}).{axis}")
        } else if texture.kind == ResourceKind::Texture2DSamples {
            format!("textureSize({texture_name}).{axis}")
        } else {
            format!("textureSize({texture_name}, int({})).{axis}", value(0))
        };
        return assign_color(emitter, result_id, &size);
    }
    let coordinate = if layered {
        format!("ivec3(ivec2({}), int({}))", value(0), value(1))
    } else {
        format!("ivec{lanes}({})", value(0))
    };
    let after = usize::from(layered) + 1;
    if name.starts_with("read_") {
        if texture.written {
            return Err("reading a writable texture is not supported".to_string());
        }
        let channel = if texture.depth { ".x" } else { "" };
        let color = format!(
            "texelFetch({texture_name}, {coordinate}, int({})){channel}",
            value(after)
        );
        return assign_color(emitter, result_id, &color);
    }
    if !texture.written {
        return Err("writing a texture not declared writable".to_string());
    }
    let pixel = match texture.sample.glsl() {
        "int" => "ivec4",
        "uint" => "uvec4",
        _ => "vec4",
    };
    emitter.line(&format!(
        "imageStore({texture_name}, {coordinate}, {pixel}({}));",
        value(after)
    ));
    Ok(())
}

/// `air.atomic.<space>.<operation>.<sign>.i32(pointer, value, ...)`.
fn atomic(emitter: &mut Emitter<'_>, result_id: Option<usize>, name: &str, arguments: &[usize]) -> Result<(), String> {
    let parts: Vec<&str> = name.split('.').collect();
    let operation = parts.get(2).copied().unwrap_or_default();
    let is_unsigned = parts.contains(&"u");
    let address = arguments
        .first()
        .copied()
        .ok_or_else(|| "atomic call without an address".to_string())?;
    // Threadgroup variables are `int`; storage buffers hold `uint` words.
    let (target, word) = match pointer(emitter, address)? {
        Pointer::Variable { path, .. } => (path, "int"),
        Pointer::Buffer { buffer, offset, .. } => {
            let entry = &mut emitter.buffers[buffer];
            if entry.words.vectors {
                return Err("atomics outside a compute shader are not supported".to_string());
            }
            entry.used_bytes = entry.used_bytes.max(offset.constant.saturating_add(4));
            (entry.words.load(&Shape::Scalar(Scalar::Uint), &offset), "uint")
        }
    };
    let operand = |emitter: &mut Emitter<'_>| -> Result<String, String> {
        let value = arguments
            .get(1)
            .copied()
            .ok_or_else(|| "atomic call without a value".to_string())?;
        Ok(format!("{word}({})", emitter.value(value)?))
    };
    let function = match operation {
        "cmpxchg" => {
            // The old value is the answer, and is written over the expected one.
            let [_, expected, wanted, ..] = arguments else {
                return Err("atomic call without a value".to_string());
            };
            let whole = Shape::Scalar(Scalar::Int);
            let known = load(emitter, *expected, &whole)?;
            let wanted = emitter.value(*wanted)?;
            let id = result_id.ok_or("a compared exchange nobody looks at")?;
            emitter.line(&format!(
                "v{id} = int(atomicCompSwap({target}, {word}({known}), {word}({wanted})));"
            ));
            return store_text(emitter, *expected, &whole, &format!("v{id}"));
        }
        "load" => {
            if let Some(id) = result_id {
                emitter.line(&format!("v{id} = int({target});"));
            }
            return Ok(());
        }
        "store" => {
            let value = operand(emitter)?;
            emitter.line(&format!("{target} = {value};"));
            return Ok(());
        }
        "add" | "sub" => "atomicAdd",
        "min" if (word == "uint") == is_unsigned => "atomicMin",
        "max" if (word == "uint") == is_unsigned => "atomicMax",
        "and" => "atomicAnd",
        "or" => "atomicOr",
        "xor" => "atomicXor",
        "xchg" => "atomicExchange",
        _ => return Err(format!("atomic operation '{name}' is not supported")),
    };
    let mut value = operand(emitter)?;
    if operation == "sub" {
        value = if word == "uint" {
            format!("(~{value} + 1u)")
        } else {
            format!("-{value}")
        };
    }
    match result_id {
        Some(id) => emitter.line(&format!("v{id} = int({function}({target}, {value}));")),
        None => emitter.line(&format!("{function}({target}, {value});")),
    }
    Ok(())
}

/// `llvm.memcpy(to, from, length, ...)`: copies the largest whole thing of that length.
fn copy_memory(emitter: &mut Emitter<'_>, arguments: &[usize]) -> Result<(), String> {
    let [to, from, length, ..] = arguments else {
        return Err("a memory copy without its arguments".to_string());
    };
    let length = emitter
        .constant_integer(*length)
        .and_then(|length| u64::try_from(length).ok());
    let length = length.ok_or("a memory copy of a length known only at run time")?;
    let (target, source) = (pointer(emitter, *to)?, pointer(emitter, *from)?);
    let mut shape = None;
    for side in [&source, &target] {
        let held = match side {
            Pointer::Variable { shape, .. } => Some(shape.clone()),
            Pointer::Buffer { pointee, .. } => pointee.and_then(|pointee| emitter.shape(pointee).ok()),
        };
        shape = shape.or(held.and_then(|held| part_of_size(&held, length)));
    }
    // Memory of no known kind is copied word by word.
    let words = u32::try_from(length / 4).ok().filter(|_| length % 4 == 0);
    let is_buffer = |side: &Pointer| matches!(side, Pointer::Buffer { .. });
    let shape = match (shape, words) {
        (Some(shape), _) => shape,
        (None, Some(words)) if is_buffer(&source) && is_buffer(&target) && words <= MOST_COPIED_WORDS => {
            Shape::Array(Box::new(Shape::Scalar(Scalar::Int)), words)
        }
        _ => return Err("a memory copy between different kinds is not supported".to_string()),
    };
    let value = load(emitter, *from, &shape)?;
    store_text(emitter, *to, &shape, &value)
}

/// `llvm.memset(to, byte, length, ...)` with zeros, the only kind the compiler writes.
fn clear_memory(emitter: &mut Emitter<'_>, arguments: &[usize]) -> Result<(), String> {
    let [to, byte, length, ..] = arguments else {
        return Err("a memory fill without its arguments".to_string());
    };
    let length = emitter
        .constant_integer(*length)
        .and_then(|length| u64::try_from(length).ok());
    let (Some(length), Some(0)) = (length, emitter.constant_integer(*byte)) else {
        return Err("this kind of memory fill is not supported".to_string());
    };
    let held = match pointer(emitter, *to)? {
        Pointer::Variable { shape, .. } => Some(shape),
        Pointer::Buffer { pointee, .. } => pointee.and_then(|pointee| emitter.shape(pointee).ok()),
    };
    let shape = held.and_then(|held| part_of_size(&held, length));
    let shape = shape.ok_or("this kind of memory fill is not supported")?;
    store_text(emitter, *to, &shape, &shape.zero())
}

/// The thing itself, or what lies at its start, that takes `length` bytes.
fn part_of_size(shape: &Shape, length: u64) -> Option<Shape> {
    if shape.size() == length || (matches!(shape, Shape::Struct(_)) && shape.stride() == length) {
        return Some(shape.clone());
    }
    match shape {
        Shape::Array(element, _) => part_of_size(element, length),
        Shape::Struct(fields) => part_of_size(&fields.fields.first()?.1, length),
        _ => None,
    }
}
