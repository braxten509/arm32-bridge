//! `addUnwrappedTextureCoordinatesForAttributeNamed:`: a place of its own in the texture for every face.
//!
//! Used by `super` (`mesh`), which registers the method. Uses what `super` imports.
//!
//! Every triangle is laid flat in its own plane, keeping its shape and size, and the flat triangles are
//! packed in rows into the square from 0 to 1. So no two faces overlap. Triangles that shared a vertex
//! need their own copies of it, since each copy gets another texture place.
//!
//! Main parts, in order: flattening and packing, splitting the vertices, and writing the mesh back.

use super::*;

/// The space kept between two faces, as a share of a row's width.
const GAP: f32 = 0.002;

/// A triangle laid flat: its corners, the lowest and leftmost at 0.
#[derive(Clone, Copy, Default)]
struct Flat {
    corners: [[f32; 2]; 3],
    width: f32,
    height: f32,
}

fn flatten(points: [[f32; 3]; 3]) -> Flat {
    let edge = |to: usize| -> [f32; 3] { std::array::from_fn(|axis| points[to][axis] - points[0][axis]) };
    let dot = |first: [f32; 3], second: [f32; 3]| (0..3).map(|axis| first[axis] * second[axis]).sum::<f32>();
    let (first, second) = (edge(1), edge(2));
    let base = dot(first, first).sqrt();
    if !base.is_normal() {
        return Flat::default();
    }
    let along = dot(first, second) / base;
    let height = (dot(second, second) - along * along).max(0.0).sqrt();
    if !along.is_finite() || !height.is_finite() {
        return Flat::default();
    }
    let left = along.min(0.0);
    Flat {
        corners: [[-left, 0.0], [base - left, 0.0], [along - left, height]],
        width: base.max(along) - left,
        height,
    }
}

/// Where each flat triangle goes, and what to multiply every place by to stay within 1.
fn pack(flats: &[Flat]) -> (Vec<[f32; 2]>, f32) {
    let widest = flats.iter().map(|flat| flat.width).fold(0.0f32, f32::max);
    let area: f32 = flats.iter().map(|flat| flat.width * flat.height).sum();
    let row = (area.sqrt() * 1.2).max(widest).max(f32::MIN_POSITIVE);
    let gap = row * GAP;
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by(|&first, &second| flats[second].height.total_cmp(&flats[first].height));
    let mut places = vec![[0.0; 2]; flats.len()];
    let (mut across, mut down, mut tallest, mut used) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for index in order {
        let flat = flats[index];
        if across > 0.0 && across + flat.width > row {
            down += tallest + gap;
            (across, tallest) = (0.0, 0.0);
        }
        places[index] = [across, down];
        used = used.max(across + flat.width);
        across += flat.width + gap;
        tallest = tallest.max(flat.height);
    }
    let side = used.max(down + tallest).max(f32::MIN_POSITIVE);
    (places, 1.0 / side)
}

/// The mesh after its triangles got vertices of their own.
struct Split {
    /// For every vertex of the new mesh, the old vertex it copies.
    copies: Vec<usize>,
    /// Its texture place.
    places: Vec<[f32; 4]>,
    /// The new indices of each submesh that holds triangles.
    indices: Vec<(Id, Vec<u32>)>,
}

/// The submeshes whose faces can be unwrapped, with their triangles.
fn faces(mesh: Id, vertex_count: usize) -> Vec<(Id, Vec<[u32; 3]>)> {
    let submeshes = mesh_submeshes(mesh, 0);
    if submeshes == 0 {
        return Vec::new();
    }
    collections::array_items(submeshes)
        .into_iter()
        .filter(|&submesh| {
            matches!(
                submesh_geometry_type(submesh, 0),
                GEOMETRY_TYPE_TRIANGLES | GEOMETRY_TYPE_TRIANGLE_STRIPS | GEOMETRY_TYPE_QUADS
            )
        })
        .map(|submesh| {
            let mut triangles = read_submesh_triangles(submesh);
            triangles.retain(|triangle| triangle.iter().all(|&index| (index as usize) < vertex_count));
            (submesh, triangles)
        })
        .collect()
}

fn split(positions: &[[f32; 3]], faces: Vec<(Id, Vec<[u32; 3]>)>) -> Split {
    let flats: Vec<Flat> = faces
        .iter()
        .flat_map(|(_, triangles)| triangles)
        .map(|triangle| flatten(triangle.map(|index| positions[index as usize])))
        .collect();
    let (starts, scale) = pack(&flats);
    let mut laid = flats.iter().zip(&starts);
    // Every old vertex keeps its number; the first face that uses it takes it, later ones copy it.
    let mut copies: Vec<usize> = (0..positions.len()).collect();
    let mut places = vec![[0.0; 4]; positions.len()];
    let mut taken = vec![false; positions.len()];
    let mut indices = Vec::with_capacity(faces.len());
    for (submesh, triangles) in faces {
        let mut made = Vec::with_capacity(triangles.len() * 3);
        for (triangle, (flat, start)) in triangles.iter().zip(&mut laid) {
            for (corner, &old) in triangle.iter().enumerate() {
                let old = old as usize;
                let vertex = if taken[old] {
                    copies.push(old);
                    places.push([0.0; 4]);
                    copies.len() - 1
                } else {
                    taken[old] = true;
                    old
                };
                let place = [0, 1].map(|axis| (start[axis] + flat.corners[corner][axis]) * scale);
                places[vertex] = [place[0], place[1], 0.0, 0.0];
                made.push(vertex as u32);
            }
        }
        indices.push((submesh, made));
    }
    Split {
        copies,
        places,
        indices,
    }
}

/// Gives each vertex buffer one element for every vertex of the new mesh.
fn copy_vertices(mesh: Id, copies: &[usize]) {
    let descriptor = mesh_vertex_descriptor(mesh, 0);
    let layouts = collections::array_items(runtime::send(descriptor, "layouts", &[]));
    let allocator = mesh_allocator(mesh, 0);
    let made: Vec<Id> = collections::array_items(mesh_vertex_buffers(mesh, 0))
        .into_iter()
        .enumerate()
        .map(|(slot, buffer)| {
            let old = read_mesh_buffer_bytes(buffer);
            let stride = layouts
                .get(slot)
                .map_or(0, |&layout| runtime::send(layout, "stride", &[]));
            if stride == 0 {
                return allocate_mesh_buffer(allocator, &old, BUFFER_TYPE_VERTEX);
            }
            let mut bytes = vec![0u8; copies.len() * stride];
            for (element, &from) in bytes.chunks_exact_mut(stride).zip(copies) {
                let start = (from * stride).min(old.len());
                let found = &old[start..(start + stride).min(old.len())];
                element[..found.len()].copy_from_slice(found);
            }
            allocate_mesh_buffer(allocator, &bytes, BUFFER_TYPE_VERTEX)
        })
        .collect();
    let buffers = collections::array_from(&made);
    let mutable = runtime::send(buffers, "mutableCopy", &[]);
    property_set_object(mesh, "vertexBuffers", mutable);
    property_set(mesh, "vertexCount", copies.len() as u64);
    counted::release(mutable);
    counted::release(buffers);
    for buffer in made {
        counted::release(buffer);
    }
}

/// Puts a submesh's new triangle list in the place of its indices.
fn keep_indices(mesh: Id, submesh: Id, indices: &[u32]) {
    let short = indices.iter().all(|&index| index <= u32::from(u16::MAX));
    let index_type = if short {
        INDEX_BIT_DEPTH_UINT16
    } else {
        INDEX_BIT_DEPTH_UINT32
    };
    let bytes = encode_indices(indices, index_type);
    let buffer = allocate_mesh_buffer(mesh_allocator(mesh, 0), &bytes, BUFFER_TYPE_INDEX);
    property_set_object(submesh, "indexBuffer", buffer);
    counted::release(buffer);
    property_set(submesh, "indexCount", indices.len() as u64);
    property_set(submesh, "indexType", index_type as u64);
    property_set(submesh, "geometryType", GEOMETRY_TYPE_TRIANGLES as u64);
}

pub(super) extern "C" fn mesh_unwrap_texcoords(this: Id, _: Sel, name: Id) {
    let positions = read_mesh_positions(this);
    if positions.is_empty() {
        return;
    }
    let split = split(&positions, faces(this, positions.len()));
    if split.copies.len() > positions.len() {
        copy_vertices(this, &split.copies);
    }
    for (submesh, indices) in &split.indices {
        keep_indices(this, *submesh, indices);
    }
    write_dedicated_attribute(this, &string::get(name), VERTEX_FORMAT_FLOAT2, &split.places);
}
