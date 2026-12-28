//! `MTLArgumentEncoder` and `MTLArgumentDescriptor`: filling a buffer with textures, samplers and buffers.
//!
//! A shader then finds them all behind one buffer. Each takes 8 bytes that name it, in the way
//! `gles_held.rs` reads them back. The calls with which a game says it will use them are here too:
//! they make sure the bytes the game wrote reach the graphics chip.
//!
//! Used by `super::{device, libraries}`, which make encoders, `super::{render_encoder,
//! compute_encoder}`, which get the "will use" calls, and `super::{buffers, textures,
//! samplers_sync}` for the addresses newer games write themselves. Uses `super::{buffers,
//! function_constants, gles_held, samplers_sync, textures}` and `metal_shaders::ArgumentLayout`.
//!
//! Main parts, in order: the encoder table, `register`, `register_uses`, `make_encoder`,
//! `layout_of` for descriptors, the encoder's methods, the "will use" calls, and the addresses.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::backend;
use super::buffers::{buffer_info, buffer_memory};
use super::function_constants::type_room;
use super::samplers_sync::{heap_resources, sampler_handle};
use super::textures::texture_info;
use super::{
    alloc_tracked, compute_encoder, copy_properties, define_metal_class, define_usize_property, render_encoder,
    MetalRange,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::metal_shaders::{ArgumentLayout, ArgumentSlot, HeldKind, HELD_BYTES};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

// Metal's numbers for the types of arguments that are not plain values.
const TYPE_TEXTURE: usize = 58;
const TYPE_SAMPLER: usize = 59;
const TYPE_POINTER: usize = 60;
/// Where a buffer with argument buffers in it may start.
const SMALLEST_ALIGNMENT: u64 = 8;

/// The bit of `MTLResourceUsage` that says a kernel writes.
const USAGE_WRITE: usize = 2;

struct EncoderState {
    device: Id,
    layout: ArgumentLayout,
    /// Where the element being filled starts in the game's memory, and the bytes from there on.
    memory: usize,
    room: usize,
}

static ENCODERS: OnceLock<Mutex<HashMap<Id, EncoderState>>> = OnceLock::new();

fn encoders() -> &'static Mutex<HashMap<Id, EncoderState>> {
    ENCODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers both classes.
pub(super) fn register() {
    let encoder = define_metal_class("MTLArgumentEncoder", "NSObject", &["MTLArgumentEncoder"]);
    methods(
        encoder,
        &[
            ("encodedLength", encoded_length as usize),
            ("alignment", alignment as usize),
            ("device", encoder_device as usize),
            ("label", encoder_label as usize),
            ("setLabel:", encoder_set_label as usize),
            ("setArgumentBuffer:offset:", set_target as usize),
            (
                "setArgumentBuffer:startOffset:arrayElement:",
                set_target_element as usize,
            ),
            ("setBuffer:offset:atIndex:", set_buffer as usize),
            ("setBuffers:offsets:withRange:", set_buffers as usize),
            ("setTexture:atIndex:", set_texture as usize),
            ("setTextures:withRange:", set_textures as usize),
            ("setSamplerState:atIndex:", set_sampler as usize),
            ("setSamplerStates:withRange:", set_samplers as usize),
            ("setVisibleFunctionTable:atIndex:", set_table as usize),
            ("setIntersectionFunctionTable:atIndex:", set_table as usize),
            ("setVisibleFunctionTables:withRange:", set_tables as usize),
            ("setIntersectionFunctionTables:withRange:", set_tables as usize),
            ("constantDataAtIndex:", constant_data as usize),
            ("newArgumentEncoderForBufferAtIndex:", new_inner_encoder as usize),
        ],
    );
    let descriptor = define_metal_class("MTLArgumentDescriptor", "NSObject", &[]);
    methods(
        descriptor,
        &[
            ("dataType", data_type as usize),
            ("setDataType:", set_data_type as usize),
            ("index", argument_index as usize),
            ("setIndex:", set_argument_index as usize),
            ("arrayLength", array_length as usize),
            ("setArrayLength:", set_array_length as usize),
            ("access", access as usize),
            ("setAccess:", set_access as usize),
            ("textureType", texture_kind as usize),
            ("setTextureType:", set_texture_kind as usize),
            ("constantBlockAlignment", block_alignment as usize),
            ("setConstantBlockAlignment:", set_block_alignment as usize),
            ("copyWithZone:", copy_descriptor as usize),
        ],
    );
    class_methods(descriptor, &[("argumentDescriptor", new_descriptor as usize)]);
}

/// Gives an encoder of draws or kernels the calls that name what an argument buffer leads to.
pub(super) fn register_uses(encoder: Class) {
    methods(
        encoder,
        &[
            ("useResource:usage:", use_resource as usize),
            ("useResource:usage:stages:", use_resource as usize),
            ("useResources:count:usage:", use_resources as usize),
            ("useResources:count:usage:stages:", use_resources as usize),
            ("useHeap:", use_heap as usize),
            ("useHeap:stages:", use_heap as usize),
            ("useHeaps:count:", use_heaps as usize),
            ("useHeaps:count:stages:", use_heaps as usize),
        ],
    );
}

/// Makes a `+1` `MTLArgumentEncoder` for a layout.
pub(super) fn make_encoder(device: Id, layout: ArgumentLayout) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLArgumentEncoder"));
    let state = EncoderState {
        device,
        layout,
        memory: 0,
        room: 0,
    };
    encoders().lock().unwrap().insert(object, state);
    counted::track(object, |dead| {
        encoders().lock().unwrap().remove(&dead);
    });
    object
}

/// The layout that an array of `MTLArgumentDescriptor` asks for: one after the other, by index.
pub(super) fn layout_of(descriptors: Id) -> ArgumentLayout {
    let mut wanted: Vec<Id> = collections::array_items(descriptors);
    wanted.sort_by_key(|&item| argument_index(item, 0));
    let mut layout = ArgumentLayout {
        bytes: 0,
        alignment: SMALLEST_ALIGNMENT,
        slots: Vec::new(),
    };
    for item in wanted {
        let kind = match data_type(item, 0) {
            TYPE_TEXTURE => HeldKind::Texture,
            TYPE_SAMPLER => HeldKind::Sampler,
            TYPE_POINTER => HeldKind::Buffer,
            _ => HeldKind::Constant,
        };
        let plain = type_room(data_type(item, 0)).filter(|_| kind == HeldKind::Constant);
        let (stride, start) = plain.map_or((HELD_BYTES, HELD_BYTES), |(size, start)| (size as u64, start as u64));
        let start = start.max(block_alignment(item, 0) as u64);
        layout.alignment = layout.alignment.max(start);
        layout.bytes = layout.bytes.next_multiple_of(start);
        for element in 0..array_length(item, 0).max(1) {
            layout.slots.push(ArgumentSlot {
                id: (argument_index(item, 0) + element) as u32,
                offset: layout.bytes,
                kind,
                type_name: String::new(),
                inner: None,
            });
            layout.bytes += stride;
        }
    }
    layout.bytes = layout.bytes.next_multiple_of(layout.alignment);
    layout
}

fn read<Output: Default>(this: Id, action: impl FnOnce(&EncoderState) -> Output) -> Output {
    encoders().lock().unwrap().get(&this).map(action).unwrap_or_default()
}

/// The place in the game's memory of the argument with a number, if it lies within the buffer.
fn place(this: Id, index: usize, bytes: u64) -> Option<*mut u8> {
    read(this, |state| {
        let slot = state.layout.slots.iter().find(|slot| slot.id as usize == index)?;
        let end = usize::try_from(slot.offset.checked_add(bytes)?).ok()?;
        (state.memory != 0 && end <= state.room).then_some(state.memory + slot.offset as usize)
    })
    .map(|address| address as *mut u8)
}

/// Writes the 8 bytes that name a texture, sampler or buffer.
fn write_name(this: Id, index: usize, name: u64) {
    if let Some(place) = place(this, index, HELD_BYTES) {
        unsafe { place.cast::<u64>().write_unaligned(name) };
    }
}

extern "C" fn encoded_length(this: Id, _: Sel) -> usize {
    read(this, |state| state.layout.bytes as usize)
}
extern "C" fn alignment(this: Id, _: Sel) -> usize {
    read(this, |state| state.layout.alignment.max(SMALLEST_ALIGNMENT) as usize)
}
extern "C" fn encoder_device(this: Id, _: Sel) -> Id {
    read(this, |state| state.device)
}
extern "C" fn encoder_label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}
extern "C" fn encoder_set_label(this: Id, _: Sel, label: Id) {
    property_set_object(this, "label", label);
}

extern "C" fn set_target(this: Id, _: Sel, buffer: Id, offset: usize) {
    let (memory, length) = buffer_memory(buffer).unwrap_or((0, 0));
    if let Some(state) = encoders().lock().unwrap().get_mut(&this) {
        state.room = length.saturating_sub(offset);
        state.memory = if state.room > 0 { memory + offset } else { 0 };
    }
}

extern "C" fn set_target_element(this: Id, _: Sel, buffer: Id, start: usize, element: usize) {
    let place = element
        .checked_mul(encoded_length(this, 0))
        .and_then(|skipped| skipped.checked_add(start));
    // One too far away to count leaves the encoder without a place to write.
    set_target(this, 0, buffer, place.unwrap_or(usize::MAX));
}

extern "C" fn set_buffer(this: Id, _: Sel, buffer: Id, offset: usize, index: usize) {
    write_name(this, index, buffer_address(buffer, offset));
}

extern "C" fn set_buffers(this: Id, _: Sel, buffers: *const Id, offsets: *const usize, range: MetalRange) {
    if offsets.is_null() {
        return;
    }
    for (position, buffer) in listed(buffers, range.length) {
        let offset = unsafe { *offsets.add(position) };
        set_buffer(this, 0, buffer, offset, range.location.wrapping_add(position));
    }
}

extern "C" fn set_texture(this: Id, _: Sel, texture: Id, index: usize) {
    write_name(this, index, texture_name(texture));
}

extern "C" fn set_textures(this: Id, _: Sel, textures: *const Id, range: MetalRange) {
    for (position, texture) in listed(textures, range.length) {
        set_texture(this, 0, texture, range.location.wrapping_add(position));
    }
}

extern "C" fn set_sampler(this: Id, _: Sel, sampler: Id, index: usize) {
    write_name(this, index, backend().sampler_name(sampler_handle(sampler)));
}

extern "C" fn set_samplers(this: Id, _: Sel, samplers: *const Id, range: MetalRange) {
    for (position, sampler) in listed(samplers, range.length) {
        set_sampler(this, 0, sampler, range.location.wrapping_add(position));
    }
}

/// A function table is named by its `gpuResourceID`; no table gives 0.
extern "C" fn set_table(this: Id, _: Sel, table: Id, index: usize) {
    write_name(this, index, runtime::send(table, "gpuResourceID", &[]) as u64);
}

extern "C" fn set_tables(this: Id, _: Sel, tables: *const Id, range: MetalRange) {
    for (position, table) in listed(tables, range.length) {
        set_table(this, 0, table, range.location.wrapping_add(position));
    }
}

extern "C" fn constant_data(this: Id, _: Sel, index: usize) -> *mut u8 {
    place(this, index, 1).unwrap_or(std::ptr::null_mut())
}

extern "C" fn new_inner_encoder(this: Id, _: Sel, index: usize) -> Id {
    let inner = read(this, |state| {
        let slot = state.layout.slots.iter().find(|slot| slot.id as usize == index)?;
        Some((state.device, slot.inner.clone()?))
    });
    inner.map_or(0, |(device, layout)| make_encoder(device, layout))
}

extern "C" fn new_descriptor(_class: Id, _: Sel) -> Id {
    counted::autorelease(alloc_tracked("MTLArgumentDescriptor"))
}

define_usize_property!(data_type, set_data_type, "dataType", 0usize);
define_usize_property!(argument_index, set_argument_index, "index", 0usize);
define_usize_property!(array_length, set_array_length, "arrayLength", 0usize);
define_usize_property!(access, set_access, "access", 0usize);
define_usize_property!(texture_kind, set_texture_kind, "textureType", 2usize);
define_usize_property!(block_alignment, set_block_alignment, "constantBlockAlignment", 0usize);

extern "C" fn copy_descriptor(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = alloc_tracked("MTLArgumentDescriptor");
    copy_properties(
        this,
        copy,
        &[
            "dataType",
            "index",
            "arrayLength",
            "access",
            "textureType",
            "constantBlockAlignment",
        ],
    );
    copy
}

/// The objects of a C list with their places; none for a list that isn't there.
fn listed(objects: *const Id, count: usize) -> impl Iterator<Item = (usize, Id)> {
    let count = if objects.is_null() { 0 } else { count };
    (0..count).map(move |position| (position, unsafe { *objects.add(position) }))
}

/// Keeps what only an argument buffer names alive, and sends along what the game wrote into it.
fn send_along(encoder: Id, resource: Id, usage: usize) {
    if resource == 0 {
        return;
    }
    if buffer_info(resource).is_none() {
        render_encoder::hold(encoder, resource);
        compute_encoder::hold(encoder, resource);
    } else {
        // One of the two knows this encoder; the other does nothing.
        render_encoder::note_sync_buffer(encoder, resource);
        compute_encoder::note_sync_buffer(encoder, resource);
        if usage & USAGE_WRITE != 0 {
            compute_encoder::note_written_buffer(encoder, resource);
        }
    }
}

extern "C" fn use_resource(this: Id, _: Sel, resource: Id, usage: usize, _stages: usize) {
    send_along(this, resource, usage);
}

extern "C" fn use_resources(this: Id, _: Sel, resources: *const Id, count: usize, usage: usize, _stages: usize) {
    for (_, resource) in listed(resources, count) {
        send_along(this, resource, usage);
    }
}

extern "C" fn use_heap(this: Id, _: Sel, heap: Id, _stages: usize) {
    // The game does not say which of them a kernel writes.
    for resource in heap_resources(heap) {
        send_along(this, resource, USAGE_WRITE);
    }
}

extern "C" fn use_heaps(this: Id, _: Sel, heaps: *const Id, count: usize, _stages: usize) {
    for (_, heap) in listed(heaps, count) {
        use_heap(this, 0, heap, 0);
    }
}

pub(super) fn buffer_address(buffer: Id, offset: usize) -> u64 {
    buffer_info(buffer).map_or(0, |(handle, _)| backend().buffer_address(handle, offset))
}

fn texture_name(texture: Id) -> u64 {
    texture_info(texture).map_or(0, |(handle, _)| backend().texture_name(handle))
}

/// `gpuAddress` of a buffer, which newer games write into argument buffers themselves.
pub(super) extern "C" fn gpu_address(this: Id, _: Sel) -> u64 {
    buffer_address(this, 0)
}

/// `gpuResourceID` of a texture.
pub(super) extern "C" fn texture_resource(this: Id, _: Sel) -> u64 {
    texture_name(this)
}

/// `gpuResourceID` of a sampler.
pub(super) extern "C" fn sampler_resource(this: Id, _: Sel) -> u64 {
    backend().sampler_name(sampler_handle(this))
}
