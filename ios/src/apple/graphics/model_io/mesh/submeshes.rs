//! The methods of submeshes and their topology.
//!
//! Used by `super` (`mesh`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn topology_init(this: Id, _: Sel, submesh: Id) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    if submesh != 0 {
        let index_count = submesh_index_count(submesh, 0);
        let geometry = submesh_geometry_type(submesh, 0);
        let per_face = if geometry == GEOMETRY_TYPE_QUADS { 4 } else { 3 };
        let faces = index_count / per_face;
        property_set(this, "faceCount", faces as u64);
    }
    this
}

pub(super) extern "C" fn topology_face_count(this: Id, _: Sel) -> usize {
    property_get(this, "faceCount").unwrap_or(0) as usize
}
pub(super) extern "C" fn topology_set_face_count(this: Id, _: Sel, count: usize) {
    property_set(this, "faceCount", count as u64);
}
pub(super) extern "C" fn topology_vertex_crease_count(this: Id, _: Sel) -> usize {
    property_get(this, "vertexCreaseCount").unwrap_or(0) as usize
}
pub(super) extern "C" fn topology_set_vertex_crease_count(this: Id, _: Sel, count: usize) {
    property_set(this, "vertexCreaseCount", count as u64);
}
pub(super) extern "C" fn topology_edge_crease_count(this: Id, _: Sel) -> usize {
    property_get(this, "edgeCreaseCount").unwrap_or(0) as usize
}
pub(super) extern "C" fn topology_set_edge_crease_count(this: Id, _: Sel, count: usize) {
    property_set(this, "edgeCreaseCount", count as u64);
}
pub(super) extern "C" fn topology_hole_count(this: Id, _: Sel) -> usize {
    property_get(this, "holeCount").unwrap_or(0) as usize
}
pub(super) extern "C" fn topology_set_hole_count(this: Id, _: Sel, count: usize) {
    property_set(this, "holeCount", count as u64);
}

// ----- MDLSubmesh handlers -----

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn submesh_init_full(
    this: Id,
    _: Sel,
    name: Id,
    index_buffer: Id,
    index_count: usize,
    index_type: usize,
    geometry_type: isize,
    material: Id,
    topology: Id,
) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    submesh_set_name(this, 0, name);
    property_set_object(this, "indexBuffer", index_buffer);
    property_set(this, "indexCount", index_count as u64);
    property_set(this, "indexType", index_type as u64);
    property_set(this, "geometryType", geometry_type as u64);
    submesh_set_material(this, 0, material);
    submesh_set_topology(this, 0, topology);
    this
}

pub(super) extern "C" fn submesh_init_named(
    this: Id,
    _: Sel,
    name: Id,
    index_buffer: Id,
    index_count: usize,
    index_type: usize,
    geometry_type: isize,
    material: Id,
) -> Id {
    submesh_init_full(
        this,
        0,
        name,
        index_buffer,
        index_count,
        index_type,
        geometry_type,
        material,
        0,
    )
}

pub(super) extern "C" fn submesh_init(
    this: Id,
    _: Sel,
    index_buffer: Id,
    index_count: usize,
    index_type: usize,
    geometry_type: isize,
    material: Id,
) -> Id {
    submesh_init_full(
        this,
        0,
        0,
        index_buffer,
        index_count,
        index_type,
        geometry_type,
        material,
        0,
    )
}

pub(super) extern "C" fn submesh_init_convert(
    this: Id,
    _: Sel,
    source: Id,
    index_type: usize,
    geometry_type: isize,
) -> Id {
    if source == 0 {
        return 0;
    }
    let indices = if geometry_type == GEOMETRY_TYPE_TRIANGLES {
        read_submesh_triangles(source)
            .into_iter()
            .flat_map(|triangle| triangle.into_iter())
            .collect()
    } else {
        decode_submesh_indices(source)
    };
    let encoded = encode_indices(&indices, index_type);
    let source_buffer = submesh_index_buffer(source, 0);
    let allocator = if source_buffer != 0 {
        runtime::send(source_buffer, "allocator", &[])
    } else {
        0
    };
    let converted = allocate_mesh_buffer(allocator, &encoded, BUFFER_TYPE_INDEX);
    submesh_init_full(
        this,
        0,
        submesh_name(source, 0),
        converted,
        indices.len(),
        index_type,
        geometry_type,
        submesh_material(source, 0),
        0,
    );
    counted::release(converted);
    this
}

pub(super) fn encode_indices(indices: &[u32], index_type: usize) -> Vec<u8> {
    match index_type {
        INDEX_BIT_DEPTH_UINT8 => indices.iter().map(|&entry| entry as u8).collect(),
        INDEX_BIT_DEPTH_UINT16 => indices.iter().flat_map(|&entry| (entry as u16).to_le_bytes()).collect(),
        _ => indices.iter().flat_map(|&entry| entry.to_le_bytes()).collect(),
    }
}

pub(super) extern "C" fn submesh_index_buffer(this: Id, _: Sel) -> Id {
    property_get(this, "indexBuffer").unwrap_or(0) as Id
}

pub(super) extern "C" fn submesh_index_buffer_as(this: Id, _: Sel, target_type: usize) -> Id {
    if submesh_index_type(this, 0) == target_type {
        return submesh_index_buffer(this, 0);
    }
    let indices = decode_submesh_indices(this);
    let encoded = encode_indices(&indices, target_type);
    let current = submesh_index_buffer(this, 0);
    let allocator = if current != 0 {
        runtime::send(current, "allocator", &[])
    } else {
        0
    };
    counted::autorelease(allocate_mesh_buffer(allocator, &encoded, BUFFER_TYPE_INDEX))
}

pub(super) extern "C" fn submesh_index_count(this: Id, _: Sel) -> usize {
    property_get(this, "indexCount").unwrap_or(0) as usize
}

pub(super) extern "C" fn submesh_index_type(this: Id, _: Sel) -> usize {
    property_get(this, "indexType").unwrap_or(INDEX_BIT_DEPTH_UINT32 as u64) as usize
}

pub(super) extern "C" fn submesh_geometry_type(this: Id, _: Sel) -> isize {
    property_get(this, "geometryType").unwrap_or(GEOMETRY_TYPE_TRIANGLES as u64) as isize
}

// ----- MDLMesh handlers -----
