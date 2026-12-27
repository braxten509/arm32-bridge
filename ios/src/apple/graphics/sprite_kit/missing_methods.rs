//! Remaining SpriteKit methods: warp grids, SIMD uniforms, custom fields, and reach actions.
//!
//! Used by `super::register`. Adds `SKAction` warp/reach factories, `SKFieldNode` custom and
//! velocity fields, `SKRange` initializer, `SKUniform` SIMD vector/matrix initializers and
//! getters, `SKView.preferredFrameRate`, and `SKWarpGeometryGrid` vertex accessors.
//!
//! Uses `crate::apple::graphics::geometry`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: SIMD value structs and state tables, `register`, `SKUniform` SIMD
//! methods, `SKWarpGeometryGrid` methods, and `SKAction` / `SKFieldNode` / `SKRange` / `SKView`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FloatTwo {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FloatThree {
    x: f32,
    y: f32,
    z: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FloatFour {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MatrixTwo {
    columns: [[f32; 2]; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MatrixThree {
    columns: [[f32; 4]; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MatrixFour {
    columns: [[f32; 4]; 4],
}

fn uniform_matrices() -> &'static Mutex<HashMap<Id, [f32; 16]>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, [f32; 16]>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_uniform_matrix(object: Id) {
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
}

/// Registers missing SpriteKit methods across actions, fields, ranges, uniforms, views, and warps.
pub(super) fn register() {
    runtime::on_object_finished(forget_uniform_matrix);
    let action = runtime::class_named("SKAction");
    if action != 0 {
        class_methods(
            action,
            &[
                ("animateWithWarps:times:", action_warps as usize),
                ("animateWithWarps:times:restore:", action_warps_restore as usize),
                ("reachTo:rootNode:velocity:", action_reach_point as usize),
                ("reachToNode:rootNode:velocity:", action_reach_node as usize),
            ],
        );
    }

    let field = runtime::class_named("SKFieldNode");
    if field != 0 {
        class_methods(
            field,
            &[
                ("customFieldWithEvaluationBlock:", field_custom as usize),
                ("velocityFieldWithTexture:", field_velocity_texture as usize),
            ],
        );
    }

    let range = runtime::class_named("SKRange");
    if range != 0 {
        methods(range, &[("initWithLowerLimit:upperLimit:", range_init as usize)]);
    }

    let uniform = runtime::class_named("SKUniform");
    if uniform != 0 {
        class_methods(
            uniform,
            &[
                ("uniformWithName:floatMatrix2:", uniform_with_matrix2 as usize),
                ("uniformWithName:floatMatrix3:", uniform_with_matrix3 as usize),
                ("uniformWithName:floatMatrix4:", uniform_with_matrix4 as usize),
            ],
        );
        methods(
            uniform,
            &[
                ("initWithName:floatVector2:", uniform_init_vector2 as usize),
                ("initWithName:floatVector3:", uniform_init_vector3 as usize),
                ("initWithName:floatVector4:", uniform_init_vector4 as usize),
                ("initWithName:floatMatrix2:", uniform_init_matrix2 as usize),
                ("initWithName:floatMatrix3:", uniform_init_matrix3 as usize),
                ("initWithName:floatMatrix4:", uniform_init_matrix4 as usize),
                ("floatMatrix2Value", uniform_matrix2_value as usize),
                ("setFloatMatrix2Value:", uniform_set_matrix2 as usize),
                ("floatMatrix3Value", uniform_matrix3_value as usize),
                ("setFloatMatrix3Value:", uniform_set_matrix3 as usize),
                ("floatMatrix4Value", uniform_matrix4_value as usize),
                ("setFloatMatrix4Value:", uniform_set_matrix4 as usize),
            ],
        );
    }

    let view = runtime::class_named("SKView");
    if view != 0 {
        methods(
            view,
            &[
                ("preferredFrameRate", view_frame_rate as usize),
                ("setPreferredFrameRate:", view_set_frame_rate as usize),
            ],
        );
    }

    let grid = runtime::class_named("SKWarpGeometryGrid");
    if grid != 0 {
        methods(
            grid,
            &[
                (
                    "initWithColumns:rows:sourcePositions:destPositions:",
                    grid_init as usize,
                ),
                ("sourcePositionAtIndex:", grid_source_at as usize),
                ("destPositionAtIndex:", grid_destination_at as usize),
                ("gridByReplacingSourcePositions:", grid_replacing_sources as usize),
                ("gridByReplacingDestPositions:", grid_replacing_destinations as usize),
            ],
        );
    }
}

extern "C" fn action_warps(_class: Class, _: Sel, warps: Id, times: Id) -> Id {
    super::warp_and_reach::make_animate_warps(warps, times, false)
}

extern "C" fn action_warps_restore(_class: Class, _: Sel, warps: Id, times: Id, restore: bool) -> Id {
    super::warp_and_reach::make_animate_warps(warps, times, restore)
}

extern "C" fn action_reach_point(_class: Class, _: Sel, point: Point, root: Id, velocity: f64) -> Id {
    super::warp_and_reach::make_reach(super::warp_and_reach::ReachTarget::Point(point), root, 0.0, velocity)
}

extern "C" fn action_reach_node(_class: Class, _: Sel, node: Id, root: Id, velocity: f64) -> Id {
    let target = super::warp_and_reach::ReachTarget::Node(super::bridge::RetainedObject::keep(node));
    super::warp_and_reach::make_reach(target, root, 0.0, velocity)
}

extern "C" fn field_custom(class: Class, _: Sel, block: usize) -> Id {
    counted::autorelease(super::physics_fields::make_custom_field(class, block))
}

extern "C" fn field_velocity_texture(class: Class, _: Sel, texture: Id) -> Id {
    counted::autorelease(super::physics_fields::make_velocity_texture_field(class, texture))
}

extern "C" fn range_init(this: Id, _: Sel, lower: f64, upper: f64) -> Id {
    property_set(this, "lowerLimit", lower.to_bits());
    property_set(this, "upperLimit", upper.to_bits());
    this
}

extern "C" fn uniform_init_vector2(this: Id, _: Sel, name: Id, vector: FloatTwo) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            initialized,
            [
                vector.x, vector.y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
        );
    initialized
}

extern "C" fn uniform_init_vector3(this: Id, _: Sel, name: Id, vector: FloatThree) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            initialized,
            [
                vector.x, vector.y, vector.z, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
        );
    initialized
}

extern "C" fn uniform_init_vector4(this: Id, _: Sel, name: Id, vector: FloatFour) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            initialized,
            [
                vector.x, vector.y, vector.z, vector.w, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
        );
    initialized
}

extern "C" fn uniform_init_matrix2(this: Id, _: Sel, name: Id, matrix: MatrixTwo) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_set_matrix2(initialized, 0, matrix);
    initialized
}

extern "C" fn uniform_init_matrix3(this: Id, _: Sel, name: Id, matrix: MatrixThree) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_set_matrix3(initialized, 0, matrix);
    initialized
}

extern "C" fn uniform_init_matrix4(this: Id, _: Sel, name: Id, matrix: MatrixFour) -> Id {
    let initialized = runtime::send(this, "initWithName:", &[name]);
    uniform_set_matrix4(initialized, 0, matrix);
    initialized
}

extern "C" fn uniform_with_matrix2(class: Class, _: Sel, name: Id, matrix: MatrixTwo) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(uniform_init_matrix2(instance, 0, name, matrix))
}

extern "C" fn uniform_with_matrix3(class: Class, _: Sel, name: Id, matrix: MatrixThree) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(uniform_init_matrix3(instance, 0, name, matrix))
}

extern "C" fn uniform_with_matrix4(class: Class, _: Sel, name: Id, matrix: MatrixFour) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(uniform_init_matrix4(instance, 0, name, matrix))
}

extern "C" fn uniform_set_matrix2(this: Id, _: Sel, matrix: MatrixTwo) {
    let mut flat = [0.0f32; 16];
    flat[0] = matrix.columns[0][0];
    flat[1] = matrix.columns[0][1];
    flat[2] = matrix.columns[1][0];
    flat[3] = matrix.columns[1][1];
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, flat);
}

extern "C" fn uniform_matrix2_value(this: Id, _: Sel) -> MatrixTwo {
    let flat = uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .copied()
        .unwrap_or([
            1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ]);
    MatrixTwo {
        columns: [[flat[0], flat[1]], [flat[2], flat[3]]],
    }
}

extern "C" fn uniform_set_matrix3(this: Id, _: Sel, matrix: MatrixThree) {
    let mut flat = [0.0f32; 16];
    for column in 0..3 {
        for row in 0..3 {
            flat[column * 4 + row] = matrix.columns[column][row];
        }
    }
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, flat);
}

extern "C" fn uniform_matrix3_value(this: Id, _: Sel) -> MatrixThree {
    let flat = uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .copied()
        .unwrap_or([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
    MatrixThree {
        columns: [
            [flat[0], flat[1], flat[2], 0.0],
            [flat[4], flat[5], flat[6], 0.0],
            [flat[8], flat[9], flat[10], 0.0],
        ],
    }
}

extern "C" fn uniform_set_matrix4(this: Id, _: Sel, matrix: MatrixFour) {
    let mut flat = [0.0f32; 16];
    for column in 0..4 {
        for row in 0..4 {
            flat[column * 4 + row] = matrix.columns[column][row];
        }
    }
    uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, flat);
}

extern "C" fn uniform_matrix4_value(this: Id, _: Sel) -> MatrixFour {
    let flat = uniform_matrices()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .copied()
        .unwrap_or([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
    MatrixFour {
        columns: [
            [flat[0], flat[1], flat[2], flat[3]],
            [flat[4], flat[5], flat[6], flat[7]],
            [flat[8], flat[9], flat[10], flat[11]],
            [flat[12], flat[13], flat[14], flat[15]],
        ],
    }
}

extern "C" fn view_frame_rate(this: Id, _: Sel) -> f32 {
    property_get(this, "skPreferredFrameRate").map_or(60.0, |raw| f32::from_bits(raw as u32))
}

extern "C" fn view_set_frame_rate(this: Id, _: Sel, rate: f32) {
    property_set(this, "skPreferredFrameRate", rate.to_bits() as u64);
}

extern "C" fn grid_init(
    this: Id,
    _: Sel,
    columns: isize,
    rows: isize,
    source_positions: *const FloatTwo,
    destination_positions: *const FloatTwo,
) -> Id {
    let defaults = super::warp_and_reach::default_grid_vertices(columns, rows);
    let count = defaults.len();
    let sources = if source_positions.is_null() {
        defaults.clone()
    } else {
        unsafe { std::slice::from_raw_parts(source_positions as *const [f32; 2], count).to_vec() }
    };
    let destinations = if destination_positions.is_null() {
        defaults
    } else {
        unsafe { std::slice::from_raw_parts(destination_positions as *const [f32; 2], count).to_vec() }
    };
    super::warp_and_reach::store_warp_grid(this, columns, rows, sources, destinations);
    this
}

extern "C" fn grid_source_at(this: Id, _: Sel, index: isize) -> FloatTwo {
    if index < 0 {
        return FloatTwo::default();
    }
    super::warp_and_reach::read_warp_grid(this)
        .and_then(|state| state.sources.get(index as usize).copied())
        .map(|[x, y]| FloatTwo { x, y })
        .unwrap_or_default()
}

extern "C" fn grid_destination_at(this: Id, _: Sel, index: isize) -> FloatTwo {
    if index < 0 {
        return FloatTwo::default();
    }
    super::warp_and_reach::read_warp_grid(this)
        .and_then(|state| state.destinations.get(index as usize).copied())
        .map(|[x, y]| FloatTwo { x, y })
        .unwrap_or_default()
}

extern "C" fn grid_replacing_sources(this: Id, _: Sel, positions: *const FloatTwo) -> Id {
    let existing = super::warp_and_reach::read_warp_grid(this).unwrap_or_default();
    let count = existing.sources.len();
    let sources = if positions.is_null() {
        existing.sources
    } else {
        unsafe { std::slice::from_raw_parts(positions as *const [f32; 2], count).to_vec() }
    };
    let instance = runtime::alloc_instance(runtime::class_named("SKWarpGeometryGrid"));
    super::warp_and_reach::store_warp_grid(
        instance,
        existing.columns,
        existing.rows,
        sources,
        existing.destinations,
    );
    counted::autorelease(instance)
}

extern "C" fn grid_replacing_destinations(this: Id, _: Sel, positions: *const FloatTwo) -> Id {
    let existing = super::warp_and_reach::read_warp_grid(this).unwrap_or_default();
    let count = existing.destinations.len();
    let destinations = if positions.is_null() {
        existing.destinations
    } else {
        unsafe { std::slice::from_raw_parts(positions as *const [f32; 2], count).to_vec() }
    };
    let instance = runtime::alloc_instance(runtime::class_named("SKWarpGeometryGrid"));
    super::warp_and_reach::store_warp_grid(
        instance,
        existing.columns,
        existing.rows,
        existing.sources,
        destinations,
    );
    counted::autorelease(instance)
}
