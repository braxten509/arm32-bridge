//! `SKPhysicsBody` physical material properties, speeds, and bit masks.
//!
//! Used by `sprite_kit::register`, `node` (attaching bodies), `physics_shapes` (making bodies),
//! `physics_engine` (stepping bodies), and `physics_queries` (spatial lookups).
//!
//! Uses `super::{bridge, physics_shapes, pushes, state}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default physics constants, `PhysicsBodyState`, `BODIES` table, shared attachment/cleanup helpers, `register`, and `SKPhysicsBody` Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bridge::attach_protocols;
use super::physics_shapes::BodyShape;
use super::state::{ACTIVE_CONTACT_TRACKER, ALL_MASK_BITS};
use super::{physics_shapes, pushes, Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const DEFAULT_FRICTION: f64 = 0.2;
const DEFAULT_RESTITUTION: f64 = 0.2;
const DEFAULT_DAMPING: f64 = 0.1;
const DEFAULT_DENSITY: f64 = 1.0;
/// Points in one of the metres that physics counts in.
pub(crate) const PIXELS_PER_METER: f64 = 150.0;

/// Complete physical state stored for an `SKPhysicsBody`.
#[derive(Clone)]
pub(super) struct PhysicsBodyState {
    pub(super) shape: BodyShape,
    pub(super) is_edge: bool,
    pub(super) dynamic: bool,
    pub(super) affected_by_gravity: bool,
    pub(super) allows_rotation: bool,
    pub(super) pinned: bool,
    /// It lies still, so the physics leaves it out. Games are never told: Apple's bodies don't say so either.
    pub(super) resting: bool,
    /// The game said that it rests. That only lasts until the next step, and it moves on all the same.
    pub(super) said_to_rest: bool,
    pub(super) friction: f64,
    pub(super) charge: f64,
    pub(super) restitution: f64,
    pub(super) linear_damping: f64,
    pub(super) angular_damping: f64,
    pub(super) density: f64,
    pub(super) mass: f64,
    pub(super) area: f64,
    pub(super) velocity: Vector,
    pub(super) angular_velocity: f64,
    pub(super) force: Vector,
    pub(super) torque: f64,
    pub(super) category_bit_mask: u32,
    pub(super) collision_bit_mask: u32,
    pub(super) contact_test_bit_mask: u32,
    pub(super) field_bit_mask: u32,
    pub(super) precise_collision: bool,
    pub(super) node: Id,
    pub(super) contacted_bodies: Vec<Id>,
    /// How long it has hardly moved, and the bodies it leaned on in the last step.
    pub(super) calm_for: f64,
    pub(super) leaned_on: Vec<Id>,
    /// Where physics left its node (in metres), and at what angle.
    pub(super) last_place: Option<(Vector, f64)>,
}

impl PhysicsBodyState {
    /// Makes physics move it again after it came to rest.
    pub(super) fn wake(&mut self) {
        (self.resting, self.calm_for) = (false, 0.0);
    }

    fn from_shape(shape: BodyShape, is_edge: bool) -> Self {
        let area = shape.weight.area;
        Self {
            shape,
            is_edge,
            // Apple says this of lines too, though they never move.
            dynamic: true,
            affected_by_gravity: true,
            allows_rotation: true,
            pinned: false,
            resting: false,
            said_to_rest: false,
            friction: DEFAULT_FRICTION,
            charge: 0.0,
            restitution: DEFAULT_RESTITUTION,
            linear_damping: DEFAULT_DAMPING,
            angular_damping: DEFAULT_DAMPING,
            density: DEFAULT_DENSITY,
            mass: if is_edge { 0.0 } else { area * DEFAULT_DENSITY },
            area,
            velocity: Vector::default(),
            angular_velocity: 0.0,
            force: Vector::default(),
            torque: 0.0,
            category_bit_mask: ALL_MASK_BITS,
            collision_bit_mask: ALL_MASK_BITS,
            contact_test_bit_mask: 0,
            field_bit_mask: ALL_MASK_BITS,
            precise_collision: false,
            node: 0,
            contacted_bodies: Vec::new(),
            calm_for: 0.0,
            leaned_on: Vec::new(),
            last_place: None,
        }
    }
}

pub(super) static BODIES: Mutex<Option<HashMap<Id, PhysicsBodyState>>> = Mutex::new(None);

/// Links `body` to `node` when `node.physicsBody = body`.
pub(super) fn attach_body_node(body: Id, node: Id) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        state.node = node;
    }
}

/// Clears `body`'s back-reference to its node.
pub(super) fn detach_body_node(body: Id) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        state.node = 0;
    }
}

/// Returns the node `body` is attached to, or `0`.
pub(super) fn body_node_of(body: Id) -> Id {
    read_body(body, |state| state.node, 0)
}

/// Removes `object` from the physics body table on deallocation.
pub(super) fn cleanup_physics(object: Id) {
    if let Some(map) = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        if map.remove(&object).is_none() {
            return;
        }
        for state in map.values_mut() {
            state.contacted_bodies.retain(|&other| other != object);
        }
    }
    // Nobody hears any more that it stopped touching something.
    if let Some(worlds) = ACTIVE_CONTACT_TRACKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        for pairs in worlds.values_mut() {
            pairs.retain(|&(first, second)| first != object && second != object);
        }
    }
}

/// Takes over a number the game gave, unless it is none: one of those would spread through the world.
fn change(kept: &mut f64, value: f64) {
    if value.is_finite() {
        *kept = value;
    }
}

/// Registers `SKPhysicsBody` and all shape constructors and physics methods.
pub(super) fn register() {
    let body_class = define_class("SKPhysicsBody", "NSObject", OBJECT_INSTANCE_SIZE);
    attach_protocols(body_class, &["NSCopying", "NSCoding"]);
    methods(
        body_class,
        &[
            ("isDynamic", body_is_dynamic as usize),
            ("setDynamic:", body_set_dynamic as usize),
            ("affectedByGravity", body_affected_by_gravity as usize),
            ("setAffectedByGravity:", body_set_affected_by_gravity as usize),
            ("allowsRotation", body_allows_rotation as usize),
            ("setAllowsRotation:", body_set_allows_rotation as usize),
            ("pinned", body_pinned as usize),
            ("setPinned:", body_set_pinned as usize),
            ("isResting", body_is_resting as usize),
            ("setResting:", body_set_resting as usize),
            ("friction", body_friction as usize),
            ("setFriction:", body_set_friction as usize),
            ("charge", body_charge as usize),
            ("setCharge:", body_set_charge as usize),
            ("restitution", body_restitution as usize),
            ("setRestitution:", body_set_restitution as usize),
            ("linearDamping", body_linear_damping as usize),
            ("setLinearDamping:", body_set_linear_damping as usize),
            ("angularDamping", body_angular_damping as usize),
            ("setAngularDamping:", body_set_angular_damping as usize),
            ("density", body_density as usize),
            ("setDensity:", body_set_density as usize),
            ("area", body_area as usize),
            ("velocity", body_velocity as usize),
            ("setVelocity:", body_set_velocity as usize),
            ("angularVelocity", body_angular_velocity as usize),
            ("setAngularVelocity:", body_set_angular_velocity as usize),
            ("categoryBitMask", body_category_mask as usize),
            ("setCategoryBitMask:", body_set_category_mask as usize),
            ("collisionBitMask", body_collision_mask as usize),
            ("setCollisionBitMask:", body_set_collision_mask as usize),
            ("contactTestBitMask", body_contact_mask as usize),
            ("setContactTestBitMask:", body_set_contact_mask as usize),
            ("fieldBitMask", body_field_mask as usize),
            ("setFieldBitMask:", body_set_field_mask as usize),
            ("usesPreciseCollisionDetection", body_precise as usize),
            ("setUsesPreciseCollisionDetection:", body_set_precise as usize),
            ("node", body_node as usize),
            ("allContactedBodies", body_all_contacted as usize),
            ("copyWithZone:", body_copy_with_zone as usize),
        ],
    );
    physics_shapes::register(body_class);
    pushes::register(body_class);
}

pub(super) fn make_body(shape: BodyShape, is_edge: bool) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKPhysicsBody"));
    BODIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, PhysicsBodyState::from_shape(shape, is_edge));
    instance
}

pub(super) fn read_body<ResultType>(
    body: Id,
    read: impl FnOnce(&PhysicsBodyState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&body))
        .map(read)
        .unwrap_or(fallback)
}

pub(super) fn with_body_mut(body: Id, update: impl FnOnce(&mut PhysicsBodyState)) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        update(state);
    }
}

extern "C" fn body_is_dynamic(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.dynamic, false)
}

extern "C" fn body_set_dynamic(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        if !state.is_edge {
            state.dynamic = value != 0;
            state.wake();
        }
    });
}

extern "C" fn body_affected_by_gravity(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.affected_by_gravity, false)
}

extern "C" fn body_set_affected_by_gravity(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        state.affected_by_gravity = value != 0;
        state.wake();
    });
}

extern "C" fn body_allows_rotation(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.allows_rotation, false)
}

extern "C" fn body_set_allows_rotation(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        state.allows_rotation = value != 0;
        state.wake();
    });
}

extern "C" fn body_pinned(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.pinned, false)
}

extern "C" fn body_set_pinned(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        state.pinned = value != 0;
        state.wake();
    });
}

extern "C" fn body_is_resting(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.said_to_rest, false)
}

extern "C" fn body_set_resting(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        state.wake();
        state.said_to_rest = value != 0;
    });
}

extern "C" fn body_friction(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.friction, DEFAULT_FRICTION)
}

extern "C" fn body_set_friction(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| change(&mut state.friction, value.clamp(0.0, 1.0)));
}

extern "C" fn body_charge(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.charge, 0.0)
}

extern "C" fn body_set_charge(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| change(&mut state.charge, value));
}

extern "C" fn body_restitution(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.restitution, DEFAULT_RESTITUTION)
}

extern "C" fn body_set_restitution(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| change(&mut state.restitution, value.clamp(0.0, 1.0)));
}

extern "C" fn body_linear_damping(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.linear_damping, DEFAULT_DAMPING)
}

extern "C" fn body_set_linear_damping(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| change(&mut state.linear_damping, value.clamp(0.0, 1.0)));
}

extern "C" fn body_angular_damping(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.angular_damping, DEFAULT_DAMPING)
}

extern "C" fn body_set_angular_damping(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| change(&mut state.angular_damping, value.clamp(0.0, 1.0)));
}

extern "C" fn body_density(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.density, DEFAULT_DENSITY)
}

extern "C" fn body_set_density(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| {
        change(&mut state.density, value.max(0.0));
        if !state.is_edge {
            state.mass = state.area * state.density;
        }
    });
}

extern "C" fn body_area(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.area, 0.0)
}

extern "C" fn body_velocity(this: Id, _selector: Sel) -> Vector {
    read_body(this, |state| state.velocity, Vector::default())
}

extern "C" fn body_set_velocity(this: Id, _selector: Sel, velocity: Vector) {
    with_body_mut(this, |state| {
        change(&mut state.velocity.x, velocity.x);
        change(&mut state.velocity.y, velocity.y);
        state.wake();
    });
}

extern "C" fn body_angular_velocity(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.angular_velocity, 0.0)
}

extern "C" fn body_set_angular_velocity(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| {
        change(&mut state.angular_velocity, value);
        state.wake();
    });
}

extern "C" fn body_category_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.category_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_category_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| {
        state.category_bit_mask = mask;
        state.wake();
    });
}

extern "C" fn body_collision_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.collision_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_collision_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| {
        state.collision_bit_mask = mask;
        state.wake();
    });
}

extern "C" fn body_contact_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.contact_test_bit_mask, 0)
}

extern "C" fn body_set_contact_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.contact_test_bit_mask = mask);
}

extern "C" fn body_field_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.field_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_field_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.field_bit_mask = mask);
}

extern "C" fn body_precise(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.precise_collision, false)
}

extern "C" fn body_set_precise(this: Id, _selector: Sel, enabled: u8) {
    with_body_mut(this, |state| state.precise_collision = enabled != 0);
}

extern "C" fn body_node(this: Id, _selector: Sel) -> Id {
    read_body(this, |state| state.node, 0)
}

extern "C" fn body_all_contacted(this: Id, _selector: Sel) -> Id {
    let list = read_body(this, |state| state.contacted_bodies.clone(), Vec::new());
    collections::array_from(&list)
}

extern "C" fn body_copy_with_zone(this: Id, _selector: Sel, _zone: usize) -> Id {
    let copied = read_body(
        this,
        |state| {
            let mut clone = state.clone();
            clone.node = 0;
            clone.contacted_bodies.clear();
            (clone.last_place, clone.resting) = (None, false);
            clone.leaned_on.clear();
            clone
        },
        PhysicsBodyState::from_shape(BodyShape::circle(1.0, Point::default()), false),
    );
    let instance = runtime::alloc_instance(runtime::class_named("SKPhysicsBody"));
    BODIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, copied);
    instance
}
