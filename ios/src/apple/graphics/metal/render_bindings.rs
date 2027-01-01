//! `MTLRenderCommandEncoder` resource bindings: buffers, inline bytes, textures, and samplers.
//!
//! Used by `super::render_encoder`, which defines the class and keeps the recorded actions;
//! each handler here holds its resource for the command buffer and records one `RenderAction`.
//!
//! Uses `super::{backend, buffers, render_encoder, samplers_sync, textures, MetalRange}`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, vertex-stage handlers, fragment-stage handlers, and the
//! helpers that describe a bound buffer or copy inline bytes.

use super::backend::{BoundBuffer, RenderAction};
use super::buffers::buffer_info;
use super::render_encoder::{hold, note_sync_buffer, push_action};
use super::samplers_sync::{clamped_sampler_handle, sampler_handle};
use super::textures::texture_info;
use super::MetalRange;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Adds the binding methods to the render encoder class.
pub(super) fn register(encoder: Class) {
    methods(
        encoder,
        &[
            ("setVertexBuffer:offset:atIndex:", encoder_set_vertex_buffer as usize),
            (
                "setVertexBuffers:offsets:withRange:",
                encoder_set_vertex_buffers_range as usize,
            ),
            (
                "setVertexBufferOffset:atIndex:",
                encoder_set_vertex_buffer_offset as usize,
            ),
            ("setVertexBytes:length:atIndex:", encoder_set_vertex_bytes as usize),
            ("setVertexTexture:atIndex:", encoder_set_vertex_texture as usize),
            (
                "setVertexTextures:withRange:",
                encoder_set_vertex_textures_range as usize,
            ),
            ("setVertexSamplerState:atIndex:", encoder_set_vertex_sampler as usize),
            (
                "setVertexSamplerStates:withRange:",
                encoder_set_vertex_samplers_range as usize,
            ),
            (
                "setVertexSamplerState:lodMinClamp:lodMaxClamp:atIndex:",
                encoder_set_vertex_sampler_lod as usize,
            ),
            (
                "setFragmentBuffer:offset:atIndex:",
                encoder_set_fragment_buffer as usize,
            ),
            (
                "setFragmentBuffers:offsets:withRange:",
                encoder_set_fragment_buffers_range as usize,
            ),
            (
                "setFragmentBufferOffset:atIndex:",
                encoder_set_fragment_buffer_offset as usize,
            ),
            ("setFragmentBytes:length:atIndex:", encoder_set_fragment_bytes as usize),
            ("setFragmentTexture:atIndex:", encoder_set_fragment_texture as usize),
            (
                "setFragmentTextures:withRange:",
                encoder_set_fragment_textures_range as usize,
            ),
            (
                "setFragmentSamplerState:atIndex:",
                encoder_set_fragment_sampler as usize,
            ),
            (
                "setFragmentSamplerStates:withRange:",
                encoder_set_fragment_samplers_range as usize,
            ),
            (
                "setFragmentSamplerState:lodMinClamp:lodMaxClamp:atIndex:",
                encoder_set_fragment_sampler_lod as usize,
            ),
        ],
    );
}

extern "C" fn encoder_set_vertex_buffer(this: Id, _: Sel, buffer_object: Id, offset: usize, index: usize) {
    note_sync_buffer(this, buffer_object);
    push_action(
        this,
        RenderAction::SetVertexBuffer {
            index,
            binding: make_bound_buffer(buffer_object, offset),
        },
    );
}

extern "C" fn encoder_set_vertex_buffers_range(
    this: Id,
    _: Sel,
    buffers_pointer: *const Id,
    offsets_pointer: *const usize,
    range: MetalRange,
) {
    if !buffers_pointer.is_null() && !offsets_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_vertex_buffer(
                this,
                0,
                unsafe { *buffers_pointer.add(i) },
                unsafe { *offsets_pointer.add(i) },
                range.location + i,
            );
        }
    }
}

extern "C" fn encoder_set_vertex_buffer_offset(this: Id, _: Sel, offset: usize, index: usize) {
    push_action(this, RenderAction::SetVertexBufferOffset { index, offset });
}

extern "C" fn encoder_set_vertex_bytes(this: Id, _: Sel, bytes: *const u8, length: usize, index: usize) {
    let copied = copy_inline_bytes(bytes, length);
    push_action(
        this,
        RenderAction::SetVertexBuffer {
            index,
            binding: Some(BoundBuffer::InlineBytes(copied)),
        },
    );
}

extern "C" fn encoder_set_vertex_texture(this: Id, _: Sel, texture_object: Id, index: usize) {
    hold(this, texture_object);
    let (handle, texture_type) = texture_info(texture_object)
        .map(|(handle, spec)| (handle, spec.texture_type))
        .unwrap_or((0, 2));
    push_action(
        this,
        RenderAction::SetVertexTexture {
            index,
            handle,
            texture_type,
        },
    );
}

extern "C" fn encoder_set_vertex_textures_range(this: Id, _: Sel, textures_pointer: *const Id, range: MetalRange) {
    if !textures_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_vertex_texture(this, 0, unsafe { *textures_pointer.add(i) }, range.location + i);
        }
    }
}

extern "C" fn encoder_set_vertex_sampler(this: Id, _: Sel, sampler: Id, index: usize) {
    hold(this, sampler);
    push_action(
        this,
        RenderAction::SetVertexSampler {
            index,
            handle: sampler_handle(sampler),
        },
    );
}

extern "C" fn encoder_set_vertex_samplers_range(this: Id, _: Sel, samplers_pointer: *const Id, range: MetalRange) {
    if !samplers_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_vertex_sampler(this, 0, unsafe { *samplers_pointer.add(i) }, range.location + i);
        }
    }
}

extern "C" fn encoder_set_vertex_sampler_lod(this: Id, _: Sel, sampler: Id, lowest: f32, highest: f32, index: usize) {
    hold(this, sampler);
    let handle = clamped_sampler_handle(sampler, lowest, highest);
    push_action(this, RenderAction::SetVertexSampler { index, handle });
}

extern "C" fn encoder_set_fragment_buffer(this: Id, _: Sel, buffer_object: Id, offset: usize, index: usize) {
    note_sync_buffer(this, buffer_object);
    push_action(
        this,
        RenderAction::SetFragmentBuffer {
            index,
            binding: make_bound_buffer(buffer_object, offset),
        },
    );
}

extern "C" fn encoder_set_fragment_buffers_range(
    this: Id,
    _: Sel,
    buffers_pointer: *const Id,
    offsets_pointer: *const usize,
    range: MetalRange,
) {
    if !buffers_pointer.is_null() && !offsets_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_fragment_buffer(
                this,
                0,
                unsafe { *buffers_pointer.add(i) },
                unsafe { *offsets_pointer.add(i) },
                range.location + i,
            );
        }
    }
}

extern "C" fn encoder_set_fragment_buffer_offset(this: Id, _: Sel, offset: usize, index: usize) {
    push_action(this, RenderAction::SetFragmentBufferOffset { index, offset });
}

extern "C" fn encoder_set_fragment_bytes(this: Id, _: Sel, bytes: *const u8, length: usize, index: usize) {
    let copied = copy_inline_bytes(bytes, length);
    push_action(
        this,
        RenderAction::SetFragmentBuffer {
            index,
            binding: Some(BoundBuffer::InlineBytes(copied)),
        },
    );
}

extern "C" fn encoder_set_fragment_texture(this: Id, _: Sel, texture_object: Id, index: usize) {
    hold(this, texture_object);
    let (handle, texture_type) = texture_info(texture_object)
        .map(|(handle, spec)| (handle, spec.texture_type))
        .unwrap_or((0, 2));
    push_action(
        this,
        RenderAction::SetFragmentTexture {
            index,
            handle,
            texture_type,
        },
    );
}

extern "C" fn encoder_set_fragment_textures_range(this: Id, _: Sel, textures_pointer: *const Id, range: MetalRange) {
    if !textures_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_fragment_texture(this, 0, unsafe { *textures_pointer.add(i) }, range.location + i);
        }
    }
}

extern "C" fn encoder_set_fragment_sampler(this: Id, _: Sel, sampler: Id, index: usize) {
    hold(this, sampler);
    push_action(
        this,
        RenderAction::SetFragmentSampler {
            index,
            handle: sampler_handle(sampler),
        },
    );
}

extern "C" fn encoder_set_fragment_samplers_range(this: Id, _: Sel, samplers_pointer: *const Id, range: MetalRange) {
    if !samplers_pointer.is_null() {
        for i in 0..range.length {
            encoder_set_fragment_sampler(this, 0, unsafe { *samplers_pointer.add(i) }, range.location + i);
        }
    }
}

extern "C" fn encoder_set_fragment_sampler_lod(this: Id, _: Sel, sampler: Id, lowest: f32, highest: f32, index: usize) {
    hold(this, sampler);
    let handle = clamped_sampler_handle(sampler, lowest, highest);
    push_action(this, RenderAction::SetFragmentSampler { index, handle });
}

fn copy_inline_bytes(bytes: *const u8, length: usize) -> Vec<u8> {
    if !bytes.is_null() && length > 0 {
        unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec()
    } else {
        Vec::new()
    }
}

fn make_bound_buffer(buffer_object: Id, offset: usize) -> Option<BoundBuffer> {
    let (handle, total_length) = buffer_info(buffer_object)?;
    Some(BoundBuffer::DeviceBuffer {
        handle,
        offset,
        total_length,
    })
}
