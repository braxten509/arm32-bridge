//! Sums with `Vector`, a turn, and a placement (a turn and a move), for the physics.
//!
//! Used by every other file of `super`. Uses `Vector` from `sprite_kit`.
//!
//! Main parts, in order: the operators, products and lengths, `Turn`, and `Place`.

use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

use crate::apple::graphics::sprite_kit::Vector;

/// The shortest length that still says a direction.
const LEAST_LENGTH: f64 = 1e-12;

pub fn vector(x: f64, y: f64) -> Vector {
    Vector { x, y }
}

impl Add for Vector {
    type Output = Vector;
    fn add(self, other: Vector) -> Vector {
        vector(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vector {
    type Output = Vector;
    fn sub(self, other: Vector) -> Vector {
        vector(self.x - other.x, self.y - other.y)
    }
}

impl Mul<f64> for Vector {
    type Output = Vector;
    fn mul(self, by: f64) -> Vector {
        vector(self.x * by, self.y * by)
    }
}

impl Neg for Vector {
    type Output = Vector;
    fn neg(self) -> Vector {
        vector(-self.x, -self.y)
    }
}

impl AddAssign for Vector {
    fn add_assign(&mut self, other: Vector) {
        *self = *self + other;
    }
}

impl SubAssign for Vector {
    fn sub_assign(&mut self, other: Vector) {
        *self = *self - other;
    }
}

pub fn dot(first: Vector, second: Vector) -> f64 {
    first.x * second.x + first.y * second.y
}

/// How much `b` lies to the left of `a`, times both lengths.
pub fn cross(first: Vector, second: Vector) -> f64 {
    first.x * second.y - first.y * second.x
}

/// The speed that spinning gives a point `arm` away from the middle.
pub fn spun(spin: f64, arm: Vector) -> Vector {
    vector(-spin * arm.y, spin * arm.x)
}

/// A quarter turn to the right: the outside of an edge that runs with the shape on its left.
pub fn right_of(arrow: Vector) -> Vector {
    vector(arrow.y, -arrow.x)
}

pub fn length(arrow: Vector) -> f64 {
    arrow.x.hypot(arrow.y)
}

/// The direction of `a` and its length; no direction when it has none.
pub fn direction(arrow: Vector) -> (Vector, f64) {
    let length = length(arrow);
    if length < LEAST_LENGTH || !length.is_finite() {
        return (Vector::default(), 0.0);
    }
    (arrow * (1.0 / length), length)
}

/// A turn by an angle.
#[derive(Clone, Copy, Debug)]
pub struct Turn {
    sine: f64,
    cosine: f64,
}

impl Turn {
    pub fn by(angle: f64) -> Turn {
        let (sine, cosine) = angle.sin_cos();
        Turn { sine, cosine }
    }

    pub fn apply(self, arrow: Vector) -> Vector {
        vector(
            self.cosine * arrow.x - self.sine * arrow.y,
            self.sine * arrow.x + self.cosine * arrow.y,
        )
    }

    pub fn undo(self, arrow: Vector) -> Vector {
        vector(
            self.cosine * arrow.x + self.sine * arrow.y,
            self.cosine * arrow.y - self.sine * arrow.x,
        )
    }
}

/// Where a body's own points are in the world.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub turn: Turn,
    /// Where its own (0, 0) is.
    pub origin: Vector,
}

impl Place {
    pub fn apply(&self, arrow: Vector) -> Vector {
        self.turn.apply(arrow) + self.origin
    }

    pub fn undo(&self, arrow: Vector) -> Vector {
        self.turn.undo(arrow - self.origin)
    }
}
