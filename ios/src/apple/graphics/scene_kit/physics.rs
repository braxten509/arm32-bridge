//! `SCNPhysicsShape`, `SCNPhysicsBody`, `SCNPhysicsContact`, and `SCNHitTestResult`.
//!
//! Used by `super::register`, `super::physics_world`, and `super::scene_queries`. Stores shape
//! bounding volumes, rigid-body dynamics parameters, contact records, and 3D hit-test results.
//!
//! Uses `super::geometry`, `super::math`, `super::node`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::heap`.
//!
//! Main parts, in order: body-type constants and state tables, `BodyState`, `ContactState`, and
//! `HitTestState`, public `register` and shared state builders/accessors, and Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::geometry;
use super::math::{
    vector3_add, vector3_cross, vector3_length, vector3_normalize, vector3_scale, ScnBoundingBox, ScnMatrix4,
    ScnVector3, ScnVector4, MATRIX4_IDENTITY, VECTOR3_ZERO,
};
use super::node::node_local_bounds;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::type_ids::bind_counted_class;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::heap;

const OBJECT_INSTANCE_SIZE: usize = 8;

/// `SCNPhysicsBodyTypeStatic`.
pub const BODY_STATIC: isize = 0;
/// `SCNPhysicsBodyTypeDynamic`.
pub const BODY_DYNAMIC: isize = 1;
/// `SCNPhysicsBodyTypeKinematic`.
pub const BODY_KINEMATIC: isize = 2;

const DEFAULT_RESTITUTION: f64 = 0.5;
const DEFAULT_FRICTION: f64 = 0.5;
const DEFAULT_DAMPING: f64 = 0.1;

static SHAPE_BOUNDS: Mutex<Option<HashMap<Id, ScnBoundingBox>>> = Mutex::new(None);
static BODY_TABLE: Mutex<Option<HashMap<Id, BodyState>>> = Mutex::new(None);
static CONTACT_TABLE: Mutex<Option<HashMap<Id, ContactState>>> = Mutex::new(None);
static HIT_RESULT_TABLE: Mutex<Option<HashMap<Id, HitTestState>>> = Mutex::new(None);

/// Rigid-body dynamics state stored per `SCNPhysicsBody`.
#[derive(Clone)]
pub struct BodyState {
    pub body_type: isize,
    pub shape: Id,
    pub mass: f64,
    pub restitution: f64,
    pub friction: f64,
    pub damping: f64,
    pub angular_damping: f64,
    pub velocity: ScnVector3,
    pub angular_velocity: ScnVector4,
    pub affected_by_gravity: bool,
    pub category_bit_mask: usize,
    pub collision_bit_mask: usize,
    pub contact_test_bit_mask: usize,
    pub accumulated_force: ScnVector3,
    pub accumulated_torque: ScnVector3,
}

impl BodyState {
    pub fn for_type(body_type: isize, shape: Id) -> Self {
        Self {
            body_type,
            shape,
            mass: if body_type == BODY_DYNAMIC { 1.0 } else { 0.0 },
            restitution: DEFAULT_RESTITUTION,
            friction: DEFAULT_FRICTION,
            damping: DEFAULT_DAMPING,
            angular_damping: DEFAULT_DAMPING,
            velocity: VECTOR3_ZERO,
            angular_velocity: ScnVector4::default(),
            affected_by_gravity: true,
            category_bit_mask: if body_type == BODY_STATIC { 2 } else { 1 },
            // Things that never move do not hit each other.
            collision_bit_mask: if body_type == BODY_STATIC { !2 } else { usize::MAX },
            contact_test_bit_mask: 0,
            accumulated_force: VECTOR3_ZERO,
            accumulated_torque: VECTOR3_ZERO,
        }
    }
}

/// Stored fields for an `SCNPhysicsContact` instance.
#[derive(Clone, Default)]
pub struct ContactState {
    pub node_first: Id,
    pub node_second: Id,
    pub contact_point: ScnVector3,
    pub contact_normal: ScnVector3,
    pub collision_impulse: f64,
    pub penetration_distance: f64,
}

/// Stored fields for an `SCNHitTestResult` instance.
#[derive(Clone, Default)]
pub struct HitTestState {
    pub node: Id,
    pub geometry_index: isize,
    pub face_index: isize,
    pub local_coordinates: ScnVector3,
    pub world_coordinates: ScnVector3,
    pub local_normal: ScnVector3,
    pub world_normal: ScnVector3,
    pub model_transform: ScnMatrix4,
    pub texture_coordinates: [f32; 2],
}

/// Registers `SCNPhysicsShape`, `SCNPhysicsBody`, `SCNPhysicsContact`, and `SCNHitTestResult`.
pub(super) fn register() {
    let shape_class = define_class("SCNPhysicsShape", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        shape_class,
        &[
            ("shapeWithGeometry:options:", shape_with_geometry as usize),
            ("shapeWithNode:options:", shape_with_node as usize),
            ("shapeWithShapes:transforms:", shape_with_shapes as usize),
        ],
    );
    methods(
        shape_class,
        &[
            ("sourceObject", shape_source_object as usize),
            ("options", shape_options as usize),
        ],
    );

    let body_class = define_class("SCNPhysicsBody", "NSObject", OBJECT_INSTANCE_SIZE);
    stored_settings(body_class, &[("rollingFriction", Setting::Number(0.0))]);
    class_methods(
        body_class,
        &[
            ("staticBody", body_static as usize),
            ("dynamicBody", body_dynamic as usize),
            ("kinematicBody", body_kinematic as usize),
            ("bodyWithType:shape:", body_with_type_shape as usize),
        ],
    );
    methods(
        body_class,
        &[
            ("type", body_type as usize),
            ("setType:", body_set_type as usize),
            ("physicsShape", body_shape as usize),
            ("setPhysicsShape:", body_set_shape as usize),
            ("mass", body_mass as usize),
            ("setMass:", body_set_mass as usize),
            ("restitution", body_restitution as usize),
            ("setRestitution:", body_set_restitution as usize),
            ("friction", body_friction as usize),
            ("setFriction:", body_set_friction as usize),
            ("damping", body_damping as usize),
            ("setDamping:", body_set_damping as usize),
            ("angularDamping", body_angular_damping as usize),
            ("setAngularDamping:", body_set_angular_damping as usize),
            ("velocity", body_velocity as usize),
            ("setVelocity:", body_set_velocity as usize),
            ("angularVelocity", body_angular_velocity as usize),
            ("setAngularVelocity:", body_set_angular_velocity as usize),
            ("isAffectedByGravity", body_affected_by_gravity as usize),
            ("setAffectedByGravity:", body_set_affected_by_gravity as usize),
            ("categoryBitMask", body_category_mask as usize),
            ("setCategoryBitMask:", body_set_category_mask as usize),
            ("collisionBitMask", body_collision_mask as usize),
            ("setCollisionBitMask:", body_set_collision_mask as usize),
            ("contactTestBitMask", body_contact_mask as usize),
            ("setContactTestBitMask:", body_set_contact_mask as usize),
            ("applyForce:impulse:", body_apply_force as usize),
            ("applyForce:atPosition:impulse:", body_apply_force_at_position as usize),
            ("applyTorque:impulse:", body_apply_torque as usize),
            ("isResting", body_is_resting as usize),
            ("clearAllForces", body_clear_all_forces as usize),
            ("resetTransform", body_reset_transform as usize),
        ],
    );

    // Contacts and hit results are made every frame, so they are counted and freed again.
    let contact_class = define_class("SCNPhysicsContact", "NSObject", OBJECT_INSTANCE_SIZE);
    bind_counted_class(contact_class);
    methods(
        contact_class,
        &[
            ("nodeA", contact_node_first as usize),
            ("nodeB", contact_node_second as usize),
            ("contactPoint", contact_point as usize),
            ("contactNormal", contact_normal as usize),
            ("collisionImpulse", contact_collision_impulse as usize),
            ("penetrationDistance", contact_penetration_distance as usize),
        ],
    );

    let hit_class = define_class("SCNHitTestResult", "NSObject", OBJECT_INSTANCE_SIZE);
    bind_counted_class(hit_class);
    methods(
        hit_class,
        &[
            ("node", hit_node as usize),
            ("geometryIndex", hit_geometry_index as usize),
            ("faceIndex", hit_face_index as usize),
            ("localCoordinates", hit_local_coordinates as usize),
            ("worldCoordinates", hit_world_coordinates as usize),
            ("localNormal", hit_local_normal as usize),
            ("worldNormal", hit_world_normal as usize),
            ("modelTransform", hit_model_transform as usize),
            (
                "textureCoordinatesWithMappingChannel:",
                hit_texture_coordinates as usize,
            ),
        ],
    );
}

/// Returns the cached local bounding box of `shape`, if any.
pub fn shape_bounds(shape: Id) -> Option<ScnBoundingBox> {
    SHAPE_BOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&shape).copied())
}

/// Runs `operation` with read-only access to `body`'s state.
pub fn with_body<ResultType>(body: Id, operation: impl FnOnce(&BodyState) -> ResultType) -> ResultType {
    let mut guard = BODY_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table
        .entry(body)
        .or_insert_with(|| BodyState::for_type(BODY_DYNAMIC, 0));
    operation(state)
}

/// Runs `operation` with mutable access to `body`'s state.
pub fn with_body_mut<ResultType>(body: Id, operation: impl FnOnce(&mut BodyState) -> ResultType) -> ResultType {
    let mut guard = BODY_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table
        .entry(body)
        .or_insert_with(|| BodyState::for_type(BODY_DYNAMIC, 0));
    operation(state)
}

/// Returns a cloned snapshot of `body`'s dynamics state.
pub fn body_snapshot(body: Id) -> BodyState {
    with_body(body, Clone::clone)
}

/// Creates an `SCNPhysicsContact` populated from `state`, with one reference owned by the caller.
pub fn make_contact(state: ContactState) -> Id {
    let created = runtime::alloc_instance(runtime::class_named("SCNPhysicsContact"));
    CONTACT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(created, state);
    counted::track(created, free_contact);
    created
}

/// Creates an `SCNHitTestResult` populated from `state`, with one reference owned by the caller.
pub fn make_hit_test_result(state: HitTestState) -> Id {
    let created = runtime::alloc_instance(runtime::class_named("SCNHitTestResult"));
    HIT_RESULT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(created, state);
    counted::track(created, free_hit_test_result);
    created
}

fn free_contact(contact: Id) {
    if let Some(table) = CONTACT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&contact);
    }
    heap::free(contact as *mut libc::c_void);
}

fn free_hit_test_result(result: Id) {
    if let Some(table) = HIT_RESULT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&result);
    }
    heap::free(result as *mut libc::c_void);
}

define_property!(shape_source_object, shape_set_source_object, "scnShapeSource", id, 0);
define_property!(shape_options, shape_set_options, "scnShapeOptions", copy, 0);

extern "C" fn shape_with_geometry(class: Class, _: Sel, geometry_object: Id, options: Id) -> Id {
    let created = runtime::alloc_instance(class);
    shape_set_source_object(created, 0, geometry_object);
    shape_set_options(created, 0, options);
    if let Some(bounds) = geometry::geometry_bounds(geometry_object) {
        SHAPE_BOUNDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(created, bounds);
    }
    counted::autorelease(created)
}

extern "C" fn shape_with_node(class: Class, _: Sel, node: Id, options: Id) -> Id {
    let created = runtime::alloc_instance(class);
    shape_set_source_object(created, 0, node);
    shape_set_options(created, 0, options);
    if let Some(bounds) = node_local_bounds(node) {
        SHAPE_BOUNDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(created, bounds);
    }
    counted::autorelease(created)
}

extern "C" fn shape_with_shapes(class: Class, _: Sel, shapes: Id, _transforms: Id) -> Id {
    let created = runtime::alloc_instance(class);
    shape_set_source_object(created, 0, shapes);
    counted::autorelease(created)
}

fn create_body(class: Class, body_type: isize, shape: Id) -> Id {
    let created = runtime::alloc_instance(class);
    if shape != 0 {
        property_set_object(created, "scnBodyShape", shape);
    }
    BODY_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(created, BodyState::for_type(body_type, shape));
    counted::autorelease(created)
}

extern "C" fn body_static(class: Class, _: Sel) -> Id {
    create_body(class, BODY_STATIC, 0)
}
extern "C" fn body_dynamic(class: Class, _: Sel) -> Id {
    create_body(class, BODY_DYNAMIC, 0)
}
extern "C" fn body_kinematic(class: Class, _: Sel) -> Id {
    create_body(class, BODY_KINEMATIC, 0)
}
extern "C" fn body_with_type_shape(class: Class, _: Sel, body_type: isize, shape: Id) -> Id {
    create_body(class, body_type, shape)
}
extern "C" fn body_type(this: Id, _: Sel) -> isize {
    with_body(this, |state| state.body_type)
}
extern "C" fn body_set_type(this: Id, _: Sel, value: isize) {
    with_body_mut(this, |state| {
        state.body_type = value;
        // A body made static has no mass; it needs one to start moving.
        if value == BODY_DYNAMIC && state.mass <= 0.0 {
            state.mass = 1.0;
        }
    });
}
extern "C" fn body_shape(this: Id, _: Sel) -> Id {
    with_body(this, |state| state.shape)
}
extern "C" fn body_set_shape(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnBodyShape", value);
    with_body_mut(this, |state| state.shape = value);
}
extern "C" fn body_mass(this: Id, _: Sel) -> f64 {
    with_body(this, |state| state.mass)
}
extern "C" fn body_set_mass(this: Id, _: Sel, value: f64) {
    with_body_mut(this, |state| state.mass = value.max(0.0));
}
extern "C" fn body_restitution(this: Id, _: Sel) -> f64 {
    with_body(this, |state| state.restitution)
}
extern "C" fn body_set_restitution(this: Id, _: Sel, value: f64) {
    with_body_mut(this, |state| state.restitution = value);
}
extern "C" fn body_friction(this: Id, _: Sel) -> f64 {
    with_body(this, |state| state.friction)
}
extern "C" fn body_set_friction(this: Id, _: Sel, value: f64) {
    with_body_mut(this, |state| state.friction = value);
}
extern "C" fn body_damping(this: Id, _: Sel) -> f64 {
    with_body(this, |state| state.damping)
}
extern "C" fn body_set_damping(this: Id, _: Sel, value: f64) {
    with_body_mut(this, |state| state.damping = value.clamp(0.0, 1.0));
}
extern "C" fn body_angular_damping(this: Id, _: Sel) -> f64 {
    with_body(this, |state| state.angular_damping)
}
extern "C" fn body_set_angular_damping(this: Id, _: Sel, value: f64) {
    with_body_mut(this, |state| state.angular_damping = value.clamp(0.0, 1.0));
}
extern "C" fn body_velocity(this: Id, _: Sel) -> ScnVector3 {
    with_body(this, |state| state.velocity)
}
extern "C" fn body_set_velocity(this: Id, _: Sel, value: ScnVector3) {
    with_body_mut(this, |state| state.velocity = value);
}
extern "C" fn body_angular_velocity(this: Id, _: Sel) -> ScnVector4 {
    with_body(this, |state| state.angular_velocity)
}
extern "C" fn body_set_angular_velocity(this: Id, _: Sel, value: ScnVector4) {
    with_body_mut(this, |state| state.angular_velocity = value);
}
extern "C" fn body_affected_by_gravity(this: Id, _: Sel) -> bool {
    with_body(this, |state| state.affected_by_gravity)
}
extern "C" fn body_set_affected_by_gravity(this: Id, _: Sel, value: u8) {
    with_body_mut(this, |state| state.affected_by_gravity = value != 0);
}
extern "C" fn body_category_mask(this: Id, _: Sel) -> usize {
    with_body(this, |state| state.category_bit_mask)
}
extern "C" fn body_set_category_mask(this: Id, _: Sel, value: usize) {
    with_body_mut(this, |state| state.category_bit_mask = value);
}
extern "C" fn body_collision_mask(this: Id, _: Sel) -> usize {
    with_body(this, |state| state.collision_bit_mask)
}
extern "C" fn body_set_collision_mask(this: Id, _: Sel, value: usize) {
    with_body_mut(this, |state| state.collision_bit_mask = value);
}
extern "C" fn body_contact_mask(this: Id, _: Sel) -> usize {
    with_body(this, |state| state.contact_test_bit_mask)
}
extern "C" fn body_set_contact_mask(this: Id, _: Sel, value: usize) {
    with_body_mut(this, |state| state.contact_test_bit_mask = value);
}
extern "C" fn body_apply_force(this: Id, _: Sel, force: ScnVector3, impulse: u8) {
    with_body_mut(this, |state| {
        if impulse != 0 && state.mass > 0.0 {
            state.velocity = vector3_add(state.velocity, vector3_scale(force, (1.0 / state.mass) as f32));
        } else {
            state.accumulated_force = vector3_add(state.accumulated_force, force);
        }
    });
}
extern "C" fn body_apply_force_at_position(
    this: Id,
    selector: Sel,
    force: ScnVector3,
    offset: ScnVector3,
    impulse: u8,
) {
    body_apply_force(this, selector, force, impulse);
    let torque = vector3_cross(offset, force);
    with_body_mut(this, |state| {
        state.accumulated_torque = vector3_add(state.accumulated_torque, torque);
    });
}
extern "C" fn body_apply_torque(this: Id, _: Sel, torque: ScnVector4, impulse: u8) {
    let vector = vector3_scale(
        ScnVector3 {
            x: torque.x,
            y: torque.y,
            z: torque.z,
        },
        torque.w,
    );
    with_body_mut(this, |state| {
        if impulse != 0 && state.mass > 0.0 {
            // Added to the spin the body already has, as vectors.
            let spin = state.angular_velocity;
            let current = vector3_scale(
                ScnVector3 {
                    x: spin.x,
                    y: spin.y,
                    z: spin.z,
                },
                spin.w,
            );
            let combined = vector3_add(current, vector3_scale(vector, (1.0 / state.mass) as f32));
            let axis = vector3_normalize(combined);
            state.angular_velocity = ScnVector4 {
                x: axis.x,
                y: axis.y,
                z: axis.z,
                w: vector3_length(combined),
            };
        } else {
            state.accumulated_torque = vector3_add(state.accumulated_torque, vector);
        }
    });
}
/// Our bodies never fall asleep.
extern "C" fn body_is_resting(_: Id, _: Sel) -> bool {
    false
}
extern "C" fn body_clear_all_forces(this: Id, _: Sel) {
    with_body_mut(this, |state| {
        state.accumulated_force = VECTOR3_ZERO;
        state.accumulated_torque = VECTOR3_ZERO;
    });
}
extern "C" fn body_reset_transform(_this: Id, _: Sel) {}

fn contact_snapshot(contact: Id) -> ContactState {
    CONTACT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&contact).cloned())
        .unwrap_or_default()
}

extern "C" fn contact_node_first(this: Id, _: Sel) -> Id {
    contact_snapshot(this).node_first
}
extern "C" fn contact_node_second(this: Id, _: Sel) -> Id {
    contact_snapshot(this).node_second
}
extern "C" fn contact_point(this: Id, _: Sel) -> ScnVector3 {
    contact_snapshot(this).contact_point
}
extern "C" fn contact_normal(this: Id, _: Sel) -> ScnVector3 {
    contact_snapshot(this).contact_normal
}
extern "C" fn contact_collision_impulse(this: Id, _: Sel) -> f64 {
    contact_snapshot(this).collision_impulse
}
extern "C" fn contact_penetration_distance(this: Id, _: Sel) -> f64 {
    contact_snapshot(this).penetration_distance
}

fn hit_snapshot(result: Id) -> HitTestState {
    HIT_RESULT_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&result).cloned())
        .unwrap_or_else(|| HitTestState {
            model_transform: MATRIX4_IDENTITY,
            ..HitTestState::default()
        })
}

extern "C" fn hit_node(this: Id, _: Sel) -> Id {
    hit_snapshot(this).node
}
extern "C" fn hit_geometry_index(this: Id, _: Sel) -> isize {
    hit_snapshot(this).geometry_index
}
extern "C" fn hit_face_index(this: Id, _: Sel) -> isize {
    hit_snapshot(this).face_index
}
extern "C" fn hit_local_coordinates(this: Id, _: Sel) -> ScnVector3 {
    hit_snapshot(this).local_coordinates
}
extern "C" fn hit_world_coordinates(this: Id, _: Sel) -> ScnVector3 {
    hit_snapshot(this).world_coordinates
}
extern "C" fn hit_local_normal(this: Id, _: Sel) -> ScnVector3 {
    hit_snapshot(this).local_normal
}
extern "C" fn hit_world_normal(this: Id, _: Sel) -> ScnVector3 {
    hit_snapshot(this).world_normal
}
extern "C" fn hit_model_transform(this: Id, _: Sel) -> ScnMatrix4 {
    hit_snapshot(this).model_transform
}
extern "C" fn hit_texture_coordinates(this: Id, _: Sel, _channel: isize) -> Point {
    let coords = hit_snapshot(this).texture_coordinates;
    Point {
        x: coords[0] as f64,
        y: coords[1] as f64,
    }
}
