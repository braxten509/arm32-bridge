//! `SKPhysicsJoint` and its kinds: pins, fixed joints, springs, ropes (limits) and sliders.
//!
//! Used by `physics_world` (`register_joints`, `make_joint`) and `physics_engine` (`joints_between`,
//! `note_reactions`). Uses `super::{physics, physics_engine, physics_shapes, rigid_bodies}`,
//! `crate::apple::shared::object` and `crate::apple_objects::runtime`.
//!
//! A joint takes hold of its bodies where they are when it is added to the world.
//!
//! Main parts, in order: `PhysicsJointState`, what the physics asks, `register_joints`, making
//! joints, and their properties.

use std::collections::HashMap;
use std::sync::Mutex;

use super::physics::{body_node_of, with_body_mut, PIXELS_PER_METER};
use super::physics_engine::place_of;
use super::physics_shapes::metres;
use super::rigid_bodies::bodies::Body;
use super::rigid_bodies::joints::{Held, Joint, Kind};
use super::rigid_bodies::vectors::direction;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Which class of joint it is.
#[derive(Clone, Copy, PartialEq)]
enum JointClass {
    Pin,
    Fixed,
    Spring,
    Limit,
    Sliding,
}

/// Where a joint took hold: a point of each body and the angle between them.
#[derive(Clone, Copy)]
struct Hold {
    anchors: (Vector, Vector),
    angle: f64,
    /// How far apart the points were, in metres, and the sliding axis in the first body's directions.
    length: f64,
    axis: Vector,
}

/// Stored state for `SKPhysicsJoint` and its subclasses.
#[derive(Clone)]
struct PhysicsJointState {
    class: JointClass,
    body_first: Id,
    body_second: Id,
    /// In the scene.
    anchors: (Point, Point),
    axis: Vector,
    hold: Option<Hold>,
    damping: f64,
    frequency: f64,
    /// In points; none until the game sets it: as far apart as the points are.
    max_length: Option<f64>,
    friction_torque: f64,
    rotation_speed: f64,
    should_enable_limits: bool,
    lower_limit: f64,
    upper_limit: f64,
    reaction_force: Vector,
    reaction_torque: f64,
}

static JOINTS: Mutex<Option<HashMap<Id, PhysicsJointState>>> = Mutex::new(None);

/// Forgets a joint that is gone.
pub(super) fn cleanup_joint(object: Id) {
    if let Some(map) = JOINTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
}

/// Takes hold of the joint's bodies where they are now, and wakes them.
pub(super) fn hold_bodies(joint: Id) {
    let Some(state) = read_joint(joint, |state| Some(state.clone()), None) else {
        return;
    };
    let nodes = (body_node_of(state.body_first), body_node_of(state.body_second));
    if nodes.0 == 0 || nodes.1 == 0 {
        return;
    }
    let ((first, first_angle), (second, second_angle)) = (place_of(nodes.0), place_of(nodes.1));
    let at = (
        metres(state.anchors.0.x, state.anchors.0.y),
        metres(state.anchors.1.x, state.anchors.1.y),
    );
    let hold = Hold {
        anchors: (first.undo(at.0), second.undo(at.1)),
        angle: second_angle - first_angle,
        length: direction(at.1 - at.0).1,
        axis: first.turn.undo(direction(state.axis).0),
    };
    with_joint_mut(joint, |state| state.hold = Some(hold));
    wake_bodies(joint);
}

pub(super) fn joins(joint: Id, body: Id) -> bool {
    read_joint(
        joint,
        |state| state.body_first == body || state.body_second == body,
        false,
    )
}

pub(super) fn wake_bodies(joint: Id) {
    let pair = read_joint(joint, |state| (state.body_first, state.body_second), (0, 0));
    for body in [pair.0, pair.1] {
        with_body_mut(body, |state| state.wake());
    }
}

/// The joints whose bodies are both in the scene, for the physics.
pub(super) fn joints_between(joints: &[Id], bodies: &[Body]) -> Vec<Joint> {
    let places: HashMap<Id, usize> = bodies
        .iter()
        .enumerate()
        .map(|(place, body)| (body.key, place))
        .collect();
    joints
        .iter()
        .filter_map(|&joint| {
            if read_joint(joint, |state| state.hold.is_none(), false) {
                hold_bodies(joint);
            }
            let state = read_joint(joint, |state| Some(state.clone()), None)?;
            let place = |body: Id| places.get(&body).copied();
            let pair = (place(state.body_first)?, place(state.body_second)?);
            let hold = state.hold.filter(|_| pair.0 != pair.1)?;
            let limits = |scale: f64| {
                state
                    .should_enable_limits
                    .then_some((state.lower_limit * scale, state.upper_limit * scale))
            };
            Some(Joint {
                key: joint,
                pair,
                anchors: hold.anchors,
                angle: hold.angle,
                kind: match state.class {
                    JointClass::Pin => Kind::Pin {
                        limits: limits(1.0),
                        speed: state.rotation_speed,
                        strength: state.friction_torque,
                    },
                    JointClass::Fixed => Kind::Fixed,
                    JointClass::Spring => Kind::Spring {
                        length: hold.length,
                        frequency: state.frequency,
                        damping: state.damping,
                    },
                    JointClass::Limit => Kind::Rope {
                        longest: state.max_length.map_or(hold.length, |length| length / PIXELS_PER_METER),
                    },
                    JointClass::Sliding => Kind::Slider {
                        axis: hold.axis,
                        limits: limits(1.0 / PIXELS_PER_METER),
                    },
                },
                held: Held::default(),
            })
        })
        .collect()
}

/// Keeps what each joint gave, for the game to ask.
pub(super) fn note_reactions(joints: &[Joint], bodies: &[Body], step: f64) {
    for joint in joints {
        let (force, torque) = joint.reaction(bodies, step);
        with_joint_mut(joint.key, |state| {
            state.reaction_force = force * PIXELS_PER_METER;
            state.reaction_torque = torque;
        });
    }
}

/// Registers `SKPhysicsJoint` and its subclasses.
pub(super) fn register_joints() {
    let joint = define_class("SKPhysicsJoint", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        joint,
        &[
            ("bodyA", joint_body_first as usize),
            ("setBodyA:", joint_set_body_first as usize),
            ("bodyB", joint_body_second as usize),
            ("setBodyB:", joint_set_body_second as usize),
            ("reactionForce", joint_reaction_force as usize),
            ("reactionTorque", joint_reaction_torque as usize),
        ],
    );

    let pin = define_class("SKPhysicsJointPin", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(pin, &[("jointWithBodyA:bodyB:anchor:", make_pin as usize)]);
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
            ("rotationSpeed", joint_rotation_speed as usize),
            ("setRotationSpeed:", joint_set_rotation_speed as usize),
        ],
    );

    let fixed = define_class("SKPhysicsJointFixed", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(fixed, &[("jointWithBodyA:bodyB:anchor:", make_fixed as usize)]);

    let spring = define_class("SKPhysicsJointSpring", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(
        spring,
        &[("jointWithBodyA:bodyB:anchorA:anchorB:", make_spring as usize)],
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
    class_methods(limit, &[("jointWithBodyA:bodyB:anchorA:anchorB:", make_limit as usize)]);
    methods(
        limit,
        &[
            ("maxLength", joint_max_length as usize),
            ("setMaxLength:", joint_set_max_length as usize),
        ],
    );

    let sliding = define_class("SKPhysicsJointSliding", "SKPhysicsJoint", OBJECT_INSTANCE_SIZE);
    class_methods(sliding, &[("jointWithBodyA:bodyB:anchor:axis:", make_sliding as usize)]);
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

// ----- Making joints -----

fn store_joint(class: Class, kind: JointClass, bodies: (Id, Id), anchors: (Point, Point), axis: Vector) -> Id {
    let instance = runtime::alloc_instance(class);
    JOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            instance,
            PhysicsJointState {
                class: kind,
                body_first: bodies.0,
                body_second: bodies.1,
                anchors,
                axis,
                hold: None,
                damping: 0.0,
                frequency: 0.0,
                max_length: None,
                friction_torque: 0.0,
                rotation_speed: 0.0,
                should_enable_limits: false,
                lower_limit: 0.0,
                upper_limit: 0.0,
                reaction_force: Vector::default(),
                reaction_torque: 0.0,
            },
        );
    instance
}

extern "C" fn make_pin(class: Class, _: Sel, first: Id, second: Id, anchor: Point) -> Id {
    store_joint(
        class,
        JointClass::Pin,
        (first, second),
        (anchor, anchor),
        Vector::default(),
    )
}

extern "C" fn make_fixed(class: Class, _: Sel, first: Id, second: Id, anchor: Point) -> Id {
    store_joint(
        class,
        JointClass::Fixed,
        (first, second),
        (anchor, anchor),
        Vector::default(),
    )
}

extern "C" fn make_spring(class: Class, _: Sel, first: Id, second: Id, at_first: Point, at_second: Point) -> Id {
    store_joint(
        class,
        JointClass::Spring,
        (first, second),
        (at_first, at_second),
        Vector::default(),
    )
}

extern "C" fn make_limit(class: Class, _: Sel, first: Id, second: Id, at_first: Point, at_second: Point) -> Id {
    store_joint(
        class,
        JointClass::Limit,
        (first, second),
        (at_first, at_second),
        Vector::default(),
    )
}

extern "C" fn make_sliding(class: Class, _: Sel, first: Id, second: Id, anchor: Point, axis: Vector) -> Id {
    store_joint(class, JointClass::Sliding, (first, second), (anchor, anchor), axis)
}

// ----- Properties -----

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

/// Changes a joint and wakes its bodies, which may have to move now.
fn change(joint: Id, update: impl FnOnce(&mut PhysicsJointState)) {
    with_joint_mut(joint, update);
    wake_bodies(joint);
}

extern "C" fn joint_body_first(this: Id, _: Sel) -> Id {
    read_joint(this, |state| state.body_first, 0)
}

extern "C" fn joint_set_body_first(this: Id, _: Sel, body: Id) {
    change(this, |state| (state.body_first, state.hold) = (body, None));
}

extern "C" fn joint_body_second(this: Id, _: Sel) -> Id {
    read_joint(this, |state| state.body_second, 0)
}

extern "C" fn joint_set_body_second(this: Id, _: Sel, body: Id) {
    change(this, |state| (state.body_second, state.hold) = (body, None));
}

extern "C" fn joint_reaction_force(this: Id, _: Sel) -> Vector {
    read_joint(this, |state| state.reaction_force, Vector::default())
}

extern "C" fn joint_reaction_torque(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.reaction_torque, 0.0)
}

extern "C" fn joint_damping(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.damping, 0.0)
}

extern "C" fn joint_set_damping(this: Id, _: Sel, value: f64) {
    change(this, |state| state.damping = value);
}

extern "C" fn joint_frequency(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.frequency, 0.0)
}

extern "C" fn joint_set_frequency(this: Id, _: Sel, value: f64) {
    change(this, |state| state.frequency = value);
}

extern "C" fn joint_max_length(this: Id, _: Sel) -> f64 {
    let between = |(a, b): (Point, Point)| ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
    read_joint(this, |state| state.max_length.unwrap_or(between(state.anchors)), 0.0)
}

extern "C" fn joint_set_max_length(this: Id, _: Sel, value: f64) {
    change(this, |state| state.max_length = Some(value.max(0.0)));
}

extern "C" fn joint_friction_torque(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.friction_torque, 0.0)
}

extern "C" fn joint_set_friction_torque(this: Id, _: Sel, value: f64) {
    change(this, |state| state.friction_torque = value);
}

extern "C" fn joint_rotation_speed(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.rotation_speed, 0.0)
}

extern "C" fn joint_set_rotation_speed(this: Id, _: Sel, value: f64) {
    change(this, |state| state.rotation_speed = value);
}

extern "C" fn joint_limits_enabled(this: Id, _: Sel) -> bool {
    read_joint(this, |state| state.should_enable_limits, false)
}

extern "C" fn joint_set_limits_enabled(this: Id, _: Sel, enabled: u8) {
    change(this, |state| state.should_enable_limits = enabled != 0);
}

extern "C" fn joint_lower_limit(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.lower_limit, 0.0)
}

extern "C" fn joint_set_lower_limit(this: Id, _: Sel, value: f64) {
    change(this, |state| state.lower_limit = value);
}

extern "C" fn joint_upper_limit(this: Id, _: Sel) -> f64 {
    read_joint(this, |state| state.upper_limit, 0.0)
}

extern "C" fn joint_set_upper_limit(this: Id, _: Sel, value: f64) {
    change(this, |state| state.upper_limit = value);
}
