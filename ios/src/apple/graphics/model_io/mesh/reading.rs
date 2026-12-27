//! Building plain meshes and reading a mesh's numbers.
//!
//! Used by `super` (`mesh`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Builds a `+1` `MDLMesh` from interleaved `[position(3), normal(3), texcoord(2)]` vertices and 32-bit triangle indices.
pub(crate) fn build_standard_mesh(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    texcoords: &[[f32; 2]],
    indices: &[u32],
    geometry_type: isize,
    material: Id,
    allocator: Id,
) -> Id {
    let vertex_count = positions.len();
    let stride = 32usize;
    let mut vertex_bytes = Vec::with_capacity(vertex_count * stride);
    for (index, position) in positions.iter().enumerate() {
        let normal = normals.get(index).copied().unwrap_or([0.0, 1.0, 0.0]);
        let texcoord = texcoords.get(index).copied().unwrap_or([0.0, 0.0]);
        for value in [
            position[0],
            position[1],
            position[2],
            normal[0],
            normal[1],
            normal[2],
            texcoord[0],
            texcoord[1],
        ] {
            vertex_bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let vertex_buffer = allocate_mesh_buffer(allocator, &vertex_bytes, BUFFER_TYPE_VERTEX);
    let descriptor = make_vertex_descriptor();
    let attributes = runtime::send(descriptor, "attributes", &[]);
    let position_attribute = make_vertex_attribute("position", VERTEX_FORMAT_FLOAT3, 0, 0);
    let norm_attr = make_vertex_attribute("normal", VERTEX_FORMAT_FLOAT3, 12, 0);
    let uv_attr = make_vertex_attribute("textureCoordinate", VERTEX_FORMAT_FLOAT2, 24, 0);
    runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[0, position_attribute]);
    runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[1, norm_attr]);
    runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[2, uv_attr]);
    counted::release(position_attribute);
    counted::release(norm_attr);
    counted::release(uv_attr);
    let layouts = runtime::send(descriptor, "layouts", &[]);
    let layout = make_vertex_layout(stride);
    runtime::send(layouts, "replaceObjectAtIndex:withObject:", &[0, layout]);
    counted::release(layout);

    let submesh = build_submesh_u32(indices, geometry_type, material, allocator);
    let submeshes = collections::array_from(&[submesh]);
    let vertex_buffers = collections::array_from(&[vertex_buffer]);
    let mesh = alloc_model("MDLMesh");
    mesh_init_buffers(mesh, 0, vertex_buffers, vertex_count, descriptor, submeshes);
    if allocator != 0 {
        property_set_object(mesh, "allocator", allocator);
    }
    counted::release(vertex_buffer);
    counted::release(descriptor);
    counted::release(submesh);
    counted::release(submeshes);
    counted::release(vertex_buffers);
    mesh
}

/// Builds a `+1` `MDLSubmesh` from 32-bit indices (or 16-bit when fitting cleanly).
pub(crate) fn build_submesh_u32(indices: &[u32], geometry_type: isize, material: Id, allocator: Id) -> Id {
    let use_u16 = indices.iter().all(|&entry| entry <= u32::from(u16::MAX));
    let (index_type, raw_bytes) = if use_u16 {
        let mut bytes = Vec::with_capacity(indices.len() * 2);
        for &entry in indices {
            bytes.extend_from_slice(&(entry as u16).to_le_bytes());
        }
        (INDEX_BIT_DEPTH_UINT16, bytes)
    } else {
        let mut bytes = Vec::with_capacity(indices.len() * 4);
        for &entry in indices {
            bytes.extend_from_slice(&entry.to_le_bytes());
        }
        (INDEX_BIT_DEPTH_UINT32, bytes)
    };
    let index_buffer = allocate_mesh_buffer(allocator, &raw_bytes, BUFFER_TYPE_INDEX);
    let submesh = alloc_model("MDLSubmesh");
    submesh_init_full(
        submesh,
        0,
        0,
        index_buffer,
        indices.len(),
        index_type,
        geometry_type,
        material,
        0,
    );
    counted::release(index_buffer);
    submesh
}

/// Extracts all vertex positions of an `MDLMesh`, or returns an empty vector if unavailable.
pub(crate) fn read_mesh_positions(mesh: Id) -> Vec<[f32; 3]> {
    read_mesh_attribute_vec4(mesh, "position")
        .into_iter()
        .map(|quad| [quad[0], quad[1], quad[2]])
        .collect()
}

/// Extracts an attribute stream from `mesh` as `[f32; 4]` values per vertex.
pub(crate) fn read_mesh_attribute_vec4(mesh: Id, attribute_name: &str) -> Vec<[f32; 4]> {
    if mesh == 0 || !runtime::is_kind_of(mesh, runtime::class_named("MDLMesh")) {
        return Vec::new();
    }
    let vertex_count = mesh_vertex_count(mesh, 0);
    if vertex_count == 0 {
        return Vec::new();
    }
    let descriptor = mesh_vertex_descriptor(mesh, 0);
    let name_object = string::make(attribute_name);
    let attribute = runtime::send(descriptor, "attributeNamed:", &[name_object]);
    counted::release(name_object);
    if attribute == 0 {
        return Vec::new();
    }
    let format = runtime::send(attribute, "format", &[]);
    let offset = runtime::send(attribute, "offset", &[]);
    let buffer_index = runtime::send(attribute, "bufferIndex", &[]);
    let buffers = collections::array_items(mesh_vertex_buffers(mesh, 0));
    let Some(&buffer) = buffers.get(buffer_index) else {
        return Vec::new();
    };
    let layouts = collections::array_items(runtime::send(descriptor, "layouts", &[]));
    let stride = layouts
        .get(buffer_index)
        .map(|&layout| runtime::send(layout, "stride", &[]))
        .filter(|&stride| stride > 0)
        .unwrap_or_else(|| vertex_format_bytes(format).max(1));
    let bytes = read_mesh_buffer_bytes(buffer);
    let mut output = Vec::with_capacity(vertex_count);
    for vertex in 0..vertex_count {
        let start = vertex * stride + offset;
        let slice = if start < bytes.len() { &bytes[start..] } else { &[] };
        output.push(unpack_vertex_element(slice, format));
    }
    output
}

/// Decodes a submesh's index buffer into triangle index triples (`u32`).
pub(crate) fn read_submesh_triangles(submesh: Id) -> Vec<[u32; 3]> {
    let raw_indices = decode_submesh_indices(submesh);
    let geometry_type = submesh_geometry_type(submesh, 0);
    let mut triangles = Vec::new();
    match geometry_type {
        GEOMETRY_TYPE_TRIANGLES => {
            for chunk in raw_indices.chunks_exact(3) {
                triangles.push([chunk[0], chunk[1], chunk[2]]);
            }
        }
        GEOMETRY_TYPE_TRIANGLE_STRIPS => {
            for index in 2..raw_indices.len() {
                let tri = if index % 2 == 0 {
                    [raw_indices[index - 2], raw_indices[index - 1], raw_indices[index]]
                } else {
                    [raw_indices[index - 1], raw_indices[index - 2], raw_indices[index]]
                };
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2] {
                    triangles.push(tri);
                }
            }
        }
        GEOMETRY_TYPE_QUADS => {
            for chunk in raw_indices.chunks_exact(4) {
                triangles.push([chunk[0], chunk[1], chunk[2]]);
                triangles.push([chunk[0], chunk[2], chunk[3]]);
            }
        }
        _ => {
            for chunk in raw_indices.chunks_exact(3) {
                triangles.push([chunk[0], chunk[1], chunk[2]]);
            }
        }
    }
    triangles
}

/// Decodes raw indices from an `MDLSubmesh` into a `Vec<u32>`.
pub(crate) fn decode_submesh_indices(submesh: Id) -> Vec<u32> {
    if submesh == 0 {
        return Vec::new();
    }
    let buffer = submesh_index_buffer(submesh, 0);
    let count = submesh_index_count(submesh, 0);
    let index_type = submesh_index_type(submesh, 0);
    let bytes = read_mesh_buffer_bytes(buffer);
    let mut output = Vec::with_capacity(count);
    for slot in 0..count {
        let value = match index_type {
            INDEX_BIT_DEPTH_UINT8 => bytes.get(slot).copied().map(u32::from).unwrap_or(0),
            INDEX_BIT_DEPTH_UINT16 => {
                let offset = slot * 2;
                if offset + 2 <= bytes.len() {
                    u32::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
                } else {
                    0
                }
            }
            _ => {
                let offset = slot * 4;
                if offset + 4 <= bytes.len() {
                    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
                } else {
                    0
                }
            }
        };
        output.push(value);
    }
    output
}

/// Computes the local-space min/max bounding box of an `MDLMesh`, or `None` if not a mesh or empty.
pub(crate) fn mesh_local_bounds(object: Id) -> Option<([f32; 3], [f32; 3])> {
    let positions = read_mesh_positions(object);
    if positions.is_empty() {
        return None;
    }
    let mut minimum = [f32::INFINITY; 3];
    let mut maximum = [f32::NEG_INFINITY; 3];
    for point in positions {
        for axis in 0..3 {
            minimum[axis] = minimum[axis].min(point[axis]);
            maximum[axis] = maximum[axis].max(point[axis]);
        }
    }
    Some((minimum, maximum))
}

// ----- MDLSubmeshTopology handlers -----
