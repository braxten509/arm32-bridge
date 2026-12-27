//! Textures, samplers and buffers that a shader takes out of an argument buffer.
//!
//! OpenGL cannot read those from memory. So each one a shader loads becomes an argument of its own
//! with a number no game uses, and `held` tells the drawing code in which buffer, and where in it,
//! the real one is named.
//!
//! Used by `air_instructions.rs` for loads of pointers, `air_intrinsics.rs`
//! for calls on one of several textures, and `air_to_glsl.rs` for pictures a kernel writes.
//! Uses `argument_layouts`, `air_memory`, `air_metadata`, `air_values` and `glsl_shapes`.
//!
//! Main parts, in order: `load_held`, the choice among several, `with_choice`, and
//! `declare_written`.

use std::fmt::Write as _;

use super::air_memory::pointer;
use super::air_metadata::parse_texture;
use super::air_to_glsl::new_buffer;
use super::air_values::{Emitter, Operand, Pointer};
use super::argument_layouts::{ArgumentLayout, ArgumentSlot, HeldKind};
use super::bitcode_model::AirType;
use super::glsl_memory::Offset;
use super::glsl_shapes::{stage_prefix, TextureShape};
use super::glsl_textures::{read_name, VERTEX_IMAGE_UNITS_FROM};
use super::{HeldResource, ResourceBinding, SamplerChoice, ShaderStage, FIRST_HELD_INDEX};

/// The most textures one choice at run time can be among, as each takes a texture unit.
const MOST_CHOICES: usize = 16;
/// The same when the shader's file does not say how many there are.
const UNCOUNTED_CHOICES: u64 = 8;

/// Loads a pointer, texture or sampler through `address`; `id` stands for it from then on.
pub(crate) fn load_held(emitter: &mut Emitter<'_>, id: usize, address: usize) -> Result<(), String> {
    let Pointer::Buffer { buffer, offset, .. } = pointer(emitter, address)? else {
        return Err("a pointer kept in a local value is not supported".to_string());
    };
    let layout = emitter.buffers[buffer].layout.clone();
    let layout = layout.ok_or_else(|| "a buffer holds a pointer that nothing describes".to_string())?;
    // Older shader files say only here what the loaded pointer leads to.
    let pointee = match emitter.module.type_at(emitter.value_type(id)?) {
        AirType::Pointer { pointee, .. } => *pointee,
        _ => None,
    };
    let operand = match &offset.dynamic {
        None => {
            let slot = layout.slot_at(offset.constant);
            let slot = slot.ok_or_else(|| "an argument buffer holds nothing there".to_string())?;
            held_operand(emitter, buffer, offset.constant, slot, pointee)?
        }
        Some(moved) => {
            let mut options = Vec::new();
            for distance in choices(&layout, &offset)? {
                let place = offset.constant + distance;
                if let Some(slot) = layout.slot_at(place) {
                    options.push((distance, held_operand(emitter, buffer, place, slot, pointee)?));
                }
            }
            Operand::Choice {
                moved: moved.clone(),
                options,
            }
        }
    };
    emitter.operands.insert(id, operand);
    Ok(())
}

/// How far from the fixed part of `offset` the things can be that a shader picks from.
fn choices(layout: &ArgumentLayout, offset: &Offset) -> Result<Vec<u64>, String> {
    let first = layout.slot_at(offset.constant);
    let first = first.ok_or_else(|| "an argument buffer holds nothing there".to_string())?;
    if first.kind == HeldKind::Buffer {
        return Err("a buffer chosen at run time is not supported".to_string());
    }
    let alike = |place: u64| {
        let slot = layout.slot_at(place);
        slot.is_some_and(|slot| slot.kind == first.kind && slot.type_name == first.type_name)
    };
    let mut distances = vec![0];
    for &stride in &offset.strides {
        let start = offset.constant;
        let count = if stride >= layout.bytes {
            UNCOUNTED_CHOICES
        } else {
            // Up to the end of the list this one is in, or the first thing of another kind.
            let larger = offset.strides.iter().copied().filter(|&other| other > stride);
            let around = larger.min().unwrap_or(layout.bytes).min(layout.bytes);
            let end = (start / around + 1) * around;
            let most = (end - start).div_ceil(stride.max(1));
            (1..most).find(|step| !alike(start + step * stride)).unwrap_or(most)
        };
        let steps = distances
            .iter()
            .flat_map(|before| (0..count).map(move |step| before + step * stride));
        distances = steps.collect();
        if distances.len() > MOST_CHOICES {
            return Err(format!(
                "a choice among more than {MOST_CHOICES} textures is not supported"
            ));
        }
    }
    Ok(distances)
}

/// Gives the thing at `offset` of a buffer a number of its own, once, and says what it stands for.
fn held_operand(
    emitter: &mut Emitter<'_>,
    buffer: usize,
    offset: u64,
    slot: &ArgumentSlot,
    pointee: Option<usize>,
) -> Result<Operand, String> {
    let wanted = HeldResource {
        metal_index: FIRST_HELD_INDEX + emitter.held.len() as u32,
        buffer_index: emitter.buffers[buffer].metal_index,
        offset,
        kind: slot.kind,
    };
    let known = emitter
        .held
        .iter()
        .find(|held| (held.buffer_index, held.offset, held.kind) == (wanted.buffer_index, offset, slot.kind));
    let (metal_index, is_new) = match known {
        Some(held) => (held.metal_index, false),
        None => (wanted.metal_index, true),
    };
    if is_new {
        emitter.held.push(wanted);
    }
    match slot.kind {
        HeldKind::Constant => Err("a pointer is loaded where a plain value is".to_string()),
        HeldKind::Sampler => Ok(Operand::Sampler(metal_index)),
        HeldKind::Texture => {
            let texture = parse_texture(&slot.type_name)?;
            let name = format!("{}_tex_held{metal_index}", stage_prefix(emitter.stage));
            if texture.written && is_new {
                declare_written(emitter, &name, &texture, metal_index)?;
            }
            Ok(Operand::Texture {
                name,
                texture,
                metal_index,
            })
        }
        HeldKind::Buffer => {
            if is_new {
                let added = new_buffer(emitter.stage, metal_index, false, slot.inner.clone());
                emitter.buffers.push(added);
            }
            let position = emitter
                .buffers
                .iter()
                .position(|buffer| buffer.metal_index == metal_index)
                .ok_or_else(|| "a held buffer is lost".to_string())?;
            Ok(Operand::Pointer(Pointer::Buffer {
                buffer: position,
                offset: Offset::default(),
                pointee,
            }))
        }
    }
}

/// Runs `emit` once for each thing that an argument of a call may be, if one is a choice.
///
/// Arguments chosen by the same number, as a texture and its sampler are, go together: each needs
/// room of its own in the shader. Returns `None` without a choice, so the call is written plainly.
pub(crate) fn with_choice(
    emitter: &mut Emitter<'_>,
    arguments: &[usize],
    mut emit: impl FnMut(&mut Emitter<'_>) -> Result<(), String>,
) -> Option<Result<(), String>> {
    let choice_of = |id: &usize| match emitter.operands.get(id) {
        Some(Operand::Choice { moved, options }) => Some((*id, moved.clone(), options.clone())),
        _ => None,
    };
    let mut chosen: Vec<_> = arguments.iter().filter_map(choice_of).collect();
    let moved = chosen.first()?.1.clone();
    chosen.retain(|(_, other, _)| *other == moved);
    let mut result = Ok(());
    for (distance, _) in &chosen[0].2 {
        let picks = chosen.iter().map(|(id, _, options)| {
            let option = options.iter().find(|(other, _)| other == distance)?;
            Some((*id, option.1.clone()))
        });
        let Some(picks) = picks.collect::<Option<Vec<_>>>() else {
            continue;
        };
        emitter.operands.extend(picks);
        emitter.line(&format!("if (({moved}) == {distance}) {{"));
        emitter.indent += 1;
        result = result.and_then(|()| emit(emitter));
        emitter.indent -= 1;
        emitter.line("}");
    }
    for (id, moved, options) in chosen {
        emitter.operands.insert(id, Operand::Choice { moved, options });
    }
    Some(result)
}

/// Declares a picture that a kernel writes, at the next free place for those.
pub(crate) fn declare_written(
    emitter: &mut Emitter<'_>,
    name: &str,
    texture: &TextureShape,
    metal_index: u32,
) -> Result<(), String> {
    let first = match emitter.stage {
        ShaderStage::Vertex => VERTEX_IMAGE_UNITS_FROM,
        _ => 0,
    };
    let read = texture.read_write.then(|| read_name(name));
    for (name, reads) in std::iter::once((name.to_string(), false)).chain(read.map(|name| (name, true))) {
        let gl_binding = first + emitter.written.len() as u32;
        let declaration = match reads {
            true => texture.declare_read(&name, gl_binding),
            false => texture.declare(&name, false, gl_binding),
        };
        let _ = writeln!(emitter.globals, "{declaration}");
        emitter.written.push(ResourceBinding {
            name,
            kind: texture.kind.clone(),
            metal_index,
            gl_binding,
            byte_size: None,
            sampler: SamplerChoice::Unsampled,
            compares: false,
        });
    }
    Ok(())
}
