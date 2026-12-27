//! Procedural primitive geometry generators and subdivision for `MDLMesh`.
//!
//! Used by `super::register` to install box, sphere, ellipsoid, hemisphere, cylinder, cone, capsule, plane,
//! icosahedron, and Loop-subdivided mesh initializers and class factories on `MDLMesh`. Uses `super::{mesh,
//! from_float2, from_float3, from_uint2, from_uint3}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, parametric mesh builders (box, plane, sphere/ellipsoid,
//! cylinder/cone/capsule, icosahedron, subdivision), and Objective-C factory/initializer wrappers.

use std::arch::aarch64::{float32x2_t, float32x4_t, uint32x2_t, uint32x4_t};
use std::collections::HashMap;
use std::f32::consts::PI;

use super::mesh::{
    build_standard_mesh, read_mesh_attribute_vec4, read_mesh_positions, read_submesh_triangles, GEOMETRY_TYPE_TRIANGLES,
};
use super::{from_float2, from_float3, from_uint2, from_uint3};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod shapes;
use shapes::*;
mod initializers;
use initializers::*;

/// Installs all procedural primitive factories and initializers onto `MDLMesh`.
pub(super) fn register() {
    let mesh = runtime::class_named("MDLMesh");
    class_methods(
        mesh,
        &[
            (
                "newBoxWithDimensions:segments:geometryType:inwardNormals:allocator:",
                new_box as usize,
            ),
            ("newPlaneWithDimensions:segments:geometryType:allocator:", new_plane as usize),
            (
                "newEllipsoidWithRadii:radialSegments:verticalSegments:geometryType:inwardNormals:hemisphere:allocator:",
                new_ellipsoid as usize,
            ),
            (
                "newCylinderWithHeight:radii:radialSegments:verticalSegments:geometryType:inwardNormals:allocator:",
                new_cylinder as usize,
            ),
            (
                "newEllipticalConeWithHeight:radii:radialSegments:verticalSegments:geometryType:inwardNormals:allocator:",
                new_cone as usize,
            ),
            (
                "newCapsuleWithHeight:radii:radialSegments:verticalSegments:hemisphereSegments:geometryType:inwardNormals:allocator:",
                new_capsule as usize,
            ),
            ("newIcosahedronWithRadius:inwardNormals:allocator:", new_icosahedron as usize),
            (
                "newIcosahedronWithRadius:inwardNormals:geometryType:allocator:",
                new_icosahedron_typed as usize,
            ),
            ("newSubdividedMesh:submeshIndex:subdivisionLevels:", new_subdivided as usize),
        ],
    );
    methods(
        mesh,
        &[
            (
                "initBoxWithExtent:segments:inwardNormals:geometryType:allocator:",
                init_box as usize,
            ),
            (
                "initPlaneWithExtent:segments:geometryType:allocator:",
                init_plane as usize,
            ),
            (
                "initSphereWithExtent:segments:inwardNormals:geometryType:allocator:",
                init_sphere as usize,
            ),
            (
                "initHemisphereWithExtent:segments:inwardNormals:cap:geometryType:allocator:",
                init_hemisphere as usize,
            ),
            (
                "initCylinderWithExtent:segments:inwardNormals:topCap:bottomCap:geometryType:allocator:",
                init_cylinder as usize,
            ),
            (
                "initConeWithExtent:segments:inwardNormals:cap:geometryType:allocator:",
                init_cone as usize,
            ),
            (
                "initCapsuleWithExtent:cylinderSegments:hemisphereSegments:inwardNormals:geometryType:allocator:",
                init_capsule as usize,
            ),
            (
                "initIcosahedronWithExtent:inwardNormals:geometryType:allocator:",
                init_icosahedron as usize,
            ),
            (
                "initMeshBySubdividingMesh:submeshIndex:subdivisionLevels:allocator:",
                init_subdivided as usize,
            ),
        ],
    );
}

struct BuiltGeometry {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    texcoords: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

impl BuiltGeometry {
    fn flip_if_inward(&mut self, inward: bool) {
        if !inward {
            return;
        }
        for normal in &mut self.normals {
            normal[0] = -normal[0];
            normal[1] = -normal[1];
            normal[2] = -normal[2];
        }
        for triangle in self.indices.chunks_exact_mut(3) {
            triangle.swap(1, 2);
        }
    }

    fn into_mesh(self, geometry_type: isize, allocator: Id) -> Id {
        build_standard_mesh(
            &self.positions,
            &self.normals,
            &self.texcoords,
            &self.indices,
            geometry_type,
            0,
            allocator,
        )
    }

    fn install_into(self, target: Id, geometry_type: isize, allocator: Id) -> Id {
        let built = self.into_mesh(geometry_type, allocator);
        let buffers = runtime::send(built, "vertexBuffers", &[]);
        let descriptor = runtime::send(built, "vertexDescriptor", &[]);
        let submeshes = runtime::send(built, "submeshes", &[]);
        let count = runtime::send(built, "vertexCount", &[]);
        let result = runtime::send(
            target,
            "initWithVertexBuffers:vertexCount:descriptor:submeshes:",
            &[buffers, count, descriptor, submeshes],
        );
        counted::release(built);
        result
    }
}
