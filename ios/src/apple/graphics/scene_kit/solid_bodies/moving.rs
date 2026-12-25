//! One solid body: its shape, place and speed, and how easily it is pushed.
//!
//! Used by `super::solver` and `super::super::world_step`. Uses `super::{shapes, vectors}`.
//!
//! Main parts, in order: `Body`, and `Motion`, its speed in a form that is quick to push.

use std::sync::Arc;

use super::shapes::Shape;
use super::vectors::{Place, Turn, Vector, NOWHERE};

/// Seconds without moving before a body rests.
const UNTIL_REST: f64 = 2.0;

/// One body, its middle of mass at `place`.
#[derive(Clone, Debug)]
pub(crate) struct Body {
    /// Tells it from others between moments.
    pub(crate) name: u64,
    pub(crate) shape: Arc<Shape>,
    pub(crate) place: Place,
    pub(crate) speed: Vector,
    /// Radians a second around its own length's way.
    pub(crate) spin: Vector,
    /// How easily it is pushed (1 / mass); 0 when nothing moves it.
    pub(crate) ease: f64,
    /// How easily each of its own axes is turned.
    pub(crate) turn_ease: Vector,
    /// What speeds it up, such as falling.
    pub(crate) pull: Vector,
    pub(crate) twist: Vector,
    pub(crate) friction: f64,
    pub(crate) rolling: f64,
    pub(crate) bounce: f64,
    pub(crate) damping: f64,
    pub(crate) spin_damping: f64,
    /// How much of each world axis it may move along and turn around.
    pub(crate) move_parts: Vector,
    pub(crate) spin_parts: Vector,
    /// The speed and spin below which it may come to rest; `None` if it never may.
    pub(crate) rest_below: Option<(f64, f64)>,
    /// Seconds it has been that slow. Set to 0 to wake it.
    pub(crate) quiet: f64,
}

impl Body {
    /// Puts the body to rest, or wakes it.
    pub(crate) fn rest(&mut self, rests: bool) {
        self.quiet = if rests { UNTIL_REST } else { 0.0 };
        if rests {
            (self.speed, self.spin) = (NOWHERE, NOWHERE);
        }
    }

    pub(crate) fn is_resting(&self) -> bool {
        self.ease > 0.0 && self.rest_below.is_some() && self.quiet >= UNTIL_REST
    }

    /// How fast the point at `arm` from its middle goes.
    pub(crate) fn speed_at(&self, arm: Vector) -> Vector {
        self.speed + self.spin.cross(arm)
    }

    /// Changes its speed as if hit at `arm` from its middle.
    pub(crate) fn push(&mut self, arm: Vector, push: Vector) {
        let mut motion = Motion::new(self, false);
        motion.push(arm, push);
        (self.speed, self.spin) = (motion.speed, motion.spin);
    }

    /// How much faster a push of 1 along `way` makes the point at `arm` go.
    pub(crate) fn ease_at(&self, arm: Vector, way: Vector) -> f64 {
        Motion::new(self, false).ease_at(arm, way)
    }

    pub(super) fn is_still(&self) -> bool {
        self.is_resting() || self.ease <= 0.0 && self.speed == NOWHERE && self.spin == NOWHERE && self.quiet > 0.0
    }
}
/// How a body moves, in a form that is quick to push.
#[derive(Clone, Copy, Debug)]
pub(super) struct Motion {
    pub(super) speed: Vector,
    pub(super) spin: Vector,
    pub(super) ease: Vector,
    pub(super) turn_ease: Vector,
    pub(super) turn: Turn,
    pub(super) spin_parts: Vector,
    /// It is free to move, and awake.
    pub(super) moves: bool,
}

impl Motion {
    /// The world stands still and can't be pushed.
    pub(super) const WORLD: Motion = Motion {
        speed: NOWHERE,
        spin: NOWHERE,
        ease: NOWHERE,
        turn_ease: NOWHERE,
        turn: Turn { way: NOWHERE, w: 1.0 },
        spin_parts: NOWHERE,
        moves: false,
    };

    pub(super) fn new(body: &Body, asleep: bool) -> Motion {
        let moves = body.ease > 0.0 && !asleep;
        let ease = if moves { body.ease } else { 0.0 };
        Motion {
            speed: if asleep { NOWHERE } else { body.speed },
            spin: if asleep { NOWHERE } else { body.spin },
            ease: body.move_parts * ease,
            turn_ease: if moves { body.turn_ease } else { NOWHERE },
            turn: body.place.turn,
            spin_parts: body.spin_parts,
            moves,
        }
    }

    pub(super) fn turned_by(&self, twist: Vector) -> Vector {
        let own = self.turn.back().of(twist).by_parts(self.turn_ease);
        self.turn.of(own).by_parts(self.spin_parts)
    }

    pub(super) fn at(&self, arm: Vector) -> Vector {
        self.speed + self.spin.cross(arm)
    }

    pub(super) fn push(&mut self, arm: Vector, push: Vector) {
        self.speed += push.by_parts(self.ease);
        self.spin += self.turned_by(arm.cross(push));
    }

    /// How much faster a push of 1 along `way` makes the point at `arm` go.
    pub(super) fn ease_at(&self, arm: Vector, way: Vector) -> f64 {
        let twist = arm.cross(way);
        way.by_parts(self.ease).dot(way) + twist.dot(self.turned_by(twist))
    }
}
