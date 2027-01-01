//! `MTLComputeCommandEncoder` Objective-C class for compute pipelines, bindings, and dispatches.
//!
//! Used by `super::commands` when a command buffer encodes compute kernels, flushing recorded
//! `ComputeAction` batches back into the command buffer on `endEncoding`.
//!
//! Uses `super::{backend, buffers, commands, pipelines, samplers_sync, textures,
//! define_metal_class, MetalRange, MetalSize}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: encoder state table, `register`, `make_compute_encoder`, and Objective-C
//! resource-binding, dispatch, and lifecycle handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{BoundBuffer, ComputeAction, RecordedCommand};
use super::buffers::buffer_info;
use super::commands::{append_recorded_command, hold_resource};
use super::pipelines::compute_pipeline_handle;
use super::samplers_sync::{clamped_sampler_handle, sampler_handle};
use super::textures::texture_info;
use super::{argument_encoders, define_metal_class, draws_from_buffers, stage_input, MetalRange, MetalSize};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

struct ComputeEncoderState {
    device: Id,
    command_buffer: Id,
    actions: Vec<ComputeAction>,
    sync_in: Vec<Id>,
    sync_out: Vec<Id>,
    ended: bool,
    label: String,
}

static COMPUTE_ENCODERS: OnceLock<Mutex<HashMap<Id, ComputeEncoderState>>> = OnceLock::new();

fn compute_encoders() -> &'static Mutex<HashMap<Id, ComputeEncoderState>> {
    COMPUTE_ENCODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The command buffer an encoder records into, or 0.
pub(super) fn command_buffer_of(encoder: Id) -> Id {
    let guard = compute_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.get(&encoder).map_or(0, |state| state.command_buffer)
}

/// Registers the `MTLComputeCommandEncoder` Objective-C class.
pub(super) fn register() {
    let compute = define_metal_class(
        "MTLComputeCommandEncoder",
        "NSObject",
        &["MTLComputeCommandEncoder", "MTLCommandEncoder"],
    );
    methods(
        compute,
        &[
            ("device", compute_device as usize),
            ("label", compute_label as usize),
            ("setLabel:", compute_set_label as usize),
            ("setComputePipelineState:", compute_set_pipeline as usize),
            ("setBuffer:offset:atIndex:", compute_set_buffer as usize),
            ("setBuffers:offsets:withRange:", compute_set_buffers_range as usize),
            ("setBufferOffset:atIndex:", compute_set_buffer_offset as usize),
            ("setBytes:length:atIndex:", compute_set_bytes as usize),
            ("setTexture:atIndex:", compute_set_texture as usize),
            ("setTextures:withRange:", compute_set_textures_range as usize),
            ("setSamplerState:atIndex:", compute_set_sampler as usize),
            ("setSamplerStates:withRange:", compute_set_samplers_range as usize),
            (
                "setSamplerState:lodMinClamp:lodMaxClamp:atIndex:",
                compute_set_sampler_lod as usize,
            ),
            (
                "setThreadgroupMemoryLength:atIndex:",
                compute_set_shared_memory as usize,
            ),
            (
                "dispatchThreadgroups:threadsPerThreadgroup:",
                compute_dispatch_threadgroups as usize,
            ),
            (
                "dispatchThreads:threadsPerThreadgroup:",
                compute_dispatch_threads as usize,
            ),
            ("memoryBarrierWithScope:", compute_memory_barrier_scope as usize),
            (
                "memoryBarrierWithResources:count:",
                compute_memory_barrier_resources as usize,
            ),
            ("updateFence:", compute_noop_one as usize),
            ("waitForFence:", compute_noop_one as usize),
            ("insertDebugSignpost:", compute_noop_one as usize),
            ("pushDebugGroup:", compute_noop_one as usize),
            ("popDebugGroup", compute_noop as usize),
            ("endEncoding", compute_end_encoding as usize),
        ],
    );
    draws_from_buffers::register_runs(compute);
    argument_encoders::register_uses(compute);
    stage_input::register_region_calls(compute);
}

/// Allocates an autoreleased `MTLComputeCommandEncoder` for `command_buffer`.
pub(super) fn make_compute_encoder(device: Id, command_buffer: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLComputeCommandEncoder"));
    compute_encoders().lock().unwrap().insert(
        object,
        ComputeEncoderState {
            device,
            command_buffer,
            actions: Vec::new(),
            sync_in: Vec::new(),
            sync_out: Vec::new(),
            ended: false,
            label: String::new(),
        },
    );
    counted::track(object, |dead| {
        compute_encoders().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

/// Keeps a resource alive until the command buffer has run.
pub(super) fn hold(this: Id, resource: Id) {
    let command_buffer = compute_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.command_buffer);
    if let Some(command_buffer) = command_buffer {
        hold_resource(command_buffer, resource);
    }
}

pub(super) fn push_action(this: Id, action: ComputeAction) {
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(action);
        }
    }
}

/// Has what the kernels write into a buffer brought back to the game's memory.
pub(super) fn note_written_buffer(this: Id, buffer: Id) {
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        state.sync_out.push(buffer);
    }
}

/// Has what the game wrote into a buffer sent along before the encoder's commands run.
pub(super) fn note_sync_buffer(this: Id, buffer: Id) {
    hold(this, buffer);
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        state.sync_in.push(buffer);
    }
}

extern "C" fn compute_device(this: Id, _: Sel) -> Id {
    compute_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn compute_label(this: Id, _: Sel) -> Id {
    compute_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn compute_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn compute_set_pipeline(this: Id, _: Sel, pipeline: Id) {
    let handle = compute_pipeline_handle(pipeline);
    if handle == 0 {
        return;
    }
    hold(this, pipeline);
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetPipeline(handle));
        }
    }
}

extern "C" fn compute_set_buffer(this: Id, _: Sel, buffer_object: Id, offset: usize, index: usize) {
    let binding = buffer_info(buffer_object).map(|(handle, total_length)| BoundBuffer::DeviceBuffer {
        handle,
        offset,
        total_length,
    });
    hold(this, buffer_object);
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            if buffer_object != 0 {
                state.sync_in.push(buffer_object);
                state.sync_out.push(buffer_object);
            }
            state.actions.push(ComputeAction::SetBuffer { index, binding });
        }
    }
}

extern "C" fn compute_set_buffers_range(
    this: Id,
    _: Sel,
    buffers_pointer: *const Id,
    offsets_pointer: *const usize,
    range: MetalRange,
) {
    if buffers_pointer.is_null() || offsets_pointer.is_null() {
        return;
    }
    for i in 0..range.length {
        compute_set_buffer(
            this,
            0,
            unsafe { *buffers_pointer.add(i) },
            unsafe { *offsets_pointer.add(i) },
            range.location + i,
        );
    }
}

extern "C" fn compute_set_buffer_offset(this: Id, _: Sel, offset: usize, index: usize) {
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetBufferOffset { index, offset });
        }
    }
}

extern "C" fn compute_set_bytes(this: Id, _: Sel, bytes: *const u8, length: usize, index: usize) {
    let copied = if !bytes.is_null() && length > 0 {
        unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec()
    } else {
        Vec::new()
    };
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetBuffer {
                index,
                binding: Some(BoundBuffer::InlineBytes(copied)),
            });
        }
    }
}

extern "C" fn compute_set_texture(this: Id, _: Sel, texture_object: Id, index: usize) {
    let (handle, texture_type) = texture_info(texture_object)
        .map(|(handle, spec)| (handle, spec.texture_type))
        .unwrap_or((0, 2));
    hold(this, texture_object);
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetTexture {
                index,
                handle,
                texture_type,
            });
        }
    }
}

extern "C" fn compute_set_textures_range(this: Id, _: Sel, textures_pointer: *const Id, range: MetalRange) {
    if textures_pointer.is_null() {
        return;
    }
    for i in 0..range.length {
        compute_set_texture(this, 0, unsafe { *textures_pointer.add(i) }, range.location + i);
    }
}

extern "C" fn compute_set_sampler(this: Id, _: Sel, sampler: Id, index: usize) {
    bind_sampler(this, sampler, sampler_handle(sampler), index);
}

extern "C" fn compute_set_sampler_lod(this: Id, _: Sel, sampler: Id, lowest: f32, highest: f32, index: usize) {
    bind_sampler(this, sampler, clamped_sampler_handle(sampler, lowest, highest), index);
}

fn bind_sampler(this: Id, sampler: Id, handle: u64, index: usize) {
    hold(this, sampler);
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetSampler { index, handle });
        }
    }
}

extern "C" fn compute_set_samplers_range(this: Id, _: Sel, samplers_pointer: *const Id, range: MetalRange) {
    if samplers_pointer.is_null() {
        return;
    }
    for i in 0..range.length {
        compute_set_sampler(this, 0, unsafe { *samplers_pointer.add(i) }, range.location + i);
    }
}

extern "C" fn compute_set_shared_memory(this: Id, _: Sel, length: usize, index: usize) {
    if let Some(state) = compute_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(ComputeAction::SetSharedMemory { index, length });
        }
    }
}

extern "C" fn compute_dispatch_threadgroups(this: Id, _: Sel, groups: MetalSize, per_group: MetalSize) {
    let threads = MetalSize {
        width: groups.width.saturating_mul(per_group.width),
        height: groups.height.saturating_mul(per_group.height),
        depth: groups.depth.saturating_mul(per_group.depth),
    };
    compute_dispatch_threads(this, 0, threads, per_group);
}

extern "C" fn compute_dispatch_threads(this: Id, _: Sel, threads: MetalSize, per_group: MetalSize) {
    push_action(this, ComputeAction::Dispatch { threads, per_group });
}

extern "C" fn compute_end_encoding(this: Id, _: Sel) {
    let finished = {
        let mut guard = compute_encoders().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else { return };
        if state.ended {
            return;
        }
        state.ended = true;
        (
            state.command_buffer,
            std::mem::take(&mut state.actions),
            std::mem::take(&mut state.sync_in),
            std::mem::take(&mut state.sync_out),
        )
    };
    let (command_buffer, actions, sync_in, sync_out) = finished;
    super::newer::encoders::ended(this, command_buffer);
    append_recorded_command(command_buffer, RecordedCommand::Compute(actions), sync_in, sync_out);
}

extern "C" fn compute_memory_barrier_scope(this: Id, _: Sel, scope: usize) {
    if scope != 0 {
        push_action(this, ComputeAction::MemoryBarrier);
    }
}

extern "C" fn compute_memory_barrier_resources(this: Id, _: Sel, resources: *const Id, count: usize) {
    if !resources.is_null() && count > 0 {
        push_action(this, ComputeAction::MemoryBarrier);
    }
}

extern "C" fn compute_noop(_this: Id, _: Sel) {}
extern "C" fn compute_noop_one(_this: Id, _: Sel, _first: usize) {}
