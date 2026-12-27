//! Buffer bindings that come with a stride, in lists too, and those of the object and mesh stages.
//!
//! Used by `super::register`. Uses `super::residency` (C arrays), `super::super::{backend, render_encoder,
//! }` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the vertex stage, the compute encoder, and the mesh stages.

use super::super::backend::RenderAction;
use super::super::{render_encoder, MetalRange};
use super::residency::listed;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLAttributeStrideStatic`: the stride stays the pipeline's.
const STATIC_STRIDE: usize = usize::MAX;

pub(super) fn register() {
    methods(
        runtime::class_named("MTLRenderCommandEncoder"),
        &[
            (
                "setVertexBuffer:offset:attributeStride:atIndex:",
                vertex_buffer as usize,
            ),
            (
                "setVertexBuffers:offsets:attributeStrides:withRange:",
                vertex_buffers as usize,
            ),
            ("setVertexBufferOffset:attributeStride:atIndex:", vertex_offset as usize),
            ("setVertexBytes:length:attributeStride:atIndex:", vertex_bytes as usize),
            ("setObjectBuffer:offset:atIndex:", mesh_buffer as usize),
            ("setMeshBuffer:offset:atIndex:", mesh_buffer as usize),
            ("setObjectBuffers:offsets:withRange:", mesh_buffers as usize),
            ("setMeshBuffers:offsets:withRange:", mesh_buffers as usize),
            ("setObjectBufferOffset:atIndex:", mesh_nothing as usize),
            ("setMeshBufferOffset:atIndex:", mesh_nothing as usize),
            ("setObjectBytes:length:atIndex:", mesh_bytes as usize),
            ("setMeshBytes:length:atIndex:", mesh_bytes as usize),
            ("setObjectTexture:atIndex:", mesh_nothing as usize),
            ("setMeshTexture:atIndex:", mesh_nothing as usize),
            ("setObjectSamplerState:atIndex:", mesh_nothing as usize),
            ("setMeshSamplerState:atIndex:", mesh_nothing as usize),
        ],
    );
    methods(
        runtime::class_named("MTLComputeCommandEncoder"),
        &[
            ("setBuffer:offset:attributeStride:atIndex:", compute_buffer as usize),
            (
                "setBuffers:offsets:attributeStrides:withRange:",
                compute_buffers as usize,
            ),
            ("setBufferOffset:attributeStride:atIndex:", compute_offset as usize),
            ("setBytes:length:attributeStride:atIndex:", compute_bytes as usize),
        ],
    );
}

fn set_stride(encoder: Id, stride: usize, index: usize) {
    if stride != STATIC_STRIDE {
        render_encoder::push_action(encoder, RenderAction::SetVertexStride { index, stride });
    }
}

extern "C" fn vertex_buffer(this: Id, _: Sel, buffer: Id, offset: usize, stride: usize, index: usize) {
    runtime::send(this, "setVertexBuffer:offset:atIndex:", &[buffer, offset, index]);
    set_stride(this, stride, index);
}

extern "C" fn vertex_buffers(
    this: Id,
    selector: Sel,
    buffers: *const Id,
    offsets: *const usize,
    strides: *const usize,
    range: MetalRange,
) {
    if offsets.is_null() || strides.is_null() {
        return;
    }
    for (place, buffer) in listed(buffers, range.length).into_iter().enumerate() {
        // SAFETY: the game gives as many offsets and strides as buffers.
        let (offset, stride) = unsafe { (*offsets.add(place), *strides.add(place)) };
        vertex_buffer(this, selector, buffer, offset, stride, range.location + place);
    }
}

extern "C" fn vertex_offset(this: Id, _: Sel, offset: usize, stride: usize, index: usize) {
    runtime::send(this, "setVertexBufferOffset:atIndex:", &[offset, index]);
    set_stride(this, stride, index);
}

extern "C" fn vertex_bytes(this: Id, _: Sel, bytes: usize, length: usize, stride: usize, index: usize) {
    runtime::send(this, "setVertexBytes:length:atIndex:", &[bytes, length, index]);
    set_stride(this, stride, index);
}

// A kernel reads its buffers at offsets of its own, so a stride changes nothing for it.
extern "C" fn compute_buffer(this: Id, _: Sel, buffer: Id, offset: usize, _stride: usize, index: usize) {
    runtime::send(this, "setBuffer:offset:atIndex:", &[buffer, offset, index]);
}

extern "C" fn compute_buffers(
    this: Id,
    _: Sel,
    buffers: *const Id,
    offsets: *const usize,
    _strides: *const usize,
    range: MetalRange,
) {
    if offsets.is_null() {
        return;
    }
    for (place, buffer) in listed(buffers, range.length).into_iter().enumerate() {
        // SAFETY: the game gives as many offsets as buffers.
        let offset = unsafe { *offsets.add(place) };
        runtime::send(
            this,
            "setBuffer:offset:atIndex:",
            &[buffer, offset, range.location + place],
        );
    }
}

extern "C" fn compute_offset(this: Id, _: Sel, offset: usize, _stride: usize, index: usize) {
    runtime::send(this, "setBufferOffset:atIndex:", &[offset, index]);
}

extern "C" fn compute_bytes(this: Id, _: Sel, bytes: usize, length: usize, _stride: usize, index: usize) {
    runtime::send(this, "setBytes:length:atIndex:", &[bytes, length, index]);
}

// This device makes no mesh pipelines, so what the mesh stages are given is only kept alive.
extern "C" fn mesh_buffer(this: Id, _: Sel, buffer: Id, _offset: usize, _index: usize) {
    render_encoder::hold(this, buffer);
}

extern "C" fn mesh_buffers(this: Id, _: Sel, buffers: *const Id, _offsets: *const usize, range: MetalRange) {
    for buffer in listed(buffers, range.length) {
        render_encoder::hold(this, buffer);
    }
}

extern "C" fn mesh_bytes(_: Id, _: Sel, _bytes: usize, _length: usize, _index: usize) {}
extern "C" fn mesh_nothing(_: Id, _: Sel, _first: usize, _index: usize) {}
