//! Looking up textures in translated shaders: which sampler goes with which texture, and the calls.
//!
//! Metal pairs a texture with a sampler in every call; OpenGL has one sampler per texture unit. So
//! each pair a shader uses becomes its own GLSL uniform, and the drawing code binds both to its
//! unit. Used by `air_intrinsics.rs` (the calls) and `air_to_glsl.rs` (the declarations). Uses
//! `air_values`, `bitcode_model` and `glsl_shapes`.
//!
//! Main parts, in order: `TextureUse`, `sampler_of`, `texture_uniform`, `sample`, `gather`, and
//! the shared reading of coordinates and options.

use super::air_intrinsics::{assign_color, texture_of};
use super::air_values::{Emitter, Operand};
use super::bitcode_model::AirGlobalValue;
use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::glsl_textures::count_name;
use super::{ResourceKind, SamplerChoice, ShaderStage};

/// One GLSL texture uniform: a Metal texture looked at in one way.
#[derive(Clone, Debug)]
pub(crate) struct TextureUse {
    pub(crate) name: String,
    pub(crate) metal_index: u32,
    pub(crate) texture: TextureShape,
    pub(crate) sampler: SamplerChoice,
    /// Whether the shader compares depths instead of reading them.
    pub(crate) compares: bool,
    /// Whether the shader asks how many levels the texture has.
    pub(crate) counts_levels: bool,
}

/// Which sampler a value stands for: an argument, or one written in the shader.
fn sampler_of(emitter: &Emitter<'_>, value_id: usize) -> Result<SamplerChoice, String> {
    if let Some(Operand::Sampler(index)) = emitter.operands.get(&value_id) {
        return Ok(SamplerChoice::Slot(*index));
    }
    let global = emitter
        .global_behind(value_id)
        .ok_or_else(|| "a sampler chosen at run time is not supported".to_string())?;
    let Some(AirGlobalValue::Global(index)) = emitter.module.global_values.get(global) else {
        return Err("a sampler is not a global value".to_string());
    };
    let packed = emitter.module.globals[*index]
        .initializer
        .and_then(|initializer| emitter.find_constant(initializer));
    match packed.and_then(|packed| packed.sampler_settings(|id| emitter.find_constant(id))) {
        Some(bits) => Ok(SamplerChoice::Fixed(bits)),
        None => Err("a sampler written in the shader has no settings".to_string()),
    }
}

/// The uniform for a texture looked at with `sampler`, declared when it is new.
pub(crate) fn texture_uniform(
    emitter: &mut Emitter<'_>,
    texture_id: usize,
    sampler: SamplerChoice,
    compares: bool,
) -> Result<(String, TextureShape), String> {
    let (base, texture, metal_index) = texture_of(emitter, texture_id)?;
    // A constant can switch between textures of several kinds at one index, each needing its own uniform.
    let same = emitter.texture_uses.iter_mut().filter(|item| {
        item.metal_index == metal_index
            && item.compares == compares
            && item.texture.kind == texture.kind
            && item.texture.sample == texture.sample
    });
    let mut uses: Vec<_> = same.collect();
    // Reading single pixels works with any sampler.
    let position = uses.iter().position(|item| {
        item.sampler == sampler || sampler == SamplerChoice::Unsampled || item.sampler == SamplerChoice::Unsampled
    });
    if let Some(position) = position {
        let found = &mut uses[position];
        if found.sampler == SamplerChoice::Unsampled {
            found.sampler = sampler;
        }
        return Ok((found.name.clone(), texture));
    }
    let count = emitter
        .texture_uses
        .iter()
        .filter(|item| item.metal_index == metal_index)
        .count();
    let name = if count == 0 { base } else { format!("{base}_{count}") };
    emitter.texture_uses.push(TextureUse {
        name: name.clone(),
        metal_index,
        texture: texture.clone(),
        sampler,
        compares,
        counts_levels: false,
    });
    Ok((name, texture))
}

/// The uniform that holds how many levels or samples a texture has, which GLSL ES cannot ask.
pub(crate) fn level_count(emitter: &mut Emitter<'_>, texture_id: usize) -> Result<String, String> {
    let (written_name, texture, _) = texture_of(emitter, texture_id)?;
    if texture.written {
        // A picture the kernel writes is declared already; only the number is missing.
        let counted = count_name(&written_name, &texture.kind);
        let declaration = format!("uniform highp int {counted};\n");
        if !emitter.globals.contains(&declaration) {
            emitter.globals.push_str(&declaration);
        }
        return Ok(counted);
    }
    let (name, texture) = texture_uniform(emitter, texture_id, SamplerChoice::Unsampled, false)?;
    if let Some(found) = emitter.texture_uses.iter_mut().find(|item| item.name == name) {
        found.counts_levels = true;
    }
    Ok(count_name(&name, &texture.kind))
}

/// A texture call read as far as its coordinate.
struct Lookup {
    uniform: String,
    texture: TextureShape,
    coordinate: String,
    /// The depth to compare with.
    reference: Option<String>,
    /// The first argument after those.
    next: usize,
}

fn lookup(emitter: &mut Emitter<'_>, name: &str, arguments: &[usize]) -> Result<Lookup, String> {
    let argument = |index: usize| {
        let value = arguments.get(index).copied();
        value.ok_or_else(|| format!("'{name}' has too few arguments"))
    };
    let compares = name.contains("_compare");
    let sampler = sampler_of(emitter, argument(1)?)?;
    let (uniform, mut texture) = texture_uniform(emitter, argument(0)?, sampler, compares)?;
    texture.depth |= name.contains("_depth_");
    // Depth textures name the channel to read before the coordinate.
    let mut next = if texture.depth { 3 } else { 2 };
    let mut coordinate = texture.point(&emitter.value(argument(next)?)?);
    next += 1;
    coordinate = texture.coordinate_counted(coordinate, &uniform, sampler, emitter.stage);
    if texture.has_slices() {
        let slice = emitter.value(argument(next)?)?;
        coordinate = texture.with_slice(&coordinate, &format!("float({slice})"));
        next += 1;
    }
    let mut reference = None;
    if compares {
        reference = Some(emitter.value(argument(next)?)?);
        next += 1;
    }
    Ok(Lookup {
        uniform,
        texture,
        coordinate,
        reference,
        next,
    })
}

/// The constant pixel offset at `position`, if it is not zero.
fn pixel_offset(emitter: &mut Emitter<'_>, value_id: usize) -> Result<Option<String>, String> {
    let shape = emitter.value_shape(value_id)?;
    let text = emitter.value(value_id)?;
    if text == shape.zero() {
        return Ok(None);
    }
    if emitter.find_constant(value_id).is_none() {
        return Err("a texture offset chosen at run time is not supported".to_string());
    }
    Ok(Some(text))
}

/// A layered coordinate moved by some pixels, which GLSL ES has no comparison for.
pub(crate) fn shifted_layer(uniform: &str, coordinate: &str, offset: &str) -> String {
    format!("({coordinate} + vec4(vec2({offset}) / vec2(textureSize({uniform}, 0).xy), 0.0, 0.0))")
}

/// `air.sample_*`: a filtered color, or how much of a depth comparison passes.
pub(crate) fn sample(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let mut look = lookup(emitter, name, arguments)?;
    if let Some(reference) = look.reference.take() {
        look.coordinate = look.texture.with_reference(&look.coordinate, &reference);
        let flat = look.texture.kind == ResourceKind::Texture2D;
        let level = sampling_level(emitter, arguments, look.next)?;
        let (uniform, coordinate) = (&look.uniform, &look.coordinate);
        // GLSL ES has no chosen level for layered and cube comparisons; those have one level.
        let passed = match (level.offset, emitter.stage == ShaderStage::Fragment && !level.explicit) {
            (Some(offset), false) if flat => format!("textureLodOffset({uniform}, {coordinate}, 0.0, {offset})"),
            (Some(offset), _) if flat => format!("textureOffset({uniform}, {coordinate}, {offset})"),
            (None, false) if flat => format!("textureLod({uniform}, {coordinate}, {})", level.amount),
            (Some(offset), _) => format!("texture({uniform}, {})", shifted_layer(uniform, coordinate, &offset)),
            _ => format!("texture({uniform}, {coordinate})"),
        };
        return assign_color(emitter, result_id, &passed);
    }
    let (uniform, coordinate) = (look.uniform.clone(), look.coordinate.clone());
    let channel = if look.texture.depth { ".x" } else { "" };
    if name.contains("_grad") {
        let across = arguments.get(look.next).copied().ok_or("a gradient is missing")?;
        let down = arguments.get(look.next + 1).copied().ok_or("a gradient is missing")?;
        let (across, down) = (emitter.value(across)?, emitter.value(down)?);
        let color = format!("textureGrad({uniform}, {coordinate}, {across}, {down}){channel}");
        return assign_color(emitter, result_id, &color);
    }
    let level = sampling_level(emitter, arguments, look.next)?;
    let fragment = emitter.stage == ShaderStage::Fragment;
    let (function, extra) = if level.explicit {
        ("textureLod", Some(level.amount))
    } else if fragment {
        ("texture", Some(level.amount).filter(|bias| bias != "0.0"))
    } else {
        // Only fragment shaders pick a level on their own.
        ("textureLod", Some("0.0".to_string()))
    };
    let color = match (level.offset, extra) {
        (None, None) => format!("{function}({uniform}, {coordinate})"),
        (None, Some(extra)) => format!("{function}({uniform}, {coordinate}, {extra})"),
        (Some(offset), Some(extra)) if function == "textureLod" => {
            format!("textureLodOffset({uniform}, {coordinate}, {extra}, {offset})")
        }
        (Some(offset), None) => format!("textureOffset({uniform}, {coordinate}, {offset})"),
        (Some(offset), Some(bias)) => format!("textureOffset({uniform}, {coordinate}, {offset}, {bias})"),
    };
    assign_color(emitter, result_id, &format!("{color}{channel}"))
}

/// How a call picks the texture's level: `amount` is the level itself or an addition to it.
struct SamplingLevel {
    offset: Option<String>,
    explicit: bool,
    amount: String,
}

/// Reads the optional (flag, pixel offset) pair and the (explicit?, level or addition) pair.
fn sampling_level(emitter: &mut Emitter<'_>, arguments: &[usize], from: usize) -> Result<SamplingLevel, String> {
    let mut level = SamplingLevel {
        offset: None,
        explicit: false,
        amount: "0.0".to_string(),
    };
    for pair in arguments.get(from..).unwrap_or_default().chunks_exact(2) {
        let (flag, value) = (pair[0], pair[1]);
        if emitter.value_shape(flag)? != Shape::Scalar(Scalar::Bool) {
            break;
        }
        let shape = emitter.value_shape(value)?;
        match shape.base() {
            Some(Scalar::Int) if shape.lanes() > 1 => level.offset = pixel_offset(emitter, value)?,
            Some(Scalar::Float) => {
                level.explicit = match emitter.value(flag)?.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err("a texture level mode chosen at run time is not supported".to_string()),
                };
                level.amount = emitter.value(value)?;
            }
            _ => break,
        }
    }
    Ok(level)
}

/// `air.gather_*`: one channel of the four pixels around a point.
pub(crate) fn gather(
    emitter: &mut Emitter<'_>,
    result_id: Option<usize>,
    name: &str,
    arguments: &[usize],
) -> Result<(), String> {
    let look = lookup(emitter, name, arguments)?;
    let (uniform, coordinate) = (&look.uniform, &look.coordinate);
    let mut offset = None;
    let mut channel = None;
    for &value in arguments.get(look.next..).unwrap_or_default() {
        let shape = emitter.value_shape(value)?;
        if shape.base() == Some(Scalar::Int) && shape.lanes() == 2 {
            offset = pixel_offset(emitter, value)?;
        } else if shape == Shape::Scalar(Scalar::Int) && channel.is_none() {
            channel = Some(emitter.constant_integer(value).unwrap_or(0));
        }
    }
    let mut parts = vec![uniform.clone(), coordinate.clone()];
    let function = if offset.is_some() {
        "textureGatherOffset"
    } else {
        "textureGather"
    };
    let plain = look.reference.is_none() && !look.texture.depth;
    parts.extend(look.reference);
    parts.extend(offset);
    if plain {
        parts.push(channel.unwrap_or(0).to_string());
    }
    assign_color(emitter, result_id, &format!("{function}({})", parts.join(", ")))
}
