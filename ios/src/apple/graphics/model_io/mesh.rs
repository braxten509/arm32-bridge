//! ModelIO meshes, submeshes, submesh topology, normals, tangents, UV unwrapping, and baking helpers.
//!
//! Used by `super::{mesh_makers, formats, asset, voxels, objects}`, MetalKit (`MTKMesh`, `MTKSubmesh`),
//! and GLKit (`GLKMesh`, `GLKSubmesh`). Uses `super::{buffers, alloc_model, define_model_class,
//! empty_bounding_box, make_bounding_box, BoundingBox}`, `crate::apple::core_data`,
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: geometry and index type constants, `register`, public mesh data helpers
//! (bounds, reading/writing vertex streams, index decoding), `MDLSubmesh`/`MDLSubmeshTopology`,
//! and `MDLMesh` methods (attributes, normals, tangents, vertex uniqueness, subdivision, baking).

use std::arch::aarch64::int32x2_t;

use super::buffers::{
    allocate_mesh_buffer, make_vertex_attribute, make_vertex_attribute_data, make_vertex_descriptor,
    make_vertex_layout, pack_vertex_element, read_mesh_buffer_bytes, unpack_vertex_element, vertex_format_bytes,
    BUFFER_TYPE_INDEX, BUFFER_TYPE_VERTEX, VERTEX_FORMAT_FLOAT2, VERTEX_FORMAT_FLOAT3, VERTEX_FORMAT_FLOAT4,
    VERTEX_FORMAT_INVALID,
};
use super::{alloc_model, define_model_class, empty_bounding_box, from_int2, make_bounding_box, BoundingBox};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Id, Sel};

mod reading;
pub(crate) use reading::{
    build_standard_mesh, build_submesh_u32, decode_submesh_indices, mesh_local_bounds, read_mesh_attribute_vec4,
    read_mesh_positions, read_submesh_triangles,
};
mod submeshes;
use submeshes::*;
mod methods;
pub(crate) use methods::mesh_submeshes;
use methods::*;
mod surface_work;
use surface_work::*;
mod unwrap;
use unwrap::mesh_unwrap_texcoords;

/// `MDLIndexBitDepth` values matching Apple's public headers.
pub(crate) const INDEX_BIT_DEPTH_UINT8: usize = 8;
pub(crate) const INDEX_BIT_DEPTH_UINT16: usize = 16;
pub(crate) const INDEX_BIT_DEPTH_UINT32: usize = 32;

/// `MDLGeometryType` values matching Apple's public headers.
pub(crate) const GEOMETRY_TYPE_POINTS: isize = 0;
pub(crate) const GEOMETRY_TYPE_LINES: isize = 1;
pub(crate) const GEOMETRY_TYPE_TRIANGLES: isize = 2;
pub(crate) const GEOMETRY_TYPE_TRIANGLE_STRIPS: isize = 3;
pub(crate) const GEOMETRY_TYPE_QUADS: isize = 4;

/// Registers `MDLSubmeshTopology`, `MDLSubmesh`, and core `MDLMesh` methods.
pub(super) fn register() {
    let topology = define_model_class("MDLSubmeshTopology", "NSObject", &[]);
    methods(
        topology,
        &[
            ("initWithSubmesh:", topology_init as usize),
            ("faceTopology", topology_face_topology as usize),
            ("setFaceTopology:", topology_set_face_topology as usize),
            ("faceCount", topology_face_count as usize),
            ("setFaceCount:", topology_set_face_count as usize),
            ("vertexCreaseIndices", topology_vertex_crease_indices as usize),
            ("setVertexCreaseIndices:", topology_set_vertex_crease_indices as usize),
            ("vertexCreases", topology_vertex_creases as usize),
            ("setVertexCreases:", topology_set_vertex_creases as usize),
            ("vertexCreaseCount", topology_vertex_crease_count as usize),
            ("setVertexCreaseCount:", topology_set_vertex_crease_count as usize),
            ("edgeCreaseIndices", topology_edge_crease_indices as usize),
            ("setEdgeCreaseIndices:", topology_set_edge_crease_indices as usize),
            ("edgeCreases", topology_edge_creases as usize),
            ("setEdgeCreases:", topology_set_edge_creases as usize),
            ("edgeCreaseCount", topology_edge_crease_count as usize),
            ("setEdgeCreaseCount:", topology_set_edge_crease_count as usize),
            ("holes", topology_holes as usize),
            ("setHoles:", topology_set_holes as usize),
            ("holeCount", topology_hole_count as usize),
            ("setHoleCount:", topology_set_hole_count as usize),
        ],
    );

    let submesh = define_model_class("MDLSubmesh", "NSObject", &["MDLNamed"]);
    methods(
        submesh,
        &[
            (
                "initWithName:indexBuffer:indexCount:indexType:geometryType:material:",
                submesh_init_named as usize,
            ),
            (
                "initWithIndexBuffer:indexCount:indexType:geometryType:material:",
                submesh_init as usize,
            ),
            (
                "initWithName:indexBuffer:indexCount:indexType:geometryType:material:topology:",
                submesh_init_full as usize,
            ),
            (
                "initWithMDLSubmesh:indexType:geometryType:",
                submesh_init_convert as usize,
            ),
            ("indexBuffer", submesh_index_buffer as usize),
            ("indexBufferAsIndexType:", submesh_index_buffer_as as usize),
            ("indexCount", submesh_index_count as usize),
            ("indexType", submesh_index_type as usize),
            ("geometryType", submesh_geometry_type as usize),
            ("material", submesh_material as usize),
            ("setMaterial:", submesh_set_material as usize),
            ("topology", submesh_topology as usize),
            ("setTopology:", submesh_set_topology as usize),
            ("name", submesh_name as usize),
            ("setName:", submesh_set_name as usize),
        ],
    );

    let mesh = define_model_class("MDLMesh", "MDLObject", &[]);
    methods(
        mesh,
        &[
            ("initWithBufferAllocator:", mesh_init_allocator as usize),
            (
                "initWithVertexBuffer:vertexCount:descriptor:submeshes:",
                mesh_init_single_buffer as usize,
            ),
            (
                "initWithVertexBuffers:vertexCount:descriptor:submeshes:",
                mesh_init_buffers as usize,
            ),
            ("vertexBuffers", mesh_vertex_buffers as usize),
            ("setVertexBuffers:", mesh_set_vertex_buffers as usize),
            ("vertexDescriptor", mesh_vertex_descriptor as usize),
            ("setVertexDescriptor:", mesh_set_vertex_descriptor as usize),
            ("vertexCount", mesh_vertex_count as usize),
            ("setVertexCount:", mesh_set_vertex_count as usize),
            ("submeshes", mesh_submeshes as usize),
            ("setSubmeshes:", mesh_set_submeshes as usize),
            ("allocator", mesh_allocator as usize),
            ("boundingBox", gives_vectors!(mesh_bounding_box)),
            ("vertexAttributeDataForAttributeNamed:", mesh_attribute_data as usize),
            ("vertexAttributeDataForAttributeNamed:asFormat:", mesh_attribute_data_format as usize),
            ("addAttributeWithName:format:", mesh_add_attribute as usize),
            ("addAttributeWithName:format:type:data:stride:", mesh_add_attribute_data as usize),
            ("addAttributeWithName:format:type:data:stride:time:", mesh_add_attribute_data_time as usize),
            ("replaceAttributeNamed:withData:", mesh_replace_attribute as usize),
            ("updateAttributeNamed:withData:", mesh_replace_attribute as usize),
            ("removeAttributeNamed:", mesh_remove_attribute as usize),
            ("addNormalsWithAttributeNamed:creaseThreshold:", mesh_add_normals as usize),
            (
                "addTangentBasisForTextureCoordinateAttributeNamed:normalAttributeNamed:tangentAttributeNamed:",
                mesh_add_tangent_basis_normal as usize,
            ),
            (
                "addTangentBasisForTextureCoordinateAttributeNamed:tangentAttributeNamed:bitangentAttributeNamed:",
                mesh_add_tangent_basis_bitangent as usize,
            ),
            (
                "addOrthTanBasisForTextureCoordinateAttributeNamed:normalAttributeNamed:tangentAttributeNamed:",
                mesh_add_tangent_basis_normal as usize,
            ),
            ("flipTextureCoordinatesInAttributeNamed:", mesh_flip_texcoords as usize),
            ("addUnwrappedTextureCoordinatesForAttributeNamed:", mesh_unwrap_texcoords as usize),
            ("makeVerticesUnique", mesh_make_unique as usize),
            ("makeVerticesUniqueAndReturnError:", mesh_make_unique_error as usize),
            (
                "generateAmbientOcclusionTextureWithSize:raysPerSample:attenuationFactor:objectsToConsider:vertexAttributeNamed:materialPropertyNamed:",
                mesh_generate_ao_texture_size as usize,
            ),
            (
                "generateAmbientOcclusionTextureWithQuality:attenuationFactor:objectsToConsider:vertexAttributeNamed:materialPropertyNamed:",
                mesh_generate_ao_texture_quality as usize,
            ),
            (
                "generateAmbientOcclusionVertexColorsWithRaysPerSample:attenuationFactor:objectsToConsider:vertexAttributeNamed:",
                mesh_generate_ao_vertex_rays as usize,
            ),
            (
                "generateAmbientOcclusionVertexColorsWithQuality:attenuationFactor:objectsToConsider:vertexAttributeNamed:",
                mesh_generate_ao_vertex_quality as usize,
            ),
            (
                "generateLightMapTextureWithTextureSize:lightsToConsider:objectsToConsider:vertexAttributeNamed:materialPropertyNamed:",
                mesh_generate_lightmap_size as usize,
            ),
            (
                "generateLightMapTextureWithQuality:lightsToConsider:objectsToConsider:vertexAttributeNamed:materialPropertyNamed:",
                mesh_generate_lightmap_quality as usize,
            ),
            (
                "generateLightMapVertexColorsWithLightsToConsider:objectsToConsider:vertexAttributeNamed:",
                mesh_generate_lightmap_vertices as usize,
            ),
        ],
    );
}

define_property!(
    topology_face_topology,
    topology_set_face_topology,
    "faceTopology",
    id,
    0
);
define_property!(
    topology_vertex_crease_indices,
    topology_set_vertex_crease_indices,
    "vertexCreaseIndices",
    id,
    0
);
define_property!(
    topology_vertex_creases,
    topology_set_vertex_creases,
    "vertexCreases",
    id,
    0
);
define_property!(
    topology_edge_crease_indices,
    topology_set_edge_crease_indices,
    "edgeCreaseIndices",
    id,
    0
);
define_property!(topology_edge_creases, topology_set_edge_creases, "edgeCreases", id, 0);
define_property!(topology_holes, topology_set_holes, "holes", id, 0);

define_property!(submesh_material, submesh_set_material, "material", id, 0);
define_property!(submesh_topology, submesh_set_topology, "topology", id, 0);
define_property!(submesh_name, submesh_set_name, "name", copy, 0);
