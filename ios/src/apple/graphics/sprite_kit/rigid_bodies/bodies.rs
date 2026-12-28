//! A moving or fixed body for the length of a frame, in metres, kilograms and seconds.
//!
//! Used by `super::{joints, pressing, solver, sweeps}` and `sprite_kit::physics_engine`. Uses
//! `super::{shapes, vectors}`.
//!
//! Main parts, in order: `Body`, its places and speeds, and `Weights` (what pushing a pair of them does).

use std::sync::Arc;

use super::shapes::{Extent, Piece};
use super::vectors::{cross, spun, Place, Turn};
use crate::apple::graphics::sprite_kit::Vector;

/// A body no faster than this, and spinning no faster, for a while is at rest (Box2D's numbers).
const CALM_SPEED: f64 = 0.01;
const CALM_SPIN: f64 = 2.0 * std::f64::consts::PI / 180.0;

/// The masks that say what pushes a body and what it wants to hear of.
#[derive(Clone, Copy, Debug)]
pub struct Masks {
    pub category: u32,
    pub collides: u32,
    pub hears: u32,
}

#[derive(Clone, Debug)]
pub struct Body {
    /// Says which body it is from frame to frame.
    pub key: usize,
    pub pieces: Arc<Vec<Piece>>,
    pub masks: Masks,
    /// Its middle (centre of mass) in the points of its node.
    pub own_middle: Vector,
    pub middle: Vector,
    pub angle: f64,
    pub velocity: Vector,
    pub spin: f64,
    /// It is moved by the world: not fixed, and not an edge.
    pub moves: bool,
    /// One over its mass and one over how hard it is to turn; zero when nothing can.
    pub inverse_mass: f64,
    pub inverse_inertia: f64,
    /// Speed and spin that gravity and forces add in a second.
    pub pull: Vector,
    pub twist: f64,
    pub linear_damping: f64,
    pub angular_damping: f64,
    pub friction: f64,
    pub bounce: f64,
    /// Even other moving bodies stop it within a step.
    pub precise: bool,
    pub resting: bool,
    /// How long it has hardly moved.
    pub calm_for: f64,
    /// The game moved it since the last step.
    pub was_moved: bool,
    /// The bodies it touched in the last step.
    pub touched: Vec<usize>,
    pub place: Place,
    /// Each piece's corners and the box around it, in the world.
    pub corners: Vec<Vec<Vector>>,
    pub extents: Vec<Extent>,
    pub extent: Extent,
}

impl Body {
    /// Works out where its node is from its middle and angle.
    pub fn settle(&mut self) {
        let turn = Turn::by(self.angle);
        self.place = Place {
            turn,
            origin: self.middle - turn.apply(self.own_middle),
        };
    }

    /// Finds its pieces' corners in the world.
    pub fn spread(&mut self) {
        self.settle();
        self.corners.resize(self.pieces.len(), Vec::new());
        self.extents.clear();
        self.extent = Extent::NOTHING;
        for (piece, corners) in self.pieces.iter().zip(&mut self.corners) {
            corners.clear();
            corners.extend(piece.corners().into_iter().map(|corner| self.place.apply(corner)));
            let extent = corners
                .iter()
                .fold(Extent::NOTHING, |extent, &at| extent.with(Extent { low: at, high: at }))
                .wider(piece.radius());
            self.extents.push(extent);
            self.extent = self.extent.with(extent);
        }
    }

    pub fn is_awake(&self) -> bool {
        self.moves && !self.resting
    }

    /// The speed of the point of it `arm` away from its middle.
    pub fn speed_at(&self, arm: Vector) -> Vector {
        self.velocity + spun(self.spin, arm)
    }

    /// Adds gravity and forces to its speed for a step, and slows it.
    pub fn speed_up(&mut self, step: f64) {
        if self.inverse_mass > 0.0 {
            self.velocity = (self.velocity + self.pull * step) * (1.0 / (1.0 + step * self.linear_damping));
        }
        if self.inverse_inertia > 0.0 {
            self.spin = (self.spin + self.twist * step) / (1.0 + step * self.angular_damping);
        }
    }

    /// Notes how long it has been calm; a moving one starts again. Apple adds the steps up in 32-bit
    /// numbers, so half a second takes 61 steps of 1/120 and not 60.
    pub fn count_calm(&mut self, step: f64) {
        let calm = super::vectors::length(self.velocity) <= CALM_SPEED && self.spin.abs() <= CALM_SPIN;
        self.calm_for = if calm {
            f64::from(self.calm_for as f32 + step as f32)
        } else {
            0.0
        };
    }

    pub fn wake(&mut self) {
        if self.resting {
            self.resting = false;
            self.calm_for = 0.0;
        }
    }
}

/// How easily each of a pair of bodies is moved and turned: nothing for one that isn't pushed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Weights {
    pub mass: (f64, f64),
    pub inertia: (f64, f64),
}

impl Weights {
    pub fn of(first: &Body, second: &Body, pushed: (bool, bool)) -> Weights {
        let own = |body: &Body, pushed: bool| match pushed {
            true => (body.inverse_mass, body.inverse_inertia),
            false => (0.0, 0.0),
        };
        let (first, second) = (own(first, pushed.0), own(second, pushed.1));
        Weights {
            mass: (first.0, second.0),
            inertia: (first.1, second.1),
        }
    }

    /// How much closer a unit push along `way` at these arms brings the two together.
    pub fn give(&self, arms: (Vector, Vector), way: Vector) -> f64 {
        let (first, second) = (cross(arms.0, way), cross(arms.1, way));
        self.mass.0 + self.mass.1 + self.inertia.0 * first * first + self.inertia.1 * second * second
    }

    /// The same at one pair of arms for a push at other ones.
    pub fn shared_give(&self, arms: (Vector, Vector), pushed: (Vector, Vector), way: Vector) -> f64 {
        let first = cross(arms.0, way) * cross(pushed.0, way);
        let second = cross(arms.1, way) * cross(pushed.1, way);
        self.mass.0 + self.mass.1 + self.inertia.0 * first + self.inertia.1 * second
    }

    /// Pushes the second body along `impulse` and the first against it.
    pub fn push(&self, bodies: &mut [Body], pair: (usize, usize), arms: (Vector, Vector), impulse: Vector) {
        let first = &mut bodies[pair.0];
        first.velocity -= impulse * self.mass.0;
        first.spin -= self.inertia.0 * cross(arms.0, impulse);
        let second = &mut bodies[pair.1];
        second.velocity += impulse * self.mass.1;
        second.spin += self.inertia.1 * cross(arms.1, impulse);
    }

    /// Moves them the same way without giving them speed.
    pub fn shift(&self, bodies: &mut [Body], pair: (usize, usize), arms: (Vector, Vector), by: Vector) {
        let first = &mut bodies[pair.0];
        first.middle -= by * self.mass.0;
        first.angle -= self.inertia.0 * cross(arms.0, by);
        first.settle();
        let second = &mut bodies[pair.1];
        second.middle += by * self.mass.1;
        second.angle += self.inertia.1 * cross(arms.1, by);
        second.settle();
    }

    /// Turns the second by `impulse` and the first against it.
    pub fn twist(&self, bodies: &mut [Body], pair: (usize, usize), impulse: f64) {
        bodies[pair.0].spin -= self.inertia.0 * impulse;
        bodies[pair.1].spin += self.inertia.1 * impulse;
    }

    pub fn turn(&self, bodies: &mut [Body], pair: (usize, usize), by: f64) {
        bodies[pair.0].angle -= self.inertia.0 * by;
        bodies[pair.1].angle += self.inertia.1 * by;
    }
}
