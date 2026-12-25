//! `SCNConstraint` and its kinds: what a game sets to keep a node looking at another, near it, or facing the camera.
//!
//! Used by `super::register`, and by `super::held_nodes`, which reads the settings through `rule_of`. Uses
//! `super::math`, `crate::apple::shared`, `crate::apple_objects::runtime` and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Rule` and `Constraint`, `register`, `rule_of`, and the methods.
//!
//! `SCNSliderConstraint` and `SCNAvoidOccluderConstraint` only remember their settings.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::math::{ScnVector3, ScnVector4, VECTOR3_ONE, VECTOR3_ZERO};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_setting, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const INSTANCE_SIZE: usize = 8;
/// `SCNBillboardAxisAll`.
const ALL_AXES: usize = 7;
/// Apple's "no limit", `MAXFLOAT`.
const NO_LIMIT: f64 = f32::MAX as f64;
const DEFAULT_DAMPING: f64 = 0.1;
/// How far a joint may turn unless the game says otherwise, in degrees.
const WHOLE_TURN: f64 = 180.0;
const KIND: &str = "scnConstraintKind";
const BLOCK: &str = "scnConstraintBlock";
const IN_WORLD: &str = "scnConstraintInWorld";
const FRONT: ScnVector3 = ScnVector3 {
    x: 0.0,
    y: 0.0,
    z: -1.0,
};
const UP: ScnVector3 = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
const NO_TURN: ScnVector4 = ScnVector4 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    w: 1.0,
};

/// The kinds, by the number kept under `KIND`.
const LOOK_AT: u64 = 1;
const BILLBOARD: u64 = 2;
const DISTANCE: u64 = 3;
const REPLICATE: u64 = 4;
const ACCELERATE: u64 = 5;
const REACH: u64 = 6;
const TRANSFORM_BLOCK: u64 = 7;
const POSITION_BLOCK: u64 = 8;
const ORIENTATION_BLOCK: u64 = 9;

/// Which part of a node a game's own block changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Changes {
    Transform,
    Position,
    Orientation,
}

/// What a constraint asks for.
#[derive(Clone, Debug)]
pub(super) enum Rule {
    LookAt {
        target: Id,
        offset: ScnVector3,
        front: ScnVector3,
        /// Where up is, for a node that must not lean.
        up: Option<ScnVector3>,
    },
    Billboard {
        free_axes: usize,
    },
    Distance {
        target: Id,
        least: f64,
        most: f64,
    },
    /// Each part that follows the target, with what is added to it.
    Replicate {
        target: Id,
        turn: Option<ScnVector4>,
        place: Option<ScnVector3>,
        size: Option<ScnVector3>,
    },
    Accelerate {
        most_acceleration: f64,
        most_velocity: f64,
        slow_down_within: f64,
        damping: f64,
    },
    /// Turns the joints from `root` down to the node until the node is at `place`.
    Reach {
        root: Id,
        place: ScnVector3,
    },
    Block {
        changes: Changes,
        in_world: bool,
        block: usize,
    },
}

#[derive(Clone, Debug)]
pub(super) struct Constraint {
    pub(super) rule: Rule,
    /// From 0, no effect, to 1.
    pub(super) influence: f32,
    /// Whether each frame goes on from where the last one held the node.
    pub(super) incremental: bool,
}

/// Whether any constraint was ever made, so that other games look no further.
static ANY: AtomicBool = AtomicBool::new(false);
/// How far each joint may turn, in degrees, by constraint and joint.
static MOST_TURNS: Mutex<Option<HashMap<(Id, Id), f64>>> = Mutex::new(None);

pub(super) fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// Defines the constraint classes.
pub(super) fn register() {
    let base = define_class("SCNConstraint", "NSObject", INSTANCE_SIZE);
    stored_settings(
        base,
        &[
            ("influenceFactor", Setting::Number(1.0)),
            ("isEnabled", Setting::Flag(true)),
            ("isIncremental", Setting::Flag(true)),
        ],
    );
    let define = |name: &str, makers: &[(&str, usize)], settings: &[(&'static str, Setting)]| {
        let class = define_class(name, "SCNConstraint", INSTANCE_SIZE);
        class_methods(class, makers);
        stored_settings(class, settings);
        class
    };
    let look_at_class = define(
        "SCNLookAtConstraint",
        &[("lookAtConstraintWithTarget:", look_at as usize)],
        &[("target", Setting::Object), ("gimbalLockEnabled", Setting::Flag(false))],
    );
    methods(
        look_at_class,
        &[
            ("targetOffset", target_offset as usize),
            ("setTargetOffset:", set_target_offset as usize),
            ("localFront", local_front as usize),
            ("setLocalFront:", set_local_front as usize),
            ("worldUp", world_up as usize),
            ("setWorldUp:", set_world_up as usize),
        ],
    );
    define(
        "SCNBillboardConstraint",
        &[("billboardConstraint", billboard as usize)],
        &[("freeAxes", Setting::Integer(ALL_AXES as isize))],
    );
    define(
        "SCNDistanceConstraint",
        &[("distanceConstraintWithTarget:", distance as usize)],
        &[
            ("target", Setting::Object),
            ("minimumDistance", Setting::Number(0.0)),
            ("maximumDistance", Setting::Number(NO_LIMIT)),
        ],
    );
    let replicator = define(
        "SCNReplicatorConstraint",
        &[("replicatorConstraintWithTarget:", replicate as usize)],
        &[
            ("target", Setting::Object),
            ("replicatesOrientation", Setting::Flag(true)),
            ("replicatesPosition", Setting::Flag(true)),
            ("replicatesScale", Setting::Flag(true)),
        ],
    );
    methods(
        replicator,
        &[
            ("orientationOffset", orientation_offset as usize),
            ("setOrientationOffset:", set_orientation_offset as usize),
            ("positionOffset", position_offset as usize),
            ("setPositionOffset:", set_position_offset as usize),
            ("scaleOffset", scale_offset as usize),
            ("setScaleOffset:", set_scale_offset as usize),
        ],
    );
    define(
        "SCNAccelerationConstraint",
        &[("accelerationConstraint", accelerate as usize)],
        &[
            ("maximumLinearAcceleration", Setting::Number(NO_LIMIT)),
            ("maximumLinearVelocity", Setting::Number(NO_LIMIT)),
            ("decelerationDistance", Setting::Number(0.0)),
            ("damping", Setting::Number(DEFAULT_DAMPING)),
        ],
    );
    let reach_class = define(
        "SCNIKConstraint",
        &[("inverseKinematicsConstraintWithChainRootNode:", reach as usize)],
        &[("chainRootNode", Setting::Object)],
    );
    methods(
        reach_class,
        &[
            ("initWithChainRootNode:", reach_init as usize),
            ("targetPosition", target_position as usize),
            ("setTargetPosition:", set_target_position as usize),
            ("maxAllowedRotationAngleForJoint:", most_turn as usize),
            ("setMaxAllowedRotationAngle:forJoint:", set_most_turn as usize),
        ],
    );
    define(
        "SCNTransformConstraint",
        &[
            ("transformConstraintInWorldSpace:withBlock:", transform_block as usize),
            ("positionConstraintInWorldSpace:withBlock:", position_block as usize),
            (
                "orientationConstraintInWorldSpace:withBlock:",
                orientation_block as usize,
            ),
        ],
        &[],
    );
    let slider = define(
        "SCNSliderConstraint",
        &[("sliderConstraint", plain as usize)],
        &[
            ("collisionCategoryBitMask", Setting::Integer(0)),
            ("radius", Setting::Number(1.0)),
        ],
    );
    methods(
        slider,
        &[
            ("offset", slider_offset as usize),
            ("setOffset:", set_slider_offset as usize),
        ],
    );
    define(
        "SCNAvoidOccluderConstraint",
        &[("avoidOccluderConstraintWithTarget:", with_target as usize)],
        &[
            ("target", Setting::Object),
            ("delegate", Setting::Weak),
            ("occluderCategoryBitMask", Setting::Integer(1)),
            ("bias", Setting::Number(0.0)),
        ],
    );
    runtime::on_object_finished(|object| {
        if any() {
            let mut turns = MOST_TURNS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(turns) = turns.as_mut() {
                turns.retain(|&(constraint, joint), _| constraint != object && joint != object);
            }
        }
    });
}

// ----- Reading a constraint -----

fn number(constraint: Id, key: &'static str, unset: f64) -> f64 {
    stored_setting(constraint, key).map_or(unset, f64::from_bits)
}

fn flag(constraint: Id, key: &'static str, unset: bool) -> bool {
    stored_setting(constraint, key).map_or(unset, |value| value != 0)
}

fn object(constraint: Id, key: &'static str) -> Id {
    property_get(constraint, key).unwrap_or(0) as Id
}

/// What `constraint` asks for right now; `None` when it is off or has no effect here.
pub(super) fn rule_of(constraint: Id) -> Option<Constraint> {
    let influence = number(constraint, "influenceFactor", 1.0).clamp(0.0, 1.0) as f32;
    if !flag(constraint, "isEnabled", true) || influence.is_nan() || influence == 0.0 {
        return None;
    }
    let target = object(constraint, "target");
    let block = |changes: Changes| Rule::Block {
        changes,
        in_world: property_get(constraint, IN_WORLD).is_some_and(|value| value != 0),
        block: object(constraint, BLOCK),
    };
    let kind = property_get(constraint, KIND)?;
    let rule = match kind {
        LOOK_AT => Rule::LookAt {
            target,
            offset: target_offset(constraint, 0),
            front: local_front(constraint, 0),
            up: flag(constraint, "gimbalLockEnabled", false).then(|| world_up(constraint, 0)),
        },
        BILLBOARD => Rule::Billboard {
            free_axes: property_get(constraint, "freeAxes").map_or(ALL_AXES, |axes| axes as usize),
        },
        DISTANCE => Rule::Distance {
            target,
            least: number(constraint, "minimumDistance", 0.0),
            most: number(constraint, "maximumDistance", NO_LIMIT),
        },
        REPLICATE => Rule::Replicate {
            target,
            turn: flag(constraint, "replicatesOrientation", true).then(|| orientation_offset(constraint, 0)),
            place: flag(constraint, "replicatesPosition", true).then(|| position_offset(constraint, 0)),
            size: flag(constraint, "replicatesScale", true).then(|| scale_offset(constraint, 0)),
        },
        ACCELERATE => Rule::Accelerate {
            most_acceleration: number(constraint, "maximumLinearAcceleration", NO_LIMIT),
            most_velocity: number(constraint, "maximumLinearVelocity", NO_LIMIT),
            slow_down_within: number(constraint, "decelerationDistance", 0.0),
            damping: number(constraint, "damping", DEFAULT_DAMPING),
        },
        REACH => Rule::Reach {
            root: object(constraint, "chainRootNode"),
            place: target_position(constraint, 0),
        },
        TRANSFORM_BLOCK => block(Changes::Transform),
        POSITION_BLOCK => block(Changes::Position),
        ORIENTATION_BLOCK => block(Changes::Orientation),
        _ => return None,
    };
    let has_what_it_needs = match rule {
        Rule::LookAt { target, .. } | Rule::Distance { target, .. } | Rule::Replicate { target, .. } => target != 0,
        Rule::Reach { root, .. } => root != 0,
        Rule::Block { block, .. } => block != 0,
        Rule::Billboard { .. } | Rule::Accelerate { .. } => true,
    };
    has_what_it_needs.then_some(Constraint {
        rule,
        influence,
        incremental: flag(constraint, "isIncremental", true),
    })
}

/// How far `joint` may turn, in degrees.
pub(super) fn most_turn_of(constraint: Id, joint: Id) -> f64 {
    let turns = MOST_TURNS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = turns.as_ref().and_then(|turns| turns.get(&(constraint, joint)));
    known.copied().unwrap_or(WHOLE_TURN)
}

// ----- Vectors, two numbers to a property -----

fn read_vector(constraint: Id, [first, second]: [&'static str; 2], unset: ScnVector4) -> ScnVector4 {
    let Some((first, second)) = property_get(constraint, first).zip(property_get(constraint, second)) else {
        return unset;
    };
    let half = |pair: u64, shift: u32| f32::from_bits((pair >> shift) as u32);
    ScnVector4 {
        x: half(first, 0),
        y: half(first, u32::BITS),
        z: half(second, 0),
        w: half(second, u32::BITS),
    }
}

fn write_vector(constraint: Id, [first, second]: [&'static str; 2], value: ScnVector4) {
    let pair = |low: f32, high: f32| u64::from(low.to_bits()) | (u64::from(high.to_bits()) << u32::BITS);
    property_set(constraint, first, pair(value.x, value.y));
    property_set(constraint, second, pair(value.z, value.w));
}

fn widened(vector: ScnVector3) -> ScnVector4 {
    ScnVector4 {
        x: vector.x,
        y: vector.y,
        z: vector.z,
        w: 0.0,
    }
}

/// A getter and a setter for a vector that is only remembered.
macro_rules! vector_setting {
    ($get:ident, $set:ident, $key:literal, $unset:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> ScnVector3 {
            let found = read_vector(this, [$key, concat!($key, ".z")], widened($unset));
            ScnVector3 {
                x: found.x,
                y: found.y,
                z: found.z,
            }
        }

        extern "C" fn $set(this: Id, _: Sel, value: ScnVector3) {
            write_vector(this, [$key, concat!($key, ".z")], widened(value));
        }
    };
}

vector_setting!(target_offset, set_target_offset, "targetOffset", VECTOR3_ZERO);
vector_setting!(local_front, set_local_front, "localFront", FRONT);
vector_setting!(world_up, set_world_up, "worldUp", UP);
vector_setting!(position_offset, set_position_offset, "positionOffset", VECTOR3_ZERO);
vector_setting!(scale_offset, set_scale_offset, "scaleOffset", VECTOR3_ONE);
vector_setting!(target_position, set_target_position, "targetPosition", VECTOR3_ZERO);
vector_setting!(slider_offset, set_slider_offset, "sliderOffset", VECTOR3_ZERO);

extern "C" fn orientation_offset(this: Id, _: Sel) -> ScnVector4 {
    read_vector(this, ["orientationOffset", "orientationOffset.z"], NO_TURN)
}

extern "C" fn set_orientation_offset(this: Id, _: Sel, value: ScnVector4) {
    write_vector(this, ["orientationOffset", "orientationOffset.z"], value);
}

// ----- Making constraints -----

fn make(class: Class, kind: u64) -> Id {
    ANY.store(true, Ordering::Relaxed);
    let made = runtime::alloc_instance(class);
    property_set(made, KIND, kind);
    counted::autorelease(made)
}

extern "C" fn plain(class: Class, _: Sel) -> Id {
    make(class, 0)
}

extern "C" fn with_target(class: Class, _: Sel, target: Id) -> Id {
    make_with_target(class, 0, target)
}

fn make_with_target(class: Class, kind: u64, target: Id) -> Id {
    let made = make(class, kind);
    property_set_object(made, "target", target);
    made
}

extern "C" fn look_at(class: Class, _: Sel, target: Id) -> Id {
    make_with_target(class, LOOK_AT, target)
}

extern "C" fn distance(class: Class, _: Sel, target: Id) -> Id {
    make_with_target(class, DISTANCE, target)
}

extern "C" fn replicate(class: Class, _: Sel, target: Id) -> Id {
    make_with_target(class, REPLICATE, target)
}

extern "C" fn billboard(class: Class, _: Sel) -> Id {
    make(class, BILLBOARD)
}

extern "C" fn accelerate(class: Class, _: Sel) -> Id {
    make(class, ACCELERATE)
}

extern "C" fn reach(class: Class, selector: Sel, root: Id) -> Id {
    reach_init(make(class, REACH), selector, root)
}

extern "C" fn reach_init(this: Id, _: Sel, root: Id) -> Id {
    ANY.store(true, Ordering::Relaxed);
    property_set(this, KIND, REACH);
    property_set_object(this, "chainRootNode", root);
    this
}

extern "C" fn most_turn(this: Id, _: Sel, joint: Id) -> f64 {
    most_turn_of(this, joint)
}

extern "C" fn set_most_turn(this: Id, _: Sel, degrees: f64, joint: Id) {
    let mut turns = MOST_TURNS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    turns.get_or_insert_with(HashMap::new).insert((this, joint), degrees);
}

fn make_with_block(class: Class, kind: u64, in_world: u8, block: usize) -> Id {
    let made = make(class, kind);
    property_set(made, IN_WORLD, u64::from(in_world != 0));
    // The property keeps the copy, so the copy's own reference goes.
    let copied = mach::block_copy(block as *mut _);
    property_set_object(made, BLOCK, copied as Id);
    mach::block_release(copied);
    made
}

extern "C" fn transform_block(class: Class, _: Sel, in_world: u8, block: usize) -> Id {
    make_with_block(class, TRANSFORM_BLOCK, in_world, block)
}

extern "C" fn position_block(class: Class, _: Sel, in_world: u8, block: usize) -> Id {
    make_with_block(class, POSITION_BLOCK, in_world, block)
}

extern "C" fn orientation_block(class: Class, _: Sel, in_world: u8, block: usize) -> Id {
    make_with_block(class, ORIENTATION_BLOCK, in_world, block)
}
