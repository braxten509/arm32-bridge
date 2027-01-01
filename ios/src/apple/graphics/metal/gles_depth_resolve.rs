//! Multisample depth and stencil resolve on OpenGL ES 3 with `sample0`, `min`, `max`, and `depthResolvedSample`.
//!
//! Used by `super::gles_state::resolve_attachments` at the end of a Metal render pass whenever a
//! multisampled depth or stencil attachment requests `MTLStoreActionMultisampleResolve` or
//! `MTLStoreActionStoreAndMultisampleResolve`.
//!
//! Uses `super::{backend, constants, gles_backend, gles_joined_depth, gles_shaders, gles_symbols,
//! gles_textures}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: GL constants and `DepthResolvers` shader cache, `resolve_depth_and_stencil`,
//! depth resolve pass, winning-sample index pass for `depthResolvedSample`, stencil resolve pass,
//! and framebuffer blit fallback.

use std::collections::HashMap;

use super::backend::{RenderAttachmentSpec, RenderPassSpec};
use super::gles_backend::GlesState;
use super::gles_joined_depth::holds_both;
use super::gles_shaders::compile_and_link_render_program;
use super::gles_state::resolve_target;
use super::gles_symbols::{
    glClearBufferiv, glDeleteTextures, glDepthFunc, glDepthMask, glDepthRangef, glDrawBuffers, glStencilFuncSeparate,
    glStencilMaskSeparate, glStencilOpSeparate, glTexStorage2D, GL_TEXTURE_MULTISAMPLE, GL_TEXTURE_MULTISAMPLE_ARRAY,
    GL_TEXTURE_TWO_DIMENSIONAL,
};
use super::gles_textures::attach_texture_raw;
use crate::apple::graphics::opengl::{self, Enum};

const GL_DEPTH_ATTACHMENT: Enum = 0x8D00;
const GL_STENCIL_ATTACHMENT: Enum = 0x8D20;
const GL_STENCIL: Enum = 0x1802;
const GL_STENCIL_INDEX: Enum = 0x1901;
const GL_DEPTH_COMPONENT: Enum = 0x1902;
const GL_DEPTH_STENCIL_TEXTURE_MODE: Enum = 0x90EA;
const GL_DEPTH_BUFFER_BIT: u32 = 0x0100;
const GL_STENCIL_BUFFER_BIT: u32 = 0x0400;
const GL_RED_EIGHT_UINT: Enum = 0x8232;
const GL_NONE: Enum = 0;
const GL_KEEP: Enum = 0x1E00;
const GL_REPLACE: Enum = 0x1E01;
const GL_ALWAYS: Enum = 0x0207;
const GL_FRONT_AND_BACK: Enum = 0x0408;
const GL_TRIANGLES: Enum = 0x0004;
const STENCIL_BITS: u32 = 8;

const RESOLVE_FILTER_SAMPLE_ZERO: usize = 0;
const RESOLVE_FILTER_MIN: usize = 1;
const RESOLVE_FILTER_MAX: usize = 2;
const STENCIL_FILTER_DEPTH_RESOLVED: usize = 1;

const FULLSCREEN_VERTEX: &str = "void main() {\n\
    vec2 corner = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);\n\
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);\n}\n";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ResolveKind {
    Depth,
    SampleIndex,
    StencilSampleZero,
    StencilIndexed,
}

#[derive(Clone, Copy)]
struct ResolveProgram {
    program: u32,
    samples: i32,
    filter: i32,
    layer: i32,
    bit: i32,
    index_sampler: i32,
}

/// Cached GLES 3.1/3.2 shaders and dedicated framebuffers used for multisample depth/stencil resolve.
#[derive(Default)]
pub(super) struct DepthResolvers {
    programs: HashMap<(ResolveKind, Enum), Option<ResolveProgram>>,
    framebuffer: u32,
    index_framebuffer: u32,
    blit_read_framebuffer: u32,
    blit_draw_framebuffer: u32,
    vertex_array: u32,
}

/// Resolves multisampled depth and stencil attachments of `pass` at `layer_offset`.
pub(super) fn resolve_depth_and_stencil(state: &mut GlesState, pass: &RenderPassSpec, layer_offset: usize) {
    let depth_filter = pass.depth_attachment.as_ref().map_or(0, |depth| depth.resolve_filter);

    if let Some(depth) = pass.depth_attachment.as_ref() {
        if let Some(resolve_handle) = resolve_target(depth) {
            resolve_depth(state, pass, depth, resolve_handle, layer_offset);
        }
    }

    if let Some(stencil) = pass.stencil_attachment.as_ref() {
        if let Some(resolve_handle) = resolve_target(stencil) {
            resolve_stencil(state, pass, stencil, resolve_handle, depth_filter, layer_offset);
        }
    }
}

fn resolve_depth(
    state: &mut GlesState,
    pass: &RenderPassSpec,
    depth: &RenderAttachmentSpec,
    resolve_handle: u64,
    layer_offset: usize,
) {
    let (Some(source), Some(destination)) = (
        state.textures.get(&depth.texture_handle),
        state.textures.get(&resolve_handle),
    ) else {
        return;
    };
    let (source_name, source_target, samples) = (source.gl_name, source.target, source.spec.sample_count.max(1));
    let (dest_name, dest_target) = (destination.gl_name, destination.target);
    let is_ms = matches!(source_target, GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY);
    if is_ms && samples > 1 {
        if let Some(program) = resolve_program(state, ResolveKind::Depth, source_target) {
            draw_depth_resolve(
                state,
                program,
                (source_name, source_target),
                (dest_name, dest_target),
                (pass.width as i32, pass.height as i32),
                depth.resolve_level,
                depth.resolve_slice + layer_offset,
                depth.slice + layer_offset,
                samples as i32,
                depth.resolve_filter as i32,
            );
            return;
        }
    }
    blit_depth_stencil_fallback(
        state,
        pass,
        (source_name, source_target, depth.level, depth.slice + layer_offset),
        (
            dest_name,
            dest_target,
            depth.resolve_level,
            depth.resolve_slice + layer_offset,
        ),
        GL_DEPTH_ATTACHMENT,
        GL_DEPTH_BUFFER_BIT,
    );
}

fn resolve_stencil(
    state: &mut GlesState,
    pass: &RenderPassSpec,
    stencil: &RenderAttachmentSpec,
    resolve_handle: u64,
    depth_filter: usize,
    layer_offset: usize,
) {
    let owner = state.views.owner(stencil.texture_handle);
    let held_handle = state.depth_pairs.holder(owner).unwrap_or(stencil.texture_handle);
    let (Some(source), Some(destination)) = (state.textures.get(&held_handle), state.textures.get(&resolve_handle))
    else {
        return;
    };
    let (source_name, source_target, samples, combined) = (
        source.gl_name,
        source.target,
        source.spec.sample_count.max(1),
        holds_both(source),
    );
    let (dest_name, dest_target) = (destination.gl_name, destination.target);
    let is_ms = matches!(source_target, GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY);
    if is_ms && samples > 1 {
        let needs_depth_index =
            stencil.resolve_filter == STENCIL_FILTER_DEPTH_RESOLVED && depth_filter != RESOLVE_FILTER_SAMPLE_ZERO;
        let sample_index_tex = if needs_depth_index {
            let depth_handle = pass
                .depth_attachment
                .as_ref()
                .map_or(held_handle, |depth| depth.texture_handle);
            let depth_slice = pass
                .depth_attachment
                .as_ref()
                .map_or(stencil.slice + layer_offset, |depth| depth.slice + layer_offset);
            compute_winning_sample_index(
                state,
                depth_handle,
                (pass.width as i32, pass.height as i32),
                depth_slice,
                depth_filter as i32,
            )
        } else {
            None
        };
        let kind = if sample_index_tex.is_some() {
            ResolveKind::StencilIndexed
        } else {
            ResolveKind::StencilSampleZero
        };
        if let Some(program) = resolve_program(state, kind, source_target) {
            if combined {
                unsafe {
                    opengl::glBindTexture(source_target, source_name);
                    opengl::glTexParameteri(source_target, GL_DEPTH_STENCIL_TEXTURE_MODE, GL_STENCIL_INDEX as i32);
                    opengl::glBindTexture(source_target, 0);
                }
            }
            draw_stencil_resolve(
                state,
                program,
                (source_name, source_target),
                sample_index_tex,
                (dest_name, dest_target),
                (pass.width as i32, pass.height as i32),
                stencil.resolve_level,
                stencil.resolve_slice + layer_offset,
                stencil.slice + layer_offset,
            );
            if combined {
                unsafe {
                    opengl::glBindTexture(source_target, source_name);
                    opengl::glTexParameteri(source_target, GL_DEPTH_STENCIL_TEXTURE_MODE, GL_DEPTH_COMPONENT as i32);
                    opengl::glBindTexture(source_target, 0);
                }
            }
            if let Some(index_tex) = sample_index_tex {
                unsafe { glDeleteTextures(1, &index_tex) };
            }
            return;
        }
        if let Some(index_tex) = sample_index_tex {
            unsafe { glDeleteTextures(1, &index_tex) };
        }
    }
    blit_depth_stencil_fallback(
        state,
        pass,
        (source_name, source_target, stencil.level, stencil.slice + layer_offset),
        (
            dest_name,
            dest_target,
            stencil.resolve_level,
            stencil.resolve_slice + layer_offset,
        ),
        GL_STENCIL_ATTACHMENT,
        GL_STENCIL_BUFFER_BIT,
    );
}

/// Computes a temporary `R8UI` texture holding the winning depth sample index (`0..samples-1`) per pixel.
fn compute_winning_sample_index(
    state: &mut GlesState,
    depth_handle: u64,
    (width, height): (i32, i32),
    layer: usize,
    depth_filter: i32,
) -> Option<u32> {
    let (source_name, source_target, samples) = state
        .textures
        .get(&depth_handle)
        .map(|texture| (texture.gl_name, texture.target, texture.spec.sample_count.max(1)))?;
    if !matches!(source_target, GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY) || samples <= 1 {
        return None;
    }
    let program = resolve_program(state, ResolveKind::SampleIndex, source_target)?;
    let mut index_tex = 0u32;
    unsafe {
        if state.depth_resolvers.index_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.depth_resolvers.index_framebuffer);
        }
        opengl::glGenTextures(1, &mut index_tex);
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, index_tex);
        glTexStorage2D(GL_TEXTURE_TWO_DIMENSIONAL, 1, GL_RED_EIGHT_UINT, width, height);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, state.depth_resolvers.index_framebuffer);
        attach_texture_raw(
            opengl::FRAMEBUFFER,
            opengl::COLOR_ATTACHMENT0,
            index_tex,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        disable_common_state();
        opengl::glColorMask(1, 1, 1, 1);
        opengl::glViewport(0, 0, width, height);
        opengl::glUseProgram(program.program);
        if program.samples >= 0 {
            opengl::glUniform1i(program.samples, samples as i32);
        }
        if program.filter >= 0 {
            opengl::glUniform1i(program.filter, depth_filter);
        }
        if program.layer >= 0 {
            opengl::glUniform1i(program.layer, layer as i32);
        }
        opengl::glBindTexture(source_target, source_name);
        opengl::glBindSampler(0, 0);
        ensure_vertex_array(state);
        opengl::glBindVertexArray(state.depth_resolvers.vertex_array);
        opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindTexture(source_target, 0);
        opengl::glFramebufferTexture2D(
            opengl::FRAMEBUFFER,
            opengl::COLOR_ATTACHMENT0,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
    Some(index_tex)
}

#[allow(clippy::too_many_arguments)]
fn draw_depth_resolve(
    state: &mut GlesState,
    program: ResolveProgram,
    (source_name, source_target): (u32, Enum),
    (dest_name, dest_target): (u32, Enum),
    (width, height): (i32, i32),
    dest_level: usize,
    dest_slice: usize,
    source_layer: usize,
    samples: i32,
    filter: i32,
) {
    enter_depth_framebuffer(state);
    attach_texture_raw(
        opengl::FRAMEBUFFER,
        GL_DEPTH_ATTACHMENT,
        dest_name,
        dest_target,
        dest_level,
        dest_slice,
    );
    unsafe {
        disable_common_state();
        glDepthRangef(0.0, 1.0);
        opengl::glViewport(0, 0, width, height);
        opengl::glUseProgram(program.program);
        if program.samples >= 0 {
            opengl::glUniform1i(program.samples, samples);
        }
        if program.filter >= 0 {
            opengl::glUniform1i(program.filter, filter);
        }
        if program.layer >= 0 {
            opengl::glUniform1i(program.layer, source_layer as i32);
        }
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(source_target, source_name);
        opengl::glBindSampler(0, 0);
        ensure_vertex_array(state);
        opengl::glBindVertexArray(state.depth_resolvers.vertex_array);
        opengl::glEnable(opengl::DEPTH_TEST);
        glDepthFunc(GL_ALWAYS);
        glDepthMask(1);
        opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
        opengl::glDisable(opengl::DEPTH_TEST);
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindTexture(source_target, 0);
    }
    leave_depth_framebuffer();
}

#[allow(clippy::too_many_arguments)]
fn draw_stencil_resolve(
    state: &mut GlesState,
    program: ResolveProgram,
    (source_name, source_target): (u32, Enum),
    sample_index_tex: Option<u32>,
    (dest_name, dest_target): (u32, Enum),
    (width, height): (i32, i32),
    dest_level: usize,
    dest_slice: usize,
    source_layer: usize,
) {
    enter_depth_framebuffer(state);
    attach_texture_raw(
        opengl::FRAMEBUFFER,
        GL_STENCIL_ATTACHMENT,
        dest_name,
        dest_target,
        dest_level,
        dest_slice,
    );
    unsafe {
        disable_common_state();
        opengl::glViewport(0, 0, width, height);
        opengl::glUseProgram(program.program);
        if program.layer >= 0 {
            opengl::glUniform1i(program.layer, source_layer as i32);
        }
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(source_target, source_name);
        opengl::glBindSampler(0, 0);
        if let Some(index_tex) = sample_index_tex {
            opengl::glActiveTexture(opengl::TEXTURE0 + 1);
            opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, index_tex);
            opengl::glBindSampler(1, 0);
            if program.index_sampler >= 0 {
                opengl::glUniform1i(program.index_sampler, 1);
            }
            opengl::glActiveTexture(opengl::TEXTURE0);
        }
        ensure_vertex_array(state);
        opengl::glBindVertexArray(state.depth_resolvers.vertex_array);
        glStencilMaskSeparate(GL_FRONT_AND_BACK, u32::MAX);
        glClearBufferiv(GL_STENCIL, 0, &0);
        opengl::glEnable(opengl::STENCIL_TEST);
        glStencilFuncSeparate(GL_FRONT_AND_BACK, GL_ALWAYS, i32::from(u8::MAX), u32::MAX);
        glStencilOpSeparate(GL_FRONT_AND_BACK, GL_KEEP, GL_KEEP, GL_REPLACE);
        for bit in 0..STENCIL_BITS {
            glStencilMaskSeparate(GL_FRONT_AND_BACK, 1 << bit);
            if program.bit >= 0 {
                opengl::glUniform1i(program.bit, 1 << bit);
            }
            opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
        }
        glStencilMaskSeparate(GL_FRONT_AND_BACK, u32::MAX);
        opengl::glDisable(opengl::STENCIL_TEST);
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        if sample_index_tex.is_some() {
            opengl::glActiveTexture(opengl::TEXTURE0 + 1);
            opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, 0);
            opengl::glActiveTexture(opengl::TEXTURE0);
        }
        opengl::glBindTexture(source_target, 0);
    }
    leave_depth_framebuffer();
}

fn blit_depth_stencil_fallback(
    state: &mut GlesState,
    pass: &RenderPassSpec,
    (source_name, source_target, source_level, source_slice): (u32, Enum, usize, usize),
    (dest_name, dest_target, dest_level, dest_slice): (u32, Enum, usize, usize),
    attachment_point: Enum,
    buffer_bit: u32,
) {
    unsafe {
        if state.depth_resolvers.blit_read_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.depth_resolvers.blit_read_framebuffer);
        }
        if state.depth_resolvers.blit_draw_framebuffer == 0 {
            opengl::glGenFramebuffers(1, &mut state.depth_resolvers.blit_draw_framebuffer);
        }
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.depth_resolvers.blit_read_framebuffer);
        attach_texture_raw(
            opengl::READ_FRAMEBUFFER,
            attachment_point,
            source_name,
            source_target,
            source_level,
            source_slice,
        );
        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.depth_resolvers.blit_draw_framebuffer);
        attach_texture_raw(
            opengl::DRAW_FRAMEBUFFER,
            attachment_point,
            dest_name,
            dest_target,
            dest_level,
            dest_slice,
        );
        let read_complete = opengl::glCheckFramebufferStatus(opengl::READ_FRAMEBUFFER) == opengl::FRAMEBUFFER_COMPLETE;
        let draw_complete = opengl::glCheckFramebufferStatus(opengl::DRAW_FRAMEBUFFER) == opengl::FRAMEBUFFER_COMPLETE;
        if read_complete && draw_complete {
            opengl::glDisable(opengl::SCISSOR_TEST);
            opengl::glBlitFramebuffer(
                0,
                0,
                pass.width as i32,
                pass.height as i32,
                0,
                0,
                pass.width as i32,
                pass.height as i32,
                buffer_bit,
                opengl::NEAREST,
            );
        }
        opengl::glFramebufferTexture2D(
            opengl::READ_FRAMEBUFFER,
            attachment_point,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        opengl::glFramebufferTexture2D(
            opengl::DRAW_FRAMEBUFFER,
            attachment_point,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
    }
}

fn resolve_program(state: &mut GlesState, kind: ResolveKind, target: Enum) -> Option<ResolveProgram> {
    if let Some(known) = state.depth_resolvers.programs.get(&(kind, target)) {
        return *known;
    }
    let array = target == GL_TEXTURE_MULTISAMPLE_ARRAY;
    let version = if array { "320" } else { "310" };
    let sampler_suffix = if array { "2DMSArray" } else { "2DMS" };
    let coord = if array {
        "ivec3(gl_FragCoord.xy, u_layer)"
    } else {
        "ivec2(gl_FragCoord.xy)"
    };
    let fragment = match kind {
        ResolveKind::Depth => format!(
            "#version {version} es\nprecision highp float;\nprecision highp int;\n\
             uniform highp sampler{sampler_suffix} u_source;\n\
             uniform int u_samples;\nuniform int u_filter;\nuniform int u_layer;\n\
             void main() {{\n\
                 float value = texelFetch(u_source, {coord}, 0).r;\n\
                 if (u_filter == {RESOLVE_FILTER_MIN}) {{\n\
                     for (int i = 1; i < u_samples; ++i) value = min(value, texelFetch(u_source, {coord}, i).r);\n\
                 }} else if (u_filter == {RESOLVE_FILTER_MAX}) {{\n\
                     for (int i = 1; i < u_samples; ++i) value = max(value, texelFetch(u_source, {coord}, i).r);\n\
                 }}\n\
                 gl_FragDepth = value;\n\
             }}\n"
        ),
        ResolveKind::SampleIndex => format!(
            "#version {version} es\nprecision highp float;\nprecision highp int;\n\
             uniform highp sampler{sampler_suffix} u_source;\n\
             uniform int u_samples;\nuniform int u_filter;\nuniform int u_layer;\n\
             out uint o_index;\n\
             void main() {{\n\
                 float best = texelFetch(u_source, {coord}, 0).r;\n\
                 int winner = 0;\n\
                 for (int i = 1; i < u_samples; ++i) {{\n\
                     float sample_value = texelFetch(u_source, {coord}, i).r;\n\
                     bool better = (u_filter == {RESOLVE_FILTER_MIN}) ? (sample_value < best) : (sample_value > best);\n\
                     if (better) {{ best = sample_value; winner = i; }}\n\
                 }}\n\
                 o_index = uint(winner);\n\
             }}\n"
        ),
        ResolveKind::StencilSampleZero => format!(
            "#version {version} es\nprecision highp float;\nprecision highp int;\n\
             uniform highp usampler{sampler_suffix} u_source;\n\
             uniform int u_layer;\nuniform int u_bit;\n\
             void main() {{\n\
                 uint value = texelFetch(u_source, {coord}, 0).r;\n\
                 if ((value & uint(u_bit)) == 0u) discard;\n\
             }}\n"
        ),
        ResolveKind::StencilIndexed => format!(
            "#version {version} es\nprecision highp float;\nprecision highp int;\n\
             uniform highp usampler{sampler_suffix} u_source;\n\
             uniform highp usampler2D u_index;\n\
             uniform int u_layer;\nuniform int u_bit;\n\
             void main() {{\n\
                 int sample_index = int(texelFetch(u_index, ivec2(gl_FragCoord.xy), 0).r);\n\
                 uint value = texelFetch(u_source, {coord}, sample_index).r;\n\
                 if ((value & uint(u_bit)) == 0u) discard;\n\
             }}\n"
        ),
    };
    let vertex = format!("#version {version} es\n{FULLSCREEN_VERTEX}");
    let built = compile_and_link_render_program(&vertex, &fragment)
        .ok()
        .map(|program| unsafe {
            ResolveProgram {
                program,
                samples: opengl::glGetUniformLocation(program, c"u_samples".as_ptr()),
                filter: opengl::glGetUniformLocation(program, c"u_filter".as_ptr()),
                layer: opengl::glGetUniformLocation(program, c"u_layer".as_ptr()),
                bit: opengl::glGetUniformLocation(program, c"u_bit".as_ptr()),
                index_sampler: opengl::glGetUniformLocation(program, c"u_index".as_ptr()),
            }
        });
    state.depth_resolvers.programs.insert((kind, target), built);
    built
}

fn ensure_vertex_array(state: &mut GlesState) {
    if state.depth_resolvers.vertex_array == 0 {
        unsafe { opengl::glGenVertexArrays(1, &mut state.depth_resolvers.vertex_array) };
    }
}

fn enter_depth_framebuffer(state: &mut GlesState) {
    unsafe {
        let is_new = state.depth_resolvers.framebuffer == 0;
        if is_new {
            opengl::glGenFramebuffers(1, &mut state.depth_resolvers.framebuffer);
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, state.depth_resolvers.framebuffer);
        if is_new {
            glDrawBuffers(1, &GL_NONE);
        }
    }
}

fn leave_depth_framebuffer() {
    unsafe {
        for attachment in [GL_DEPTH_ATTACHMENT, GL_STENCIL_ATTACHMENT] {
            opengl::glFramebufferTexture2D(opengl::FRAMEBUFFER, attachment, GL_TEXTURE_TWO_DIMENSIONAL, 0, 0);
        }
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
}

unsafe fn disable_common_state() {
    for capability in [
        opengl::BLEND,
        opengl::CULL_FACE,
        opengl::SCISSOR_TEST,
        opengl::DEPTH_TEST,
        opengl::STENCIL_TEST,
        opengl::SAMPLE_ALPHA_TO_COVERAGE,
        opengl::POLYGON_OFFSET_FILL,
        opengl::RASTERIZER_DISCARD,
    ] {
        opengl::glDisable(capability);
    }
}
