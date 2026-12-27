//! `MTLBlitCommandEncoder` Objective-C class for buffer/texture copies, mipmaps, and fills.
//!
//! Used by `super::commands` when a command buffer creates a blit encoder, flushing recorded
//! `BlitAction` batches back into the command buffer on `endEncoding`.
//!
//! Uses `super::{backend, buffers, commands, textures, define_metal_class, MetalOrigin,
//! MetalRange, MetalSize}`, `crate::apple::core_data::string`, `crate::apple::shared::{counted,
//! object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: encoder state table, `register`, `make_blit_encoder`, and Objective-C
//! copy, mipmap, fill, synchronize, and lifecycle handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{BlitAction, RecordedCommand};
use super::buffers::{buffer_info, sync_buffer_from_gpu, sync_buffer_to_gpu};
use super::commands::{append_recorded_command, hold_resource};
use super::textures::{region_fits, texture_info};
use super::{define_metal_class, indirect_commands, MetalOrigin, MetalRange, MetalRegion, MetalSize};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

struct BlitEncoderState {
    device: Id,
    command_buffer: Id,
    actions: Vec<BlitAction>,
    sync_in: Vec<Id>,
    sync_out: Vec<Id>,
    ended: bool,
    label: String,
}

static BLIT_ENCODERS: OnceLock<Mutex<HashMap<Id, BlitEncoderState>>> = OnceLock::new();

fn blit_encoders() -> &'static Mutex<HashMap<Id, BlitEncoderState>> {
    BLIT_ENCODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The command buffer an encoder records into, or 0.
pub(super) fn command_buffer_of(encoder: Id) -> Id {
    let guard = blit_encoders().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.get(&encoder).map_or(0, |state| state.command_buffer)
}

/// Registers the `MTLBlitCommandEncoder` Objective-C class.
pub(super) fn register() {
    let blit = define_metal_class(
        "MTLBlitCommandEncoder",
        "NSObject",
        &["MTLBlitCommandEncoder", "MTLCommandEncoder"],
    );
    methods(
        blit,
        &[
            ("device", blit_device as usize),
            ("label", blit_label as usize),
            ("setLabel:", blit_set_label as usize),
            (
                "copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:",
                blit_copy_buffer_to_buffer as usize,
            ),
            (
                "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                blit_copy_buffer_to_texture as usize,
            ),
            (
                "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:",
                blit_copy_buffer_to_texture_options as usize,
            ),
            (
                "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
                blit_copy_texture_to_buffer as usize,
            ),
            (
                "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:",
                blit_copy_texture_to_buffer_options as usize,
            ),
            (
                "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                blit_copy_texture_to_texture as usize,
            ),
            ("copyFromTexture:toTexture:", blit_copy_texture_whole as usize),
            ("generateMipmapsForTexture:", blit_generate_mipmaps as usize),
            ("fillBuffer:range:value:", blit_fill_buffer as usize),
            ("synchronizeResource:", blit_synchronize_resource as usize),
            ("synchronizeTexture:slice:level:", blit_noop_three as usize),
            ("optimizeContentsForGPUAccess:", blit_noop_one as usize),
            ("optimizeContentsForGPUAccess:slice:level:", blit_noop_three as usize),
            ("optimizeContentsForCPUAccess:", blit_noop_one as usize),
            ("optimizeContentsForCPUAccess:slice:level:", blit_noop_three as usize),
            ("updateFence:", blit_noop_one as usize),
            ("waitForFence:", blit_noop_one as usize),
            ("insertDebugSignpost:", blit_noop_one as usize),
            ("pushDebugGroup:", blit_noop_one as usize),
            ("popDebugGroup", blit_noop as usize),
            ("endEncoding", blit_end_encoding as usize),
        ],
    );
    indirect_commands::register_clearing(blit);
}

/// Allocates an autoreleased `MTLBlitCommandEncoder` for `command_buffer`.
pub(super) fn make_blit_encoder(device: Id, command_buffer: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLBlitCommandEncoder"));
    blit_encoders().lock().unwrap().insert(
        object,
        BlitEncoderState {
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
        blit_encoders().lock().unwrap().remove(&dead);
    });
    counted::autorelease(object)
}

/// Keeps buffers and textures alive until the command buffer has run.
fn hold(this: Id, resources: &[Id]) {
    let command_buffer = blit_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.command_buffer);
    if let Some(command_buffer) = command_buffer {
        for &resource in resources {
            hold_resource(command_buffer, resource);
        }
    }
}

extern "C" fn blit_device(this: Id, _: Sel) -> Id {
    blit_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn blit_label(this: Id, _: Sel) -> Id {
    blit_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn blit_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = blit_encoders().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn blit_copy_buffer_to_buffer(
    this: Id,
    _: Sel,
    source_buffer: Id,
    source_offset: usize,
    destination_buffer: Id,
    destination_offset: usize,
    size: usize,
) {
    let (Some((source_handle, _)), Some((destination_handle, _))) =
        (buffer_info(source_buffer), buffer_info(destination_buffer))
    else {
        return;
    };
    hold(this, &[source_buffer, destination_buffer]);
    let mut guard = blit_encoders().lock().unwrap();
    let Some(state) = guard.get_mut(&this) else { return };
    if state.ended {
        return;
    }
    state.sync_in.push(source_buffer);
    state.sync_out.push(destination_buffer);
    state.actions.push(BlitAction::CopyBufferToBuffer {
        source_handle,
        source_offset,
        destination_handle,
        destination_offset,
        size,
    });
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blit_copy_buffer_to_texture(
    this: Id,
    _: Sel,
    source_buffer: Id,
    source_offset: usize,
    source_bytes_per_row: usize,
    source_bytes_per_image: usize,
    source_size: MetalSize,
    destination_texture: Id,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: MetalOrigin,
) {
    let (Some((source_handle, _)), Some((destination_handle, destination_spec))) =
        (buffer_info(source_buffer), texture_info(destination_texture))
    else {
        return;
    };
    let region = MetalRegion {
        origin: destination_origin,
        size: source_size,
    };
    if !region_fits(&destination_spec, region, destination_level) {
        return;
    }
    hold(this, &[source_buffer, destination_texture]);
    let mut guard = blit_encoders().lock().unwrap();
    let Some(state) = guard.get_mut(&this) else { return };
    if state.ended {
        return;
    }
    state.sync_in.push(source_buffer);
    state.actions.push(BlitAction::CopyBufferToTexture {
        source_handle,
        source_offset,
        source_bytes_per_row,
        source_bytes_per_image,
        source_size,
        destination_handle,
        destination_spec,
        destination_slice,
        destination_level,
        destination_origin,
    });
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blit_copy_buffer_to_texture_options(
    this: Id,
    _: Sel,
    source_buffer: Id,
    source_offset: usize,
    source_bytes_per_row: usize,
    source_bytes_per_image: usize,
    source_size: MetalSize,
    destination_texture: Id,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: MetalOrigin,
    _options: usize,
) {
    blit_copy_buffer_to_texture(
        this,
        0,
        source_buffer,
        source_offset,
        source_bytes_per_row,
        source_bytes_per_image,
        source_size,
        destination_texture,
        destination_slice,
        destination_level,
        destination_origin,
    );
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blit_copy_texture_to_buffer(
    this: Id,
    _: Sel,
    source_texture: Id,
    source_slice: usize,
    source_level: usize,
    source_origin: MetalOrigin,
    source_size: MetalSize,
    destination_buffer: Id,
    destination_offset: usize,
    destination_bytes_per_row: usize,
    destination_bytes_per_image: usize,
) {
    let (Some((source_handle, source_spec)), Some((destination_handle, _))) =
        (texture_info(source_texture), buffer_info(destination_buffer))
    else {
        return;
    };
    let region = MetalRegion {
        origin: source_origin,
        size: source_size,
    };
    if !region_fits(&source_spec, region, source_level) {
        return;
    }
    hold(this, &[source_texture, destination_buffer]);
    let mut guard = blit_encoders().lock().unwrap();
    let Some(state) = guard.get_mut(&this) else { return };
    if state.ended {
        return;
    }
    state.sync_out.push(destination_buffer);
    state.actions.push(BlitAction::CopyTextureToBuffer {
        source_handle,
        source_spec,
        source_slice,
        source_level,
        source_origin,
        source_size,
        destination_handle,
        destination_offset,
        destination_bytes_per_row,
        destination_bytes_per_image,
    });
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blit_copy_texture_to_buffer_options(
    this: Id,
    _: Sel,
    source_texture: Id,
    source_slice: usize,
    source_level: usize,
    source_origin: MetalOrigin,
    source_size: MetalSize,
    destination_buffer: Id,
    destination_offset: usize,
    destination_bytes_per_row: usize,
    destination_bytes_per_image: usize,
    _options: usize,
) {
    blit_copy_texture_to_buffer(
        this,
        0,
        source_texture,
        source_slice,
        source_level,
        source_origin,
        source_size,
        destination_buffer,
        destination_offset,
        destination_bytes_per_row,
        destination_bytes_per_image,
    );
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blit_copy_texture_to_texture(
    this: Id,
    _: Sel,
    source_texture: Id,
    source_slice: usize,
    source_level: usize,
    source_origin: MetalOrigin,
    source_size: MetalSize,
    destination_texture: Id,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: MetalOrigin,
) {
    let (Some((source_handle, source_spec)), Some((destination_handle, destination_spec))) =
        (texture_info(source_texture), texture_info(destination_texture))
    else {
        return;
    };
    let region = |origin| MetalRegion {
        origin,
        size: source_size,
    };
    if !region_fits(&source_spec, region(source_origin), source_level)
        || !region_fits(&destination_spec, region(destination_origin), destination_level)
    {
        return;
    }
    hold(this, &[source_texture, destination_texture]);
    let mut guard = blit_encoders().lock().unwrap();
    let Some(state) = guard.get_mut(&this) else { return };
    if state.ended {
        return;
    }
    state.actions.push(BlitAction::CopyTextureToTexture {
        source_handle,
        source_slice,
        source_level,
        source_origin,
        source_size,
        destination_handle,
        destination_slice,
        destination_level,
        destination_origin,
    });
}

extern "C" fn blit_copy_texture_whole(this: Id, _: Sel, source_texture: Id, destination_texture: Id) {
    let Some((_, source_spec)) = texture_info(source_texture) else {
        return;
    };
    let size = MetalSize {
        width: source_spec.width,
        height: source_spec.height,
        depth: source_spec.depth,
    };
    blit_copy_texture_to_texture(
        this,
        0,
        source_texture,
        0,
        0,
        MetalOrigin::default(),
        size,
        destination_texture,
        0,
        0,
        MetalOrigin::default(),
    );
}

extern "C" fn blit_generate_mipmaps(this: Id, _: Sel, texture_object: Id) {
    let Some((texture_handle, _)) = texture_info(texture_object) else {
        return;
    };
    hold(this, &[texture_object]);
    if let Some(state) = blit_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.actions.push(BlitAction::GenerateMipmaps { texture_handle });
        }
    }
}

extern "C" fn blit_fill_buffer(this: Id, _: Sel, buffer_object: Id, range: MetalRange, value: u8) {
    let Some((buffer_handle, _)) = buffer_info(buffer_object) else {
        return;
    };
    hold(this, &[buffer_object]);
    if let Some(state) = blit_encoders().lock().unwrap().get_mut(&this) {
        if !state.ended {
            state.sync_out.push(buffer_object);
            state.actions.push(BlitAction::FillBuffer {
                buffer_handle,
                location: range.location,
                length: range.length,
                value,
            });
        }
    }
}

extern "C" fn blit_synchronize_resource(_this: Id, _: Sel, resource: Id) {
    if buffer_info(resource).is_some() {
        sync_buffer_to_gpu(resource);
        sync_buffer_from_gpu(resource);
    }
}

extern "C" fn blit_end_encoding(this: Id, _: Sel) {
    let finished = {
        let mut guard = blit_encoders().lock().unwrap();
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
    append_recorded_command(command_buffer, RecordedCommand::Blit(actions), sync_in, sync_out);
}

extern "C" fn blit_noop(_this: Id, _: Sel) {}
extern "C" fn blit_noop_one(_this: Id, _: Sel, _first: usize) {}
extern "C" fn blit_noop_three(_this: Id, _: Sel, _first: usize, _second: usize, _third: usize) {}
