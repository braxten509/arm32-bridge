//! GLKit mesh bridge on top of ModelIO: `GLKMesh`, `GLKSubmesh`, `GLKMeshBuffer`, and `GLKMeshBufferAllocator`.
//!
//! Used by `super::register` so OpenGL ES apps can upload `MDLMesh`/`MDLAsset` buffers into OpenGL
//! buffer objects (`GL_ARRAY_BUFFER` / `GL_ELEMENT_ARRAY_BUFFER`) and render submeshes directly.
//! Uses `crate::apple::graphics::{model_io, opengl}`, `crate::apple::core_data`,
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: OpenGL buffer helpers, `GLKMeshBuffer` storage, `register`,
//! `GLKMeshBufferAllocator`/`GLKMeshBuffer` handlers, and `GLKSubmesh`/`GLKMesh` handlers.

use std::sync::Mutex;

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::model_io::buffers::{
    make_mesh_buffer_map_owned, read_mesh_buffer_bytes, BUFFER_TYPE_INDEX, BUFFER_TYPE_VERTEX,
};
use crate::apple::graphics::model_io::mesh::{
    decode_submesh_indices, read_submesh_triangles, GEOMETRY_TYPE_LINES, GEOMETRY_TYPE_POINTS, GEOMETRY_TYPE_QUADS,
    GEOMETRY_TYPE_TRIANGLES, GEOMETRY_TYPE_TRIANGLE_STRIPS, INDEX_BIT_DEPTH_UINT16, INDEX_BIT_DEPTH_UINT8,
};
use crate::apple::graphics::opengl;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::FxHashMap;

const INSTANCE_SIZE: usize = 8;
const GL_ARRAY_BUFFER: u32 = 0x8892;
const GL_ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
const GL_STATIC_DRAW: u32 = 0x88E4;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_UNSIGNED_SHORT: u32 = 0x1403;
const GL_UNSIGNED_INT: u32 = 0x1405;
const GL_POINTS: u32 = 0x0000;
const GL_LINES: u32 = 0x0001;
const GL_TRIANGLES: u32 = 0x0004;
const GL_TRIANGLE_STRIP: u32 = 0x0005;

struct GlBufferState {
    gl_name: u32,
    bytes: Box<[u8]>,
    buffer_type: usize,
}

static GL_BUFFERS: Mutex<Option<FxHashMap<Id, GlBufferState>>> = Mutex::new(None);

/// Registers `GLKMeshBufferAllocator`, `GLKMeshBuffer`, `GLKSubmesh`, and `GLKMesh`.
pub(super) fn register() {
    let buffer = define_glkit_class("GLKMeshBuffer", &["MDLMeshBuffer", "NSCopying"]);
    methods(
        buffer,
        &[
            ("length", buffer_length as usize),
            ("allocator", buffer_allocator as usize),
            ("zone", buffer_zone as usize),
            ("glBufferName", buffer_gl_name as usize),
            ("offset", buffer_offset as usize),
            ("type", buffer_type as usize),
            ("fillData:offset:", buffer_fill_data as usize),
            ("map", buffer_map as usize),
            ("copyWithZone:", buffer_copy as usize),
        ],
    );

    let allocator = define_glkit_class("GLKMeshBufferAllocator", &["MDLMeshBufferAllocator"]);
    methods(
        allocator,
        &[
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

    let submesh = define_glkit_class("GLKSubmesh", &[]);
    methods(
        submesh,
        &[
            ("type", submesh_type as usize),
            ("mode", submesh_mode as usize),
            ("elementCount", submesh_element_count as usize),
            ("elementBuffer", submesh_element_buffer as usize),
            ("mesh", submesh_mesh as usize),
            ("name", submesh_name as usize),
        ],
    );

    let mesh = define_glkit_class("GLKMesh", &[]);
    class_methods(
        mesh,
        &[("newMeshesFromAsset:sourceMeshes:error:", mesh_new_from_asset as usize)],
    );
    methods(
        mesh,
        &[
            ("initWithMesh:error:", mesh_init_with_model as usize),
            ("vertexCount", mesh_vertex_count as usize),
            ("vertexBuffers", mesh_vertex_buffers as usize),
            ("vertexDescriptor", mesh_vertex_descriptor as usize),
            ("submeshes", mesh_submeshes as usize),
            ("name", mesh_name as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        if let Some(state) = GL_BUFFERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&dead))
        {
            if state.gl_name != 0 {
                delete_gl_buffer(state.gl_name);
            }
        }
    });
}

fn define_glkit_class(name: &str, protocols: &[&str]) -> Class {
    let class = define_class(name, "NSObject", INSTANCE_SIZE);
    type_ids::bind_counted_class(class);
    let ids: Vec<usize> = protocols.iter().map(|&proto| register_empty_protocol(proto)).collect();
    if !ids.is_empty() {
        runtime::add_protocols(class, &ids);
    }
    class
}

fn alloc_glkit(class_name: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    object
}

fn upload_gl_buffer(bytes: &[u8], buffer_type: usize) -> u32 {
    if unsafe { opengl::eglGetCurrentContext() } == 0 {
        return 0;
    }
    let Some(gen_addr) = opengl::core_function("glGenBuffers") else {
        return 0;
    };
    let Some(data_addr) = opengl::core_function("glBufferData") else {
        return 0;
    };
    let gl_gen_buffers: unsafe extern "C" fn(i32, *mut u32) = unsafe { std::mem::transmute(gen_addr) };
    let gl_buffer_data: unsafe extern "C" fn(u32, isize, *const u8, u32) = unsafe { std::mem::transmute(data_addr) };
    let target = if buffer_type == BUFFER_TYPE_INDEX {
        GL_ELEMENT_ARRAY_BUFFER
    } else {
        GL_ARRAY_BUFFER
    };
    let mut name = 0u32;
    unsafe {
        gl_gen_buffers(1, &mut name);
        if name != 0 {
            opengl::glBindBuffer(target, name);
            gl_buffer_data(target, bytes.len() as isize, bytes.as_ptr(), GL_STATIC_DRAW);
            opengl::glBindBuffer(target, 0);
        }
    }
    name
}

fn update_gl_subdata(gl_name: u32, buffer_type: usize, offset: usize, bytes: &[u8]) {
    if gl_name == 0 || unsafe { opengl::eglGetCurrentContext() } == 0 {
        return;
    }
    let Some(sub_addr) = opengl::core_function("glBufferSubData") else {
        return;
    };
    let gl_buffer_sub_data: unsafe extern "C" fn(u32, isize, isize, *const u8) =
        unsafe { std::mem::transmute(sub_addr) };
    let target = if buffer_type == BUFFER_TYPE_INDEX {
        GL_ELEMENT_ARRAY_BUFFER
    } else {
        GL_ARRAY_BUFFER
    };
    unsafe {
        opengl::glBindBuffer(target, gl_name);
        gl_buffer_sub_data(target, offset as isize, bytes.len() as isize, bytes.as_ptr());
        opengl::glBindBuffer(target, 0);
    }
}

fn delete_gl_buffer(gl_name: u32) {
    if gl_name == 0 || unsafe { opengl::eglGetCurrentContext() } == 0 {
        return;
    }
    if let Some(delete_addr) = opengl::core_function("glDeleteBuffers") {
        let gl_delete_buffers: unsafe extern "C" fn(i32, *const u32) = unsafe { std::mem::transmute(delete_addr) };
        unsafe { gl_delete_buffers(1, &gl_name) };
    }
}

fn create_glk_buffer(allocator: Id, zone: Id, bytes: &[u8], buffer_type: usize) -> Id {
    let gl_name = upload_gl_buffer(bytes, buffer_type);
    let object = alloc_glkit("GLKMeshBuffer");
    if allocator != 0 {
        property_set_object(object, "allocator", allocator);
    }
    if zone != 0 {
        property_set_object(object, "zone", zone);
    }
    GL_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .insert(
            object,
            GlBufferState {
                gl_name,
                bytes: bytes.to_vec().into_boxed_slice(),
                buffer_type,
            },
        );
    object
}

extern "C" fn buffer_length(this: Id, _: Sel) -> usize {
    GL_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |state| state.bytes.len())
}

extern "C" fn buffer_allocator(this: Id, _: Sel) -> Id {
    property_get(this, "allocator").unwrap_or(0) as Id
}
extern "C" fn buffer_zone(this: Id, _: Sel) -> Id {
    property_get(this, "zone").unwrap_or(0) as Id
}
extern "C" fn buffer_offset(_this: Id, _: Sel) -> usize {
    0
}

extern "C" fn buffer_gl_name(this: Id, _: Sel) -> u32 {
    GL_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |state| state.gl_name)
}

extern "C" fn buffer_type(this: Id, _: Sel) -> usize {
    GL_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(BUFFER_TYPE_VERTEX, |state| state.buffer_type)
}

extern "C" fn buffer_fill_data(this: Id, _: Sel, raw_data: Id, offset: usize) {
    if raw_data == 0 {
        return;
    }
    let incoming = data::bytes(raw_data);
    let mut guard = GL_BUFFERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        if offset < state.bytes.len() {
            let count = incoming.len().min(state.bytes.len() - offset);
            state.bytes[offset..offset + count].copy_from_slice(&incoming[..count]);
            update_gl_subdata(state.gl_name, state.buffer_type, offset, &incoming[..count]);
        }
    }
}

extern "C" fn buffer_map(this: Id, _: Sel) -> Id {
    let pointer = GL_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |state| state.bytes.as_ptr() as usize);
    counted::autorelease(make_mesh_buffer_map_owned(pointer, this, 0))
}

extern "C" fn buffer_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let bytes = read_mesh_buffer_bytes(this);
    create_glk_buffer(
        buffer_allocator(this, 0),
        buffer_zone(this, 0),
        &bytes,
        buffer_type(this, 0),
    )
}

extern "C" fn allocator_new_zone(this: Id, _: Sel, capacity: usize) -> Id {
    let zone = alloc_glkit("MDLMeshBufferZoneDefault");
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
    create_glk_buffer(this, 0, &vec![0u8; length], buffer_type)
}

extern "C" fn allocator_new_buffer_data(this: Id, _: Sel, raw_data: Id, buffer_type: usize) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_glk_buffer(this, 0, &bytes, buffer_type)
}

extern "C" fn allocator_new_buffer_zone(this: Id, _: Sel, zone: Id, length: usize, buffer_type: usize) -> Id {
    create_glk_buffer(this, zone, &vec![0u8; length], buffer_type)
}

extern "C" fn allocator_new_buffer_zone_data(this: Id, _: Sel, zone: Id, raw_data: Id, buffer_type: usize) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_glk_buffer(this, zone, &bytes, buffer_type)
}

// ----- GLKSubmesh and GLKMesh -----

extern "C" fn submesh_type(this: Id, _: Sel) -> u32 {
    property_get(this, "type").unwrap_or(u64::from(GL_UNSIGNED_SHORT)) as u32
}
extern "C" fn submesh_mode(this: Id, _: Sel) -> u32 {
    property_get(this, "mode").unwrap_or(u64::from(GL_TRIANGLES)) as u32
}
extern "C" fn submesh_element_count(this: Id, _: Sel) -> i32 {
    property_get(this, "elementCount").unwrap_or(0) as i32
}
extern "C" fn submesh_element_buffer(this: Id, _: Sel) -> Id {
    property_get(this, "elementBuffer").unwrap_or(0) as Id
}
extern "C" fn submesh_mesh(this: Id, _: Sel) -> Id {
    property_get(this, "mesh").unwrap_or(0) as Id
}
extern "C" fn submesh_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}

fn write_glkit_error(out_error: *mut Id, description: &str) {
    if out_error.is_null() {
        return;
    }
    let key = string::make("NSLocalizedDescription");
    let value = string::make(description);
    let info = collections::dictionary_from(&[(key, value)]);
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::make("GLKModelErrorDomain"), 1, info],
    );
    unsafe { *out_error = error };
}

extern "C" fn mesh_init_with_model(this: Id, _: Sel, model_mesh: Id, out_error: *mut Id) -> Id {
    if model_mesh == 0 {
        write_glkit_error(out_error, "MDLMesh is nil");
        return 0;
    }
    let allocator = alloc_glkit("GLKMeshBufferAllocator");
    let mut vertex_buffers = Vec::new();
    for source_buffer in collections::array_items(runtime::send(model_mesh, "vertexBuffers", &[])) {
        if runtime::is_kind_of(source_buffer, runtime::class_named("GLKMeshBuffer")) {
            vertex_buffers.push(counted::retain(source_buffer));
        } else {
            let bytes = read_mesh_buffer_bytes(source_buffer);
            vertex_buffers.push(create_glk_buffer(allocator, 0, &bytes, BUFFER_TYPE_VERTEX));
        }
    }
    let vb_array = collections::array_from(&vertex_buffers);
    property_set_object(this, "vertexBuffers", vb_array);
    counted::release(vb_array);
    for item in vertex_buffers {
        counted::release(item);
    }

    let descriptor = runtime::send(runtime::send(model_mesh, "vertexDescriptor", &[]), "copy", &[]);
    property_set_object(this, "vertexDescriptor", descriptor);
    counted::release(descriptor);
    property_set(
        this,
        "vertexCount",
        runtime::send(model_mesh, "vertexCount", &[]) as u64,
    );
    property_set_object(this, "name", runtime::send(model_mesh, "name", &[]));

    let mut submeshes = Vec::new();
    for model_submesh in collections::array_items(runtime::send(model_mesh, "submeshes", &[])) {
        let geometry = runtime::send(model_submesh, "geometryType", &[]) as isize;
        let (mode, indices) = match geometry {
            GEOMETRY_TYPE_POINTS => (GL_POINTS, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_LINES => (GL_LINES, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_TRIANGLE_STRIPS => (GL_TRIANGLE_STRIP, decode_submesh_indices(model_submesh)),
            GEOMETRY_TYPE_QUADS => (
                GL_TRIANGLES,
                read_submesh_triangles(model_submesh).into_iter().flatten().collect(),
            ),
            GEOMETRY_TYPE_TRIANGLES => (GL_TRIANGLES, decode_submesh_indices(model_submesh)),
            _ => (
                GL_TRIANGLES,
                read_submesh_triangles(model_submesh).into_iter().flatten().collect(),
            ),
        };
        let bit_depth = runtime::send(model_submesh, "indexType", &[]);
        let (gl_type, raw_bytes): (_, Vec<u8>) = match bit_depth {
            INDEX_BIT_DEPTH_UINT8 => (GL_UNSIGNED_BYTE, indices.iter().map(|&entry| entry as u8).collect()),
            INDEX_BIT_DEPTH_UINT16 => (
                GL_UNSIGNED_SHORT,
                indices.iter().flat_map(|&entry| (entry as u16).to_le_bytes()).collect(),
            ),
            _ => (
                GL_UNSIGNED_INT,
                indices.iter().flat_map(|&entry| entry.to_le_bytes()).collect(),
            ),
        };
        let index_buffer = create_glk_buffer(allocator, 0, &raw_bytes, BUFFER_TYPE_INDEX);
        let sub = alloc_glkit("GLKSubmesh");
        property_set(sub, "type", u64::from(gl_type));
        property_set(sub, "mode", u64::from(mode));
        property_set(sub, "elementCount", indices.len() as u64);
        property_set_object(sub, "elementBuffer", index_buffer);
        property_set(sub, "mesh", this as u64);
        property_set_object(sub, "name", runtime::send(model_submesh, "name", &[]));
        counted::release(index_buffer);
        submeshes.push(sub);
    }
    let sub_array = collections::array_from(&submeshes);
    property_set_object(this, "submeshes", sub_array);
    counted::release(sub_array);
    for item in submeshes {
        counted::release(item);
    }
    counted::release(allocator);
    this
}

extern "C" fn mesh_new_from_asset(_class: Class, _: Sel, asset: Id, out_sources: *mut Id, out_error: *mut Id) -> Id {
    if asset == 0 {
        write_glkit_error(out_error, "MDLAsset is nil");
        return 0;
    }
    let mesh_class = runtime::class_named("MDLMesh");
    let sources = runtime::send(asset, "childObjectsOfClass:", &[mesh_class]);
    if !out_sources.is_null() {
        unsafe { *out_sources = sources };
    }
    let mut converted = Vec::new();
    for source_mesh in collections::array_items(sources) {
        let allocated = alloc_glkit("GLKMesh");
        let built = mesh_init_with_model(allocated, 0, source_mesh, out_error);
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

extern "C" fn mesh_vertex_count(this: Id, _: Sel) -> usize {
    property_get(this, "vertexCount").unwrap_or(0) as usize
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
extern "C" fn mesh_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
