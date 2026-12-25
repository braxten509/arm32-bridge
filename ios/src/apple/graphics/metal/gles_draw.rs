//! OpenGL ES 3 render-pass execution: FBO setup, pipeline state, UBOs, and instanced draws.
//!
//! Used by `super::gles_backend` while Metal's private EGL context is current. Replays recorded
//! `RenderPassSpec` and `RenderAction` streams with aligned zero-padded UBO ranges, top-left
//! viewport/scissor coordinates, and inverted winding matching the vertex Y-flip.
//!
//! Uses `super::{backend, constants, gles_backend, gles_samplers, gles_state, gles_symbols}` and
//! `crate::apple::graphics::{metal_shaders, opengl}`.
//!
//! Main parts, in order: render-pass constants and `PassBindings`, `execute_render_pass`,
//! `prepare_draw`, and UBO binding helpers.

use std::collections::HashMap;

use super::backend::{BoundBuffer, DepthStencilSpec, RenderAction, RenderPassSpec};
use super::constants::{
    CULL_BACK, CULL_FRONT, INDEX_TYPE_UINT16, STEP_FUNCTION_CONSTANT, STEP_FUNCTION_PER_INSTANCE, WINDING_CLOCKWISE,
};
use super::draws_from_buffers::draw_with_counts;
use super::gles_backend::GlesState;
use super::gles_corners::{Indices, TurnedDraw};
use super::gles_groups::Settings;
use super::gles_held::{bind_held, StageBindings};
use super::gles_samplers::bind_texture;
use super::gles_state::{
    apply_blend_states, apply_depth_stencil_state, apply_pass_clears, attach_depth_stencil, attach_to_fbo,
    decode_vertex_format, gl_primitive_mode, resolve_attachments, resolve_target, GL_BACK, GL_FRONT,
};
use super::gles_symbols::{
    glBindBufferRange, glBlendColor, glBufferData, glCullFace, glDepthMask, glDepthRangef, glDisableVertexAttribArray,
    glDrawArraysInstanced, glDrawBuffers, glDrawElementsInstanced, glEnableVertexAttribArray, glFrontFace,
    glVertexAttribDivisor, glVertexAttribIPointer, glVertexAttribPointer, GL_ARRAY_BUFFER, GL_COPY_READ_BUFFER,
    GL_DYNAMIC_DRAW, GL_ELEMENT_ARRAY_BUFFER, GL_TEXTURE_TWO_DIMENSIONAL, GL_UNIFORM_BUFFER,
};
use super::gles_views::{refresh, written};
use crate::apple::graphics::metal_shaders::ShaderStage;
use crate::apple::graphics::opengl::{self, Enum};

const GL_NONE_ATTACHMENT: Enum = 0;
const GL_CW: Enum = 0x0900;
const GL_CCW: Enum = 0x0901;
const MAX_TRACKED_ATTRIBUTES: u32 = 16;
const GL_PRIMITIVE_RESTART_FIXED_INDEX: Enum = 0x8D69;
const GL_UNSIGNED_SHORT: Enum = 0x1403;
const GL_UNSIGNED_INT: Enum = 0x1405;

#[derive(Clone)]
struct PassBindings {
    settings: Settings,
    pipeline_handle: u64,
    depth_stencil: DepthStencilSpec,
    stencil_front_ref: u32,
    stencil_back_ref: u32,
    vertex_buffers: HashMap<usize, BoundBuffer>,
    fragment_buffers: HashMap<usize, BoundBuffer>,
    vertex_textures: HashMap<usize, (u64, usize)>,
    fragment_textures: HashMap<usize, (u64, usize)>,
    vertex_samplers: HashMap<usize, u64>,
    fragment_samplers: HashMap<usize, u64>,
}

impl PassBindings {
    fn new(pass: &RenderPassSpec) -> Self {
        Self {
            settings: Settings::new(pass.width, pass.height),
            pipeline_handle: 0,
            depth_stencil: DepthStencilSpec::default(),
            stencil_front_ref: 0,
            stencil_back_ref: 0,
            vertex_buffers: HashMap::new(),
            fragment_buffers: HashMap::new(),
            vertex_textures: HashMap::new(),
            fragment_textures: HashMap::new(),
            vertex_samplers: HashMap::new(),
            fragment_samplers: HashMap::new(),
        }
    }
}

/// Executes one recorded Metal render pass against GLES 3.
pub(super) fn execute_render_pass(state: &mut GlesState, pass: &RenderPassSpec, actions: &[RenderAction]) {
    let color = pass.color_attachments.iter().flatten();
    let others = pass.depth_attachment.iter().chain(&pass.stencil_attachment);
    let targets: Vec<u64> = color.chain(others).map(|target| target.texture_handle).collect();
    let resolved = pass.color_attachments.iter().flatten().filter_map(resolve_target);
    let changed: Vec<u64> = targets.into_iter().chain(resolved).collect();
    for &target in &changed {
        refresh(state, target);
    }
    unsafe { opengl::glBindFramebuffer(opengl::FRAMEBUFFER, state.render_fbo) };
    let mut draw_buffers = Vec::with_capacity(pass.color_attachments.len());
    for (slot, attachment) in pass.color_attachments.iter().enumerate() {
        let color_slot = opengl::COLOR_ATTACHMENT0 + slot as Enum;
        if let Some(attachment) = attachment {
            attach_to_fbo(state, opengl::FRAMEBUFFER, color_slot, attachment);
            draw_buffers.push(color_slot);
        } else {
            unsafe {
                opengl::glFramebufferTexture2D(opengl::FRAMEBUFFER, color_slot, GL_TEXTURE_TWO_DIMENSIONAL, 0, 0);
            }
            draw_buffers.push(GL_NONE_ATTACHMENT);
        }
    }
    // Some chips take only 4 entries, so the list ends at the last slot in use.
    while draw_buffers.len() > 1 && draw_buffers.last() == Some(&GL_NONE_ATTACHMENT) {
        draw_buffers.pop();
    }
    if !draw_buffers.is_empty() {
        unsafe { glDrawBuffers(draw_buffers.len() as i32, draw_buffers.as_ptr()) };
    }
    attach_depth_stencil(state, pass);

    let status = unsafe { opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER) };
    if status != opengl::FRAMEBUFFER_COMPLETE {
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| crate::log!("Metal: the chip refuses a pass's targets ({status:#x}); skipping its draws"));
        unsafe { opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0) };
        return;
    }

    apply_pass_clears(pass);
    reset_pass_gl_state(state, pass);

    let mut bindings = PassBindings::new(pass);
    for action in actions {
        apply_render_action(state, &mut bindings, action);
    }

    resolve_attachments(state, pass);
    unsafe {
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
    for target in changed {
        written(state, target);
    }
}

/// Inserts or removes a stage buffer binding entry.
pub(super) fn update_buffer_slot(map: &mut HashMap<usize, BoundBuffer>, index: usize, binding: Option<BoundBuffer>) {
    match binding {
        Some(value) => {
            map.insert(index, value);
        }
        None => {
            map.remove(&index);
        }
    }
}

/// Updates the byte offset of an already-bound device buffer slot.
pub(super) fn update_buffer_offset(map: &mut HashMap<usize, BoundBuffer>, index: usize, new_offset: usize) {
    if let Some(BoundBuffer::DeviceBuffer { offset, .. }) = map.get_mut(&index) {
        *offset = new_offset;
    }
}

fn reset_pass_gl_state(state: &GlesState, pass: &RenderPassSpec) {
    unsafe {
        opengl::glViewport(0, 0, pass.width as i32, pass.height as i32);
        glDepthRangef(0.0, 1.0);
        opengl::glDisable(opengl::SCISSOR_TEST);
        opengl::glDisable(opengl::CULL_FACE);
        glFrontFace(GL_CCW);
        opengl::glDisable(opengl::DEPTH_TEST);
        glDepthMask(0);
        opengl::glDisable(opengl::STENCIL_TEST);
        opengl::glDisable(opengl::POLYGON_OFFSET_FILL);
        opengl::glDisable(opengl::RASTERIZER_DISCARD);
        // Metal always restarts a strip at the largest index.
        opengl::glEnable(GL_PRIMITIVE_RESTART_FIXED_INDEX);
        opengl::glBindVertexArray(state.draw_vao);
    }
}

/// Runs a group's actions, then sets again what they changed.
fn apply_group(state: &mut GlesState, bindings: &mut PassBindings, actions: &[RenderAction]) {
    let before = bindings.clone();
    for action in actions {
        apply_render_action(state, bindings, action);
    }
    let changed = std::mem::replace(bindings, before);
    if changed.settings.changes != bindings.settings.changes {
        for action in bindings.settings.again() {
            apply_render_action(state, bindings, &action);
        }
    }
    apply_render_action(state, bindings, &RenderAction::SetPipeline(bindings.pipeline_handle));
    let (front, back) = (bindings.stencil_front_ref, bindings.stencil_back_ref);
    apply_depth_stencil_state(&bindings.depth_stencil, front, back);
}

fn apply_render_action(state: &mut GlesState, bindings: &mut PassBindings, action: &RenderAction) {
    bindings.settings.note(action);
    match action {
        RenderAction::Group(actions) => apply_group(state, bindings, actions),
        RenderAction::SetPipeline(handle) => {
            bindings.pipeline_handle = *handle;
            if let Some(pipeline) = state.render_pipelines.get(handle) {
                unsafe { opengl::glUseProgram(pipeline.program) };
                apply_blend_states(&state.draw_abilities, &pipeline.color_attachments);
                unsafe {
                    if pipeline.alpha_to_coverage {
                        opengl::glEnable(opengl::SAMPLE_ALPHA_TO_COVERAGE);
                    } else {
                        opengl::glDisable(opengl::SAMPLE_ALPHA_TO_COVERAGE);
                    }
                    if pipeline.rasterization_enabled {
                        opengl::glDisable(opengl::RASTERIZER_DISCARD);
                    } else {
                        opengl::glEnable(opengl::RASTERIZER_DISCARD);
                    }
                }
            }
        }
        RenderAction::SetDepthStencil(spec) => {
            bindings.depth_stencil = *spec;
            apply_depth_stencil_state(spec, bindings.stencil_front_ref, bindings.stencil_back_ref);
        }
        RenderAction::SetViewport(viewport) => unsafe {
            opengl::glViewport(
                viewport.origin_x.round() as i32,
                viewport.origin_y.round() as i32,
                viewport.width.round().max(1.0) as i32,
                viewport.height.round().max(1.0) as i32,
            );
            glDepthRangef(viewport.znear as f32, viewport.zfar as f32);
        },
        RenderAction::SetScissor(scissor) => unsafe {
            opengl::glEnable(opengl::SCISSOR_TEST);
            opengl::glScissor(
                scissor.x as i32,
                scissor.y as i32,
                scissor.width as i32,
                scissor.height as i32,
            );
        },
        RenderAction::SetCullMode(mode) => unsafe {
            match *mode {
                CULL_FRONT => {
                    opengl::glEnable(opengl::CULL_FACE);
                    glCullFace(GL_FRONT);
                }
                CULL_BACK => {
                    opengl::glEnable(opengl::CULL_FACE);
                    glCullFace(GL_BACK);
                }
                _ => opengl::glDisable(opengl::CULL_FACE),
            }
        },
        RenderAction::SetFrontFacing(winding) => unsafe {
            glFrontFace(if *winding == WINDING_CLOCKWISE { GL_CCW } else { GL_CW });
        },
        RenderAction::SetDepthBias {
            bias,
            slope_scale,
            clamp,
        } => state.draw_abilities.set_depth_bias(*bias, *slope_scale, *clamp),
        RenderAction::SetBlendColor(color) => unsafe {
            glBlendColor(color[0], color[1], color[2], color[3]);
        },
        RenderAction::SetStencilReference { front, back } => {
            bindings.stencil_front_ref = *front;
            bindings.stencil_back_ref = *back;
            apply_depth_stencil_state(&bindings.depth_stencil, *front, *back);
        }
        RenderAction::SetVertexBuffer { index, binding } => {
            update_buffer_slot(&mut bindings.vertex_buffers, *index, binding.clone());
        }
        RenderAction::SetVertexBufferOffset { index, offset } => {
            update_buffer_offset(&mut bindings.vertex_buffers, *index, *offset);
        }
        RenderAction::SetVertexTexture {
            index,
            handle,
            texture_type,
        } => {
            bindings.vertex_textures.insert(*index, (*handle, *texture_type));
        }
        RenderAction::SetVertexSampler { index, handle } => {
            bindings.vertex_samplers.insert(*index, *handle);
        }
        RenderAction::SetFragmentBuffer { index, binding } => {
            update_buffer_slot(&mut bindings.fragment_buffers, *index, binding.clone());
        }
        RenderAction::SetFragmentBufferOffset { index, offset } => {
            update_buffer_offset(&mut bindings.fragment_buffers, *index, *offset);
        }
        RenderAction::SetFragmentTexture {
            index,
            handle,
            texture_type,
        } => {
            bindings.fragment_textures.insert(*index, (*handle, *texture_type));
        }
        RenderAction::SetFragmentSampler { index, handle } => {
            bindings.fragment_samplers.insert(*index, *handle);
        }
        RenderAction::DrawPrimitives {
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        } => {
            if *vertex_count > 0 && *instance_count > 0 && prepare_draw(state, bindings, 0, *base_instance) {
                set_first_vertex(state, bindings, *vertex_start as i32);
                let instances = *instance_count as i32;
                let counted = Indices::Counted {
                    first: *vertex_start,
                    count: *vertex_count,
                };
                match turned_draw(state, bindings, *primitive_type, counted) {
                    Some(turned) => unsafe {
                        opengl::glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, turned.name);
                        glDrawElementsInstanced(turned.mode, turned.count, GL_UNSIGNED_INT, 0, instances);
                    },
                    None => unsafe {
                        glDrawArraysInstanced(
                            gl_primitive_mode(*primitive_type),
                            *vertex_start as i32,
                            *vertex_count as i32,
                            instances,
                        );
                    },
                }
            }
        }
        RenderAction::DrawIndexedPrimitives {
            primitive_type,
            index_count,
            index_type,
            index_buffer_handle,
            index_buffer_offset,
            instance_count,
            base_vertex,
            base_instance,
            ..
        } => {
            if *index_count > 0 && *instance_count > 0 {
                let draw = IndexedDraw {
                    primitive_type: *primitive_type,
                    index_count: *index_count,
                    short_indices: *index_type == INDEX_TYPE_UINT16,
                    index_buffer: *index_buffer_handle,
                    index_offset: *index_buffer_offset,
                    instance_count: *instance_count,
                    base_vertex: *base_vertex,
                    base_instance: *base_instance,
                };
                draw_indexed(state, bindings, &draw);
            }
        }
        RenderAction::DrawFromBuffer {
            primitive_type,
            indices,
            counts,
        } => {
            if let Some(draw) = draw_with_counts(state, *primitive_type, *indices, *counts) {
                apply_render_action(state, bindings, &draw);
            }
        }
    }
}

struct IndexedDraw {
    primitive_type: usize,
    index_count: usize,
    short_indices: bool,
    index_buffer: u64,
    index_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
}

fn draw_indexed(state: &mut GlesState, bindings: &mut PassBindings, draw: &IndexedDraw) {
    let Some((index_name, index_bytes)) = state
        .buffers
        .get(&draw.index_buffer)
        .map(|buffer| (buffer.gl_name, buffer.length))
    else {
        return;
    };
    let (gl_type, index_size) = if draw.short_indices {
        (GL_UNSIGNED_SHORT, 2)
    } else {
        (GL_UNSIGNED_INT, 4)
    };
    // Never let the driver read indices past the end of the buffer.
    let available = index_bytes.saturating_sub(draw.index_offset) / index_size;
    let count = draw.index_count.min(available) as i32;
    if count == 0 {
        return;
    }
    // With this call the shader's vertex number includes the base vertex, as Metal's does.
    let native = state.draw_abilities.base_vertex.filter(|_| draw.base_vertex != 0);
    let shifted_base = if native.is_some() { 0 } else { draw.base_vertex };
    if !prepare_draw(state, bindings, shifted_base, draw.base_instance) {
        return;
    }
    set_first_vertex(state, bindings, draw.base_vertex as i32);
    let instances = draw.instance_count as i32;
    let listed = Indices::Listed {
        handle: draw.index_buffer,
        name: index_name,
        offset: draw.index_offset,
        count: count as usize,
        short: draw.short_indices,
    };
    let (mode, name, count, gl_type, offset) = match turned_draw(state, bindings, draw.primitive_type, listed) {
        Some(turned) => (turned.mode, turned.name, turned.count, GL_UNSIGNED_INT, 0),
        None => {
            let mode = gl_primitive_mode(draw.primitive_type);
            (mode, index_name, count, gl_type, draw.index_offset)
        }
    };
    unsafe {
        opengl::glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, name);
        match native {
            Some(function) => function(mode, count, gl_type, offset, instances, draw.base_vertex as i32),
            None => glDrawElementsInstanced(mode, count, gl_type, offset, instances),
        }
    }
}

/// The draw with each triangle turned around, when the pipeline has values that need it.
fn turned_draw(
    state: &mut GlesState,
    bindings: &PassBindings,
    primitive: usize,
    indices: Indices,
) -> Option<TurnedDraw> {
    let pipeline = state.render_pipelines.get(&bindings.pipeline_handle)?;
    if !pipeline.turns_corners {
        return None;
    }
    state.turned_draws.draw(primitive, indices)
}

fn prepare_draw(state: &mut GlesState, bindings: &mut PassBindings, base_vertex: isize, base_instance: usize) -> bool {
    let Some(pipeline) = state.render_pipelines.get(&bindings.pipeline_handle).cloned() else {
        return false;
    };
    for (stage, held) in &pipeline.held {
        let found = match stage {
            ShaderStage::Fragment => StageBindings {
                buffers: &mut bindings.fragment_buffers,
                textures: &mut bindings.fragment_textures,
                samplers: &mut bindings.fragment_samplers,
            },
            _ => StageBindings {
                buffers: &mut bindings.vertex_buffers,
                textures: &mut bindings.vertex_textures,
                samplers: &mut bindings.vertex_samplers,
            },
        };
        bind_held(state, held, found);
    }

    unsafe {
        for location in 0..MAX_TRACKED_ATTRIBUTES {
            glDisableVertexAttribArray(location);
            glVertexAttribDivisor(location, 0);
        }
    }

    let mut inline_vbo_slot = 0usize;
    for attribute in &pipeline.vertex_attributes {
        let Some(bound) = bindings.vertex_buffers.get(&attribute.buffer_index) else {
            continue;
        };
        let layout = pipeline
            .vertex_layouts
            .iter()
            .find(|entry| entry.buffer_index == attribute.buffer_index);
        let stride = layout.map(|entry| entry.stride).unwrap_or(0);
        let step_function = layout.map(|entry| entry.step_function).unwrap_or(1);
        let step_rate = layout.map(|entry| entry.step_rate).unwrap_or(1);
        let (gl_buffer, base_offset) = match bound {
            BoundBuffer::DeviceBuffer { handle, offset, .. } => {
                let Some(buffer) = state.buffers.get(handle) else {
                    continue;
                };
                (buffer.gl_name, *offset)
            }
            BoundBuffer::InlineBytes(bytes) => {
                let scratch = state.scratch_vbo(inline_vbo_slot);
                inline_vbo_slot += 1;
                unsafe {
                    opengl::glBindBuffer(GL_ARRAY_BUFFER, scratch);
                    glBufferData(
                        GL_ARRAY_BUFFER,
                        bytes.len().max(1) as isize,
                        bytes.as_ptr(),
                        GL_DYNAMIC_DRAW,
                    );
                }
                (scratch, 0)
            }
        };
        let extra_offset = if step_function == STEP_FUNCTION_PER_INSTANCE {
            base_instance.saturating_mul(stride) as isize
        } else if step_function == STEP_FUNCTION_CONSTANT {
            0
        } else {
            base_vertex.saturating_mul(stride as isize)
        };
        let pointer_offset = base_offset
            .saturating_add(attribute.offset)
            .saturating_add_signed(extra_offset);
        let (components, gl_type, normalized, format_is_integer) = decode_vertex_format(attribute.format);
        let use_integer_pointer = format_is_integer && pipeline.shader_integer_locations.contains(&attribute.location);
        unsafe {
            opengl::glBindBuffer(GL_ARRAY_BUFFER, gl_buffer);
            glEnableVertexAttribArray(attribute.location);
            if use_integer_pointer {
                glVertexAttribIPointer(attribute.location, components, gl_type, stride as i32, pointer_offset);
            } else {
                glVertexAttribPointer(
                    attribute.location,
                    components,
                    gl_type,
                    u8::from(normalized),
                    stride as i32,
                    pointer_offset,
                );
            }
            if step_function == STEP_FUNCTION_PER_INSTANCE {
                glVertexAttribDivisor(attribute.location, step_rate as u32);
            } else if step_function == STEP_FUNCTION_CONSTANT {
                glVertexAttribDivisor(attribute.location, u32::MAX);
            }
        }
    }

    let alignment = state.ubo_alignment.max(1);
    for (slot_index, block) in pipeline.blocks.iter().enumerate() {
        let stage_buffers = match block.stage {
            ShaderStage::Fragment => &bindings.fragment_buffers,
            _ => &bindings.vertex_buffers,
        };
        bind_uniform_block(
            state,
            slot_index,
            stage_buffers.get(&block.metal_index),
            block.binding_point,
            block.byte_size,
            alignment,
        );
    }

    for item in &pipeline.textures {
        let (stage_textures, stage_samplers) = match item.stage {
            ShaderStage::Fragment => (&bindings.fragment_textures, &bindings.fragment_samplers),
            _ => (&bindings.vertex_textures, &bindings.vertex_samplers),
        };
        bind_texture(state, item, stage_textures, stage_samplers);
    }
    if pipeline.first_instance_location >= 0 {
        unsafe { opengl::glUniform1i(pipeline.first_instance_location, base_instance as i32) };
    }
    true
}

/// Tells a shader that asks for it which vertex the draw starts from.
fn set_first_vertex(state: &GlesState, bindings: &PassBindings, first: i32) {
    if let Some(pipeline) = state.render_pipelines.get(&bindings.pipeline_handle) {
        if pipeline.first_vertex_location >= 0 {
            unsafe { opengl::glUniform1i(pipeline.first_vertex_location, first) };
        }
    }
}

fn bind_uniform_block(
    state: &mut GlesState,
    slot_index: usize,
    bound: Option<&BoundBuffer>,
    binding_point: u32,
    needed_size: usize,
    alignment: usize,
) {
    let min_size = needed_size.max(16);
    let direct = match bound {
        Some(BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
            ..
        }) if offset % alignment == 0 && total_length.saturating_sub(*offset) >= min_size => {
            state.buffers.get(handle).map(|buffer| (buffer.gl_name, *offset))
        }
        _ => None,
    };
    if let Some((gl_name, offset)) = direct {
        unsafe {
            glBindBufferRange(
                GL_UNIFORM_BUFFER,
                binding_point,
                gl_name,
                offset as isize,
                min_size as isize,
            )
        };
        return;
    }
    let scratch = state.scratch_ubo(slot_index);
    let mut padded = vec![0u8; min_size];
    match bound {
        Some(BoundBuffer::InlineBytes(bytes)) => {
            let copy_length = bytes.len().min(min_size);
            padded[..copy_length].copy_from_slice(&bytes[..copy_length]);
        }
        Some(BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
            ..
        }) => {
            if let Some(source) = state.buffers.get(handle) {
                let available = total_length.saturating_sub(*offset).min(min_size);
                if available > 0 {
                    unsafe {
                        opengl::glBindBuffer(GL_COPY_READ_BUFFER, source.gl_name);
                        let mapped =
                            opengl::glMapBufferRange(GL_COPY_READ_BUFFER, *offset as isize, available as isize, 1);
                        if mapped != 0 {
                            padded[..available]
                                .copy_from_slice(std::slice::from_raw_parts(mapped as *const u8, available));
                            opengl::glUnmapBuffer(GL_COPY_READ_BUFFER);
                        }
                        opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
                    }
                }
            }
        }
        None => {}
    }
    unsafe {
        opengl::glBindBuffer(GL_UNIFORM_BUFFER, scratch);
        glBufferData(GL_UNIFORM_BUFFER, min_size as isize, padded.as_ptr(), GL_DYNAMIC_DRAW);
        glBindBufferRange(GL_UNIFORM_BUFFER, binding_point, scratch, 0, min_size as isize);
    }
}
