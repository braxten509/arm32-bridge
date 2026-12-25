//! `SCNNode` Objective-C transform, attachment, visibility, bounds, and action method handlers.
//!
//! Used by `super::node` (`register`) to attach Objective-C class and instance methods onto
//! `SCNNode`. Keeps transform, position, rotation, orientation, Euler angles, scale, pivot, and
//! `lookAt:` mutually consistent via `super::node` state storage.
//!
//! Uses `super::actions`, `super::math`, `super::node`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: look-at epsilon constant, `register_methods`, property macros, and
//! Objective-C method implementations.

use super::action_runner;
use super::math::{
    matrix4_decompose, matrix4_invert, matrix4_multiply, matrix4_transpose, quaternion_from_axis_angle,
    quaternion_from_matrix4, quaternion_to_axis_angle, vector3_cross, vector3_length, vector3_normalize, vector3_scale,
    vector3_sub, ScnBoundingBox, ScnBoundingSphere, ScnMatrix4, ScnVector3, ScnVector4, VECTOR3_ZERO,
};
use super::node::{
    forget_node, node_bounding_ball, node_euler, node_local_bounds, node_local_matrix, node_set_euler, node_set_hidden,
    node_set_opacity, node_set_orientation, node_set_position, node_set_scale, node_set_world_position,
    node_world_matrix, with_node, with_node_mut,
};
use super::node_animations::{changing, presentation_of};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const LOOK_AT_EPSILON: f32 = 1e-6;

/// Registers `SCNNode` constructors and transform, attachment, bounds, and action methods.
pub(super) fn register_methods(node_class: Class) {
    class_methods(
        node_class,
        &[
            ("node", node_create as usize),
            ("nodeWithGeometry:", node_with_geometry as usize),
        ],
    );
    methods(
        node_class,
        &[
            ("transform", node_transform as usize),
            ("setTransform:", node_set_transform as usize),
            ("position", node_position as usize),
            ("setPosition:", node_set_position_method as usize),
            ("rotation", node_rotation as usize),
            ("setRotation:", node_set_rotation as usize),
            ("orientation", node_orientation as usize),
            ("setOrientation:", node_set_orientation_method as usize),
            ("eulerAngles", node_euler_angles as usize),
            ("setEulerAngles:", node_set_euler_angles as usize),
            ("scale", node_scale as usize),
            ("setScale:", node_set_scale_method as usize),
            ("pivot", node_pivot as usize),
            ("setPivot:", node_set_pivot as usize),
            ("worldTransform", node_world_transform as usize),
            ("worldPosition", node_world_position as usize),
            ("setWorldPosition:", node_set_world_position_method as usize),
            ("presentationNode", node_presentation as usize),
            ("lookAt:", node_look_at as usize),
            ("lookAt:up:localFront:", node_look_at_up_front as usize),
            ("name", node_name as usize),
            ("setName:", node_set_name as usize),
            ("geometry", node_geometry as usize),
            ("setGeometry:", node_set_geometry as usize),
            ("camera", node_camera as usize),
            ("setCamera:", node_set_camera as usize),
            ("light", node_light as usize),
            ("setLight:", node_set_light as usize),
            ("physicsBody", node_physics_body as usize),
            ("setPhysicsBody:", node_set_physics_body as usize),
            ("isHidden", node_is_hidden as usize),
            ("setHidden:", node_set_hidden_method as usize),
            ("opacity", node_opacity as usize),
            ("setOpacity:", node_set_opacity_method as usize),
            ("renderingOrder", node_rendering_order as usize),
            ("setRenderingOrder:", node_set_rendering_order as usize),
            ("castsShadow", node_casts_shadow as usize),
            ("setCastsShadow:", node_set_casts_shadow as usize),
            ("categoryBitMask", node_category_bit_mask as usize),
            ("setCategoryBitMask:", node_set_category_bit_mask as usize),
            ("isPaused", node_is_paused as usize),
            ("setPaused:", node_set_paused as usize),
            ("filters", node_filters as usize),
            ("setFilters:", node_set_filters as usize),
            ("constraints", node_constraints as usize),
            ("setConstraints:", node_set_constraints as usize),
            ("getBoundingBoxMin:max:", node_get_bounding_box as usize),
            ("setBoundingBoxMin:max:", node_set_bounding_box as usize),
            ("getBoundingSphereCenter:radius:", node_get_bounding_sphere as usize),
            ("boundingBox", node_bounding_box as usize),
            ("boundingSphere", node_bounding_sphere as usize),
            ("runAction:", action_runner::node_run_action as usize),
            (
                "runAction:completionHandler:",
                action_runner::node_run_action_completion as usize,
            ),
            ("runAction:forKey:", action_runner::node_run_action_for_key as usize),
            (
                "runAction:forKey:completionHandler:",
                action_runner::node_run_action_for_key_completion as usize,
            ),
            ("hasActions", action_runner::node_has_actions as usize),
            ("actionForKey:", action_runner::node_action_for_key as usize),
            ("actionKeys", action_runner::node_action_keys as usize),
            (
                "removeActionForKey:",
                action_runner::node_remove_action_for_key as usize,
            ),
            ("removeAllActions", action_runner::node_remove_all_actions as usize),
            ("dealloc", node_dealloc as usize),
        ],
    );
}

define_property!(node_name, node_set_name, "scnNodeName", copy, 0);
define_property!(node_filters, node_set_filters, "scnNodeFilters", copy, 0);
define_property!(node_constraints, node_set_constraints, "scnNodeConstraints", copy, 0);

extern "C" fn node_create(class: Class, _: Sel) -> Id {
    let object = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(object, "init", &[]);
    counted::autorelease(initialized)
}

extern "C" fn node_with_geometry(class: Class, _: Sel, geometry_object: Id) -> Id {
    let node = node_create(class, 0);
    if node != 0 {
        node_set_geometry(node, 0, geometry_object);
    }
    node
}

pub(super) extern "C" fn node_transform(this: Id, _: Sel) -> ScnMatrix4 {
    node_local_matrix(this)
}

pub(super) extern "C" fn node_set_transform(this: Id, _: Sel, matrix: ScnMatrix4) {
    let (position, orientation, scale) = matrix4_decompose(matrix);
    changing(this, "transform", || {
        with_node_mut(this, |state| {
            state.position = position;
            state.orientation = orientation;
            (state.euler, state.rotation) = (None, None);
            state.scale = scale;
            state.custom_transform = Some(matrix);
        });
    });
}

pub(super) extern "C" fn node_position(this: Id, _: Sel) -> ScnVector3 {
    with_node(this, |state| state.position)
}

pub(super) extern "C" fn node_set_position_method(this: Id, _: Sel, position: ScnVector3) {
    changing(this, "position", || node_set_position(this, position));
}

pub(super) extern "C" fn node_rotation(this: Id, _: Sel) -> ScnVector4 {
    with_node(this, |state| {
        state
            .rotation
            .unwrap_or_else(|| quaternion_to_axis_angle(state.orientation))
    })
}

pub(super) extern "C" fn node_set_rotation(this: Id, _: Sel, rotation: ScnVector4) {
    changing(this, "rotation", || {
        node_set_orientation(this, quaternion_from_axis_angle(rotation));
        with_node_mut(this, |state| (state.euler, state.rotation) = (None, Some(rotation)));
    });
}

pub(super) extern "C" fn node_orientation(this: Id, _: Sel) -> ScnVector4 {
    with_node(this, |state| state.orientation)
}

pub(super) extern "C" fn node_set_orientation_method(this: Id, _: Sel, orientation: ScnVector4) {
    changing(this, "orientation", || node_set_orientation(this, orientation));
}

extern "C" fn node_euler_angles(this: Id, _: Sel) -> ScnVector3 {
    node_euler(this)
}

pub(super) extern "C" fn node_set_euler_angles(this: Id, _: Sel, euler: ScnVector3) {
    changing(this, "eulerAngles", || node_set_euler(this, euler));
}

pub(super) extern "C" fn node_scale(this: Id, _: Sel) -> ScnVector3 {
    with_node(this, |state| state.scale)
}

pub(super) extern "C" fn node_set_scale_method(this: Id, _: Sel, scale: ScnVector3) {
    changing(this, "scale", || node_set_scale(this, scale));
}

pub(super) extern "C" fn node_pivot(this: Id, _: Sel) -> ScnMatrix4 {
    with_node(this, |state| state.pivot)
}

pub(super) extern "C" fn node_set_pivot(this: Id, _: Sel, pivot: ScnMatrix4) {
    with_node_mut(this, |state| {
        state.pivot = pivot;
    });
}

extern "C" fn node_world_transform(this: Id, _: Sel) -> ScnMatrix4 {
    node_world_matrix(this)
}

pub(super) extern "C" fn node_world_position(this: Id, _: Sel) -> ScnVector3 {
    let world = node_world_matrix(this);
    ScnVector3 {
        x: world.values[12],
        y: world.values[13],
        z: world.values[14],
    }
}

pub(super) extern "C" fn node_set_world_position_method(this: Id, _: Sel, world_position: ScnVector3) {
    changing(this, "position", || node_set_world_position(this, world_position));
}

extern "C" fn node_presentation(this: Id, _: Sel) -> Id {
    presentation_of(this)
}

/// Turns the node's front to a place in the world, keeping its own top as far up as it is now.
pub(super) extern "C" fn node_look_at(this: Id, _: Sel, target: ScnVector3) {
    node_look_at_up_front(
        this,
        0,
        target,
        super::node_world::world_up(this, 0),
        ScnVector3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        },
    );
}

pub(super) extern "C" fn node_look_at_up_front(
    this: Id,
    _: Sel,
    target: ScnVector3,
    world_up: ScnVector3,
    local_front: ScnVector3,
) {
    let world = node_world_matrix(this);
    let origin = ScnVector3 {
        x: world.values[12],
        y: world.values[13],
        z: world.values[14],
    };
    let forward = vector3_normalize(vector3_sub(target, origin));
    if vector3_length(forward) <= LOOK_AT_EPSILON {
        return;
    }
    let up_hint = if vector3_length(world_up) > LOOK_AT_EPSILON {
        vector3_normalize(world_up)
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };
    let front = if vector3_length(local_front) > LOOK_AT_EPSILON {
        vector3_normalize(local_front)
    } else {
        ScnVector3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        }
    };
    // Turns the node's own front and up onto the direction to the target and the world's up.
    let local_basis = facing_basis(front, ScnVector3 { x: 0.0, y: 1.0, z: 0.0 });
    let world_rotation = matrix4_multiply(matrix4_transpose(local_basis), facing_basis(forward, up_hint));
    let parent = with_node(this, |state| state.parent);
    let local_rotation = if parent != 0 {
        matrix4_multiply(world_rotation, matrix4_invert(node_world_matrix(parent)))
    } else {
        world_rotation
    };
    let orientation = quaternion_from_matrix4(local_rotation);
    changing(this, "orientation", || node_set_orientation(this, orientation));
}

/// A rotation whose rows are right, up, and backward for something facing along unit `forward`.
fn facing_basis(forward: ScnVector3, up_hint: ScnVector3) -> ScnMatrix4 {
    let backward = vector3_scale(forward, -1.0);
    let mut right = vector3_cross(up_hint, backward);
    if vector3_length(right) <= LOOK_AT_EPSILON {
        right = vector3_cross(ScnVector3 { x: 0.0, y: 0.0, z: 1.0 }, backward);
    }
    if vector3_length(right) <= LOOK_AT_EPSILON {
        right = ScnVector3 { x: 1.0, y: 0.0, z: 0.0 };
    }
    let right = vector3_normalize(right);
    let upward = vector3_normalize(vector3_cross(backward, right));
    ScnMatrix4 {
        values: [
            right.x, right.y, right.z, 0.0, upward.x, upward.y, upward.z, 0.0, backward.x, backward.y, backward.z, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ],
    }
}

extern "C" fn node_geometry(this: Id, _: Sel) -> Id {
    with_node(this, |state| state.geometry)
}

extern "C" fn node_set_geometry(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnNodeGeometry", value);
    with_node_mut(this, |state| {
        state.geometry = value;
    });
}

extern "C" fn node_camera(this: Id, _: Sel) -> Id {
    with_node(this, |state| state.camera)
}

extern "C" fn node_set_camera(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnNodeCamera", value);
    with_node_mut(this, |state| {
        state.camera = value;
    });
}

extern "C" fn node_light(this: Id, _: Sel) -> Id {
    with_node(this, |state| state.light)
}

extern "C" fn node_set_light(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnNodeLight", value);
    with_node_mut(this, |state| {
        state.light = value;
    });
}

extern "C" fn node_physics_body(this: Id, _: Sel) -> Id {
    with_node(this, |state| state.physics_body)
}

extern "C" fn node_set_physics_body(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnNodePhysicsBody", value);
    with_node_mut(this, |state| {
        state.physics_body = value;
    });
}

extern "C" fn node_is_hidden(this: Id, _: Sel) -> bool {
    with_node(this, |state| state.hidden)
}

extern "C" fn node_set_hidden_method(this: Id, _: Sel, value: u8) {
    node_set_hidden(this, value != 0);
}

extern "C" fn node_opacity(this: Id, _: Sel) -> f64 {
    with_node(this, |state| state.opacity)
}

extern "C" fn node_set_opacity_method(this: Id, _: Sel, value: f64) {
    changing(this, "opacity", || node_set_opacity(this, value));
}

extern "C" fn node_rendering_order(this: Id, _: Sel) -> isize {
    with_node(this, |state| state.rendering_order)
}

extern "C" fn node_set_rendering_order(this: Id, _: Sel, value: isize) {
    with_node_mut(this, |state| {
        state.rendering_order = value;
    });
}

extern "C" fn node_casts_shadow(this: Id, _: Sel) -> bool {
    with_node(this, |state| state.casts_shadow)
}

extern "C" fn node_set_casts_shadow(this: Id, _: Sel, value: u8) {
    with_node_mut(this, |state| {
        state.casts_shadow = value != 0;
    });
}

extern "C" fn node_category_bit_mask(this: Id, _: Sel) -> usize {
    with_node(this, |state| state.category_bit_mask)
}

extern "C" fn node_set_category_bit_mask(this: Id, _: Sel, value: usize) {
    with_node_mut(this, |state| {
        state.category_bit_mask = value;
    });
}

extern "C" fn node_is_paused(this: Id, _: Sel) -> bool {
    with_node(this, |state| state.paused)
}

extern "C" fn node_set_paused(this: Id, _: Sel, value: u8) {
    with_node_mut(this, |state| {
        state.paused = value != 0;
    });
}

extern "C" fn node_get_bounding_box(this: Id, _: Sel, minimum: *mut ScnVector3, maximum: *mut ScnVector3) -> bool {
    let Some(bounds) = node_local_bounds(this) else {
        if !minimum.is_null() {
            unsafe { *minimum = VECTOR3_ZERO };
        }
        if !maximum.is_null() {
            unsafe { *maximum = VECTOR3_ZERO };
        }
        return false;
    };
    if !minimum.is_null() {
        unsafe { *minimum = bounds.minimum };
    }
    if !maximum.is_null() {
        unsafe { *maximum = bounds.maximum };
    }
    true
}

extern "C" fn node_set_bounding_box(this: Id, _: Sel, minimum: *const ScnVector3, maximum: *const ScnVector3) {
    with_node_mut(this, |state| {
        if minimum.is_null() || maximum.is_null() {
            state.custom_bounds = None;
        } else {
            state.custom_bounds = Some(ScnBoundingBox {
                minimum: unsafe { *minimum },
                maximum: unsafe { *maximum },
            });
        }
    });
}

extern "C" fn node_get_bounding_sphere(this: Id, _: Sel, center: *mut ScnVector3, radius: *mut f64) -> bool {
    let ball = node_bounding_ball(this);
    let (middle, size) = ball.unwrap_or((VECTOR3_ZERO, 0.0));
    if !center.is_null() {
        unsafe { *center = middle };
    }
    if !radius.is_null() {
        unsafe { *radius = f64::from(size) };
    }
    ball.is_some()
}

extern "C" fn node_bounding_box(this: Id, _: Sel) -> ScnBoundingBox {
    node_local_bounds(this).unwrap_or_default()
}

extern "C" fn node_bounding_sphere(this: Id, _: Sel) -> ScnBoundingSphere {
    let mut center = VECTOR3_ZERO;
    let mut radius = 0.0f64;
    node_get_bounding_sphere(this, 0, &mut center, &mut radius);
    ScnBoundingSphere {
        center,
        radius: radius as f32,
    }
}

extern "C" fn node_dealloc(this: Id, _: Sel) {
    forget_node(this);
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named("NSObject");
    // Looked up first: the runtime lock must be let go before the parent's code takes it again.
    let found = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = found {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}
