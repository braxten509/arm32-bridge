//! The triangles of `SCNTube`: an outer wall, an inner wall, and a flat ring at each end.
//!
//! Used by `super::primitives` when a tube is made or its sizes change.
//!
//! Uses `super::{geometry, math, primitive_meshes}`.
//!
//! Main parts, in order: `build_tube_mesh`, and the flat ring.

use std::f32::consts::TAU;

use super::geometry::DecodedMesh;
use super::math::ScnVector3;
use super::primitive_meshes::MOST_SEGMENTS;

/// Builds a hollow cylindrical tube mesh with outer and inner walls.
pub fn build_tube_mesh(inner_radius: f32, outer_radius: f32, height: f32, segments: usize) -> DecodedMesh {
    let outer = outer_radius.max(0.002);
    let inner = inner_radius.clamp(0.001, outer - 0.0005);
    let half_y = height.max(0.001) * 0.5;
    let slices = segments.clamp(3, MOST_SEGMENTS);
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    for (radius, flip) in [(outer, false), (inner, true)] {
        let base = mesh.positions.len();
        for slice in 0..=slices {
            let fraction = slice as f32 / slices as f32;
            let (sine, cosine) = (fraction * TAU).sin_cos();
            let sign = if flip { -1.0 } else { 1.0 };
            let normal = ScnVector3 {
                x: cosine * sign,
                y: 0.0,
                z: sine * sign,
            };
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: half_y,
                z: sine * radius,
            });
            mesh.normals.push(normal);
            mesh.texcoords.push([fraction, 0.0]);
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: -half_y,
                z: sine * radius,
            });
            mesh.normals.push(normal);
            mesh.texcoords.push([fraction, 1.0]);
        }
        for slice in 0..slices {
            let ring = base + slice * 2;
            if flip {
                triangles.push([ring, ring + 1, ring + 2]);
                triangles.push([ring + 2, ring + 1, ring + 3]);
            } else {
                triangles.push([ring, ring + 2, ring + 1]);
                triangles.push([ring + 2, ring + 3, ring + 1]);
            }
        }
    }
    push_ring_cap(&mut mesh, &mut triangles, [inner, outer], half_y, 1.0, slices);
    push_ring_cap(&mut mesh, &mut triangles, [inner, outer], -half_y, -1.0, slices);
    mesh.element_triangles.push(triangles);
    mesh
}

/// Closes one end of a tube: a flat ring between the inner and outer radius.
fn push_ring_cap(
    mesh: &mut DecodedMesh,
    triangles: &mut Vec<[usize; 3]>,
    radii: [f32; 2],
    plane_y: f32,
    normal_y: f32,
    slices: usize,
) {
    let base = mesh.positions.len();
    for slice in 0..=slices {
        let fraction = slice as f32 / slices as f32;
        let (sine, cosine) = (fraction * TAU).sin_cos();
        for (rim, radius) in radii.into_iter().enumerate() {
            mesh.positions.push(ScnVector3 {
                x: cosine * radius,
                y: plane_y,
                z: sine * radius,
            });
            mesh.normals.push(ScnVector3 {
                x: 0.0,
                y: normal_y,
                z: 0.0,
            });
            mesh.texcoords.push([fraction, rim as f32]);
        }
    }
    for slice in 0..slices {
        let inner = base + slice * 2;
        let (outer, next_inner, next_outer) = (inner + 1, inner + 2, inner + 3);
        if normal_y > 0.0 {
            triangles.push([inner, next_outer, outer]);
            triangles.push([inner, next_inner, next_outer]);
        } else {
            triangles.push([inner, outer, next_outer]);
            triangles.push([inner, next_outer, next_inner]);
        }
    }
}
