//! Joints that hold the bodies of a 3D scene together, wheels excepted.
//!
//! Used by `super::{register, force_fields}` and `super::physics_world`, once a step. Uses `super::{math, node, node_hierarchy,
//! physics}`, `crate::apple::shared::{described, object, properties}` and `crate::apple_objects::runtime`.
//!
//! A joint holds two points together (a slide lets them part along its axis); the limits of its angles are kept but
//! not obeyed. A body turns as a ball of its size and mass would.
//!
//! Main parts, in order: the classes, vectors kept on an object, `hold`, and the methods.

use super::math::{
    matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_cross, vector3_dot, vector3_length,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, ScnVector4, VECTOR3_ZERO,
};
use super::node::{node_bounding_ball, node_set_world_position, node_world_matrix};
use super::physics::{body_snapshot, with_body_mut, BodyState, BODY_DYNAMIC};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// How often all joints of a step are looked at, as holding one moves the next.
const ROUNDS: usize = 8;
/// The part of a joint's gap that is closed in one step.
const CLOSING: f32 = 0.3;
/// Of a ball's mass and squared size, what its turning weighs.
const BALL: f32 = 0.4;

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
            ("minimumLinearLimit", Real(-1.0)),
            ("maximumLinearLimit", Real(1.0)),
            ("minimumAngularLimit", Real(0.0)),
            ("maximumAngularLimit", Real(0.0)),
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
    // A vehicle and its wheels keep their settings, but nothing drives them.
    Described {
        name: "SCNPhysicsVehicleWheel",
        properties: &[
            ("node", Strong),
            ("suspensionStiffness", Real(2.0)),
            ("suspensionCompression", Real(4.4)),
            ("suspensionDamping", Real(2.3)),
            ("maximumSuspensionTravel", Real(500.0)),
            ("frictionSlip", Real(1.0)),
            ("maximumSuspensionForce", Real(6000.0)),
            ("suspensionRestLength", Real(1.6)),
            ("radius", Real(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNPhysicsVehicle",
        parent: "SCNPhysicsBehavior",
        properties: &[("chassisBody", Strong), ("wheels", Copied)],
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

// ----- Holding -----

/// A body as a joint sees it.
struct Side {
    body: Id,
    node: Id,
    state: BodyState,
    /// How easily it is pushed and turned; 0 when nothing moves it.
    push: f32,
    turn: f32,
    middle: ScnVector3,
    spin: ScnVector3,
    moved: ScnVector3,
}

impl Side {
    fn new(body: Id, nodes: &[(Id, Id)]) -> Option<Self> {
        let node = nodes.iter().find(|(_, other)| *other == body)?.0;
        let state = body_snapshot(body);
        let moves = state.body_type == BODY_DYNAMIC && state.mass > 0.0;
        let push = if moves { (1.0 / state.mass) as f32 } else { 0.0 };
        let radius = node_bounding_ball(node).map_or(0.5, |(_, radius)| radius).max(1e-3);
        let turning = state.angular_velocity;
        let axis = ScnVector3 {
            x: turning.x,
            y: turning.y,
            z: turning.z,
        };
        Some(Side {
            body,
            node,
            push,
            turn: push / (BALL * radius * radius),
            middle: matrix4_transform_point(node_world_matrix(node), VECTOR3_ZERO),
            spin: vector3_scale(axis, turning.w),
            moved: VECTOR3_ZERO,
            state,
        })
    }

    fn speed_at(&self, arm: ScnVector3) -> ScnVector3 {
        vector3_add(self.state.velocity, vector3_cross(self.spin, arm))
    }

    fn hit(&mut self, arm: ScnVector3, impulse: ScnVector3) {
        self.state.velocity = vector3_add(self.state.velocity, vector3_scale(impulse, self.push));
        self.spin = vector3_add(self.spin, vector3_scale(vector3_cross(arm, impulse), self.turn));
    }

    fn finish(self) {
        if self.push <= 0.0 {
            return;
        }
        let much = vector3_length(self.spin);
        let axis = if much > 1e-6 {
            vector3_scale(self.spin, 1.0 / much)
        } else {
            VECTOR3_ZERO
        };
        with_body_mut(self.body, |state| {
            state.velocity = self.state.velocity;
            state.angular_velocity = ScnVector4 {
                x: axis.x,
                y: axis.y,
                z: axis.z,
                w: much,
            };
        });
        node_set_world_position(self.node, vector3_add(self.middle, self.moved));
    }
}

/// Solves `matrix * answer = wanted` for a matrix given by its columns.
fn solve(columns: [ScnVector3; 3], wanted: ScnVector3) -> ScnVector3 {
    let [first, second, third] = columns;
    let whole = vector3_dot(first, vector3_cross(second, third));
    if whole.abs() < 1e-12 {
        return VECTOR3_ZERO;
    }
    vector3_scale(
        ScnVector3 {
            x: vector3_dot(wanted, vector3_cross(second, third)),
            y: vector3_dot(first, vector3_cross(wanted, third)),
            z: vector3_dot(first, vector3_cross(second, wanted)),
        },
        1.0 / whole,
    )
}

pub(super) fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// Brings the points of every joint of a world together, after the bodies have moved for `seconds`.
pub(super) fn hold(behaviors: &[Id], nodes: &[(Id, Id)], seconds: f32) {
    for _ in 0..if behaviors.is_empty() { 0 } else { ROUNDS } {
        for &behavior in behaviors {
            hold_one(behavior, nodes, seconds);
        }
    }
}

fn hold_one(joint: Id, nodes: &[(Id, Id)], seconds: f32) {
    let Some(mut first) = Side::new(held(joint, "bodyA"), nodes) else {
        return;
    };
    let mut second = Side::new(held(joint, "bodyB"), nodes);
    let place =
        |node: Id, keys: Keys| matrix4_transform_point(node_world_matrix(node), read(joint, keys, VECTOR3_ZERO));
    let here = place(first.node, ANCHORS[0]);
    // A joint with one body holds it to the place where its anchor was at first.
    let there = match &second {
        Some(second) => place(second.node, ANCHORS[1]),
        None => match property_get(joint, "isPlaced") {
            Some(_) => read(joint, ANCHORS[1], here),
            None => {
                property_set(joint, "isPlaced", 1);
                write(joint, ANCHORS[1], here);
                here
            }
        },
    };
    let mut gap = vector3_sub(there, here);
    let arms = [
        vector3_sub(here, first.middle),
        second
            .as_ref()
            .map_or(VECTOR3_ZERO, |second| vector3_sub(there, second.middle)),
    ];
    let mut speed = vector3_scale(first.speed_at(arms[0]), -1.0);
    if let Some(second) = &second {
        speed = vector3_add(speed, second.speed_at(arms[1]));
    }
    if runtime::is_kind_of(joint, runtime::class_named("SCNPhysicsSliderJoint")) {
        // Free along its axis.
        let axis = matrix4_transform_direction(node_world_matrix(first.node), read(joint, AXES[0], VECTOR3_ZERO));
        let axis = vector3_normalize(axis);
        let across = |way: ScnVector3| vector3_sub(way, vector3_scale(axis, vector3_dot(way, axis)));
        (gap, speed) = (across(gap), across(speed));
    }
    let wanted = vector3_add(speed, vector3_scale(gap, CLOSING / ROUNDS as f32 / seconds.max(1e-4)));
    let sides = [
        (first.push, first.turn, arms[0]),
        second
            .as_ref()
            .map_or((0.0, 0.0, VECTOR3_ZERO), |second| (second.push, second.turn, arms[1])),
    ];
    let column = |unit: ScnVector3| {
        sides.iter().fold(VECTOR3_ZERO, |sum, (push, turn, arm)| {
            let turned = vector3_cross(vector3_scale(vector3_cross(*arm, unit), *turn), *arm);
            vector3_add(sum, vector3_add(vector3_scale(unit, *push), turned))
        })
    };
    let units = [
        ScnVector3 { x: 1.0, y: 0.0, z: 0.0 },
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 },
        ScnVector3 { x: 0.0, y: 0.0, z: 1.0 },
    ];
    let impulse = solve(units.map(column), wanted);
    first.hit(arms[0], impulse);
    let easy = sides[0].0 + sides[1].0;
    let share = if easy > 0.0 { CLOSING / easy } else { 0.0 };
    first.moved = vector3_scale(gap, share * first.push);
    if let Some(second) = &mut second {
        second.hit(arms[1], vector3_scale(impulse, -1.0));
        second.moved = vector3_scale(gap, -share * second.push);
    }
    first.finish();
    if let Some(second) = second {
        second.finish();
    }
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

fn middle_of(frame: ScnMatrix4) -> ScnVector3 {
    matrix4_transform_point(frame, VECTOR3_ZERO)
}

extern "C" fn with_frames(
    class: Class,
    _: Sel,
    first: Id,
    first_frame: ScnMatrix4,
    second: Id,
    second_frame: ScnMatrix4,
) -> Id {
    let anchors = [middle_of(first_frame), middle_of(second_frame)];
    joint(class, [first, second], anchors, [VECTOR3_ZERO; 2])
}

extern "C" fn with_frame(class: Class, _: Sel, body: Id, frame: ScnMatrix4) -> Id {
    joint(class, [body, 0], [middle_of(frame), VECTOR3_ZERO], [VECTOR3_ZERO; 2])
}
