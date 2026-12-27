//! PHASE 3D scene hierarchy: `PHASEObject`, `PHASEListener`, `PHASESource`, `PHASEOccluder`, and shapes.
//!
//! Used by `super::{spatial, mod}` to maintain parent-child object
//! trees with real 4x4 column-major transforms (`simd_float4x4`) and compute world-space positions
//! and orientations for stereo spatial audio rendering.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Float3` and `Matrix4` math types, transform store, `register`, public
//! world-transform helper, and Objective-C scene/shape methods.

// NEON vector types travel in vector registers here, which is what Apple's SIMD types do.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;
use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::vector_groups::{ask_vectors, gives_vectors};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const ERROR_DOMAIN: &str = "com.apple.coreaudio.phase";
/// `PHASEErrorInvalidObject`.
const INVALID_OBJECT: isize = 1_346_913_634;

/// The properties of a shape that hold its mesh's box: the low corner, then the high one.
pub(super) const BOUND_NAMES: [&str; 6] = ["lowX", "lowY", "lowZ", "highX", "highY", "highZ"];

/// `simd_float4x4` as it travels: a column in each of four vector registers.
#[repr(C)]
#[derive(Clone, Copy)]
struct SimdMatrix([float32x4_t; 4]);

fn vector(numbers: [f32; 4]) -> float32x4_t {
    // SAFETY: a vector register holds four floats in the same order.
    unsafe { std::mem::transmute(numbers) }
}

fn numbers(vector: float32x4_t) -> [f32; 4] {
    // SAFETY: as above.
    unsafe { std::mem::transmute(vector) }
}

/// `simd_float4x4` column-major 4x4 matrix ABI layout.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub(super) struct Matrix4 {
    pub(super) columns: [[f32; 4]; 4],
}

impl Matrix4 {
    pub(super) const IDENTITY: Self = Self {
        columns: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    pub(super) fn multiply(self, other: Self) -> Self {
        let columns = other.columns.map(|weights| {
            std::array::from_fn(|row| {
                self.columns[0][row] * weights[0]
                    + self.columns[1][row] * weights[1]
                    + self.columns[2][row] * weights[2]
                    + self.columns[3][row] * weights[3]
            })
        });
        Self { columns }
    }

    pub(super) fn translation(self) -> [f32; 3] {
        [self.columns[3][0], self.columns[3][1], self.columns[3][2]]
    }

    /// Where the transform puts a point.
    pub(super) fn apply(self, point: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|row| {
            (0..3).map(|col| self.columns[col][row] * point[col]).sum::<f32>() + self.columns[3][row]
        })
    }

    /// The transform that undoes this one; the identity for one that flattens space.
    pub(super) fn inverse(self) -> Self {
        let column = |index: usize| {
            let [x, y, z, _] = self.columns[index];
            [x, y, z]
        };
        let cross = |first: [f32; 3], second: [f32; 3]| {
            [
                first[1] * second[2] - first[2] * second[1],
                first[2] * second[0] - first[0] * second[2],
                first[0] * second[1] - first[1] * second[0],
            ]
        };
        let (first, second, third) = (column(0), column(1), column(2));
        let rows = [cross(second, third), cross(third, first), cross(first, second)];
        let determinant: f32 = first.iter().zip(rows[0]).map(|(a, b)| a * b).sum();
        if determinant.abs() < 1e-12 {
            return Self::IDENTITY;
        }
        let mut result = Self::IDENTITY;
        for (row, values) in rows.iter().enumerate() {
            for (column, value) in result.columns.iter_mut().zip(values) {
                column[row] = value / determinant;
            }
        }
        let back = result.apply(self.translation());
        result.columns[3] = [-back[0], -back[1], -back[2], 1.0];
        result
    }
}

static TRANSFORMS: Mutex<Option<HashMap<Id, Matrix4>>> = Mutex::new(None);

/// Registers `PHASEObject`, `PHASEListener`, `PHASESource`, `PHASEOccluder`, `PHASEShape`, and `PHASEShapeElement`.
pub(super) fn register() {
    let object = define_class("PHASEObject", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        object,
        &[
            ("right", axis_right as usize),
            ("up", axis_up as usize),
            ("forward", axis_forward as usize),
        ],
    );
    methods(
        object,
        &[
            ("initWithEngine:", object_init_engine as usize),
            ("addChild:error:", object_add_child as usize),
            ("removeChild:", object_remove_child as usize),
            ("removeChildren", object_remove_children as usize),
            ("parent", object_parent as usize),
            ("children", object_children as usize),
            ("transform", gives_vectors!(object_transform)),
            ("setTransform:", object_set_transform as usize),
            ("worldTransform", gives_vectors!(object_world_transform)),
            ("setWorldTransform:", object_set_world_transform as usize),
        ],
    );

    let listener = define_class("PHASEListener", "PHASEObject", OBJECT_INSTANCE_SIZE);
    methods(
        listener,
        &[
            ("initWithEngine:", listener_init_engine as usize),
            ("gain", listener_gain as usize),
            ("setGain:", listener_set_gain as usize),
            ("automaticHeadTrackingFlags", listener_head_tracking as usize),
            ("setAutomaticHeadTrackingFlags:", listener_set_head_tracking as usize),
        ],
    );

    let shape_element = define_class("PHASEShapeElement", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        shape_element,
        &[
            ("material", shape_element_material as usize),
            ("setMaterial:", shape_element_set_material as usize),
        ],
    );

    let shape = define_class("PHASEShape", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        shape,
        &[
            ("initWithEngine:mesh:", shape_init_mesh as usize),
            ("initWithEngine:mesh:materials:", shape_init_mesh_materials as usize),
            ("elements", shape_elements as usize),
        ],
    );

    let source = define_class("PHASESource", "PHASEObject", OBJECT_INSTANCE_SIZE);
    methods(
        source,
        &[
            ("initWithEngine:", source_init_engine as usize),
            ("initWithEngine:shapes:", source_init_shapes as usize),
            ("gain", source_gain as usize),
            ("setGain:", source_set_gain as usize),
            ("shapes", source_shapes as usize),
        ],
    );

    let occluder = define_class("PHASEOccluder", "PHASEObject", OBJECT_INSTANCE_SIZE);
    methods(
        occluder,
        &[
            ("initWithEngine:shapes:", occluder_init_shapes as usize),
            ("shapes", source_shapes as usize),
        ],
    );
}

/// Computes the world-space transform of `object` by walking its parent chain.
pub(super) fn world_transform_of(object: Id) -> Matrix4 {
    if object == 0 {
        return Matrix4::IDENTITY;
    }
    let mut chain = Vec::new();
    let mut current = object;
    let mut depth = 0usize;
    while current != 0 && depth < 32 {
        chain.push(local_transform_of(current));
        current = property_get(current, "parent").unwrap_or(0) as Id;
        depth += 1;
    }
    let mut total = Matrix4::IDENTITY;
    for matrix in chain.into_iter().rev() {
        total = total.multiply(matrix);
    }
    total
}

fn local_transform_of(object: Id) -> Matrix4 {
    TRANSFORMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object).copied())
        .unwrap_or(Matrix4::IDENTITY)
}

fn store_transform(object: Id, matrix: Matrix4) {
    TRANSFORMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, matrix);
    if !counted::is_tracked(object) {
        counted::track(object, |gone| {
            TRANSFORMS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&gone));
        });
    }
}

extern "C" fn listener_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn listener_set_gain(this: Id, _: Sel, value: f64) {
    property_set(this, "gain", value.clamp(0.0, 1.0).to_bits());
}
extern "C" fn listener_head_tracking(this: Id, _: Sel) -> usize {
    property_get(this, "automaticHeadTrackingFlags").unwrap_or(0) as usize
}

extern "C" fn listener_set_head_tracking(this: Id, _: Sel, value: usize) {
    property_set(this, "automaticHeadTrackingFlags", value as u64);
}
define_property!(shape_element_material, shape_element_set_material, "material", id, 0);
extern "C" fn source_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn source_set_gain(this: Id, _: Sel, value: f64) {
    property_set(this, "gain", value.clamp(0.0, 1.0).to_bits());
}

extern "C" fn axis_right(_: Class, _: Sel) -> float32x4_t {
    vector([1.0, 0.0, 0.0, 0.0])
}

extern "C" fn axis_up(_: Class, _: Sel) -> float32x4_t {
    vector([0.0, 1.0, 0.0, 0.0])
}

extern "C" fn axis_forward(_: Class, _: Sel) -> float32x4_t {
    vector([0.0, 0.0, -1.0, 0.0])
}

extern "C" fn object_init_engine(this: Id, _: Sel, engine: Id) -> Id {
    property_set(this, "engine", engine as u64);
    store_transform(this, Matrix4::IDENTITY);
    this
}

extern "C" fn object_add_child(this: Id, _: Sel, child: Id, error_out: *mut Id) -> bool {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    if child == 0 || child == this || property_get(child, "parent").unwrap_or(0) != 0 {
        if !error_out.is_null() {
            let failure = extras::error(ERROR_DOMAIN, INVALID_OBJECT, "Object cannot be added as a child.");
            unsafe { *error_out = counted::autorelease(failure) };
        }
        return false;
    }
    let mut children = collections::array_items(property_get(this, "children").unwrap_or(0) as Id);
    children.push(child);
    let stored = collections::array_from(&children);
    property_set_object(this, "children", stored);
    counted::release(stored);
    property_set(child, "parent", this as u64);
    true
}

extern "C" fn object_remove_child(this: Id, _: Sel, child: Id) {
    if child == 0 {
        return;
    }
    let mut children = collections::array_items(property_get(this, "children").unwrap_or(0) as Id);
    children.retain(|&candidate| candidate != child);
    let stored = collections::array_from(&children);
    property_set_object(this, "children", stored);
    counted::release(stored);
    if property_get(child, "parent").unwrap_or(0) as Id == this {
        property_set(child, "parent", 0);
    }
}

extern "C" fn object_remove_children(this: Id, _: Sel) {
    let children = collections::array_items(property_get(this, "children").unwrap_or(0) as Id);
    for child in children {
        if property_get(child, "parent").unwrap_or(0) as Id == this {
            property_set(child, "parent", 0);
        }
    }
    let empty = collections::array_from(&[]);
    property_set_object(this, "children", empty);
    counted::release(empty);
}

extern "C" fn object_parent(this: Id, _: Sel) -> Id {
    property_get(this, "parent").unwrap_or(0) as Id
}

extern "C" fn object_children(this: Id, _: Sel) -> Id {
    let items = collections::array_items(property_get(this, "children").unwrap_or(0) as Id);
    collections::array_autoreleased(&items)
}

fn outgoing(matrix: Matrix4) -> SimdMatrix {
    SimdMatrix(matrix.columns.map(vector))
}

fn incoming(columns: [float32x4_t; 4]) -> Matrix4 {
    Matrix4 {
        columns: columns.map(numbers),
    }
}

extern "C" fn object_transform(this: Id, _: Sel) -> SimdMatrix {
    outgoing(local_transform_of(this))
}

extern "C" fn object_set_transform(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    store_transform(this, incoming([first, second, third, fourth]));
}

extern "C" fn object_world_transform(this: Id, _: Sel) -> SimdMatrix {
    outgoing(world_transform_of(this))
}

extern "C" fn object_set_world_transform(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    // The stored transform is the one inside the parent.
    let parent = world_transform_of(property_get(this, "parent").unwrap_or(0) as Id);
    store_transform(
        this,
        parent.inverse().multiply(incoming([first, second, third, fourth])),
    );
}

extern "C" fn listener_init_engine(this: Id, selector: Sel, engine: Id) -> Id {
    object_init_engine(this, selector, engine);
    property_set(this, "gain", 1.0f64.to_bits());
    this
}

extern "C" fn shape_init_mesh(this: Id, selector: Sel, engine: Id, mesh: Id) -> Id {
    shape_init_mesh_materials(this, selector, engine, mesh, 0)
}

extern "C" fn shape_init_mesh_materials(this: Id, _: Sel, engine: Id, mesh: Id, materials: Id) -> Id {
    property_set(this, "engine", engine as u64);
    property_set_object(this, "mesh", mesh);
    keep_bounds(this, mesh);
    let material_items = collections::array_items(materials);
    let elements: Vec<Id> = if material_items.is_empty() {
        vec![runtime::alloc_instance(runtime::class_named("PHASEShapeElement"))]
    } else {
        material_items
            .into_iter()
            .map(|material| {
                let element = runtime::alloc_instance(runtime::class_named("PHASEShapeElement"));
                property_set_object(element, "material", material);
                element
            })
            .collect()
    };
    let stored = collections::array_from(&elements);
    for element in elements {
        counted::release(element);
    }
    property_set_object(this, "elements", stored);
    counted::release(stored);
    this
}

/// Keeps the box around a mesh that can say it, for occlusion; without one a unit box stands in.
fn keep_bounds(shape: Id, mesh: Id) {
    let selector = runtime::sel("boundingBox");
    let Some(implementation) = runtime::imp_for(mesh, selector) else {
        return;
    };
    // SAFETY: `boundingBox` of a mesh takes nothing and returns the two corners, the higher one first.
    let [high, low, ..] = unsafe { ask_vectors(implementation, mesh, selector, 0.0) }.map(numbers);
    for (index, value) in low[..3].iter().chain(&high[..3]).enumerate() {
        property_set(shape, BOUND_NAMES[index], f64::from(*value).to_bits());
    }
}

extern "C" fn shape_elements(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "elements").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn source_init_engine(this: Id, selector: Sel, engine: Id) -> Id {
    object_init_engine(this, selector, engine);
    property_set(this, "gain", 1.0f64.to_bits());
    this
}

extern "C" fn source_init_shapes(this: Id, selector: Sel, engine: Id, shapes: Id) -> Id {
    source_init_engine(this, selector, engine);
    let stored = collections::array_from(&collections::array_items(shapes));
    property_set_object(this, "shapes", stored);
    counted::release(stored);
    this
}

extern "C" fn occluder_init_shapes(this: Id, selector: Sel, engine: Id, shapes: Id) -> Id {
    object_init_engine(this, selector, engine);
    let stored = collections::array_from(&collections::array_items(shapes));
    property_set_object(this, "shapes", stored);
    counted::release(stored);
    this
}

extern "C" fn source_shapes(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "shapes").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}
