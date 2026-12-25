//! How forces, impulses and twists move an `SKPhysicsBody`, and how hard it is to spin.
//!
//! Used by `physics::register` (the methods on a body), `more_actions` (actions that push) and
//! `physics_engine` (which turns forces into speed).
//!
//! Uses `super::{node_query, physics}` and `crate::apple::shared::object`. The sums were read from
//! Apple's answers: a push counts in points, a twist in metres.
//!
//! Main parts, in order: a shape's resistance to spinning, pushes and twists, mass, and the methods.

use super::node_query::world_transform;
use super::physics::{body_node_of, read_body, with_body_mut, PhysicsBodyState, PIXELS_PER_METER};
use super::Vector;
use crate::apple::graphics::geometry::{self, Point};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Nothing weighs less than this.
const LEAST_MASS: f64 = 1e-5;
/// Square points in a square metre, by which a twist counts more than a push at a distance.
const TWIST_SCALE: f64 = PIXELS_PER_METER * PIXELS_PER_METER;

impl PhysicsBodyState {
    /// One over how hard the body is to spin (kilograms and metres); zero when nothing can spin it.
    pub(super) fn inverse_inertia(&self) -> f64 {
        if !self.dynamic || self.is_edge || !self.allows_rotation || self.mass <= 0.0 {
            return 0.0;
        }
        let inertia = self.shape.weight.inertia(self.mass, self.pinned);
        if inertia > 0.0 {
            1.0 / inertia
        } else {
            0.0
        }
    }

    /// The spin a twist adds.
    pub(super) fn spin_from(&self, twist: f64) -> f64 {
        twist * self.inverse_inertia()
    }

    /// Where it turns about: its middle, or its node's place when it is pinned there.
    fn center(&self) -> Point {
        if self.pinned {
            return Point::default();
        }
        self.shape.center()
    }
}

/// The twist that a push at a point of the scene gives a body; none when it goes through the centre.
fn twist_at(body: Id, by: Vector, at: Option<Point>) -> f64 {
    let Some(at) = at else {
        return 0.0;
    };
    let center = read_body(body, PhysicsBodyState::center, Point::default());
    let (x, y) = geometry::apply(world_transform(body_node_of(body)), center.x, center.y);
    ((at.x - x) * by.y - (at.y - y) * by.x) / TWIST_SCALE
}

/// Changes a body's speed at once.
pub(super) fn push(body: Id, by: Vector, at: Option<Point>) {
    if !(by.x.is_finite() && by.y.is_finite()) {
        return;
    }
    let twist = twist_at(body, by, at);
    with_body_mut(body, |state| {
        if state.dynamic && !state.pinned && state.mass > 0.0 {
            state.velocity.x += by.x / state.mass;
            state.velocity.y += by.y / state.mass;
            state.wake();
        }
        let spin = state.spin_from(twist);
        if spin != 0.0 {
            state.angular_velocity += spin;
            state.wake();
        }
    });
}

/// Changes a body's spin at once.
pub(super) fn turn(body: Id, by: f64) {
    if !by.is_finite() {
        return;
    }
    with_body_mut(body, |state| {
        if state.dynamic && !state.is_edge && state.allows_rotation {
            state.angular_velocity += state.spin_from(by);
            state.wake();
        }
    });
}

pub(super) fn mass_of(body: Id) -> f64 {
    read_body(body, |state| state.mass, 0.0)
}

/// Sets the mass, and with it how dense the body is.
pub(super) fn change_mass(body: Id, mass: f64) {
    if !mass.is_finite() {
        return;
    }
    with_body_mut(body, |state| {
        state.mass = mass.max(LEAST_MASS);
        if state.area > 0.0 {
            state.density = state.mass / state.area;
        }
    });
}

// ----- Methods -----

/// Adds the pushing methods to `SKPhysicsBody`.
pub(super) fn register(body_class: Class) {
    methods(
        body_class,
        &[
            ("mass", body_mass as usize),
            ("setMass:", body_set_mass as usize),
            ("applyForce:", body_apply_force as usize),
            ("applyForce:atPoint:", body_apply_force_at_point as usize),
            ("applyImpulse:", body_apply_impulse as usize),
            ("applyImpulse:atPoint:", body_apply_impulse_at_point as usize),
            ("applyTorque:", body_apply_torque as usize),
            ("applyAngularImpulse:", body_apply_angular_impulse as usize),
        ],
    );
}

extern "C" fn body_mass(this: Id, _: Sel) -> f64 {
    mass_of(this)
}

extern "C" fn body_set_mass(this: Id, _: Sel, mass: f64) {
    change_mass(this, mass);
}

/// Forces add up until the next step of the world uses them.
fn add_force(body: Id, force: Vector, twist: f64) {
    if !(force.x.is_finite() && force.y.is_finite() && twist.is_finite()) {
        return;
    }
    with_body_mut(body, |state| {
        state.force.x += force.x;
        state.force.y += force.y;
        state.torque += twist;
        state.wake();
    });
}

extern "C" fn body_apply_force(this: Id, _: Sel, force: Vector) {
    add_force(this, force, 0.0);
}

extern "C" fn body_apply_force_at_point(this: Id, _: Sel, force: Vector, at: Point) {
    add_force(this, force, twist_at(this, force, Some(at)));
}

extern "C" fn body_apply_impulse(this: Id, _: Sel, impulse: Vector) {
    push(this, impulse, None);
}

extern "C" fn body_apply_impulse_at_point(this: Id, _: Sel, impulse: Vector, at: Point) {
    push(this, impulse, Some(at));
}

extern "C" fn body_apply_torque(this: Id, _: Sel, torque: f64) {
    add_force(this, Vector::default(), torque);
}

extern "C" fn body_apply_angular_impulse(this: Id, _: Sel, impulse: f64) {
    turn(this, impulse);
}
