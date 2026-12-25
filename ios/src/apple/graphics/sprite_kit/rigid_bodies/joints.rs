//! Joints that hold two bodies together: pins, fixed joints, springs, ropes and sliders.
//!
//! Used by `super::solver` and `sprite_kit::physics_joints`. Uses `super::{bodies, shapes, vectors}`.
//!
//! Box2D's published way: each joint gives the push that makes the bodies' speeds fit it, starting
//! from the push of the last step, and then moves the bodies back to where they fit.
//!
//! Main parts, in order: the kinds and `Joint`, its parts that hold a point, an angle or a length,
//! and the steps the solver takes.

use super::bodies::{Body, Weights};
use super::shapes::SLOP;
use super::vectors::{cross, direction, dot, right_of, vector};
use crate::apple::graphics::sprite_kit::Vector;

/// How far an angle may be off.
const ANGLE_SLOP: f64 = 2.0 / 180.0 * std::f64::consts::PI;
/// The most a joint moves or turns bodies back at a time.
const MOST_MOVED: f64 = 0.2;
const MOST_TURNED: f64 = 8.0 / 180.0 * std::f64::consts::PI;

/// The least and the most something may be.
pub type Limits = Option<(f64, f64)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Both turn freely about a point: within `limits`, and driven to `speed` or held by a twist of
    /// at most `strength`.
    Pin { limits: Limits, speed: f64, strength: f64 },
    /// As if they were one body.
    Fixed,
    /// Two points stay this far apart, springily when `frequency` isn't zero.
    Spring { length: f64, frequency: f64, damping: f64 },
    /// Two points are at most this far apart.
    Rope { longest: f64 },
    /// The second slides along `axis` (in the first's own directions) without turning.
    Slider { axis: Vector, limits: Limits },
}

#[derive(Clone, Copy, Debug)]
pub struct Joint {
    /// Says which joint it is from frame to frame.
    pub key: usize,
    pub pair: (usize, usize),
    /// The points it holds, in each body's node's points.
    pub anchors: (Vector, Vector),
    /// The second's angle less the first's when it was made.
    pub angle: f64,
    pub kind: Kind,
    /// The pushes of the last step.
    pub held: Held,
}

/// What a joint gave in a step: a push, a twist, and what a limit or a spring gave.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub push: Vector,
    pub twist: f64,
    pub limit: f64,
}

type Arms = (Vector, Vector);

/// A push that stops two directions at once: `rows` say what a unit push in x and y does.
fn solved(rows: (Vector, Vector), wanted: Vector) -> Vector {
    let whole = cross(rows.0, rows.1);
    if whole == 0.0 {
        return Vector::default();
    }
    vector(
        (rows.1.y * wanted.x - rows.0.y * wanted.y) / whole,
        (rows.0.x * wanted.y - rows.1.x * wanted.x) / whole,
    )
}

fn point_rows(weights: &Weights, (first, second): Arms) -> (Vector, Vector) {
    let mass = weights.mass.0 + weights.mass.1;
    let (one, two) = weights.inertia;
    let mixed = -one * first.x * first.y - two * second.x * second.y;
    (
        vector(mass + one * first.y * first.y + two * second.y * second.y, mixed),
        vector(mixed, mass + one * first.x * first.x + two * second.x * second.x),
    )
}

fn one_over(give: f64) -> f64 {
    if give > 0.0 {
        1.0 / give
    } else {
        0.0
    }
}

impl Joint {
    fn arms(&self, bodies: &[Body]) -> Arms {
        let arm = |body: &Body, anchor: Vector| body.place.apply(anchor) - body.middle;
        (
            arm(&bodies[self.pair.0], self.anchors.0),
            arm(&bodies[self.pair.1], self.anchors.1),
        )
    }

    fn weights(&self, bodies: &[Body]) -> Weights {
        Weights::of(&bodies[self.pair.0], &bodies[self.pair.1], (true, true))
    }

    /// From the first anchor to the second.
    fn between(&self, bodies: &[Body], arms: Arms) -> Vector {
        bodies[self.pair.1].middle + arms.1 - bodies[self.pair.0].middle - arms.0
    }

    /// How fast the anchors part.
    fn parting(&self, bodies: &[Body], arms: Arms) -> Vector {
        bodies[self.pair.1].speed_at(arms.1) - bodies[self.pair.0].speed_at(arms.0)
    }

    fn turned(&self, bodies: &[Body]) -> f64 {
        bodies[self.pair.1].angle - bodies[self.pair.0].angle - self.angle
    }

    fn turning(&self, bodies: &[Body]) -> f64 {
        bodies[self.pair.1].spin - bodies[self.pair.0].spin
    }

    /// The slider's axis in the world, and the arms that a push along it turns the bodies by.
    fn slide(&self, bodies: &[Body], axis: Vector, arms: Arms) -> (Vector, Arms) {
        let way = bodies[self.pair.0].place.turn.apply(axis);
        // The push acts where the second is, so the first's arm reaches over to there.
        (way, (arms.0 + self.between(bodies, arms), arms.1))
    }

    /// Drops the pushes of parts that were turned off since the last step: nothing would undo them.
    pub fn forget_unused(&mut self) {
        match self.kind {
            Kind::Pin { limits, strength, .. } => {
                if strength <= 0.0 {
                    self.held.twist = 0.0;
                }
                if limits.is_none() {
                    self.held.limit = 0.0;
                }
            }
            Kind::Slider { limits: None, .. } => self.held.limit = 0.0,
            _ => {}
        }
    }

    /// Starts with the pushes of the last step.
    pub fn start(&self, bodies: &mut [Body]) {
        let (arms, weights) = (self.arms(bodies), self.weights(bodies));
        match self.kind {
            Kind::Pin { .. } | Kind::Fixed => {
                weights.push(bodies, self.pair, arms, self.held.push);
                weights.twist(bodies, self.pair, self.held.twist + self.held.limit);
            }
            Kind::Spring { .. } | Kind::Rope { .. } => {
                let way = direction(self.between(bodies, arms)).0;
                weights.push(bodies, self.pair, arms, way * self.held.limit);
            }
            Kind::Slider { axis, .. } => {
                let (way, arms) = self.slide(bodies, axis, arms);
                let push = way * self.held.limit + right_of(way) * self.held.push.x;
                weights.push(bodies, self.pair, arms, push);
                weights.twist(bodies, self.pair, self.held.twist);
            }
        }
    }

    /// One round of making the speeds fit, in a step of `step` seconds.
    pub fn solve_speeds(&mut self, bodies: &mut [Body], step: f64) {
        let (arms, weights) = (self.arms(bodies), self.weights(bodies));
        let turn_mass = one_over(weights.inertia.0 + weights.inertia.1);
        match self.kind {
            Kind::Pin {
                limits,
                speed,
                strength,
            } => {
                if strength > 0.0 {
                    let most = strength * step;
                    let wanted = (self.held.twist - (self.turning(bodies) - speed) * turn_mass)
                        .max(-most)
                        .min(most);
                    weights.twist(bodies, self.pair, wanted - self.held.twist);
                    self.held.twist = wanted;
                }
                if let Some(limits) = limits {
                    let (turned, turning) = (self.turned(bodies), self.turning(bodies));
                    let added = self.limited(limits, turned, turning, turn_mass, step);
                    weights.twist(bodies, self.pair, added);
                }
                self.hold_point(bodies, &weights, arms);
            }
            Kind::Fixed => {
                let added = -self.turning(bodies) * turn_mass;
                self.held.twist += added;
                weights.twist(bodies, self.pair, added);
                self.hold_point(bodies, &weights, arms);
            }
            Kind::Spring {
                length,
                frequency,
                damping,
            } => {
                let (way, long) = direction(self.between(bodies, arms));
                if long == 0.0 {
                    // No direction to push in: a push now would show up later in some other one.
                    self.held.limit = 0.0;
                    return;
                }
                let give = weights.give(arms, way);
                let speed = dot(self.parting(bodies, arms), way);
                // A soft push: gives way by `soft`, and heads back by `bias`.
                let (mut soft, mut bias) = (0.0, 0.0);
                if frequency > 0.0 {
                    let around = 2.0 * std::f64::consts::PI * frequency;
                    let mass = one_over(give);
                    let (slowing, stiffness) = (2.0 * mass * damping * around, mass * around * around);
                    // One too stiff to count with is a rod.
                    if stiffness.is_finite() && slowing.is_finite() {
                        soft = one_over(step * (slowing + step * stiffness));
                        bias = (long - length) * step * stiffness * soft;
                    }
                }
                let added = -one_over(give + soft) * (speed + bias + soft * self.held.limit);
                self.held.limit += added;
                weights.push(bodies, self.pair, arms, way * added);
            }
            Kind::Rope { longest } => {
                let (way, long) = direction(self.between(bodies, arms));
                if long == 0.0 {
                    self.held.limit = 0.0;
                    return;
                }
                // Not yet tight: it may still get there within this step.
                let slack = (longest - long).max(0.0) / step;
                let speed = dot(self.parting(bodies, arms), way) - slack;
                let wanted = (self.held.limit - speed * one_over(weights.give(arms, way))).min(0.0);
                let added = wanted - self.held.limit;
                self.held.limit = wanted;
                weights.push(bodies, self.pair, arms, way * added);
            }
            Kind::Slider { axis, limits } => {
                let along = dot(self.between(bodies, arms), bodies[self.pair.0].place.turn.apply(axis));
                let (way, arms) = self.slide(bodies, axis, arms);
                if let Some(limits) = limits {
                    let speed = dot(self.parting(bodies, arms), way);
                    let added = self.limited(limits, along, speed, one_over(weights.give(arms, way)), step);
                    weights.push(bodies, self.pair, arms, way * added);
                }
                let added = -self.turning(bodies) * turn_mass;
                self.held.twist += added;
                weights.twist(bodies, self.pair, added);
                let across = right_of(way);
                let speed = dot(self.parting(bodies, arms), across);
                let added = -speed * one_over(weights.give(arms, across));
                self.held.push.x += added;
                weights.push(bodies, self.pair, arms, across * added);
            }
        }
    }

    fn hold_point(&mut self, bodies: &mut [Body], weights: &Weights, arms: Arms) {
        let added = solved(point_rows(weights, arms), -self.parting(bodies, arms));
        self.held.push += added;
        weights.push(bodies, self.pair, arms, added);
    }

    /// The push (or twist) that keeps a value at `now`, changing at `speed`, within its limits.
    fn limited(&mut self, (least, most): (f64, f64), now: f64, speed: f64, mass: f64, step: f64) -> f64 {
        let before = self.held.limit;
        // Whichever limit it is at or can reach in this step holds it back.
        let wanted = before - speed * mass;
        let low = before - (speed + (now - least).max(0.0) / step) * mass;
        let high = before - (speed - (most - now).max(0.0) / step) * mass;
        self.held.limit = if least >= most {
            wanted
        } else if low > 0.0 {
            low
        } else if high < 0.0 {
            high
        } else {
            0.0
        };
        self.held.limit - before
    }

    /// Moves the bodies back to where they fit; true when they were close already.
    pub fn solve_places(&self, bodies: &mut [Body]) -> bool {
        let weights = self.weights(bodies);
        let turn_mass = one_over(weights.inertia.0 + weights.inertia.1);
        let outside = |now: f64, limits: Limits, slop: f64| match limits {
            Some((least, _)) if now < least => (now - least + slop).min(0.0),
            Some((_, most)) if now > most => (now - most - slop).max(0.0),
            _ => 0.0,
        };
        let turn_back = |bodies: &mut [Body], off: f64| {
            weights.turn(bodies, self.pair, -off.clamp(-MOST_TURNED, MOST_TURNED) * turn_mass);
            bodies[self.pair.0].settle();
            bodies[self.pair.1].settle();
        };
        match self.kind {
            Kind::Pin { limits, .. } => {
                let off = outside(self.turned(bodies), limits, ANGLE_SLOP);
                turn_back(bodies, off);
                self.move_back(bodies, &weights) && off.abs() <= ANGLE_SLOP
            }
            Kind::Fixed => {
                let off = self.turned(bodies);
                turn_back(bodies, off);
                self.move_back(bodies, &weights) && off.abs() <= ANGLE_SLOP
            }
            Kind::Spring { frequency, .. } if frequency > 0.0 => true,
            Kind::Spring { length, .. } => {
                let arms = self.arms(bodies);
                let (way, long) = direction(self.between(bodies, arms));
                self.move_along(bodies, &weights, arms, way, long - length)
            }
            Kind::Rope { longest } => {
                let arms = self.arms(bodies);
                let (way, long) = direction(self.between(bodies, arms));
                self.move_along(bodies, &weights, arms, way, (long - longest).max(0.0))
            }
            Kind::Slider { axis, limits } => {
                let off = self.turned(bodies);
                turn_back(bodies, off);
                let arms = self.arms(bodies);
                let way = bodies[self.pair.0].place.turn.apply(axis);
                let off_side = dot(self.between(bodies, arms), right_of(way));
                let (_, long_arms) = self.slide(bodies, axis, arms);
                let straight = self.move_along(bodies, &weights, long_arms, right_of(way), off_side);
                let arms = self.arms(bodies);
                let past = outside(dot(self.between(bodies, arms), way), limits, 0.0);
                let (way, long_arms) = self.slide(bodies, axis, arms);
                self.move_along(bodies, &weights, long_arms, way, past) && straight && off.abs() <= ANGLE_SLOP
            }
        }
    }

    fn move_back(&self, bodies: &mut [Body], weights: &Weights) -> bool {
        let arms = self.arms(bodies);
        let off = self.between(bodies, arms);
        weights.shift(bodies, self.pair, arms, solved(point_rows(weights, arms), -off));
        dot(off, off) <= SLOP * SLOP
    }

    fn move_along(&self, bodies: &mut [Body], weights: &Weights, arms: Arms, way: Vector, off: f64) -> bool {
        let by = -off.clamp(-MOST_MOVED, MOST_MOVED) * one_over(weights.give(arms, way));
        weights.shift(bodies, self.pair, arms, way * by);
        off.abs() <= SLOP
    }

    /// The push and the twist on the second body in a step of `step` seconds.
    pub fn reaction(&self, bodies: &[Body], step: f64) -> (Vector, f64) {
        let arms = self.arms(bodies);
        let (push, twist) = match self.kind {
            Kind::Pin { .. } | Kind::Fixed => (self.held.push, self.held.twist + self.held.limit),
            Kind::Spring { .. } | Kind::Rope { .. } => (direction(self.between(bodies, arms)).0 * self.held.limit, 0.0),
            Kind::Slider { axis, .. } => {
                let way = bodies[self.pair.0].place.turn.apply(axis);
                (
                    way * self.held.limit + right_of(way) * self.held.push.x,
                    self.held.twist,
                )
            }
        };
        (push * (1.0 / step), twist * (1.0 / step))
    }
}
