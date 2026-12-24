//! OpenGL ES 3 render-pass execution: FBO setup, pipeline state, UBOs, and instanced draws.
//!
//! Used by `super::gles_backend` while Metal's private EGL context is current. Replays recorded
//! `RenderPassSpec` and `RenderAction` streams with aligned zero-padded UBO ranges, top-left
//! viewport/scissor coordinates, and inverted winding matching the vertex Y-flip.
//!
//! Uses `super::{backend, constants, gles_backend, gles_state, gles_symbols}` and
//! `crate::apple::graphics::{metal_shaders, opengl}`.
//!
//! Main parts, in order: render-pass constants and `PassBindings`, `execute_render_pass`,
//! `bind_stage_texture_and_sampler`, `prepare_draw`, and UBO binding helpers.

use std::collections::HashMap;

use super::backend::{BoundBuffer, DepthStencilSpec, RenderAction, RenderPassSpec};
use super::constants::{
    CULL_BACK, CULL_FRONT, INDEX_TYPE_UINT16, STEP_FUNCTION_CONSTANT, STEP_FUNCTION_PER_INSTANCE, WINDING_CLOCKWISE,
};
use super::gles_backend::GlesState;
use super::gles_state::{
    apply_blend_state, apply_depth_stencil_state, apply_pass_clears, attach_depth_stencil, attach_to_fbo,
    decode_vertex_format, gl_primitive_mode, resolve_attachments, GL_BACK, GL_FRONT,
};
use super::gles_symbols::{
    glBindBufferRange, glBlendColor, glBufferData, glCullFace, glDepthMask, glDepthRangef, glDisableVertexAttribArray,
    glDrawArraysInstanced, glDrawBuffers, glDrawElementsInstanced, glEnableVertexAttribArray, glFrontFace,
    glPolygonOffset, glVertexAttribDivisor, glVertexAttribIPointer, glVertexAttribPointer, GL_ARRAY_BUFFER,
    GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_ELEMENT_ARRAY_BUFFER, GL_TEXTURE_TWO_DIMENSIONAL, GL_UNIFORM_BUFFER,
};
use crate::apple::graphics::metal_shaders::ShaderStage;
use crate::apple::graphics::opengl::{self, Enum};

const GL_NONE_ATTACHMENT: Enum = 0;
const GL_CW: Enum = 0x0900;
const GL_CCW: Enum = 0x0901;
const MAX_TRACKED_ATTRIBUTES: u32 = 16;
const GL_PRIMITIVE_RESTART_FIXED_INDEX: Enum = 0x8D69;
const GL_UNSIGNED_SHORT: Enum = 0x1403;
const GL_UNSIGNED_INT: Enum = 0x1405;

struct PassBindings {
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
    fn new() -> Self {
        Self {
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

    if unsafe { opengl::glCheckFramebufferStatus(opengl::FRAMEBUFFER) } != opengl::FRAMEBUFFER_COMPLETE {
        unsafe { opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0) };
        return;
    }

    apply_pass_clears(pass);
    reset_pass_gl_state(state, pass);

    let mut bindings = PassBindings::new();
    for action in actions {
        apply_render_action(state, &mut bindings, action);
    }

    resolve_attachments(state, pass);
    unsafe {
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
}

/// Binds the texture and matching sampler for a stage slot onto GLES 3 texture unit `unit`.
pub(super) fn bind_stage_texture_and_sampler(
    state: &GlesState,
    stage_textures: &HashMap<usize, (u64, usize)>,
    stage_samplers: &HashMap<usize, u64>,
    metal_index: usize,
    unit: u32,
    default_target: Enum,
) {
    let (gl_texture, target) = stage_textures
        .get(&metal_index)
        .and_then(|(handle, _)| state.textures.get(handle))
        .map(|texture| (texture.gl_name, texture.target))
        .unwrap_or((0, default_target));
    let gl_sampler = stage_samplers
        .get(&metal_index)
        .or_else(|| stage_samplers.get(&0))
        .and_then(|handle| state.samplers.get(handle).copied())
        .unwrap_or(0);
    unsafe {
        opengl::glActiveTexture(opengl::TEXTURE0 + unit);
        opengl::glBindTexture(target, gl_texture);
        opengl::glBindSampler(unit, gl_sampler);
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

fn apply_render_action(state: &mut GlesState, bindings: &mut PassBindings, action: &RenderAction) {
    match action {
        RenderAction::SetPipeline(handle) => {
            bindings.pipeline_handle = *handle;
            if let Some(pipeline) = state.render_pipelines.get(handle) {
                unsafe { opengl::glUseProgram(pipeline.program) };
                if let Some(first_color) = pipeline.color_attachments.first() {
                    apply_blend_state(first_color);
                }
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
        RenderAction::SetDepthBias { bias, slope_scale, .. } => unsafe {
            if *bias != 0.0 || *slope_scale != 0.0 {
                opengl::glEnable(opengl::POLYGON_OFFSET_FILL);
                glPolygonOffset(*slope_scale, *bias);
            } else {
                opengl::glDisable(opengl::POLYGON_OFFSET_FILL);
            }
        },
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
                unsafe {
                    glDrawArraysInstanced(
                        gl_primitive_mode(*primitive_type),
                        *vertex_start as i32,
                        *vertex_count as i32,
                        *instance_count as i32,
                    );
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
                    mode: gl_primitive_mode(*primitive_type),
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
    }
}

struct IndexedDraw {
    mode: Enum,
    index_count: usize,
    short_indices: bool,
    index_buffer: u64,
    index_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
}

fn draw_indexed(state: &mut GlesState, bindings: &PassBindings, draw: &IndexedDraw) {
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
    // With ES 3.2 the shader's vertex number includes the base vertex, as Metal's does.
    let native = (draw.base_vertex != 0 && (state.gles_major, state.gles_minor) >= (3, 2))
        .then(|| opengl::core_function("glDrawElementsInstancedBaseVertex"))
        .flatten();
    let shifted_base = if native.is_some() { 0 } else { draw.base_vertex };
    if !prepare_draw(state, bindings, shifted_base, draw.base_instance) {
        return;
    }
    let instances = draw.instance_count as i32;
    unsafe {
        opengl::glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, index_name);
        match native {
            Some(address) => {
                type DrawBaseVertex = unsafe extern "C" fn(Enum, i32, Enum, usize, i32, i32);
                let function: DrawBaseVertex = std::mem::transmute(address);
                let base_vertex = draw.base_vertex as i32;
                function(draw.mode, count, gl_type, draw.index_offset, instances, base_vertex);
            }
            None => glDrawElementsInstanced(draw.mode, count, gl_type, draw.index_offset, instances),
        }
    }
}

fn prepare_draw(state: &mut GlesState, bindings: &PassBindings, base_vertex: isize, base_instance: usize) -> bool {
    let Some(pipeline_snapshot) = state.render_pipelines.get(&bindings.pipeline_handle).map(|pipeline| {
        (
            pipeline.vertex_attributes.clone(),
            pipeline.vertex_layouts.clone(),
            pipeline.shader_integer_locations.clone(),
            pipeline
                .blocks
                .iter()
                .map(|block| (block.stage, block.metal_index, block.binding_point, block.byte_size))
                .collect::<Vec<_>>(),
            pipeline
                .textures
                .iter()
                .map(|texture| {
                    (
                        texture.stage,
                        texture.metal_index,
                        texture.texture_unit,
                        texture.default_target,
                    )
                })
                .collect::<Vec<_>>(),
        )
    }) else {
        return false;
    };
    let (vertex_attributes, vertex_layouts, integer_locations, blocks, textures) = pipeline_snapshot;

    unsafe {
        for location in 0..MAX_TRACKED_ATTRIBUTES {
            glDisableVertexAttribArray(location);
            glVertexAttribDivisor(location, 0);
        }
    }

    let mut inline_vbo_slot = 0usize;
    for attribute in &vertex_attributes {
        let Some(bound) = bindings.vertex_buffers.get(&attribute.buffer_index) else {
            continue;
        };
        let layout = vertex_layouts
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
        let use_integer_pointer = format_is_integer && integer_locations.contains(&attribute.location);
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
    for (slot_index, (stage, metal_index, binding_point, needed_size)) in blocks.into_iter().enumerate() {
        let stage_buffers = match stage {
            ShaderStage::Fragment => &bindings.fragment_buffers,
            _ => &bindings.vertex_buffers,
        };
        bind_uniform_block(
            state,
            slot_index,
            stage_buffers.get(&metal_index),
            binding_point,
            needed_size,
            alignment,
        );
    }

    for (stage, metal_index, unit, default_target) in textures {
        let (stage_textures, stage_samplers) = match stage {
            ShaderStage::Fragment => (&bindings.fragment_textures, &bindings.fragment_samplers),
            _ => (&bindings.vertex_textures, &bindings.vertex_samplers),
        };
        bind_stage_texture_and_sampler(state, stage_textures, stage_samplers, metal_index, unit, default_target);
    }
    true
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
