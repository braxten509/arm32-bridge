//! ModelIO mesh buffers, allocators, zones, vertex attributes, layouts, and vertex descriptors.
//!
//! Used by `super::{mesh, mesh_makers, formats, asset}`, MetalKit (`MTKMesh`, `MTKMeshBuffer`),
//! and GLKit (`GLKMesh`, `GLKMeshBuffer`). Uses `super::{define_model_class, alloc_model, PerObject}`,
//! `crate::apple::core_data`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `MDLVertexFormat` constants and pixel/component packing helpers, buffer
//! and vertex descriptor state structs, `register`, public helpers, and Objective-C handlers.

use std::arch::aarch64::float32x4_t;

use super::{alloc_model, define_model_class, from_float4, to_float4, PerObject};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

mod numbers;
pub(crate) use numbers::{f32_to_half, half_to_f32, pack_vertex_element, unpack_vertex_element, vertex_format_bytes};
mod methods;
use methods::*;

/// `MDLMeshBufferType`: vertex = 1, index = 2, custom = 3.
pub(crate) const BUFFER_TYPE_VERTEX: usize = 1;
pub(crate) const BUFFER_TYPE_INDEX: usize = 2;

/// `MDLVertexFormat` encoding bits (Apple's public header values).
pub(crate) const VERTEX_FORMAT_INVALID: usize = 0;
pub(crate) const VERTEX_FORMAT_PACKED_BIT: usize = 0x1000;
pub(crate) const VERTEX_FORMAT_TYPE_MASK: usize = 0xF0000;
pub(crate) const VERTEX_FORMAT_CHAR_BITS: usize = 0x10000;
pub(crate) const VERTEX_FORMAT_UCHAR_BITS: usize = 0x20000;
pub(crate) const VERTEX_FORMAT_SHORT_BITS: usize = 0x30000;
pub(crate) const VERTEX_FORMAT_USHORT_BITS: usize = 0x40000;
pub(crate) const VERTEX_FORMAT_INT_BITS: usize = 0x50000;
pub(crate) const VERTEX_FORMAT_UINT_BITS: usize = 0x60000;
pub(crate) const VERTEX_FORMAT_HALF_BITS: usize = 0x70000;
pub(crate) const VERTEX_FORMAT_FLOAT_BITS: usize = 0x80000;
pub(crate) const VERTEX_FORMAT_NORMALIZED_BIT: usize = 0x100;

pub(crate) const VERTEX_FORMAT_FLOAT2: usize = VERTEX_FORMAT_FLOAT_BITS | 2;
pub(crate) const VERTEX_FORMAT_FLOAT3: usize = VERTEX_FORMAT_FLOAT_BITS | 3;
pub(crate) const VERTEX_FORMAT_FLOAT4: usize = VERTEX_FORMAT_FLOAT_BITS | 4;

const MAX_VERTEX_SLOTS: usize = 31;

#[derive(Default)]
struct BufferDataState {
    bytes: Box<[u8]>,
    buffer_type: usize,
    allocator: Id,
    zone: Id,
}

#[derive(Default)]
struct MapState {
    pointer: usize,
    owner: Id,
    deallocator: usize,
}

#[derive(Default)]
struct AttributeState {
    initialization_value: [f32; 4],
    time: f64,
}

#[derive(Default)]
struct AttributeDataState {
    map: Id,
    data_start: usize,
    stride: usize,
    format: usize,
    buffer_size: usize,
}

static BUFFER_DATA: PerObject<BufferDataState> = PerObject::new();
static MAPS: PerObject<MapState> = PerObject::new();
static ATTRIBUTES: PerObject<AttributeState> = PerObject::new();
static ATTRIBUTE_DATA: PerObject<AttributeDataState> = PerObject::new();

/// Registers ModelIO buffer, allocator, zone, map, and vertex descriptor classes.
pub(super) fn register() {
    let map = define_model_class("MDLMeshBufferMap", "NSObject", &[]);
    methods(
        map,
        &[
            ("initWithBytes:deallocator:", map_init as usize),
            ("bytes", map_bytes as usize),
        ],
    );

    let zone = define_model_class("MDLMeshBufferZoneDefault", "NSObject", &["MDLMeshBufferZone"]);
    methods(
        zone,
        &[
            ("capacity", zone_capacity as usize),
            ("allocator", zone_allocator as usize),
        ],
    );

    let buffer = define_model_class("MDLMeshBufferData", "NSObject", &["MDLMeshBuffer", "NSCopying"]);
    methods(
        buffer,
        &[
            ("initWithType:length:", buffer_init_length as usize),
            ("initWithType:data:", buffer_init_data as usize),
            ("data", buffer_data as usize),
            ("length", buffer_length as usize),
            ("allocator", buffer_allocator as usize),
            ("zone", buffer_zone as usize),
            ("type", buffer_type as usize),
            ("fillData:offset:", buffer_fill_data as usize),
            ("map", buffer_map as usize),
            ("copyWithZone:", buffer_copy as usize),
        ],
    );

    let allocator = define_model_class("MDLMeshBufferDataAllocator", "NSObject", &["MDLMeshBufferAllocator"]);
    methods(
        allocator,
        &[
            ("newZone:", allocator_new_zone as usize),
            (
                "newZoneForBuffersWithSize:andType:",
                allocator_new_zone_for_buffers as usize,
            ),
            ("newBuffer:type:", allocator_new_buffer as usize),
            ("newBufferWithData:type:", allocator_new_buffer_with_data as usize),
            (
                "newBufferFromZone:length:type:",
                allocator_new_buffer_from_zone as usize,
            ),
            (
                "newBufferFromZone:data:type:",
                allocator_new_buffer_from_zone_data as usize,
            ),
        ],
    );

    let layout = define_model_class("MDLVertexBufferLayout", "NSObject", &["NSCopying"]);
    methods(
        layout,
        &[
            ("initWithStride:", layout_init_stride as usize),
            ("stride", layout_stride as usize),
            ("setStride:", layout_set_stride as usize),
            ("copyWithZone:", layout_copy as usize),
        ],
    );

    let attribute = define_model_class("MDLVertexAttribute", "NSObject", &["NSCopying"]);
    methods(
        attribute,
        &[
            ("initWithName:format:offset:bufferIndex:", attribute_init as usize),
            ("name", attribute_name as usize),
            ("setName:", attribute_set_name as usize),
            ("format", attribute_format as usize),
            ("setFormat:", attribute_set_format as usize),
            ("offset", attribute_offset as usize),
            ("setOffset:", attribute_set_offset as usize),
            ("bufferIndex", attribute_buffer_index as usize),
            ("setBufferIndex:", attribute_set_buffer_index as usize),
            ("time", attribute_time as usize),
            ("setTime:", attribute_set_time as usize),
            ("initializationValue", attribute_init_value as usize),
            ("setInitializationValue:", attribute_set_init_value as usize),
            ("copyWithZone:", attribute_copy as usize),
        ],
    );

    let descriptor = define_model_class("MDLVertexDescriptor", "NSObject", &["NSCopying"]);
    methods(
        descriptor,
        &[
            ("init", descriptor_init as usize),
            ("initWithVertexDescriptor:", descriptor_init_with as usize),
            ("attributes", descriptor_attributes as usize),
            ("setAttributes:", descriptor_set_attributes as usize),
            ("layouts", descriptor_layouts as usize),
            ("setLayouts:", descriptor_set_layouts as usize),
            ("attributeNamed:", descriptor_attribute_named as usize),
            ("addOrReplaceAttribute:", descriptor_add_or_replace as usize),
            ("removeAttributeNamed:", descriptor_remove_named as usize),
            ("reset", descriptor_reset as usize),
            ("setPackedOffsets", descriptor_set_packed_offsets as usize),
            ("setPackedStrides", descriptor_set_packed_strides as usize),
            ("copyWithZone:", descriptor_copy as usize),
        ],
    );

    let attribute_data = define_model_class("MDLVertexAttributeData", "NSObject", &[]);
    methods(
        attribute_data,
        &[
            ("map", attribute_data_map as usize),
            ("setMap:", attribute_data_set_map as usize),
            ("dataStart", attribute_data_start as usize),
            ("setDataStart:", attribute_data_set_start as usize),
            ("stride", attribute_data_stride as usize),
            ("setStride:", attribute_data_set_stride as usize),
            ("format", attribute_data_format as usize),
            ("setFormat:", attribute_data_set_format as usize),
            ("bufferSize", attribute_data_buffer_size as usize),
            ("setBufferSize:", attribute_data_set_buffer_size as usize),
        ],
    );

    runtime::on_object_finished(|object| {
        BUFFER_DATA.forget(object);
        if let Some(state) = MAPS.forget(object) {
            if state.deallocator != 0 {
                let invoke = unsafe { (*(state.deallocator as *const BlockHeader)).invoke };
                let call: extern "C" fn(usize) = unsafe { std::mem::transmute(invoke) };
                call(state.deallocator);
                block_release(state.deallocator as *mut BlockHeader);
            }
            if state.owner != 0 {
                counted::release(state.owner);
            }
        }
        ATTRIBUTES.forget(object);
        ATTRIBUTE_DATA.forget(object);
    });
}

/// Allocates a buffer through `allocator` (or a default `MDLMeshBufferDataAllocator` when `0`), returning `+1`.
pub(crate) fn allocate_mesh_buffer(allocator: Id, bytes: &[u8], buffer_type: usize) -> Id {
    let raw_data = data::make(bytes);
    let buffer = if allocator != 0 {
        runtime::send(allocator, "newBufferWithData:type:", &[raw_data, buffer_type])
    } else {
        let default_allocator = alloc_model("MDLMeshBufferDataAllocator");
        let made = create_buffer_data(bytes, buffer_type, default_allocator, 0);
        counted::release(default_allocator);
        made
    };
    counted::release(raw_data);
    buffer
}

/// Reads the entire contents of any `id<MDLMeshBuffer>` via its `map` and `length`.
pub(crate) fn read_mesh_buffer_bytes(buffer: Id) -> Vec<u8> {
    if buffer == 0 {
        return Vec::new();
    }
    let length = runtime::send(buffer, "length", &[]);
    if length == 0 {
        return Vec::new();
    }
    let map = runtime::send(buffer, "map", &[]);
    if map == 0 {
        return Vec::new();
    }
    let pointer = runtime::send(map, "bytes", &[]) as *const u8;
    if pointer.is_null() {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec()
}

/// Creates a `+1` `MDLVertexAttributeData` wrapping `map`, pointer, stride, format, and size.
pub(crate) fn make_vertex_attribute_data(
    map: Id,
    data_start: usize,
    stride: usize,
    format: usize,
    buffer_size: usize,
) -> Id {
    let object = alloc_model("MDLVertexAttributeData");
    property_set_object(object, "map", map);
    ATTRIBUTE_DATA.set(
        object,
        AttributeDataState {
            map,
            data_start,
            stride,
            format,
            buffer_size,
        },
    );
    object
}

/// Creates a `+1` `MDLVertexDescriptor` initialized with 31 empty attributes and layouts.
pub(crate) fn make_vertex_descriptor() -> Id {
    let descriptor = alloc_model("MDLVertexDescriptor");
    reset_descriptor(descriptor);
    descriptor
}

/// Creates a `+1` `MDLVertexAttribute` with the given fields.
pub(crate) fn make_vertex_attribute(name: &str, format: usize, offset: usize, buffer_index: usize) -> Id {
    let attribute = alloc_model("MDLVertexAttribute");
    let text = string::make(name);
    property_set_object(attribute, "name", text);
    counted::release(text);
    property_set(attribute, "format", format as u64);
    property_set(attribute, "offset", offset as u64);
    property_set(attribute, "bufferIndex", buffer_index as u64);
    attribute
}

/// Creates a `+1` `MDLVertexBufferLayout` with the given stride.
pub(crate) fn make_vertex_layout(stride: usize) -> Id {
    let layout = alloc_model("MDLVertexBufferLayout");
    property_set(layout, "stride", stride as u64);
    layout
}

/// Creates a `+1` `MDLMeshBufferMap` that retains its backing buffer `owner` until released.
pub(crate) fn make_mesh_buffer_map_owned(pointer: usize, owner: Id, deallocator: usize) -> Id {
    let map = alloc_model("MDLMeshBufferMap");
    let copied = if deallocator != 0 {
        block_copy(deallocator as *mut BlockHeader) as usize
    } else {
        0
    };
    let retained_owner = if owner != 0 { counted::retain(owner) } else { 0 };
    MAPS.set(
        map,
        MapState {
            pointer,
            owner: retained_owner,
            deallocator: copied,
        },
    );
    map
}

fn create_buffer_data(bytes: &[u8], buffer_type: usize, allocator: Id, zone: Id) -> Id {
    let buffer = alloc_model("MDLMeshBufferData");
    if allocator != 0 {
        property_set_object(buffer, "allocator", allocator);
    }
    if zone != 0 {
        property_set_object(buffer, "zone", zone);
    }
    BUFFER_DATA.set(
        buffer,
        BufferDataState {
            bytes: bytes.to_vec().into_boxed_slice(),
            buffer_type,
            allocator,
            zone,
        },
    );
    buffer
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    if offset + 2 <= bytes.len() {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    } else {
        0
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    if offset + 4 <= bytes.len() {
        u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
    } else {
        0
    }
}

fn read_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_bits(read_u32(bytes, offset))
}

fn write_slice(target: &mut [u8], offset: usize, source: &[u8]) {
    if offset + source.len() <= target.len() {
        target[offset..offset + source.len()].copy_from_slice(source);
    }
}

fn reset_descriptor(descriptor: Id) {
    let attributes = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    let layouts = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    for _ in 0..MAX_VERTEX_SLOTS {
        let attribute = make_vertex_attribute("", VERTEX_FORMAT_INVALID, 0, 0);
        runtime::send(attributes, "addObject:", &[attribute]);
        counted::release(attribute);
        let layout = make_vertex_layout(0);
        runtime::send(layouts, "addObject:", &[layout]);
        counted::release(layout);
    }
    property_set_object(descriptor, "attributes", attributes);
    property_set_object(descriptor, "layouts", layouts);
}

// ----- Objective-C handlers -----

define_property!(attribute_name, attribute_set_name, "name", copy, 0);
