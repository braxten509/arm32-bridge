//! `SKPhysicsWorld`, `SKPhysicsContact`, and `SKPhysicsJoint` classes.
//!
//! Used by `sprite_kit::register`, `scene` (`create_world`), `physics_engine` (creating contacts
//! and reading world gravity/delegate), and `physics_queries`.
//!
//! Uses `super::{physics_queries, state}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: world/contact/joint state structs, global tables, public creation and
//! cleanup helpers, `register`, and Objective-C methods for worlds, contacts, and joints.

use std::collections::HashMap;
use std::sync::Mutex;

use super::physics_queries;
use super::state::DEFAULT_GRAVITY_Y;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Stored state for an `SKPhysicsWorld`.
#[derive(Clone)]
pub(super) struct PhysicsWorldState {
    pub(super) scene: Id,
    pub(super) gravity: Vector,
    pub(super) speed: f64,
    pub(super) contact_delegate: Id,
    pub(super) joints: Vec<Id>,
}

/// Stored state for an `SKPhysicsContact`.
#[derive(Clone, Copy)]
pub(super) struct PhysicsContactState {
    pub(super) body_first: Id,
    pub(super) body_second: Id,
    pub(super) contact_point: Point,
    pub(super) contact_normal: Vector,
    pub(super) collision_impulse: f64,
}

/// Stored state for `SKPhysicsJoint` and its subclasses.
#[derive(Clone)]
pub(super) struct PhysicsJointState {
    pub(super) body_first: Id,
    pub(super) body_second: Id,
    pub(super) damping: f64,
    pub(super) frequency: f64,
    pub(super) max_length: f64,
    pub(super) friction_torque: f64,
    pub(super) should_enable_limits: bool,
    pub(super) lower_limit: f64,
    pub(super) upper_limit: f64,
}

pub(super) static WORLDS: Mutex<Option<HashMap<Id, PhysicsWorldState>>> = Mutex::new(None);
static CONTACTS: Mutex<Option<HashMap<Id, PhysicsContactState>>> = Mutex::new(None);
static JOINTS: Mutex<Option<HashMap<Id, PhysicsJointState>>> = Mutex::new(None);

/// Creates a fresh `SKPhysicsWorld` owned by `scene`.
pub(super) fn create_world(scene: Id) -> Id {
    let world = runtime::alloc_instance(runtime::class_named("SKPhysicsWorld"));
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            world,
            PhysicsWorldState {
                scene,
                gravity: Vector {
                    x: 0.0,
                    y: DEFAULT_GRAVITY_Y,
                },
                speed: 1.0,
                contact_delegate: 0,
                joints: Vec::new(),
            },
        );
    world
}

/// Allocates a populated `SKPhysicsContact` instance for delegate notifications.
pub(super) fn make_contact(state: PhysicsContactState) -> Id {
    let contact = runtime::alloc_instance(runtime::class_named("SKPhysicsContact"));
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(contact, state);
    contact
}

/// Removes `object` from world, contact, and joint tables on deallocation.
pub(super) fn cleanup_world(object: Id) {
    if let Some(map) = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
    if let Some(map) = JOINTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
}

/// Registers `SKPhysicsWorld`, `SKPhysicsContact`, and all `SKPhysicsJoint*` classes.
pub(super) fn register() {
    let world_class = define_class("SKPhysicsWorld", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        world_class,
        &[
            ("gravity", world_gravity as usize),
            ("setGravity:", world_set_gravity as usize),
            ("speed", world_speed as usize),
            ("setSpeed:", world_set_speed as usize),
            ("contactDelegate", world_contact_delegate as usize),
            ("setContactDelegate:", world_set_contact_delegate as usize),
            ("addJoint:", world_add_joint as usize),
            ("removeJoint:", world_remove_joint as usize),
            ("removeAllJoints", world_remove_all_joints as usize),
            ("bodyAtPoint:", physics_queries::world_body_at_point as usize),
            ("bodyInRect:", physics_queries::world_body_in_rect as usize),
            (
                "enumerateBodiesAtPoint:usingBlock:",
                physics_queries::world_enumerate_point as usize,
            ),
            (
                "enumerateBodiesInRect:usingBlock:",
                physics_queries::world_enumerate_rect as usize,
            ),
            ("bodyAlongRayStart:end:", physics_queries::world_body_along_ray as usize),
            (
                "enumerateBodiesAlongRayStart:end:usingBlock:",
                physics_queries::world_enumerate_ray as usize,
            ),
        ],
    );

    let contact_class = define_class("SKPhysicsContact", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        contact_class,
        &[
            ("bodyA", contact_body_first as usize),
            ("bodyB", contact_body_second as usize),
            ("contactPoint", contact_point as usize),
            ("contactNormal", contact_normal as usize),
            ("collisionImpulse", contact_collision_impulse as usize),
        ],
    );

    register_joints();
}

fn register_joints() {
    let joint = define_class("SKPhysicsJoint", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        joint,
        &[
            ("bodyA", joint_body_first as usize),
            ("setBodyA:", joint_set_body_first as usize),
            ("bodyB", joint_body_second as usize),
            ("setBodyB:", joint_set_body_second as usize),
        ],
    );

    let pin = define_class("SKPhysicsJointPin", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(pin, &[("jointWithBodyA:bodyB:anchor:", joint_pin_factory as usize)]);
    methods(
        pin,
        &[
            ("shouldEnableLimits", joint_limits_enabled as usize),
            ("setShouldEnableLimits:", joint_set_limits_enabled as usize),
            ("lowerAngleLimit", joint_lower_limit as usize),
            ("setLowerAngleLimit:", joint_set_lower_limit as usize),
            ("upperAngleLimit", joint_upper_limit as usize),
            ("setUpperAngleLimit:", joint_set_upper_limit as usize),
            ("frictionTorque", joint_friction_torque as usize),
            ("setFrictionTorque:", joint_set_friction_torque as usize),
        ],
    );

    let fixed = define_class("SKPhysicsJointFixed", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(fixed, &[("jointWithBodyA:bodyB:anchor:", joint_pin_factory as usize)]);

    let spring = define_class("SKPhysicsJointSpring", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(
        spring,
        &[(
            "jointWithBodyA:bodyB:anchorA:anchorB:",
            joint_two_anchor_factory as usize,
        )],
    );
    methods(
        spring,
        &[
            ("damping", joint_damping as usize),
            ("setDamping:", joint_set_damping as usize),
            ("frequency", joint_frequency as usize),
            ("setFrequency:", joint_set_frequency as usize),
        ],
    );

    let limit = define_class("SKPhysicsJointLimit", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(
        limit,
        &[(
            "jointWithBodyA:bodyB:anchorA:anchorB:",
            joint_two_anchor_factory as usize,
        )],
    );
    methods(
        limit,
        &[
            ("maxLength", joint_max_length as usize),
            ("setMaxLength:", joint_set_max_length as usize),
        ],
    );

    let sliding = define_class("SKPhysicsJointSliding", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(
        sliding,
        &[("jointWithBodyA:bodyB:anchor:axis:", joint_sliding_factory as usize)],
    );
    methods(
        sliding,
        &[
            ("shouldEnableLimits", joint_limits_enabled as usize),
            ("setShouldEnableLimits:", joint_set_limits_enabled as usize),
            ("lowerDistanceLimit", joint_lower_limit as usize),
            ("setLowerDistanceLimit:", joint_set_lower_limit as usize),
            ("upperDistanceLimit", joint_upper_limit as usize),
            ("setUpperDistanceLimit:", joint_set_upper_limit as usize),
        ],
    );
}

extern "C" fn world_gravity(this: Id, _selector: Sel) -> Vector {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(
            Vector {
                x: 0.0,
                y: DEFAULT_GRAVITY_Y,
            },
            |world| world.gravity,
        )
}

extern "C" fn world_set_gravity(this: Id, _selector: Sel, gravity: Vector) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.gravity = gravity;
    }
}

extern "C" fn world_speed(this: Id, _selector: Sel) -> f64 {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(1.0, |world| world.speed)
}

extern "C" fn world_set_speed(this: Id, _selector: Sel, speed: f64) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.speed = speed.max(0.0);
    }
}

extern "C" fn world_contact_delegate(this: Id, _selector: Sel) -> Id {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |world| world.contact_delegate)
}

extern "C" fn world_set_contact_delegate(this: Id, _selector: Sel, delegate: Id) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.contact_delegate = delegate;
    }
}

extern "C" fn world_add_joint(this: Id, _selector: Sel, joint: Id) {
    if joint == 0 {
        return;
    }
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        if !world.joints.contains(&joint) {
            world.joints.push(joint);
        }
    }
}

extern "C" fn world_remove_joint(this: Id, _selector: Sel, joint: Id) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.joints.retain(|&item| item != joint);
    }
}

extern "C" fn world_remove_all_joints(this: Id, _selector: Sel) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.joints.clear();
    }
}

extern "C" fn contact_body_first(this: Id, _selector: Sel) -> Id {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |contact| contact.body_first)
}

extern "C" fn contact_body_second(this: Id, _selector: Sel) -> Id {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |contact| contact.body_second)
}

extern "C" fn contact_point(this: Id, _selector: Sel) -> Point {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or_else(Point::default, |contact| contact.contact_point)
}

extern "C" fn contact_normal(this: Id, _selector: Sel) -> Vector {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or_else(Vector::default, |contact| contact.contact_normal)
}

extern "C" fn contact_collision_impulse(this: Id, _selector: Sel) -> f64 {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0.0, |contact| contact.collision_impulse)
}

fn store_joint(class: Class, state: PhysicsJointState) -> Id {
    let instance = runtime::alloc_instance(class);
    JOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, state);
    instance
}

extern "C" fn joint_pin_factory(class: Class, _selector: Sel, body_first: Id, body_second: Id, _anchor: Point) -> Id {
    store_joint(
        class,
        PhysicsJointState {
            body_first,
            body_second,
            damping: 0.0,
            frequency: 0.0,
            max_length: 0.0,
            friction_torque: 0.0,
            should_enable_limits: false,
            lower_limit: 0.0,
            upper_limit: 0.0,
        },
    )
}

extern "C" fn joint_two_anchor_factory(
    class: Class,
    _selector: Sel,
    body_first: Id,
    body_second: Id,
    anchor_first: Point,
    anchor_second: Point,
) -> Id {
    let delta_x = anchor_second.x - anchor_first.x;
    let delta_y = anchor_second.y - anchor_first.y;
    store_joint(
        class,
        PhysicsJointState {
            body_first,
            body_second,
            damping: 0.0,
            frequency: 0.0,
            max_length: (delta_x * delta_x + delta_y * delta_y).sqrt(),
            friction_torque: 0.0,
            should_enable_limits: false,
            lower_limit: 0.0,
            upper_limit: 0.0,
        },
    )
}

extern "C" fn joint_sliding_factory(
    class: Class,
    _selector: Sel,
    body_first: Id,
    body_second: Id,
    anchor: Point,
    _axis: Vector,
) -> Id {
    joint_pin_factory(class, 0, body_first, body_second, anchor)
}

fn read_joint<ResultType>(
    joint: Id,
    read: impl FnOnce(&PhysicsJointState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = JOINTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&joint))
        .map(read)
        .unwrap_or(fallback)
}

fn with_joint_mut(joint: Id, update: impl FnOnce(&mut PhysicsJointState)) {
    let mut guard = JOINTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&joint)) {
        update(state);
    }
}

extern "C" fn joint_body_first(this: Id, _selector: Sel) -> Id {
    read_joint(this, |state| state.body_first, 0)
}

extern "C" fn joint_set_body_first(this: Id, _selector: Sel, body: Id) {
    with_joint_mut(this, |state| state.body_first = body);
}

extern "C" fn joint_body_second(this: Id, _selector: Sel) -> Id {
    read_joint(this, |state| state.body_second, 0)
}

extern "C" fn joint_set_body_second(this: Id, _selector: Sel, body: Id) {
    with_joint_mut(this, |state| state.body_second = body);
}

extern "C" fn joint_damping(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.damping, 0.0)
}

extern "C" fn joint_set_damping(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.damping = value);
}

extern "C" fn joint_frequency(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.frequency, 0.0)
}

extern "C" fn joint_set_frequency(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.frequency = value);
}

extern "C" fn joint_max_length(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.max_length, 0.0)
}

extern "C" fn joint_set_max_length(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.max_length = value.max(0.0));
}

extern "C" fn joint_friction_torque(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.friction_torque, 0.0)
}

extern "C" fn joint_set_friction_torque(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.friction_torque = value);
}

extern "C" fn joint_limits_enabled(this: Id, _selector: Sel) -> bool {
    read_joint(this, |state| state.should_enable_limits, false)
}

extern "C" fn joint_set_limits_enabled(this: Id, _selector: Sel, enabled: u8) {
    with_joint_mut(this, |state| state.should_enable_limits = enabled != 0);
}

extern "C" fn joint_lower_limit(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.lower_limit, 0.0)
}

extern "C" fn joint_set_lower_limit(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.lower_limit = value);
}

extern "C" fn joint_upper_limit(this: Id, _selector: Sel) -> f64 {
    read_joint(this, |state| state.upper_limit, 0.0)
}

extern "C" fn joint_set_upper_limit(this: Id, _selector: Sel, value: f64) {
    with_joint_mut(this, |state| state.upper_limit = value);
}
