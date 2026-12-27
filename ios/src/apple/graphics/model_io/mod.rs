//! Apple ModelIO framework: 3D assets, meshes, vertex layouts, materials, lights, cameras, textures, and voxels.
//!
//! Used by `crate::apple::register`, MetalKit (`MTKMesh`, `MTKSubmesh`, `MTKMeshBuffer`), GLKit
//! (`GLKMesh`), and `MTKTextureLoader`. Uses `crate::apple::core_data`, `crate::apple::graphics`,
//! `crate::apple::shared`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, ARM64 SIMD ABI vector and matrix helpers, shared
//! per-object storage and class helpers, C constant registration, and `register`.

#![allow(improper_ctypes_definitions)]

pub(crate) mod animated;
pub(crate) mod asset;
mod baking;
pub(crate) mod buffers;
pub(crate) mod formats;
pub(crate) mod lights_cameras;
pub(crate) mod materials;
pub(crate) mod mesh;
pub(crate) mod mesh_makers;
pub(crate) mod objects;
pub(crate) mod textures;
pub(crate) mod transforms;
pub(crate) mod voxels;

use std::arch::aarch64::{float32x2_t, float32x4_t, float64x2_t, int32x2_t, int32x4_t, uint32x2_t, uint32x4_t};

use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
pub(super) use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

pub(super) const MODEL_INSTANCE_SIZE: usize = 8;

/// Uniform type identifiers exported by ModelIO for 3D file formats.
const FORMAT_TYPE_SYMBOLS: [(&str, &str); 6] = [
    ("kUTType3dObject", "public.3d-content"),
    ("kUTTypeAlembic", "org.alembic.abc"),
    ("kUTTypePolygon", "public.polygon-file-format"),
    ("kUTTypeStereolithography", "public.standard-tesselated-geometry-format"),
    (
        "kUTTypeUniversalSceneDescription",
        "com.pixar.universal-scene-description",
    ),
    (
        "kUTTypeUniversalSceneDescriptionMobile",
        "com.pixar.universal-scene-description-mobile",
    ),
];

/// Standard ModelIO vertex attribute name constants.
const VERTEX_ATTRIBUTE_SYMBOLS: [(&str, &str); 15] = [
    ("MDLVertexAttributeAnisotropy", "anisotropy"),
    ("MDLVertexAttributeBinormal", "binormal"),
    ("MDLVertexAttributeBitangent", "bitangent"),
    ("MDLVertexAttributeColor", "color"),
    ("MDLVertexAttributeEdgeCrease", "edgeCrease"),
    ("MDLVertexAttributeJointIndices", "jointIndices"),
    ("MDLVertexAttributeJointWeights", "jointWeights"),
    ("MDLVertexAttributeNormal", "normal"),
    ("MDLVertexAttributeOcclusionValue", "occlusionValue"),
    ("MDLVertexAttributePosition", "position"),
    ("MDLVertexAttributeShadingBasisU", "shadingBasisU"),
    ("MDLVertexAttributeShadingBasisV", "shadingBasisV"),
    ("MDLVertexAttributeSubdivisionStencil", "subdivisionStencil"),
    ("MDLVertexAttributeTangent", "tangent"),
    ("MDLVertexAttributeTextureCoordinate", "textureCoordinate"),
];

/// Four-column single-precision matrix matching Apple's `matrix_float4x4` ARM64 HVA ABI.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Float4x4 {
    pub columns: [float32x4_t; 4],
}

/// Four-column double-precision matrix matching Apple's `matrix_double4x4` ABI (128 bytes).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Double4x4 {
    pub columns: [[f64; 4]; 4],
}

/// Double-precision 3- or 4-lane vector matching Apple's `simd_double3` and `simd_double4` ABI.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Double4 {
    pub halves: [float64x2_t; 2],
}

/// Axis-aligned bounding box matching Apple's `MDLAxisAlignedBoundingBox` (`maxBounds`, then `minBounds`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct BoundingBox {
    pub max_bounds: float32x4_t,
    pub min_bounds: float32x4_t,
}

/// Voxel index range matching Apple's `MDLVoxelIndexExtent` (`minimumExtent`, then `maximumExtent`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct VoxelExtent {
    pub minimum_extent: int32x4_t,
    pub maximum_extent: int32x4_t,
}

/// Registers every ModelIO constant, protocol, and Objective-C class.
pub fn register(registry: &mut Registry) {
    register_symbols(registry);
    register_protocols();
    buffers::register();
    objects::register();
    animated::register();
    transforms::register();
    textures::register();
    materials::register();
    lights_cameras::register();
    mesh::register();
    mesh_makers::register();
    asset::register();
    voxels::register();
}

/// Converts two floats into an ARM64 `vector_float2`.
pub(crate) fn to_float2(values: [f32; 2]) -> float32x2_t {
    unsafe { std::mem::transmute(values) }
}

/// Extracts two floats from an ARM64 `vector_float2`.
pub(crate) fn from_float2(vector: float32x2_t) -> [f32; 2] {
    unsafe { std::mem::transmute(vector) }
}

/// Converts three floats into an ARM64 `vector_float3` (stored in a 4-lane vector).
pub(crate) fn to_float3(values: [f32; 3]) -> float32x4_t {
    unsafe { std::mem::transmute([values[0], values[1], values[2], 0.0f32]) }
}

/// Extracts three floats from an ARM64 `vector_float3`.
pub(crate) fn from_float3(vector: float32x4_t) -> [f32; 3] {
    let lanes: [f32; 4] = unsafe { std::mem::transmute(vector) };
    [lanes[0], lanes[1], lanes[2]]
}

/// Converts four floats into an ARM64 `vector_float4` or `simd_quatf`.
pub(crate) fn to_float4(values: [f32; 4]) -> float32x4_t {
    unsafe { std::mem::transmute(values) }
}

/// Extracts four floats from an ARM64 `vector_float4` or `simd_quatf`.
pub(crate) fn from_float4(vector: float32x4_t) -> [f32; 4] {
    unsafe { std::mem::transmute(vector) }
}

/// Converts two doubles into an ARM64 `vector_double2`.
pub(crate) fn to_double2(values: [f64; 2]) -> float64x2_t {
    unsafe { std::mem::transmute(values) }
}

/// Extracts two doubles from an ARM64 `vector_double2`.
pub(crate) fn from_double2(vector: float64x2_t) -> [f64; 2] {
    unsafe { std::mem::transmute(vector) }
}

/// Converts four doubles into an ARM64 `Double4`.
pub(crate) fn to_double4(values: [f64; 4]) -> Double4 {
    Double4 {
        halves: [to_double2([values[0], values[1]]), to_double2([values[2], values[3]])],
    }
}

/// Extracts four doubles from an ARM64 `Double4`.
pub(crate) fn from_double4(vector: Double4) -> [f64; 4] {
    let first = from_double2(vector.halves[0]);
    let second = from_double2(vector.halves[1]);
    [first[0], first[1], second[0], second[1]]
}

/// Converts two signed 32-bit integers into an ARM64 `vector_int2`.
pub(crate) fn to_int2(values: [i32; 2]) -> int32x2_t {
    unsafe { std::mem::transmute(values) }
}

/// Extracts two signed 32-bit integers from an ARM64 `vector_int2`.
pub(crate) fn from_int2(vector: int32x2_t) -> [i32; 2] {
    unsafe { std::mem::transmute(vector) }
}

/// Converts two unsigned 32-bit integers into an ARM64 `vector_uint2`.
pub(crate) fn from_uint2(vector: uint32x2_t) -> [u32; 2] {
    unsafe { std::mem::transmute(vector) }
}

/// Extracts three unsigned 32-bit integers from an ARM64 `vector_uint3`.
pub(crate) fn from_uint3(vector: uint32x4_t) -> [u32; 3] {
    let lanes: [u32; 4] = unsafe { std::mem::transmute(vector) };
    [lanes[0], lanes[1], lanes[2]]
}

/// Converts four signed 32-bit integers into an ARM64 `vector_int4`.
pub(crate) fn to_int4(values: [i32; 4]) -> int32x4_t {
    unsafe { std::mem::transmute(values) }
}

/// Extracts four signed 32-bit integers from an ARM64 `vector_int4`.
pub(crate) fn from_int4(vector: int32x4_t) -> [i32; 4] {
    unsafe { std::mem::transmute(vector) }
}

/// Builds a column-major `Float4x4` from four float columns.
pub(crate) fn to_float4x4(columns: [[f32; 4]; 4]) -> Float4x4 {
    Float4x4 {
        columns: [
            to_float4(columns[0]),
            to_float4(columns[1]),
            to_float4(columns[2]),
            to_float4(columns[3]),
        ],
    }
}

/// Extracts four float columns from a `Float4x4`.
pub(crate) fn from_float4x4(matrix: Float4x4) -> [[f32; 4]; 4] {
    [
        from_float4(matrix.columns[0]),
        from_float4(matrix.columns[1]),
        from_float4(matrix.columns[2]),
        from_float4(matrix.columns[3]),
    ]
}

/// Column-major 4x4 identity matrix in `f64`.
pub(crate) const IDENTITY_DOUBLE4X4: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Converts a double 4x4 column-major matrix to single precision.
pub(crate) fn double4x4_to_float(columns: [[f64; 4]; 4]) -> [[f32; 4]; 4] {
    let mut output = [[0.0f32; 4]; 4];
    for column in 0..4 {
        for row in 0..4 {
            output[column][row] = columns[column][row] as f32;
        }
    }
    output
}

/// Converts a single-precision 4x4 column-major matrix to double precision.
pub(crate) fn float4x4_to_double(columns: [[f32; 4]; 4]) -> [[f64; 4]; 4] {
    let mut output = [[0.0f64; 4]; 4];
    for column in 0..4 {
        for row in 0..4 {
            output[column][row] = f64::from(columns[column][row]);
        }
    }
    output
}

/// Multiplies two column-major 4x4 matrices (`left * right`).
pub(crate) fn multiply_double4x4(left: [[f64; 4]; 4], right: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut product = [[0.0f64; 4]; 4];
    for column in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for inner in 0..4 {
                sum += left[inner][row] * right[column][inner];
            }
            product[column][row] = sum;
        }
    }
    product
}

/// Inverts a column-major 4x4 double matrix using Gauss-Jordan elimination; returns identity if singular.
pub(crate) fn invert_double4x4(matrix: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut augmented = [[0.0f64; 8]; 4];
    for column in 0..4 {
        for row in 0..4 {
            augmented[row][column] = matrix[column][row];
        }
        augmented[column][column + 4] = 1.0;
    }
    for pivot in 0..4 {
        let mut best_row = pivot;
        let mut best_value = augmented[pivot][pivot].abs();
        for (candidate, line) in augmented.iter().enumerate().skip(pivot + 1) {
            if line[pivot].abs() > best_value {
                best_value = line[pivot].abs();
                best_row = candidate;
            }
        }
        if best_value < 1e-12 {
            return IDENTITY_DOUBLE4X4;
        }
        augmented.swap(pivot, best_row);
        let divisor = augmented[pivot][pivot];
        for entry in &mut augmented[pivot] {
            *entry /= divisor;
        }
        let pivot_line = augmented[pivot];
        for (row, line) in augmented.iter_mut().enumerate() {
            if row == pivot {
                continue;
            }
            let factor = line[pivot];
            for (number, above) in line.iter_mut().zip(pivot_line) {
                *number -= factor * above;
            }
        }
    }
    let mut inverse = [[0.0f64; 4]; 4];
    for column in 0..4 {
        for row in 0..4 {
            inverse[column][row] = augmented[row][column + 4];
        }
    }
    inverse
}

/// Transforms a 3D point by a column-major 4x4 matrix.
pub(crate) fn transform_point(matrix: [[f64; 4]; 4], point: [f32; 3]) -> [f32; 3] {
    let x = f64::from(point[0]);
    let y = f64::from(point[1]);
    let z = f64::from(point[2]);
    let out_x = matrix[0][0] * x + matrix[1][0] * y + matrix[2][0] * z + matrix[3][0];
    let out_y = matrix[0][1] * x + matrix[1][1] * y + matrix[2][1] * z + matrix[3][1];
    let out_z = matrix[0][2] * x + matrix[1][2] * y + matrix[2][2] * z + matrix[3][2];
    let out_w = matrix[0][3] * x + matrix[1][3] * y + matrix[2][3] * z + matrix[3][3];
    if out_w.abs() > 1e-12 {
        [(out_x / out_w) as f32, (out_y / out_w) as f32, (out_z / out_w) as f32]
    } else {
        [out_x as f32, out_y as f32, out_z as f32]
    }
}

/// Builds an `MDLAxisAlignedBoundingBox` from min and max corners.
pub(crate) fn make_bounding_box(minimum: [f32; 3], maximum: [f32; 3]) -> BoundingBox {
    BoundingBox {
        max_bounds: to_float3(maximum),
        min_bounds: to_float3(minimum),
    }
}

/// The box of nothing, whose higher corner is below the lower one.
pub(crate) fn empty_bounding_box() -> BoundingBox {
    make_bounding_box([0.0; 3], [-1.0; 3])
}

/// Defines a reference-counted ModelIO Objective-C class and attaches its protocols.
pub(super) fn define_model_class(name: &str, parent: &str, protocols: &[&str]) -> Class {
    let class = define_class(name, parent, MODEL_INSTANCE_SIZE);
    type_ids::bind_counted_class(class);
    methods(class, &[("init", tracked_init as usize)]);
    let protocol_ids: Vec<usize> = protocols
        .iter()
        .map(|&protocol_name| register_empty_protocol(protocol_name))
        .collect();
    if !protocol_ids.is_empty() {
        runtime::add_protocols(class, &protocol_ids);
    }
    class
}

/// Allocates a tracked `+1` instance of a ModelIO class.
pub(super) fn alloc_model(class_name: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    object
}

/// Builds an autoreleased `NSError` with domain, code, and localized description.
pub(super) fn write_error(out_error: *mut Id, domain: &str, code: isize, description: &str) {
    if out_error.is_null() {
        return;
    }
    let key = string::make("NSLocalizedDescription");
    let value = string::make(description);
    let user_info = crate::apple::core_data::collections::dictionary_from(&[(key, value)]);
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::make(domain), code as usize, user_info],
    );
    unsafe { *out_error = error };
}

extern "C" fn tracked_init(this: Id, _: Sel) -> Id {
    if this != 0 && !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    this
}

fn register_symbols(registry: &mut Registry) {
    for (symbol, text) in FORMAT_TYPE_SYMBOLS.into_iter().chain(VERTEX_ATTRIBUTE_SYMBOLS) {
        if registry.get(symbol).is_none() {
            registry.data(symbol, leak(string::make(text)));
        }
    }
}

fn register_protocols() {
    for name in [
        "MDLNamed",
        "MDLComponent",
        "MDLObjectContainerComponent",
        "MDLTransformComponent",
        "MDLTransformOp",
        "MDLMeshBuffer",
        "MDLMeshBufferAllocator",
        "MDLMeshBufferZone",
        "MDLAssetResolver",
        "MDLJointAnimation",
        "MDLLightProbeIrradianceDataSource",
    ] {
        register_empty_protocol(name);
    }
}
