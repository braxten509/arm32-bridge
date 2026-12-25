//! `GKAgent`, `GKAgent2D` and `GKAgent3D`: components that move by themselves toward their goals.
//!
//! Used by `super::register`. Uses `super::steering`, `super::goals` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the numbers all agents have, places of flat and deep agents, and
//! moving on.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::goals::push_of;
use super::paths::{as_deep, as_flat, from_deep, from_flat};
use super::steering::{Agent, Place, AGENTS, ORIGIN};
use super::{kept, INSTANCE_SIZE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime::{self, Id, Sel};
use std::arch::aarch64::{float32x2_t, float32x4_t};

const BEHAVIOR: &str = "gkBehavior";
const DELEGATE: &str = "gkDelegate";

pub(super) fn register() {
    let agent = define_class("GKAgent", "GKComponent", INSTANCE_SIZE);
    methods(
        agent,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("behavior", behavior as usize),
            ("setBehavior:", set_behavior as usize),
            ("mass", mass as usize),
            ("setMass:", set_mass as usize),
            ("radius", radius as usize),
            ("setRadius:", set_radius as usize),
            ("speed", speed as usize),
            ("setSpeed:", set_speed as usize),
            ("maxAcceleration", most_acceleration as usize),
            ("setMaxAcceleration:", set_most_acceleration as usize),
            ("maxSpeed", most_speed as usize),
            ("setMaxSpeed:", set_most_speed as usize),
            ("updateWithDeltaTime:", update as usize),
        ],
    );
    let flat = define_class("GKAgent2D", "GKAgent", INSTANCE_SIZE);
    methods(
        flat,
        &[
            ("position", flat_position as usize),
            ("setPosition:", set_flat_position as usize),
            ("velocity", flat_velocity as usize),
            ("rotation", rotation as usize),
            ("setRotation:", set_rotation as usize),
        ],
    );
    let deep = define_class("GKAgent3D", "GKAgent", INSTANCE_SIZE);
    methods(
        deep,
        &[
            ("position", deep_position as usize),
            ("setPosition:", set_deep_position as usize),
            ("velocity", deep_velocity as usize),
            ("rightHanded", right_handed as usize),
            ("setRightHanded:", set_right_handed as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        AGENTS.forget(object);
    });
}

define_property!(behavior, set_behavior, "gkBehavior", id, 0);
define_property!(delegate, set_delegate, "gkDelegate", assign, 0);
define_property!(right_handed, set_right_handed, "gkRightHanded", bool, true);

/// A getter and a setter of one of the agent's numbers.
macro_rules! number {
    ($getter:ident, $setter:ident, $field:ident) => {
        extern "C" fn $getter(this: Id, _: Sel) -> f32 {
            AGENTS.with(this, |agent| agent.$field)
        }
        extern "C" fn $setter(this: Id, _: Sel, value: f32) {
            AGENTS.with(this, |agent| agent.$field = value);
        }
    };
}

number!(mass, set_mass, mass);
number!(radius, set_radius, radius);
number!(most_acceleration, set_most_acceleration, most_acceleration);
number!(most_speed, set_most_speed, most_speed);
number!(rotation, set_rotation, rotation);

extern "C" fn speed(this: Id, _: Sel) -> f32 {
    AGENTS.with(this, |agent| agent.speed())
}

extern "C" fn set_speed(this: Id, _: Sel, speed: f32) {
    AGENTS.with(this, |agent| agent.set_speed(speed));
}

fn put(this: Id, place: Place, flat: bool) {
    AGENTS.with(this, |agent| {
        agent.position = place;
        agent.flat = flat;
    });
}

extern "C" fn flat_position(this: Id, _: Sel) -> float32x2_t {
    as_flat(AGENTS.with(this, |agent| agent.position))
}

extern "C" fn set_flat_position(this: Id, _: Sel, place: float32x2_t) {
    put(this, from_flat(place), true);
}

extern "C" fn flat_velocity(this: Id, _: Sel) -> float32x2_t {
    as_flat(AGENTS.with(this, |agent| agent.velocity))
}

extern "C" fn deep_position(this: Id, _: Sel) -> float32x4_t {
    as_deep(AGENTS.with(this, |agent| agent.position))
}

extern "C" fn set_deep_position(this: Id, _: Sel, place: float32x4_t) {
    put(this, from_deep(place), false);
}

extern "C" fn deep_velocity(this: Id, _: Sel) -> float32x4_t {
    as_deep(AGENTS.with(this, |agent| agent.velocity))
}

/// Tells the delegate before, works out the push, moves, and tells the delegate after.
extern "C" fn update(this: Id, _: Sel, seconds: f64) {
    let delegate = kept(this, DELEGATE);
    let tell = |name: &str| {
        if delegate != 0 && runtime::responds(delegate, name) {
            runtime::send(delegate, name, &[this]);
        }
    };
    tell("agentWillUpdate:");
    let deep = super::is_kind(this, "GKAgent3D");
    let agent: Agent = AGENTS.with(this, |agent| {
        agent.flat = !deep;
        *agent
    });
    let push = match kept(this, BEHAVIOR) {
        0 => ORIGIN,
        behavior => push_of(behavior, this, &agent),
    };
    AGENTS.with(this, |agent| agent.go(push, seconds as f32));
    tell("agentDidUpdate:");
}
