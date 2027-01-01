//! Draws through a list of vertex numbers, and triangles turned around for values that need it.
//!
//! Used by `super::gles_draw` for each draw of a render pass. Uses
//! `super::{constants, gles_backend, gles_compute, gles_corners, gles_draw, gles_draw_layers, gles_state,
//! gles_symbols}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `IndexedDraw`, `draw_indexed`, and `turned_draw`.

use super::backend::RenderPassSpec;
use super::constants::{PRIMITIVE_TRIANGLE, PRIMITIVE_TRIANGLE_STRIP};
use super::gles_backend::GlesState;
use super::gles_compute::{GL_BUFFER_UPDATE_BARRIER_BIT, GL_ELEMENT_ARRAY_BARRIER_BIT};
use super::gles_corners::{Indices, TurnedDraw};
use super::gles_draw::{prepare_draw, PassBindings};
use super::gles_draw_layers::{note_draw_shader_writes, run_layered_draw, set_first_vertex};
use super::gles_state::gl_primitive_mode;
use super::gles_symbols::{glDrawElementsInstanced, GL_ELEMENT_ARRAY_BUFFER};
use crate::apple::graphics::opengl::{self, Enum};

const GL_UNSIGNED_SHORT: Enum = 0x1403;
const GL_UNSIGNED_INT: Enum = 0x1405;

/// One draw through a list of vertex numbers.
pub(super) struct IndexedDraw {
    pub(super) primitive_type: usize,
    pub(super) index_count: usize,
    pub(super) short_indices: bool,
    pub(super) index_buffer: u64,
    pub(super) index_offset: usize,
    pub(super) instance_count: usize,
    pub(super) base_vertex: isize,
    pub(super) base_instance: usize,
}

/// Draws the vertices that a buffer of numbers lists.
pub(super) fn draw_indexed(
    state: &mut GlesState,
    pass: &RenderPassSpec,
    bindings: &mut PassBindings,
    draw: &IndexedDraw,
) {
    state.sync_writes(GL_ELEMENT_ARRAY_BARRIER_BIT | GL_BUFFER_UPDATE_BARRIER_BIT);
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
    let Some(pipeline) = prepare_draw(state, bindings, shifted_base, draw.base_instance) else {
        return;
    };
    set_first_vertex(&pipeline, draw.base_vertex as i32);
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
    run_layered_draw(
        state,
        pass,
        &bindings.viewports,
        &bindings.scissors,
        bindings.scissor_enabled,
        &pipeline,
        || unsafe {
            opengl::glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, name);
            match native {
                Some(function) => function(mode, count, gl_type, offset, instances, draw.base_vertex as i32),
                None => glDrawElementsInstanced(mode, count, gl_type, offset, instances),
            }
        },
    );
    note_draw_shader_writes(state, &pipeline);
    state.visibility.end_draw();
}

/// The draw with each triangle turned around, when the pipeline has values that need it.
pub(super) fn turned_draw(
    state: &mut GlesState,
    bindings: &PassBindings,
    primitive: usize,
    indices: Indices,
) -> Option<TurnedDraw> {
    if bindings.lines && matches!(primitive, PRIMITIVE_TRIANGLE | PRIMITIVE_TRIANGLE_STRIP) {
        return state.turned_draws.outlines(primitive, indices);
    }
    let pipeline = state.render_pipelines.get(&bindings.pipeline_handle)?;
    if !pipeline.turns_corners {
        return None;
    }
    state.turned_draws.draw(primitive, indices)
}
