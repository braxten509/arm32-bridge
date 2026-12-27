//! Metal 4 argument tables, GPU addresses, and resource bindings applied when encoders draw or dispatch.
//!
//! Used by `super::{encoders, register}`. Uses `super::super::{argument_encoders, buffers,
//! samplers_sync, textures}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, addresses and numbers, the table, and applying it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::argument_encoders::buffer_address;
use super::super::backend::{BoundBuffer, ComputeAction};
use super::super::samplers_sync::{sampler_handle, sampler_with_handle};
use super::super::textures::{texture_info, texture_with_handle};
use super::super::{alloc_tracked, buffers, render_encoder};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What a table holds at its places.
#[derive(Clone, Default)]
struct Places {
    buffers: BTreeMap<usize, u64>,
    textures: BTreeMap<usize, u64>,
    samplers: BTreeMap<usize, u64>,
}

static TABLES: Mutex<Option<HashMap<Id, Places>>> = Mutex::new(None);

fn tables() -> MutexGuard<'static, Option<HashMap<Id, Places>>> {
    TABLES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    let table = super::super::define_metal_class("MTL4ArgumentTable", "NSObject", &["MTL4ArgumentTable"]);
    methods(
        table,
        &[
            ("setAddress:atIndex:", set_address as usize),
            ("setAddress:attributeStride:atIndex:", set_address_stride as usize),
            ("setResource:atBufferIndex:", set_resource as usize),
            ("setTexture:atIndex:", set_texture as usize),
            ("setSamplerState:atIndex:", set_sampler as usize),
            ("device", device_of as usize),
            ("label", label_of as usize),
        ],
    );
    methods(
        runtime::class_named("MTLDevice"),
        &[("newArgumentTableWithDescriptor:error:", new_table as usize)],
    );
    for class in [
        "MTLRenderPipelineState",
        "MTLComputePipelineState",
        "MTLDepthStencilState",
    ] {
        methods(runtime::class_named(class), &[("gpuResourceID", resource_id as usize)]);
    }
}

/// A pipeline stands for itself on the chip.
extern "C" fn resource_id(this: Id, _: Sel) -> u64 {
    this as u64
}

extern "C" fn new_table(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let table = runtime::alloc_instance(runtime::class_named("MTL4ArgumentTable"));
    tables()
        .get_or_insert_with(HashMap::new)
        .insert(table, Places::default());
    counted::track(table, |dead| {
        if let Some(all) = tables().as_mut() {
            all.remove(&dead);
        }
    });
    properties::property_set_object(table, "device", this);
    let label = properties::property_get(descriptor, "label").unwrap_or(0) as Id;
    properties::property_set_object(table, "label", label);
    table
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

fn change(table: Id, work: impl FnOnce(&mut Places)) {
    if let Some(places) = tables().as_mut().and_then(|all| all.get_mut(&table)) {
        work(places);
    }
}

extern "C" fn set_address(this: Id, _: Sel, address: u64, index: usize) {
    change(this, |places| {
        places.buffers.insert(index, address);
    });
}

extern "C" fn set_address_stride(this: Id, _: Sel, address: u64, _stride: usize, index: usize) {
    set_address(this, 0, address, index);
}

extern "C" fn set_resource(this: Id, _: Sel, resource: u64, index: usize) {
    let buffer = resource as Id;
    let address = match buffer_address(buffer, 0) {
        0 => resource,
        address => address,
    };
    set_address(this, 0, address, index);
}

extern "C" fn set_texture(this: Id, _: Sel, texture: u64, index: usize) {
    change(this, |places| {
        places.textures.insert(index, texture);
    });
}

extern "C" fn set_sampler(this: Id, _: Sel, sampler: u64, index: usize) {
    change(this, |places| {
        places.samplers.insert(index, sampler);
    });
}

/// The buffer and offset at an address the table holds.
pub(super) fn place_of(address: u64) -> Option<(Id, usize)> {
    buffers::buffer_at(address)
}

/// Binds what a table holds with the encoder's own calls, named for a stage.
pub(super) fn bind(table: Id, encoder: Id, calls: [&str; 3]) {
    let Some(places) = tables().as_ref().and_then(|all| all.get(&table).cloned()) else {
        return;
    };
    for (index, address) in places.buffers {
        if let Some((buffer, offset)) = place_of(address) {
            runtime::send(encoder, calls[0], &[buffer, offset, index]);
        }
    }
    for (index, texture) in places.textures {
        runtime::send(encoder, calls[1], &[texture_with_handle(texture), index]);
    }
    for (index, sampler) in places.samplers {
        runtime::send(encoder, calls[2], &[sampler_with_handle(sampler), index]);
    }
}

/// Converts an argument table's bindings into `ComputeAction`s for a tile dispatch in `encoder`.
pub(super) fn collect_tile_actions(table: Id, encoder: Id, actions: &mut Vec<ComputeAction>) {
    let Some(places) = tables().as_ref().and_then(|all| all.get(&table).cloned()) else {
        return;
    };
    for (index, address) in places.buffers {
        if let Some((buffer, offset)) = place_of(address) {
            if let Some((handle, total_length)) = buffers::buffer_info(buffer) {
                render_encoder::note_sync_buffer(encoder, buffer);
                render_encoder::note_written_buffer(encoder, buffer);
                actions.push(ComputeAction::SetBuffer {
                    index,
                    binding: Some(BoundBuffer::DeviceBuffer {
                        handle,
                        offset,
                        total_length,
                    }),
                });
            }
        }
    }
    for (index, texture) in places.textures {
        let texture_object = texture_with_handle(texture);
        if let Some((handle, spec)) = texture_info(texture_object) {
            render_encoder::hold(encoder, texture_object);
            actions.push(ComputeAction::SetTexture {
                index,
                handle,
                texture_type: spec.texture_type,
            });
        }
    }
    for (index, sampler) in places.samplers {
        let sampler_object = sampler_with_handle(sampler);
        let handle = sampler_handle(sampler_object);
        if handle != 0 {
            render_encoder::hold(encoder, sampler_object);
            actions.push(ComputeAction::SetSampler { index, handle });
        }
    }
}

/// A new autoreleased object of a Metal 4 class that only a command buffer makes.
pub(super) fn autoreleased(class: &str) -> Id {
    counted::autorelease(alloc_tracked(class))
}
