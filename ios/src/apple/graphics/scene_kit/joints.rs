//! Joints that hold the bodies of a 3D scene together, wheels excepted.
//!
//! Used by `super::{register, force_fields}` and `super::physics_world`, once a step. Uses `super::{math, node, node_hierarchy,
//! physics}`, `crate::apple::shared::{described, object, properties}` and `crate::apple_objects::runtime`.
//!
//! A joint becomes a link between two solid bodies, which `super::solid_bodies` keeps together. What it held at first
//! (a point of the world, how far a slide was) is remembered for each world.
//!
//! Main parts, in order: the classes, vectors kept on an object, joints as links, and the methods.

use std::collections::HashMap;

use super::body_shapes::{place_and_scale, wide};
use super::math::{ScnMatrix4, ScnVector3, VECTOR3_ZERO};
use super::newer_values::mass_offset_of;
use super::node::node_world_matrix;
use super::solid_bodies::{Body, Link, LinkKind, Place, Turn, Vector};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "SCNPhysicsBehavior",
        ..BARE
    },
    Described {
        name: "SCNPhysicsHingeJoint",
        parent: "SCNPhysicsBehavior",
        properties: &[("bodyA", Strong), ("bodyB", Strong)],
        ..BARE
    },
    Described {
        name: "SCNPhysicsBallSocketJoint",
        parent: "SCNPhysicsBehavior",
        properties: &[("bodyA", Strong), ("bodyB", Strong)],
        ..BARE
    },
    Described {
        name: "SCNPhysicsSliderJoint",
        parent: "SCNPhysicsBehavior",
        properties: &[
            ("bodyA", Strong),
            ("bodyB", Strong),
            ("minimumLinearLimit", Real(f64::NEG_INFINITY)),
            ("maximumLinearLimit", Real(f64::INFINITY)),
            ("minimumAngularLimit", Real(-std::f64::consts::PI)),
            ("maximumAngularLimit", Real(std::f64::consts::PI)),
            ("motorTargetLinearVelocity", Real(0.0)),
            ("motorMaximumForce", Real(0.0)),
            ("motorTargetAngularVelocity", Real(0.0)),
            ("motorMaximumTorque", Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNPhysicsConeTwistJoint",
        parent: "SCNPhysicsBehavior",
        properties: &[
            ("bodyA", Strong),
            ("bodyB", Strong),
            ("maximumAngularLimit1", Real(0.0)),
            ("maximumAngularLimit2", Real(0.0)),
            ("maximumTwistAngle", Real(0.0)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let two = |class: &str| {
        class_methods(
            runtime::class_named(class),
            &[
                ("jointWithBodyA:axisA:anchorA:bodyB:axisB:anchorB:", with_axes as usize),
                ("jointWithBody:axis:anchor:", with_axis as usize),
            ],
        );
    };
    two("SCNPhysicsHingeJoint");
    two("SCNPhysicsSliderJoint");
    class_methods(
        runtime::class_named("SCNPhysicsBallSocketJoint"),
        &[
            ("jointWithBodyA:anchorA:bodyB:anchorB:", with_anchors as usize),
            ("jointWithBody:anchor:", with_anchor as usize),
        ],
    );
    class_methods(
        runtime::class_named("SCNPhysicsConeTwistJoint"),
        &[
            ("jointWithBodyA:frameA:bodyB:frameB:", with_frames as usize),
            ("jointWithBody:frame:", with_frame as usize),
        ],
    );
    for class in JOINTS {
        methods(
            runtime::class_named(class),
            &[
                ("anchorA", first_anchor as usize),
                ("setAnchorA:", set_first_anchor as usize),
                ("anchorB", second_anchor as usize),
                ("setAnchorB:", set_second_anchor as usize),
                ("axisA", first_axis as usize),
                ("setAxisA:", set_first_axis as usize),
                ("axisB", second_axis as usize),
                ("setAxisB:", set_second_axis as usize),
            ],
        );
    }
}

const JOINTS: [&str; 4] = [
    "SCNPhysicsHingeJoint",
    "SCNPhysicsBallSocketJoint",
    "SCNPhysicsSliderJoint",
    "SCNPhysicsConeTwistJoint",
];

// ----- Vectors kept on an object -----

pub(super) type Keys = [&'static str; 3];
const ANCHORS: [Keys; 2] = [
    ["anchorFirstX", "anchorFirstY", "anchorFirstZ"],
    ["anchorSecondX", "anchorSecondY", "anchorSecondZ"],
];
const AXES: [Keys; 2] = [
    ["axisFirstX", "axisFirstY", "axisFirstZ"],
    ["axisSecondX", "axisSecondY", "axisSecondZ"],
];

/// The second way of a joint's frame, across its axis; nothing for a joint that was made without frames.
const BESIDE: [Keys; 2] = [
    ["besideFirstX", "besideFirstY", "besideFirstZ"],
    ["besideSecondX", "besideSecondY", "besideSecondZ"],
];

pub(super) fn read(object: Id, keys: Keys, usual: ScnVector3) -> ScnVector3 {
    let part = |key, usual| property_get(object, key).map_or(usual, |bits| f32::from_bits(bits as u32));
    ScnVector3 {
        x: part(keys[0], usual.x),
        y: part(keys[1], usual.y),
        z: part(keys[2], usual.z),
    }
}

pub(super) fn write(object: Id, keys: Keys, value: ScnVector3) {
    for (key, part) in keys.into_iter().zip([value.x, value.y, value.z]) {
        property_set(object, key, u64::from(part.to_bits()));
    }
}

macro_rules! vector_property {
    ($get:ident, $set:ident, $keys:expr, $usual:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> ScnVector3 {
            read(this, $keys, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: ScnVector3) {
            write(this, $keys, value);
        }
    };
}
pub(super) use vector_property;

vector_property!(first_anchor, set_first_anchor, ANCHORS[0], VECTOR3_ZERO);
vector_property!(second_anchor, set_second_anchor, ANCHORS[1], VECTOR3_ZERO);
vector_property!(first_axis, set_first_axis, AXES[0], VECTOR3_ZERO);
vector_property!(second_axis, set_second_axis, AXES[1], VECTOR3_ZERO);

// ----- As links between solid bodies -----

/// Half a turn, just short of it: a limit from here on is none.
const STRAIGHT: f64 = std::f64::consts::PI - 1e-3;

/// What is remembered of a joint between frames.
pub(super) struct Jointed {
    /// The points and axes it was read from; other ones start it anew.
    given: [ScnVector3; 6],
    /// The joint seen from the second body, or from the world when there is none.
    second_place: Place,
    /// How far apart the points were along the axis at first.
    start: f64,
    pushes: Vec<f64>,
}

pub(super) fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// A turn whose x axis goes along `axis`, and whose y axis is as near to `beside` as can be.
fn turn_along(axis: Vector, beside: Vector) -> Turn {
    let x = axis.unit().unwrap_or(Vector::new(1.0, 0.0, 0.0));
    let y = (beside - x * beside.dot(x)).unit().unwrap_or(x.across()[0]);
    Turn::from_axes(x, y, x.cross(y))
}

/// The joints of a world as links between bodies, which stand in the order of `nodes`.
pub(super) fn links(
    behaviors: &[Id],
    nodes: &[(Id, Id)],
    bodies: &[Body],
    known: &mut HashMap<Id, Jointed>,
) -> Vec<Link> {
    known.retain(|joint, _| behaviors.contains(joint));
    let links = behaviors.iter().filter_map(|&joint| link(joint, nodes, bodies, known));
    links.collect()
}

/// Keeps the pushes for the next frame.
pub(super) fn remember(links: Vec<Link>, known: &mut HashMap<Id, Jointed>) {
    for link in links {
        if let Some(jointed) = known.get_mut(&(link.name as Id)) {
            jointed.pushes = link.pushes;
        }
    }
}

fn link(joint: Id, nodes: &[(Id, Id)], bodies: &[Body], known: &mut HashMap<Id, Jointed>) -> Option<Link> {
    let kind = runtime::class_named("SCNPhysicsBehavior");
    if !runtime::is_kind_of(joint, kind) || held(joint, "bodyA") == 0 {
        return None;
    }
    let find = |body: Id| nodes.iter().position(|(_, other)| *other == body);
    let first = find(held(joint, "bodyA"))?;
    let second = match held(joint, "bodyB") {
        0 => None,
        // Not in the scene yet: nothing to hold on to.
        body => Some(find(body)?),
    };
    let given = [ANCHORS[0], ANCHORS[1], AXES[0], AXES[1], BESIDE[0], BESIDE[1]];
    let given = given.map(|keys| read(joint, keys, VECTOR3_ZERO));
    let own = given.map(wide);
    // Points are given in the space of a node, and bodies are seen from the middle of their mass.
    let point = |place: usize, at: Vector| {
        let (node, body) = nodes[place];
        let (_, scale) = place_and_scale(node_world_matrix(node));
        at.by_parts(scale) - wide(mass_offset_of(body))
    };
    let first_place = Place {
        at: point(first, own[0]),
        turn: turn_along(own[2], own[4]),
    };
    let is = |class: &str| runtime::is_kind_of(joint, runtime::class_named(class));
    let seen = known.get(&joint).is_some_and(|jointed| jointed.given == given);
    if !seen {
        let here = &bodies[first].place;
        let (at, turn) = (here.out(first_place.at), here.turn.after(first_place.turn));
        let (second_place, there) = match second {
            None => (Place { at, turn }, at),
            Some(second) => {
                let other = &bodies[second].place;
                // Without a way of its own it is turned as the first is now.
                let beside = match own[5] == Vector::default() {
                    true => other.turn.back().of(turn.of(Vector::new(0.0, 1.0, 0.0))),
                    false => own[5],
                };
                let place = Place {
                    at: point(second, own[1]),
                    turn: turn_along(own[3], beside),
                };
                (place, other.out(place.at))
            }
        };
        let start = (there - at).dot(turn.of(Vector::new(1.0, 0.0, 0.0)));
        let jointed = Jointed {
            given,
            second_place,
            start,
            pushes: Vec::new(),
        };
        known.insert(joint, jointed);
    }
    let jointed = known.get(&joint)?;
    let set = |key: &'static str| {
        property_get(joint, key)
            .map(f64::from_bits)
            .filter(|value| !value.is_nan())
    };
    let limit = |key: &'static str, usual: f64| set(key).unwrap_or(usual);
    let kind = if is("SCNPhysicsHingeJoint") {
        LinkKind::Hinge {
            speed: 0.0,
            strength: 0.0,
        }
    } else if is("SCNPhysicsBallSocketJoint") {
        LinkKind::Ball
    } else if is("SCNPhysicsSliderJoint") {
        let reach = [
            limit("minimumLinearLimit", f64::NEG_INFINITY),
            limit("maximumLinearLimit", f64::INFINITY),
        ];
        let turn = [
            limit("minimumAngularLimit", -STRAIGHT),
            limit("maximumAngularLimit", STRAIGHT),
        ];
        LinkKind::Slider {
            reach: reach.map(|limit| limit + jointed.start),
            turn: turn.map(|limit| {
                if limit.abs() < STRAIGHT {
                    limit
                } else {
                    limit.signum() * f64::INFINITY
                }
            }),
            slide_speed: limit("motorTargetLinearVelocity", 0.0),
            slide_strength: limit("motorMaximumForce", 0.0),
            turn_speed: limit("motorTargetAngularVelocity", 0.0),
            turn_strength: limit("motorMaximumTorque", 0.0),
        }
    } else if is("SCNPhysicsConeTwistJoint") {
        LinkKind::Cone {
            twist: limit("maximumTwistAngle", f64::INFINITY).max(0.0),
            swings: [
                limit("maximumAngularLimit2", f64::INFINITY),
                limit("maximumAngularLimit1", f64::INFINITY),
            ]
            .map(|limit| limit.max(0.0)),
        }
    } else {
        return None;
    };
    Some(Link {
        name: joint as u64,
        first,
        second,
        first_place,
        second_place: jointed.second_place,
        kind,
        pushes: jointed.pushes.clone(),
    })
}

fn joint(class: Class, bodies: [Id; 2], anchors: [ScnVector3; 2], axes: [ScnVector3; 2]) -> Id {
    let made = runtime::alloc_instance(class);
    property_set_object(made, "bodyA", bodies[0]);
    property_set_object(made, "bodyB", bodies[1]);
    for place in 0..2 {
        write(made, ANCHORS[place], anchors[place]);
        write(made, AXES[place], axes[place]);
    }
    counted::autorelease(made)
}

/// Six vectors don't all fit the registers a call has for them: the last ones come through memory, as `repr(C)` says.
extern "C" fn with_axes(
    class: Class,
    _: Sel,
    first: Id,
    first_axis: ScnVector3,
    first_anchor: ScnVector3,
    second: Id,
    second_axis: ScnVector3,
    second_anchor: ScnVector3,
) -> Id {
    joint(
        class,
        [first, second],
        [first_anchor, second_anchor],
        [first_axis, second_axis],
    )
}

extern "C" fn with_axis(class: Class, _: Sel, body: Id, axis: ScnVector3, anchor: ScnVector3) -> Id {
    joint(class, [body, 0], [anchor, VECTOR3_ZERO], [axis, axis])
}

extern "C" fn with_anchors(
    class: Class,
    _: Sel,
    first: Id,
    first_anchor: ScnVector3,
    second: Id,
    second_anchor: ScnVector3,
) -> Id {
    joint(class, [first, second], [first_anchor, second_anchor], [VECTOR3_ZERO; 2])
}

extern "C" fn with_anchor(class: Class, _: Sel, body: Id, anchor: ScnVector3) -> Id {
    joint(class, [body, 0], [anchor, VECTOR3_ZERO], [VECTOR3_ZERO; 2])
}

/// A row of a matrix: where it takes the x axis (0) or the y axis (1), or its middle (3).
fn row(frame: ScnMatrix4, row: usize) -> ScnVector3 {
    let [x, y, z] = [0, 1, 2].map(|part| frame.values[row * 4 + part]);
    ScnVector3 { x, y, z }
}

fn with_both_frames(class: Class, bodies: [Id; 2], frames: [ScnMatrix4; 2]) -> Id {
    let made = joint(
        class,
        bodies,
        frames.map(|frame| row(frame, 3)),
        frames.map(|frame| row(frame, 0)),
    );
    for (keys, frame) in BESIDE.into_iter().zip(frames) {
        write(made, keys, row(frame, 1));
    }
    made
}

extern "C" fn with_frames(
    class: Class,
    _: Sel,
    first: Id,
    first_frame: ScnMatrix4,
    second: Id,
    second_frame: ScnMatrix4,
) -> Id {
    with_both_frames(class, [first, second], [first_frame, second_frame])
}

extern "C" fn with_frame(class: Class, _: Sel, body: Id, frame: ScnMatrix4) -> Id {
    with_both_frames(class, [body, 0], [frame, frame])
}
