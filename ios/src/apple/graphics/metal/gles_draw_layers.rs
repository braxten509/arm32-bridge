//! Layered render-target/multi-viewport draw dispatch, MSAA sample queries, and shader-write barriers.
//!
//! Used by `super::gles_draw` and `super::gles_backend` to track incoherent SSBO/image writes across
//! draws and passes, query active framebuffer MSAA sample positions, bind vertex attribute arrays,
//! and replay draws across render-target layers and viewports on OpenGL ES 3.
//!
//! Uses `super::{backend, constants, gles_backend, gles_compute, gles_state, gles_symbols}` and
//! `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `GlesState` shader-write barrier helpers, viewport/scissor and MSAA sample
//! position helpers, `bind_vertex_attributes`, and `run_layered_draw`.

use std::collections::HashMap;

use super::backend::{BoundBuffer, RenderPassSpec};
use super::constants::{STEP_FUNCTION_CONSTANT, STEP_FUNCTION_PER_INSTANCE};
use super::gles_backend::{CompiledRenderPipeline, GlesState};
use super::gles_compute::{
    BUFFER_WRITE_BARRIER_BITS, GL_SHADER_IMAGE_ACCESS_BARRIER_BIT, GL_SHADER_STORAGE_BARRIER_BIT,
    GL_TEXTURE_FETCH_BARRIER_BIT, GL_UNIFORM_BARRIER_BIT, GL_VERTEX_ATTRIB_ARRAY_BARRIER_BIT, IMAGE_WRITE_BARRIER_BITS,
};
use super::gles_framebuffers::bind_targets;
use super::gles_state::decode_vertex_format;
use super::gles_symbols::{
    glBufferData, glDepthRangef, glDisableVertexAttribArray, glEnableVertexAttribArray, glGenBuffers,
    glVertexAttribDivisor, glVertexAttribIPointer, glVertexAttribPointer, GL_ARRAY_BUFFER, GL_DYNAMIC_DRAW,
};
use super::{MetalScissorRect, MetalViewport};
use crate::apple::graphics::opengl::{self, Enum};

const MAX_TRACKED_ATTRIBUTES: u32 = 16;
const GL_SAMPLES: Enum = 0x80A9;
const GL_SAMPLE_POSITION: Enum = 0x8E50;

impl GlesState {
    /// Marks that a shader wrote to a storage buffer and invalidates cached CPU buffer views.
    pub(super) fn note_buffer_shader_write(&mut self) {
        self.pending_barrier_bits |= BUFFER_WRITE_BARRIER_BITS;
        self.turned_draws.forget_all();
        self.held_copies.forget_all();
    }

    /// Marks that a shader wrote to a storage image.
    pub(super) fn note_image_shader_write(&mut self) {
        self.pending_barrier_bits |= IMAGE_WRITE_BARRIER_BITS;
    }

    /// Issues a GLES memory barrier for the intersection of pending shader writes and `needed`.
    pub(super) fn sync_writes(&mut self, needed: u32) {
        let bits = self.pending_barrier_bits & needed;
        if bits != 0 {
            self.compute_limits.memory_barrier(bits);
            self.pending_barrier_bits &= !bits;
        }
    }

    pub(super) fn scratch_ubo(&mut self, slot: usize) -> u32 {
        while self.scratch_ubos.len() <= slot {
            let mut buffer = 0;
            unsafe { glGenBuffers(1, &mut buffer) };
            self.scratch_ubos.push(buffer);
        }
        self.scratch_ubos[slot]
    }

    pub(super) fn scratch_vbo(&mut self, slot: usize) -> u32 {
        while self.scratch_vbos.len() <= slot {
            let mut buffer = 0;
            unsafe { glGenBuffers(1, &mut buffer) };
            self.scratch_vbos.push(buffer);
        }
        self.scratch_vbos[slot]
    }
}

/// Issues any pending shader-write barriers required by `pipeline`'s bound inputs.
pub(super) fn sync_draw_barriers(state: &mut GlesState, pipeline: &CompiledRenderPipeline) {
    let mut needed = 0u32;
    if !pipeline.vertex_attributes.is_empty() {
        needed |= GL_VERTEX_ATTRIB_ARRAY_BARRIER_BIT;
    }
    for block in &pipeline.blocks {
        needed |= if block.is_storage {
            GL_SHADER_STORAGE_BARRIER_BIT
        } else {
            GL_UNIFORM_BARRIER_BIT
        };
    }
    for item in &pipeline.textures {
        needed |= if item.image_unit.is_some() {
            GL_SHADER_IMAGE_ACCESS_BARRIER_BIT
        } else {
            GL_TEXTURE_FETCH_BARRIER_BIT
        };
    }
    state.sync_writes(needed);
}

/// Tells a shader that asks for it which vertex the draw starts from.
pub(super) fn set_first_vertex(pipeline: &CompiledRenderPipeline, first: i32) {
    if pipeline.first_vertex_location >= 0 {
        unsafe { opengl::glUniform1i(pipeline.first_vertex_location, first) };
    }
}

/// Queries the bound framebuffer's active hardware MSAA sample positions in Metal's top-left pixel space.
///
/// Because `rewrite_vertex_y_flip` negates `gl_Position.y`, GL window Y (`gl_FragCoord.y`) increases
/// downward just like Metal's pixel Y, so `glGetMultisamplefv(GL_SAMPLE_POSITION)` already matches
/// Metal's `[0, 1]` top-left sample coordinates without flipping Y again.
pub(super) fn read_sample_positions(state: &GlesState) -> [[f32; 4]; 16] {
    let mut positions = [[0.5f32, 0.5, 0.0, 0.0]; 16];
    let mut samples = 0i32;
    unsafe { opengl::glGetIntegerv(GL_SAMPLES, &mut samples) };
    if samples <= 1 {
        return positions;
    }
    let Some(get_multisample) = state.compute_limits.sample_position_reader() else {
        return positions;
    };
    let count = (samples as usize).min(positions.len());
    for (index, slot) in positions.iter_mut().take(count).enumerate() {
        let mut position = [0.5f32, 0.5];
        unsafe { get_multisample(GL_SAMPLE_POSITION, index as u32, position.as_mut_ptr()) };
        *slot = [position[0], position[1], 0.0, 0.0];
    }
    positions
}

/// Applies one Metal viewport and depth range to the active GLES context.
pub(super) fn apply_viewport(viewport: &MetalViewport) {
    unsafe {
        opengl::glViewport(
            viewport.origin_x.round() as i32,
            viewport.origin_y.round() as i32,
            viewport.width.round().max(1.0) as i32,
            viewport.height.round().max(1.0) as i32,
        );
        glDepthRangef(viewport.znear as f32, viewport.zfar as f32);
    }
}

/// Applies one Metal scissor rectangle and enables scissor testing on the active GLES context.
pub(super) fn apply_scissor(scissor: &MetalScissorRect) {
    unsafe {
        opengl::glEnable(opengl::SCISSOR_TEST);
        opengl::glScissor(
            scissor.x as i32,
            scissor.y as i32,
            scissor.width as i32,
            scissor.height as i32,
        );
    }
}

/// Records any storage-buffer or image writes performed by `pipeline` after a draw completes.
pub(super) fn note_draw_shader_writes(state: &mut GlesState, pipeline: &CompiledRenderPipeline) {
    if pipeline.blocks.iter().any(|block| block.is_storage) {
        state.note_buffer_shader_write();
    }
    if pipeline.textures.iter().any(|item| item.image_unit.is_some()) {
        state.note_image_shader_write();
    }
}

/// Issues a draw across every active render-target layer and viewport when the vertex shader
/// selects `[[render_target_array_index]]` or `[[viewport_array_index]]`.
pub(super) fn run_layered_draw<Emit: FnMut()>(
    state: &mut GlesState,
    pass: &RenderPassSpec,
    viewports: &[MetalViewport],
    scissors: &[MetalScissorRect],
    scissor_enabled: bool,
    pipeline: &CompiledRenderPipeline,
    mut emit_draw: Emit,
) {
    let layers = if pipeline.writes_layer {
        pass.render_target_array_length.max(1)
    } else {
        1
    };
    let viewport_count = if pipeline.writes_viewport {
        viewports.len().max(1)
    } else {
        1
    };
    if layers == 1 && viewport_count == 1 {
        if pipeline.target_layer_location >= 0 {
            unsafe { opengl::glUniform1i(pipeline.target_layer_location, 0) };
        }
        if pipeline.target_viewport_location >= 0 {
            unsafe { opengl::glUniform1i(pipeline.target_viewport_location, 0) };
        }
        emit_draw();
        return;
    }
    for layer in 0..layers {
        if layers > 1 {
            let _ = bind_targets(state, pass, layer);
        }
        if pipeline.target_layer_location >= 0 {
            unsafe { opengl::glUniform1i(pipeline.target_layer_location, layer as i32) };
        }
        for viewport_index in 0..viewport_count {
            if viewport_count > 1 {
                if let Some(viewport) = viewports.get(viewport_index) {
                    apply_viewport(viewport);
                }
                if scissor_enabled {
                    if let Some(scissor) = scissors.get(viewport_index).or(scissors.first()) {
                        apply_scissor(scissor);
                    }
                }
            }
            if pipeline.target_viewport_location >= 0 {
                unsafe { opengl::glUniform1i(pipeline.target_viewport_location, viewport_index as i32) };
            }
            emit_draw();
        }
    }
    if layers > 1 {
        let _ = bind_targets(state, pass, 0);
    }
    if viewport_count > 1 {
        if let Some(first) = viewports.first() {
            apply_viewport(first);
        }
        if scissor_enabled {
            if let Some(first) = scissors.first() {
                apply_scissor(first);
            }
        }
    }
}

/// Configures GLES vertex attribute pointers and instancing divisors for `pipeline`.
pub(super) fn bind_vertex_attributes(
    state: &mut GlesState,
    pipeline: &CompiledRenderPipeline,
    vertex_buffers: &HashMap<usize, BoundBuffer>,
    vertex_strides: &HashMap<usize, usize>,
    base_vertex: isize,
    base_instance: usize,
) {
    unsafe {
        for location in 0..MAX_TRACKED_ATTRIBUTES {
            glDisableVertexAttribArray(location);
            glVertexAttribDivisor(location, 0);
        }
    }

    let mut inline_vbo_slot = 0usize;
    for attribute in &pipeline.vertex_attributes {
        let Some(bound) = vertex_buffers.get(&attribute.buffer_index) else {
            continue;
        };
        let layout = pipeline
            .vertex_layouts
            .iter()
            .find(|entry| entry.buffer_index == attribute.buffer_index);
        let given = vertex_strides.get(&attribute.buffer_index).copied();
        let stride = given.or(layout.map(|entry| entry.stride)).unwrap_or(0);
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
}
