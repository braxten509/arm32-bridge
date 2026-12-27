//! MetalKit mesh bridge: `MTKMesh`, `MTKSubmesh`, `MTKMeshBuffer`, `MTKMeshBufferAllocator`, and vertex descriptor converters.
//!
//! Used by `super::register` so Metal apps can load `MDLAsset`/`MDLMesh` geometry directly into `MTLBuffer`-backed
//! meshes and translate between `MTLVertexDescriptor` and `MDLVertexDescriptor`. Uses `super::{alloc_tracked,
//! buffers, constants, define_metal_class, write_error}`, `crate::apple::graphics::model_io`,
//! `crate::apple::core_data`, `crate::apple::shared`, `crate::apple_objects::runtime`, and
//!
//! `crate::loader::symbols`.
//!
//! Main parts, in order: format conversion tables, `register`, C vertex-descriptor conversion
//! functions, `MTKMeshBufferAllocator` / `MTKMeshBuffer`, and `MTKSubmesh` / `MTKMesh`.

use super::buffers::buffer_memory;
use super::{alloc_tracked, define_metal_class, write_error};
use crate::apple::core_data::{collections, data};
use crate::apple::graphics::model_io::buffers::{
    make_mesh_buffer_map_owned, make_vertex_attribute, make_vertex_descriptor, make_vertex_layout,
    read_mesh_buffer_bytes, BUFFER_TYPE_INDEX, BUFFER_TYPE_VERTEX, VERTEX_FORMAT_CHAR_BITS, VERTEX_FORMAT_FLOAT_BITS,
    VERTEX_FORMAT_HALF_BITS, VERTEX_FORMAT_INT_BITS, VERTEX_FORMAT_INVALID, VERTEX_FORMAT_NORMALIZED_BIT,
    VERTEX_FORMAT_PACKED_BIT, VERTEX_FORMAT_SHORT_BITS, VERTEX_FORMAT_UCHAR_BITS, VERTEX_FORMAT_UINT_BITS,
    VERTEX_FORMAT_USHORT_BITS,
};
use crate::apple::graphics::model_io::mesh::{
    decode_submesh_indices, read_submesh_triangles, GEOMETRY_TYPE_LINES, GEOMETRY_TYPE_POINTS, GEOMETRY_TYPE_QUADS,
    GEOMETRY_TYPE_TRIANGLES, GEOMETRY_TYPE_TRIANGLE_STRIPS, INDEX_BIT_DEPTH_UINT16, INDEX_BIT_DEPTH_UINT32,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const MODEL_ERROR_DOMAIN: &str = "MTKModelErrorDomain";
const MAX_VERTEX_SLOTS: usize = 31;

/// Registers MetalKit mesh classes and the 6 C vertex-descriptor conversion functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "MTKModelIOVertexFormatFromMetal",
        model_vertex_format_from_metal as usize,
    );
    registry.function(
        "MTKMetalVertexFormatFromModelIO",
        metal_vertex_format_from_model as usize,
    );
    registry.function(
        "MTKModelIOVertexDescriptorFromMetal",
        model_vertex_descriptor_from_metal as usize,
    );
    registry.function(
        "MTKModelIOVertexDescriptorFromMetalWithError",
        model_vertex_descriptor_from_metal_error as usize,
    );
    registry.function(
        "MTKMetalVertexDescriptorFromModelIO",
        metal_vertex_descriptor_from_model as usize,
    );
    registry.function(
        "MTKMetalVertexDescriptorFromModelIOWithError",
        metal_vertex_descriptor_from_model_error as usize,
    );

    let buffer = define_metal_class("MTKMeshBuffer", "NSObject", &["MDLMeshBuffer", "NSCopying"]);
    methods(
        buffer,
        &[
            ("length", buffer_length as usize),
            ("allocator", buffer_allocator as usize),
            ("zone", buffer_zone as usize),
            ("buffer", buffer_metal_buffer as usize),
            ("offset", buffer_offset as usize),
            ("type", buffer_type as usize),
            ("fillData:offset:", buffer_fill_data as usize),
            ("map", buffer_map as usize),
            ("copyWithZone:", buffer_copy as usize),
        ],
    );

    let allocator = define_metal_class("MTKMeshBufferAllocator", "NSObject", &["MDLMeshBufferAllocator"]);
    methods(
        allocator,
        &[
            ("initWithDevice:", allocator_init as usize),
            ("device", allocator_device as usize),
            ("newZone:", allocator_new_zone as usize),
            (
                "newZoneForBuffersWithSize:andType:",
                allocator_new_zone_for_buffers as usize,
            ),
            ("newBuffer:type:", allocator_new_buffer as usize),
            ("newBufferWithData:type:", allocator_new_buffer_data as usize),
            ("newBufferFromZone:length:type:", allocator_new_buffer_zone as usize),
            ("newBufferFromZone:data:type:", allocator_new_buffer_zone_data as usize),
        ],
    );

    let submesh = define_metal_class("MTKSubmesh", "NSObject", &[]);
    methods(
        submesh,
        &[
            ("primitiveType", submesh_primitive_type as usize),
            ("indexType", submesh_index_type as usize),
            ("indexBuffer", submesh_index_buffer as usize),
            ("indexCount", submesh_index_count as usize),
            ("mesh", submesh_mesh as usize),
            ("name", submesh_name as usize),
            ("setName:", submesh_set_name as usize),
        ],
    );

    let mesh = define_metal_class("MTKMesh", "NSObject", &[]);
    class_methods(
        mesh,
        &[(
            "newMeshesFromAsset:device:sourceMeshes:error:",
            mesh_new_from_asset as usize,
        )],
    );
    methods(
        mesh,
        &[
            ("initWithMesh:device:error:", mesh_init_with_model as usize),
            ("vertexBuffers", mesh_vertex_buffers as usize),
            ("vertexDescriptor", mesh_vertex_descriptor as usize),
            ("submeshes", mesh_submeshes as usize),
            ("vertexCount", mesh_vertex_count as usize),
            ("name", mesh_name as usize),
            ("setName:", mesh_set_name as usize),
        ],
    );
}

// ----- Vertex format and descriptor conversion C functions -----

/// Maps an `MTLVertexFormat` to the matching `MDLVertexFormat`.
pub extern "C" fn model_vertex_format_from_metal(metal_format: usize) -> usize {
    match metal_format {
        1 => VERTEX_FORMAT_UCHAR_BITS | 2,
        2 => VERTEX_FORMAT_UCHAR_BITS | 3,
        3 => VERTEX_FORMAT_UCHAR_BITS | 4,
        4 => VERTEX_FORMAT_CHAR_BITS | 2,
        5 => VERTEX_FORMAT_CHAR_BITS | 3,
        6 => VERTEX_FORMAT_CHAR_BITS | 4,
        7 => VERTEX_FORMAT_UCHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 2,
        8 => VERTEX_FORMAT_UCHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 3,
        9 => VERTEX_FORMAT_UCHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        10 => VERTEX_FORMAT_CHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 2,
        11 => VERTEX_FORMAT_CHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 3,
        12 => VERTEX_FORMAT_CHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        13 => VERTEX_FORMAT_USHORT_BITS | 2,
        14 => VERTEX_FORMAT_USHORT_BITS | 3,
        15 => VERTEX_FORMAT_USHORT_BITS | 4,
        16 => VERTEX_FORMAT_SHORT_BITS | 2,
        17 => VERTEX_FORMAT_SHORT_BITS | 3,
        18 => VERTEX_FORMAT_SHORT_BITS | 4,
        19 => VERTEX_FORMAT_USHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 2,
        20 => VERTEX_FORMAT_USHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 3,
        21 => VERTEX_FORMAT_USHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        22 => VERTEX_FORMAT_SHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 2,
        23 => VERTEX_FORMAT_SHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 3,
        24 => VERTEX_FORMAT_SHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        25 => VERTEX_FORMAT_HALF_BITS | 2,
        26 => VERTEX_FORMAT_HALF_BITS | 3,
        27 => VERTEX_FORMAT_HALF_BITS | 4,
        28 => VERTEX_FORMAT_FLOAT_BITS | 1,
        29 => VERTEX_FORMAT_FLOAT_BITS | 2,
        30 => VERTEX_FORMAT_FLOAT_BITS | 3,
        31 => VERTEX_FORMAT_FLOAT_BITS | 4,
        32 => VERTEX_FORMAT_INT_BITS | 1,
        33 => VERTEX_FORMAT_INT_BITS | 2,
        34 => VERTEX_FORMAT_INT_BITS | 3,
        35 => VERTEX_FORMAT_INT_BITS | 4,
        36 => VERTEX_FORMAT_UINT_BITS | 1,
        37 => VERTEX_FORMAT_UINT_BITS | 2,
        38 => VERTEX_FORMAT_UINT_BITS | 3,
        39 => VERTEX_FORMAT_UINT_BITS | 4,
        40 => VERTEX_FORMAT_INT_BITS | VERTEX_FORMAT_PACKED_BIT | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        41 => VERTEX_FORMAT_UINT_BITS | VERTEX_FORMAT_PACKED_BIT | VERTEX_FORMAT_NORMALIZED_BIT | 4,
        45 => VERTEX_FORMAT_UCHAR_BITS | 1,
        46 => VERTEX_FORMAT_CHAR_BITS | 1,
        47 => VERTEX_FORMAT_UCHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 1,
        48 => VERTEX_FORMAT_CHAR_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 1,
        49 => VERTEX_FORMAT_USHORT_BITS | 1,
        50 => VERTEX_FORMAT_SHORT_BITS | 1,
        51 => VERTEX_FORMAT_USHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 1,
        52 => VERTEX_FORMAT_SHORT_BITS | VERTEX_FORMAT_NORMALIZED_BIT | 1,
        53 => VERTEX_FORMAT_HALF_BITS | 1,
        _ => VERTEX_FORMAT_INVALID,
    }
}

/// Maps an `MDLVertexFormat` to the matching `MTLVertexFormat`.
pub extern "C" fn metal_vertex_format_from_model(model_format: usize) -> usize {
    if model_format == VERTEX_FORMAT_INVALID {
        return 0;
    }
    if model_format & VERTEX_FORMAT_PACKED_BIT != 0 {
        return if (model_format & 0xF0000) == VERTEX_FORMAT_INT_BITS {
            40
        } else {
            41
        };
    }
    let count = model_format & 0xF;
    let normalized = model_format & VERTEX_FORMAT_NORMALIZED_BIT != 0;
    match (model_format & 0xF0000, normalized, count) {
        (VERTEX_FORMAT_UCHAR_BITS, false, 1) => 45,
        (VERTEX_FORMAT_UCHAR_BITS, false, 2) => 1,
        (VERTEX_FORMAT_UCHAR_BITS, false, 3) => 2,
        (VERTEX_FORMAT_UCHAR_BITS, false, 4) => 3,
        (VERTEX_FORMAT_CHAR_BITS, false, 1) => 46,
        (VERTEX_FORMAT_CHAR_BITS, false, 2) => 4,
        (VERTEX_FORMAT_CHAR_BITS, false, 3) => 5,
        (VERTEX_FORMAT_CHAR_BITS, false, 4) => 6,
        (VERTEX_FORMAT_UCHAR_BITS, true, 1) => 47,
        (VERTEX_FORMAT_UCHAR_BITS, true, 2) => 7,
        (VERTEX_FORMAT_UCHAR_BITS, true, 3) => 8,
        (VERTEX_FORMAT_UCHAR_BITS, true, 4) => 9,
        (VERTEX_FORMAT_CHAR_BITS, true, 1) => 48,
        (VERTEX_FORMAT_CHAR_BITS, true, 2) => 10,
        (VERTEX_FORMAT_CHAR_BITS, true, 3) => 11,
        (VERTEX_FORMAT_CHAR_BITS, true, 4) => 12,
        (VERTEX_FORMAT_USHORT_BITS, false, 1) => 49,
        (VERTEX_FORMAT_USHORT_BITS, false, 2) => 13,
        (VERTEX_FORMAT_USHORT_BITS, false, 3) => 14,
        (VERTEX_FORMAT_USHORT_BITS, false, 4) => 15,
        (VERTEX_FORMAT_SHORT_BITS, false, 1) => 50,
        (VERTEX_FORMAT_SHORT_BITS, false, 2) => 16,
        (VERTEX_FORMAT_SHORT_BITS, false, 3) => 17,
        (VERTEX_FORMAT_SHORT_BITS, false, 4) => 18,
        (VERTEX_FORMAT_USHORT_BITS, true, 1) => 51,
        (VERTEX_FORMAT_USHORT_BITS, true, 2) => 19,
        (VERTEX_FORMAT_USHORT_BITS, true, 3) => 20,
        (VERTEX_FORMAT_USHORT_BITS, true, 4) => 21,
        (VERTEX_FORMAT_SHORT_BITS, true, 1) => 52,
        (VERTEX_FORMAT_SHORT_BITS, true, 2) => 22,
        (VERTEX_FORMAT_SHORT_BITS, true, 3) => 23,
        (VERTEX_FORMAT_SHORT_BITS, true, 4) => 24,
        (VERTEX_FORMAT_HALF_BITS, _, 1) => 53,
        (VERTEX_FORMAT_HALF_BITS, _, 2) => 25,
        (VERTEX_FORMAT_HALF_BITS, _, 3) => 26,
        (VERTEX_FORMAT_HALF_BITS, _, 4) => 27,
        (VERTEX_FORMAT_FLOAT_BITS, _, 1) => 28,
        (VERTEX_FORMAT_FLOAT_BITS, _, 2) => 29,
        (VERTEX_FORMAT_FLOAT_BITS, _, 3) => 30,
        (VERTEX_FORMAT_FLOAT_BITS, _, 4) => 31,
        (VERTEX_FORMAT_INT_BITS, _, 1) => 32,
        (VERTEX_FORMAT_INT_BITS, _, 2) => 33,
        (VERTEX_FORMAT_INT_BITS, _, 3) => 34,
        (VERTEX_FORMAT_INT_BITS, _, 4) => 35,
        (VERTEX_FORMAT_UINT_BITS, _, 1) => 36,
        (VERTEX_FORMAT_UINT_BITS, _, 2) => 37,
        (VERTEX_FORMAT_UINT_BITS, _, 3) => 38,
        (VERTEX_FORMAT_UINT_BITS, _, 4) => 39,
        _ => 0,
    }
}

pub extern "C" fn model_vertex_descriptor_from_metal(metal_descriptor: Id) -> Id {
    model_vertex_descriptor_from_metal_error(metal_descriptor, std::ptr::null_mut())
}

pub extern "C" fn model_vertex_descriptor_from_metal_error(metal_descriptor: Id, out_error: *mut Id) -> Id {
    if metal_descriptor == 0 {
        write_error(out_error, MODEL_ERROR_DOMAIN, 1, "MTLVertexDescriptor is nil");
        return 0;
    }
    let result = make_vertex_descriptor();
    let metal_attributes = runtime::send(metal_descriptor, "attributes", &[]);
    let model_attributes = runtime::send(result, "attributes", &[]);
    for slot in 0..MAX_VERTEX_SLOTS {
        let item = runtime::send(metal_attributes, "objectAtIndexedSubscript:", &[slot]);
        let metal_format = if item != 0 {
            runtime::send(item, "format", &[])
        } else {
            0
        };
        if metal_format != 0 {
            let model_format = model_vertex_format_from_metal(metal_format);
            let offset = runtime::send(item, "offset", &[]);
            let buffer_index = runtime::send(item, "bufferIndex", &[]);
            let attribute = make_vertex_attribute("", model_format, offset, buffer_index);
            runtime::send(model_attributes, "replaceObjectAtIndex:withObject:", &[slot, attribute]);
            counted::release(attribute);
        }
    }
    let metal_layouts = runtime::send(metal_descriptor, "layouts", &[]);
    let model_layouts = runtime::send(result, "layouts", &[]);
    for slot in 0..MAX_VERTEX_SLOTS {
        let item = runtime::send(metal_layouts, "objectAtIndexedSubscript:", &[slot]);
        let stride = if item != 0 {
            runtime::send(item, "stride", &[])
        } else {
            0
        };
        if stride > 0 {
            let layout = make_vertex_layout(stride);
            runtime::send(model_layouts, "replaceObjectAtIndex:withObject:", &[slot, layout]);
            counted::release(layout);
        }
    }
    counted::autorelease(result)
}

pub extern "C" fn metal_vertex_descriptor_from_model(model_descriptor: Id) -> Id {
    metal_vertex_descriptor_from_model_error(model_descriptor, std::ptr::null_mut())
}

pub extern "C" fn metal_vertex_descriptor_from_model_error(model_descriptor: Id, out_error: *mut Id) -> Id {
    if model_descriptor == 0 {
        write_error(out_error, MODEL_ERROR_DOMAIN, 1, "MDLVertexDescriptor is nil");
        return 0;
    }
    let result = runtime::send(runtime::class_named("MTLVertexDescriptor"), "vertexDescriptor", &[]);
    let metal_attributes = runtime::send(result, "attributes", &[]);
    let model_attributes = collections::array_items(runtime::send(model_descriptor, "attributes", &[]));
    for (slot, attribute) in model_attributes.into_iter().take(MAX_VERTEX_SLOTS).enumerate() {
        let model_format = runtime::send(attribute, "format", &[]);
        let metal_format = metal_vertex_format_from_model(model_format);
        if metal_format != 0 {
            let target = runtime::send(metal_attributes, "objectAtIndexedSubscript:", &[slot]);
            runtime::send(target, "setFormat:", &[metal_format]);
            runtime::send(target, "setOffset:", &[runtime::send(attribute, "offset", &[])]);
            runtime::send(
                target,
                "setBufferIndex:",
                &[runtime::send(attribute, "bufferIndex", &[])],
            );
        }
    }
    let metal_layouts = runtime::send(result, "layouts", &[]);
    let model_layouts = collections::array_items(runtime::send(model_descriptor, "layouts", &[]));
    for (slot, layout) in model_layouts.into_iter().take(MAX_VERTEX_SLOTS).enumerate() {
        let stride = runtime::send(layout, "stride", &[]);
        if stride > 0 {
            let target = runtime::send(metal_layouts, "objectAtIndexedSubscript:", &[slot]);
            runtime::send(target, "setStride:", &[stride]);
        }
    }
    result
}

// ----- MTKMeshBuffer and MTKMeshBufferAllocator -----

fn create_mtk_buffer(device: Id, allocator: Id, zone: Id, bytes: &[u8], buffer_type: usize) -> Id {
    let length = bytes.len().max(1);
    let metal_buffer = if bytes.is_empty() {
        runtime::send(device, "newBufferWithLength:options:", &[length, 0])
    } else {
        runtime::send(
            device,
            "newBufferWithBytes:length:options:",
            &[bytes.as_ptr() as usize, bytes.len(), 0],
        )
    };
    let object = alloc_tracked("MTKMeshBuffer");
    property_set_object(object, "buffer", metal_buffer);
    counted::release(metal_buffer);
    property_set_object(object, "allocator", allocator);
    if zone != 0 {
        property_set_object(object, "zone", zone);
    }
    property_set(object, "length", bytes.len() as u64);
    property_set(object, "offset", 0);
    property_set(object, "type", buffer_type as u64);
    object
}

extern "C" fn buffer_length(this: Id, _: Sel) -> usize {
    property_get(this, "length").unwrap_or(0) as usize
}
extern "C" fn buffer_allocator(this: Id, _: Sel) -> Id {
    property_get(this, "allocator").unwrap_or(0) as Id
}
extern "C" fn buffer_zone(this: Id, _: Sel) -> Id {
    property_get(this, "zone").unwrap_or(0) as Id
}
extern "C" fn buffer_metal_buffer(this: Id, _: Sel) -> Id {
    property_get(this, "buffer").unwrap_or(0) as Id
}
extern "C" fn buffer_offset(this: Id, _: Sel) -> usize {
    property_get(this, "offset").unwrap_or(0) as usize
}
extern "C" fn buffer_type(this: Id, _: Sel) -> usize {
    property_get(this, "type").unwrap_or(BUFFER_TYPE_VERTEX as u64) as usize
}

extern "C" fn buffer_fill_data(this: Id, _: Sel, raw_data: Id, offset: usize) {
    if raw_data == 0 {
        return;
    }
    let incoming = data::bytes(raw_data);
    let metal_buffer = buffer_metal_buffer(this, 0);
    let base_offset = buffer_offset(this, 0) + offset;
    if let Some((address, total_length)) = buffer_memory(metal_buffer) {
        if base_offset < total_length {
            let count = incoming.len().min(total_length - base_offset);
            unsafe { std::ptr::copy_nonoverlapping(incoming.as_ptr(), (address + base_offset) as *mut u8, count) };
        }
    }
}

extern "C" fn buffer_map(this: Id, _: Sel) -> Id {
    let metal_buffer = buffer_metal_buffer(this, 0);
    let base_offset = buffer_offset(this, 0);
    let pointer = buffer_memory(metal_buffer)
        .map(|(address, _)| address + base_offset)
        .unwrap_or(0);
    counted::autorelease(make_mesh_buffer_map_owned(pointer, this, 0))
}

extern "C" fn buffer_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let bytes = read_mesh_buffer_bytes(this);
    let allocator = buffer_allocator(this, 0);
    let device = if allocator != 0 {
        allocator_device(allocator, 0)
    } else {
        super::system_default_device()
    };
    create_mtk_buffer(device, allocator, buffer_zone(this, 0), &bytes, buffer_type(this, 0))
}

extern "C" fn allocator_init(this: Id, _: Sel, device: Id) -> Id {
    property_set_object(this, "device", device);
    this
}

extern "C" fn allocator_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn allocator_new_zone(this: Id, _: Sel, capacity: usize) -> Id {
    let zone = alloc_tracked("MDLMeshBufferZoneDefault");
    property_set(zone, "capacity", capacity as u64);
    property_set_object(zone, "allocator", this);
    zone
}

extern "C" fn allocator_new_zone_for_buffers(this: Id, _: Sel, sizes: Id, _types: Id) -> Id {
    let capacity: usize = collections::array_items(sizes)
        .into_iter()
        .map(|entry| collections::number_as_i64(entry).max(0) as usize)
        .sum();
    allocator_new_zone(this, 0, capacity)
}

extern "C" fn allocator_new_buffer(this: Id, _: Sel, length: usize, buffer_type: usize) -> Id {
    create_mtk_buffer(allocator_device(this, 0), this, 0, &vec![0u8; length], buffer_type)
}

extern "C" fn allocator_new_buffer_data(this: Id, _: Sel, raw_data: Id, buffer_type: usize) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_mtk_buffer(allocator_device(this, 0), this, 0, &bytes, buffer_type)
}

extern "C" fn allocator_new_buffer_zone(this: Id, _: Sel, zone: Id, length: usize, buffer_type: usize) -> Id {
    create_mtk_buffer(allocator_device(this, 0), this, zone, &vec![0u8; length], buffer_type)
}

extern "C" fn allocator_new_buffer_zone_data(this: Id, _: Sel, zone: Id, raw_data: Id, buffer_type: usize) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_mtk_buffer(allocator_device(this, 0), this, zone, &bytes, buffer_type)
}

// ----- MTKSubmesh and MTKMesh -----

extern "C" fn submesh_primitive_type(this: Id, _: Sel) -> usize {
    property_get(this, "primitiveType").unwrap_or(3) as usize
}
extern "C" fn submesh_index_type(this: Id, _: Sel) -> usize {
    property_get(this, "indexType").unwrap_or(1) as usize
}
extern "C" fn submesh_index_buffer(this: Id, _: Sel) -> Id {
    property_get(this, "indexBuffer").unwrap_or(0) as Id
}
extern "C" fn submesh_index_count(this: Id, _: Sel) -> usize {
    property_get(this, "indexCount").unwrap_or(0) as usize
}
extern "C" fn submesh_mesh(this: Id, _: Sel) -> Id {
    property_get(this, "mesh").unwrap_or(0) as Id
}
extern "C" fn submesh_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
extern "C" fn submesh_set_name(this: Id, _: Sel, name: Id) {
    property_set_object(this, "name", name);
}

extern "C" fn mesh_init_with_model(this: Id, _: Sel, model_mesh: Id, device: Id, out_error: *mut Id) -> Id {
    if model_mesh == 0 || device == 0 {
        write_error(out_error, MODEL_ERROR_DOMAIN, 1, "MDLMesh or MTLDevice is nil");
        return 0;
    }
    let allocator = alloc_tracked("MTKMeshBufferAllocator");
    allocator_init(allocator, 0, device);

    let mut metal_vertex_buffers = Vec::new();
    for source_buffer in collections::array_items(runtime::send(model_mesh, "vertexBuffers", &[])) {
        if runtime::is_kind_of(source_buffer, runtime::class_named("MTKMeshBuffer")) {
            metal_vertex_buffers.push(counted::retain(source_buffer));
        } else {
            let bytes = read_mesh_buffer_bytes(source_buffer);
            metal_vertex_buffers.push(create_mtk_buffer(device, allocator, 0, &bytes, BUFFER_TYPE_VERTEX));
        }
    }
    let vertex_array = collections::array_from(&metal_vertex_buffers);
    property_set_object(this, "vertexBuffers", vertex_array);
    counted::release(vertex_array);
    for item in metal_vertex_buffers {
        counted::release(item);
    }

    let descriptor = runtime::send(model_mesh, "vertexDescriptor", &[]);
    let descriptor_copy = runtime::send(descriptor, "copy", &[]);
    property_set_object(this, "vertexDescriptor", descriptor_copy);
    counted::release(descriptor_copy);
    property_set(
        this,
        "vertexCount",
        runtime::send(model_mesh, "vertexCount", &[]) as u64,
    );
    property_set_object(this, "name", runtime::send(model_mesh, "name", &[]));

    let mut metal_submeshes = Vec::new();
    for model_submesh in collections::array_items(runtime::send(model_mesh, "submeshes", &[])) {
        let geometry = runtime::send(model_submesh, "geometryType", &[]) as isize;
        let (primitive_type, indices) = match geometry {
            GEOMETRY_TYPE_POINTS => (0usize, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_LINES => (1usize, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_TRIANGLE_STRIPS => (4usize, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_QUADS => (
                3usize,
                read_submesh_triangles(model_submesh).into_iter().flatten().collect(),
            ),
            GEOMETRY_TYPE_TRIANGLES => (3usize, decode_submesh_indices(model_submesh)),
            _ => (
                3usize,
                read_submesh_triangles(model_submesh).into_iter().flatten().collect(),
            ),
        };
        let source_bit_depth = runtime::send(model_submesh, "indexType", &[]);
        let use_u16 = source_bit_depth == INDEX_BIT_DEPTH_UINT16
            || (source_bit_depth != INDEX_BIT_DEPTH_UINT32
                && indices.iter().all(|&entry| entry <= u32::from(u16::MAX)));
        let (metal_index_type, raw_bytes) = if use_u16 {
            let bytes: Vec<u8> = indices.iter().flat_map(|&entry| (entry as u16).to_le_bytes()).collect();
            (0usize, bytes)
        } else {
            let bytes: Vec<u8> = indices.iter().flat_map(|&entry| entry.to_le_bytes()).collect();
            (1usize, bytes)
        };
        let index_buffer = create_mtk_buffer(device, allocator, 0, &raw_bytes, BUFFER_TYPE_INDEX);
        let sub = alloc_tracked("MTKSubmesh");
        property_set(sub, "primitiveType", primitive_type as u64);
        property_set(sub, "indexType", metal_index_type as u64);
        property_set_object(sub, "indexBuffer", index_buffer);
        property_set(sub, "indexCount", indices.len() as u64);
        property_set(sub, "mesh", this as u64);
        property_set_object(sub, "name", runtime::send(model_submesh, "name", &[]));
        counted::release(index_buffer);
        metal_submeshes.push(sub);
    }
    let sub_array = collections::array_from(&metal_submeshes);
    property_set_object(this, "submeshes", sub_array);
    counted::release(sub_array);
    for item in metal_submeshes {
        counted::release(item);
    }
    counted::release(allocator);
    this
}

extern "C" fn mesh_new_from_asset(
    _class: Class,
    _: Sel,
    asset: Id,
    device: Id,
    out_source_meshes: *mut Id,
    out_error: *mut Id,
) -> Id {
    if asset == 0 || device == 0 {
        write_error(out_error, MODEL_ERROR_DOMAIN, 1, "MDLAsset or MTLDevice is nil");
        return 0;
    }
    let mesh_class = runtime::class_named("MDLMesh");
    let source_array = runtime::send(asset, "childObjectsOfClass:", &[mesh_class]);
    if !out_source_meshes.is_null() {
        unsafe { *out_source_meshes = source_array };
    }
    let mut converted = Vec::new();
    for source_mesh in collections::array_items(source_array) {
        let allocated = alloc_tracked("MTKMesh");
        let built = mesh_init_with_model(allocated, 0, source_mesh, device, out_error);
        if built != 0 {
            converted.push(built);
        } else {
            counted::release(allocated);
        }
    }
    let result = collections::array_from(&converted);
    for item in converted {
        counted::release(item);
    }
    result
}

extern "C" fn mesh_vertex_buffers(this: Id, _: Sel) -> Id {
    property_get(this, "vertexBuffers").unwrap_or(0) as Id
}
extern "C" fn mesh_vertex_descriptor(this: Id, _: Sel) -> Id {
    property_get(this, "vertexDescriptor").unwrap_or(0) as Id
}
extern "C" fn mesh_submeshes(this: Id, _: Sel) -> Id {
    property_get(this, "submeshes").unwrap_or(0) as Id
}
extern "C" fn mesh_vertex_count(this: Id, _: Sel) -> usize {
    property_get(this, "vertexCount").unwrap_or(0) as usize
}
extern "C" fn mesh_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
extern "C" fn mesh_set_name(this: Id, _: Sel, name: Id) {
    property_set_object(this, "name", name);
}
