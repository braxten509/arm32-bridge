//! `SCNGeometrySource`, `SCNGeometryElement`, semantic string constants, and buffer decoding.
//!
//! Used by `super::geometry` to register attribute source and index element classes, build sources
//! and elements from procedural meshes, and decode arbitrary binary vertex/index layouts into
//! floating-point vertices and triangle/line/point lists.
//!
//! Uses `super::math`, `crate::apple::core_data::{data, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: primitive-type and semantic constants, `GeometrySourceState`,
//! `GeometryElementState`, and `DecodedMesh` types, public registration/builder/decoder helpers,
//! and Objective-C methods for `SCNGeometrySource` and `SCNGeometryElement`.

use std::collections::HashMap;
use std::sync::Mutex;

use super::math::{vector3_cross, vector3_length, vector3_normalize, vector3_sub, ScnVector3, VECTOR3_ZERO};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;
const MAX_COMPONENT_BYTES: usize = 8;
/// Most vertices read from a plain C array, far above any real mesh.
const MAX_ARRAY_VERTICES: usize = 1 << 24;

/// `SCNGeometryPrimitiveTypeTriangles`.
pub const PRIMITIVE_TRIANGLES: isize = 0;
/// `SCNGeometryPrimitiveTypeTriangleStrip`.
pub const PRIMITIVE_TRIANGLE_STRIP: isize = 1;
/// `SCNGeometryPrimitiveTypeLine`.
pub const PRIMITIVE_LINE: isize = 2;
/// `SCNGeometryPrimitiveTypePoint`.
pub const PRIMITIVE_POINT: isize = 3;
/// `SCNGeometryPrimitiveTypePolygon`.
pub const PRIMITIVE_POLYGON: isize = 4;

pub const SEMANTIC_VERTEX: &str = "kGeometrySourceSemanticVertex";
pub const SEMANTIC_NORMAL: &str = "kGeometrySourceSemanticNormal";
pub const SEMANTIC_COLOR: &str = "kGeometrySourceSemanticColor";
pub const SEMANTIC_TEXCOORD: &str = "kGeometrySourceSemanticTexcoord";
pub const SEMANTIC_TANGENT: &str = "kGeometrySourceSemanticTangent";
pub const SEMANTIC_VERTEX_CREASE: &str = "kGeometrySourceSemanticVertexCrease";
pub const SEMANTIC_EDGE_CREASE: &str = "kGeometrySourceSemanticEdgeCrease";
pub const SEMANTIC_BONE_WEIGHTS: &str = "kGeometrySourceSemanticBoneWeights";
pub const SEMANTIC_BONE_INDICES: &str = "kGeometrySourceSemanticBoneIndices";

static SOURCE_TABLE: Mutex<Option<HashMap<Id, GeometrySourceState>>> = Mutex::new(None);
static ELEMENT_TABLE: Mutex<Option<HashMap<Id, GeometryElementState>>> = Mutex::new(None);

/// Raw attribute buffer description stored for an `SCNGeometrySource`.
#[derive(Clone)]
pub struct GeometrySourceState {
    pub data_object: Id,
    pub bytes: Vec<u8>,
    pub semantic: String,
    pub semantic_object: Id,
    pub vector_count: isize,
    pub float_components: bool,
    pub components_per_vector: isize,
    pub bytes_per_component: isize,
    pub data_offset: isize,
    pub data_stride: isize,
}

/// Raw index buffer description stored for an `SCNGeometryElement`.
#[derive(Clone)]
pub struct GeometryElementState {
    pub data_object: Id,
    pub bytes: Vec<u8>,
    pub primitive_type: isize,
    pub primitive_count: isize,
    pub bytes_per_index: isize,
}

/// Complete vertex and index data for a geometry ready for rasterization or ray testing.
#[derive(Clone, Default)]
pub struct DecodedMesh {
    pub positions: Vec<ScnVector3>,
    pub normals: Vec<ScnVector3>,
    pub texcoords: Vec<[f32; 2]>,
    /// The second set of spots in pictures; empty when there is only one.
    pub second_texcoords: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub element_triangles: Vec<Vec<[usize; 3]>>,
    pub element_lines: Vec<Vec<[usize; 2]>>,
    pub element_points: Vec<Vec<usize>>,
}

impl DecodedMesh {
    /// Whether its corners say where they face, as those of mere lines may not.
    pub(super) fn faces_somewhere(&self) -> bool {
        self.normals.iter().any(|normal| *normal != VECTOR3_ZERO)
    }

    /// A corner's spots in pictures of the first and then of the second set, which is the first when missing.
    pub(super) fn spots(&self, corner: usize) -> [f32; 4] {
        let first = self.texcoords.get(corner).copied().unwrap_or_default();
        let second = self.second_texcoords.get(corner).copied().unwrap_or(first);
        [first[0], first[1], second[0], second[1]]
    }
}

/// Registers `SCNGeometrySource`, `SCNGeometryElement`, and all semantic string constants.
pub(super) fn register(registry: &mut Registry) {
    let semantics = [
        ("SCNGeometrySourceSemanticVertex", SEMANTIC_VERTEX),
        ("SCNGeometrySourceSemanticNormal", SEMANTIC_NORMAL),
        ("SCNGeometrySourceSemanticColor", SEMANTIC_COLOR),
        ("SCNGeometrySourceSemanticTexcoord", SEMANTIC_TEXCOORD),
        ("SCNGeometrySourceSemanticTangent", SEMANTIC_TANGENT),
        ("SCNGeometrySourceSemanticVertexCrease", SEMANTIC_VERTEX_CREASE),
        ("SCNGeometrySourceSemanticEdgeCrease", SEMANTIC_EDGE_CREASE),
        ("SCNGeometrySourceSemanticBoneWeights", SEMANTIC_BONE_WEIGHTS),
        ("SCNGeometrySourceSemanticBoneIndices", SEMANTIC_BONE_INDICES),
    ];
    for (symbol, value) in semantics {
        registry.data(symbol, leak(string::make(value)));
    }

    let source_class = define_class("SCNGeometrySource", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        source_class,
        &[
            (
                "geometrySourceWithData:semantic:vectorCount:floatComponents:componentsPerVector:bytesPerComponent:dataOffset:dataStride:",
                source_with_data as usize,
            ),
            ("geometrySourceWithVertices:count:", source_with_vertices as usize),
            ("geometrySourceWithNormals:count:", source_with_normals as usize),
            (
                "geometrySourceWithTextureCoordinates:count:",
                source_with_texcoords as usize,
            ),
        ],
    );
    methods(
        source_class,
        &[
            ("data", source_data as usize),
            ("semantic", source_semantic as usize),
            ("vectorCount", source_vector_count as usize),
            ("usesFloatComponents", source_uses_float_components as usize),
            ("componentsPerVector", source_components_per_vector as usize),
            ("bytesPerComponent", source_bytes_per_component as usize),
            ("dataOffset", source_data_offset as usize),
            ("dataStride", source_data_stride as usize),
        ],
    );

    let element_class = define_class("SCNGeometryElement", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        element_class,
        &[(
            "geometryElementWithData:primitiveType:primitiveCount:bytesPerIndex:",
            element_with_data as usize,
        )],
    );
    methods(
        element_class,
        &[
            ("data", element_data as usize),
            ("primitiveType", element_primitive_type as usize),
            ("primitiveCount", element_primitive_count as usize),
            ("bytesPerIndex", element_bytes_per_index as usize),
        ],
    );
}

/// Allocates a new `SCNGeometrySource` instance from raw bytes and descriptor fields.
#[allow(clippy::too_many_arguments)]
pub fn build_source(
    bytes: Vec<u8>,
    semantic: &str,
    vector_count: isize,
    float_components: bool,
    components_per_vector: isize,
    bytes_per_component: isize,
    data_offset: isize,
    data_stride: isize,
) -> Id {
    let data_object = data::make(&bytes);
    let semantic_object = string::make(semantic);
    let object = runtime::alloc_instance(runtime::class_named("SCNGeometrySource"));
    let stride = if data_stride <= 0 {
        components_per_vector.saturating_mul(bytes_per_component)
    } else {
        data_stride
    };
    let state = GeometrySourceState {
        data_object,
        bytes,
        semantic: semantic.to_string(),
        semantic_object,
        vector_count: vector_count.max(0),
        float_components,
        components_per_vector: components_per_vector.max(1),
        bytes_per_component: bytes_per_component.max(1),
        data_offset: data_offset.max(0),
        data_stride: stride.max(1),
    };
    SOURCE_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    object
}

/// Allocates a new `SCNGeometryElement` instance from raw index bytes and primitive metadata.
pub fn build_element(bytes: Vec<u8>, primitive_type: isize, primitive_count: isize, bytes_per_index: isize) -> Id {
    let data_object = data::make(&bytes);
    let object = runtime::alloc_instance(runtime::class_named("SCNGeometryElement"));
    let state = GeometryElementState {
        data_object,
        bytes,
        primitive_type,
        primitive_count: primitive_count.max(0),
        bytes_per_index: bytes_per_index.max(1),
    };
    ELEMENT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    object
}

/// Returns a cloned snapshot of an `SCNGeometrySource`, if tracked.
pub fn source_snapshot(source: Id) -> Option<GeometrySourceState> {
    SOURCE_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&source).cloned())
}

/// Decodes a list of `SCNGeometrySource` and `SCNGeometryElement` handles into a `DecodedMesh`.
pub fn decode_sources_and_elements(sources: &[Id], elements: &[Id]) -> DecodedMesh {
    let mut mesh = DecodedMesh::default();
    for &source_id in sources {
        let Some(source) = source_snapshot(source_id) else {
            continue;
        };
        let vectors = decode_source_vectors(&source);
        match source.semantic.as_str() {
            SEMANTIC_VERTEX | "Vertex" => {
                mesh.positions = vectors
                    .into_iter()
                    .map(|entry| ScnVector3 {
                        x: entry[0],
                        y: entry[1],
                        z: entry[2],
                    })
                    .collect();
            }
            SEMANTIC_NORMAL | "Normal" => {
                mesh.normals = vectors
                    .into_iter()
                    .map(|entry| {
                        vector3_normalize(ScnVector3 {
                            x: entry[0],
                            y: entry[1],
                            z: entry[2],
                        })
                    })
                    .collect();
            }
            SEMANTIC_TEXCOORD | "Texcoord" => {
                let spots = vectors.into_iter().map(|entry| [entry[0], entry[1]]).collect();
                if mesh.texcoords.is_empty() {
                    mesh.texcoords = spots;
                } else if mesh.second_texcoords.is_empty() {
                    mesh.second_texcoords = spots;
                }
            }
            SEMANTIC_COLOR | "Color" => {
                mesh.colors = vectors;
            }
            _ => {}
        }
    }
    let vertex_count = mesh.positions.len();
    for &element_id in elements {
        let Some(element) = element_snapshot(element_id) else {
            continue;
        };
        let mut triangles = Vec::new();
        let mut lines = Vec::new();
        let mut points = Vec::new();
        let width = element.bytes_per_index.clamp(1, 4) as usize;
        let has_data = !element.bytes.is_empty();
        // The game's count is not trusted past what its index data (or vertex list) can hold.
        let slots = if has_data {
            element.bytes.len() / width
        } else {
            vertex_count
        };
        let count = (element.primitive_count.max(0) as usize).min(slots);
        let index_at = |slot: usize| -> Option<usize> {
            let index = if has_data {
                read_index(&element.bytes, slot, width)?
            } else {
                slot
            };
            (index < vertex_count).then_some(index)
        };
        match element.primitive_type {
            PRIMITIVE_TRIANGLES => {
                for i in 0..count.min(slots / 3) {
                    if let (Some(first), Some(second), Some(third)) =
                        (index_at(i * 3), index_at(i * 3 + 1), index_at(i * 3 + 2))
                    {
                        triangles.push([first, second, third]);
                    }
                }
            }
            PRIMITIVE_TRIANGLE_STRIP => {
                for i in 0..count.min(slots.saturating_sub(2)) {
                    if let (Some(first), Some(second), Some(third)) = (index_at(i), index_at(i + 1), index_at(i + 2)) {
                        if i % 2 == 0 {
                            triangles.push([first, second, third]);
                        } else {
                            triangles.push([second, first, third]);
                        }
                    }
                }
            }
            PRIMITIVE_LINE => {
                for i in 0..count.min(slots / 2) {
                    if let (Some(first), Some(second)) = (index_at(i * 2), index_at(i * 2 + 1)) {
                        lines.push([first, second]);
                    }
                }
            }
            PRIMITIVE_POINT => {
                for i in 0..count {
                    if let Some(first) = index_at(i) {
                        points.push(first);
                    }
                }
            }
            PRIMITIVE_POLYGON => {
                let mut cursor = count;
                for polygon in 0..count {
                    let Some(sides) = read_index(&element.bytes, polygon, width) else {
                        break;
                    };
                    if sides > slots.saturating_sub(cursor) {
                        break;
                    }
                    if sides >= 3 {
                        if let Some(anchor) = index_at(cursor) {
                            for fan in 1..sides - 1 {
                                if let (Some(second), Some(third)) =
                                    (index_at(cursor + fan), index_at(cursor + fan + 1))
                                {
                                    triangles.push([anchor, second, third]);
                                }
                            }
                        }
                    }
                    cursor += sides;
                }
            }
            _ => {}
        }
        mesh.element_triangles.push(triangles);
        mesh.element_lines.push(lines);
        mesh.element_points.push(points);
    }
    if mesh.element_triangles.is_empty()
        && mesh.element_lines.is_empty()
        && mesh.element_points.is_empty()
        && vertex_count >= 3
    {
        let mut fallback = Vec::new();
        for i in 0..(vertex_count / 3) {
            fallback.push([i * 3, i * 3 + 1, i * 3 + 2]);
        }
        mesh.element_triangles.push(fallback);
    }
    if mesh.normals.len() != vertex_count {
        let all_triangles: Vec<[usize; 3]> = mesh.element_triangles.iter().flatten().copied().collect();
        mesh.normals = if all_triangles.is_empty() {
            // Lines and dots face nowhere unless they say so.
            vec![VECTOR3_ZERO; vertex_count]
        } else {
            compute_vertex_normals(&mesh.positions, &all_triangles)
        };
    }
    if mesh.texcoords.len() != vertex_count {
        mesh.texcoords = vec![[0.0, 0.0]; vertex_count];
    }
    mesh
}

fn compute_vertex_normals(positions: &[ScnVector3], triangles: &[[usize; 3]]) -> Vec<ScnVector3> {
    let mut accum = vec![VECTOR3_ZERO; positions.len()];
    for &[first, second, third] in triangles {
        if first >= positions.len() || second >= positions.len() || third >= positions.len() {
            continue;
        }
        let edge_one = vector3_sub(positions[second], positions[first]);
        let edge_two = vector3_sub(positions[third], positions[first]);
        let face_normal = vector3_cross(edge_one, edge_two);
        for index in [first, second, third] {
            accum[index].x += face_normal.x;
            accum[index].y += face_normal.y;
            accum[index].z += face_normal.z;
        }
    }
    accum
        .into_iter()
        .map(|normal| {
            let unit = vector3_normalize(normal);
            if vector3_length(unit) > 0.0 {
                unit
            } else {
                ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
            }
        })
        .collect()
}

fn element_snapshot(element: Id) -> Option<GeometryElementState> {
    ELEMENT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&element).cloned())
}

fn read_component_f32(bytes: &[u8], offset: usize, float_components: bool, bytes_per_component: usize) -> f32 {
    if offset + bytes_per_component > bytes.len() {
        return 0.0;
    }
    let slice = &bytes[offset..offset + bytes_per_component];
    match (float_components, bytes_per_component) {
        (true, 4) => f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]),
        (true, 8) => f64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]) as f32,
        (false, 1) => slice[0] as f32 / 255.0,
        (false, 2) => u16::from_le_bytes([slice[0], slice[1]]) as f32 / 65535.0,
        (false, 4) => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as f32,
        _ => 0.0,
    }
}

pub(super) fn decode_source_vectors(source: &GeometrySourceState) -> Vec<[f32; 4]> {
    let components = source.components_per_vector.clamp(1, 4) as usize;
    let width = (source.bytes_per_component.max(1) as usize).min(MAX_COMPONENT_BYTES);
    let offset_base = source.data_offset.max(0) as usize;
    let stride = source.data_stride.max((components * width) as isize) as usize;
    // Only the vectors that lie wholly inside the data, whatever count the game gave.
    let held = source
        .bytes
        .len()
        .checked_sub(offset_base)
        .and_then(|room| room.checked_sub(components * width))
        .map_or(0, |room| room / stride + 1);
    let count = (source.vector_count.max(0) as usize).min(held);
    let mut vectors = Vec::with_capacity(count);
    for i in 0..count {
        let mut entry = [0.0f32, 0.0, 0.0, 1.0];
        let start = offset_base + i * stride;
        for (component, slot) in entry.iter_mut().enumerate().take(components) {
            *slot = read_component_f32(&source.bytes, start + component * width, source.float_components, width);
        }
        vectors.push(entry);
    }
    vectors
}

fn read_index(bytes: &[u8], position: usize, bytes_per_index: usize) -> Option<usize> {
    let offset = position * bytes_per_index;
    if offset + bytes_per_index > bytes.len() {
        return None;
    }
    let slice = &bytes[offset..offset + bytes_per_index];
    Some(match bytes_per_index {
        1 => slice[0] as usize,
        2 => u16::from_le_bytes([slice[0], slice[1]]) as usize,
        4 => u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize,
        _ => return None,
    })
}

extern "C" fn source_with_data(
    _: Class,
    _: Sel,
    data_object: Id,
    semantic: Id,
    vector_count: isize,
    float_components: u8,
    components_per_vector: isize,
    bytes_per_component: isize,
    data_offset: isize,
    data_stride: isize,
) -> Id {
    let bytes = data::bytes(data_object);
    let semantic_text = if semantic == 0 {
        SEMANTIC_VERTEX.to_string()
    } else {
        string::get(semantic)
    };
    let created = build_source(
        bytes,
        &semantic_text,
        vector_count,
        float_components != 0,
        components_per_vector,
        bytes_per_component,
        data_offset,
        data_stride,
    );
    counted::autorelease(created)
}

extern "C" fn source_with_vertices(_: Class, _: Sel, vertices: *const ScnVector3, count: isize) -> Id {
    let safe_count = (count.max(0) as usize).min(MAX_ARRAY_VERTICES);
    let mut bytes = Vec::with_capacity(safe_count * 12);
    if !vertices.is_null() && safe_count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(vertices, safe_count) };
        for vertex in slice {
            bytes.extend_from_slice(&vertex.x.to_le_bytes());
            bytes.extend_from_slice(&vertex.y.to_le_bytes());
            bytes.extend_from_slice(&vertex.z.to_le_bytes());
        }
    }
    counted::autorelease(build_source(bytes, SEMANTIC_VERTEX, count, true, 3, 4, 0, 12))
}

extern "C" fn source_with_normals(_: Class, _: Sel, normals: *const ScnVector3, count: isize) -> Id {
    let safe_count = (count.max(0) as usize).min(MAX_ARRAY_VERTICES);
    let mut bytes = Vec::with_capacity(safe_count * 12);
    if !normals.is_null() && safe_count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(normals, safe_count) };
        for normal in slice {
            bytes.extend_from_slice(&normal.x.to_le_bytes());
            bytes.extend_from_slice(&normal.y.to_le_bytes());
            bytes.extend_from_slice(&normal.z.to_le_bytes());
        }
    }
    counted::autorelease(build_source(bytes, SEMANTIC_NORMAL, count, true, 3, 4, 0, 12))
}

extern "C" fn source_with_texcoords(_: Class, _: Sel, coords: *const Point, count: isize) -> Id {
    let safe_count = (count.max(0) as usize).min(MAX_ARRAY_VERTICES);
    let mut bytes = Vec::with_capacity(safe_count * 8);
    if !coords.is_null() && safe_count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(coords, safe_count) };
        for coord in slice {
            bytes.extend_from_slice(&(coord.x as f32).to_le_bytes());
            bytes.extend_from_slice(&(coord.y as f32).to_le_bytes());
        }
    }
    counted::autorelease(build_source(bytes, SEMANTIC_TEXCOORD, count, true, 2, 4, 0, 8))
}

extern "C" fn source_data(this: Id, _: Sel) -> Id {
    source_snapshot(this).map_or(0, |state| state.data_object)
}
extern "C" fn source_semantic(this: Id, _: Sel) -> Id {
    source_snapshot(this).map_or(0, |state| state.semantic_object)
}
extern "C" fn source_vector_count(this: Id, _: Sel) -> isize {
    source_snapshot(this).map_or(0, |state| state.vector_count)
}
extern "C" fn source_uses_float_components(this: Id, _: Sel) -> bool {
    source_snapshot(this).is_some_and(|state| state.float_components)
}
extern "C" fn source_components_per_vector(this: Id, _: Sel) -> isize {
    source_snapshot(this).map_or(0, |state| state.components_per_vector)
}
extern "C" fn source_bytes_per_component(this: Id, _: Sel) -> isize {
    source_snapshot(this).map_or(0, |state| state.bytes_per_component)
}
extern "C" fn source_data_offset(this: Id, _: Sel) -> isize {
    source_snapshot(this).map_or(0, |state| state.data_offset)
}
extern "C" fn source_data_stride(this: Id, _: Sel) -> isize {
    source_snapshot(this).map_or(0, |state| state.data_stride)
}

extern "C" fn element_with_data(
    _: Class,
    _: Sel,
    data_object: Id,
    primitive_type: isize,
    primitive_count: isize,
    bytes_per_index: isize,
) -> Id {
    let bytes = data::bytes(data_object);
    counted::autorelease(build_element(bytes, primitive_type, primitive_count, bytes_per_index))
}

extern "C" fn element_data(this: Id, _: Sel) -> Id {
    element_snapshot(this).map_or(0, |state| state.data_object)
}
extern "C" fn element_primitive_type(this: Id, _: Sel) -> isize {
    element_snapshot(this).map_or(PRIMITIVE_TRIANGLES, |state| state.primitive_type)
}
extern "C" fn element_primitive_count(this: Id, _: Sel) -> isize {
    element_snapshot(this).map_or(0, |state| state.primitive_count)
}
extern "C" fn element_bytes_per_index(this: Id, _: Sel) -> isize {
    element_snapshot(this).map_or(4, |state| state.bytes_per_index)
}
