//! Bodies that press on each other: keeps them from going into one another, bounces them and rubs them.
//!
//! Used by `super::solver`. Uses `super::{bodies, contacts, shapes, vectors}`.
//!
//! Box2D's published way: each touching point gets a push that stops it, the pushes of the last
//! step are a first guess, and going over all of them several times makes them agree.
//!
//! Main parts, in order: `Pushes` (what is kept between steps), `Contact`, its speeds and its places.

use super::bodies::{Body, Weights};
use super::contacts::Manifold;
use super::shapes::SLOP;
use super::vectors::{dot, right_of};
use crate::apple::graphics::sprite_kit::Vector;

/// Bodies that meet slower than this don't bounce: more than gravity adds in a step, so that they
/// can lie still.
const LEAST_BOUNCE_SPEED: f64 = 20.0 / 150.0;
/// The part of an overlap that is undone at a time, and the most of it.
const CORRECTED_SHARE: f64 = 0.2;
const MOST_CORRECTED: f64 = 0.2;

/// The pushes of one touching point: into the surface and along it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pushes {
    name: u32,
    into: f64,
    along: f64,
}

#[derive(Clone, Copy, Debug)]
struct Point {
    arms: (Vector, Vector),
    pushes: Pushes,
    /// One over how much a unit push changes the speed, into and along the surface.
    mass_into: f64,
    mass_along: f64,
    /// The speed they part with after bouncing.
    parting: f64,
}

/// Two pieces that press on each other.
#[derive(Clone, Debug)]
pub struct Contact {
    pub pair: (usize, usize),
    pub pieces: (usize, usize),
    manifold: Manifold,
    radii: (f64, f64),
    weights: Weights,
    friction: f64,
    normal: Vector,
    points: Vec<Point>,
}

impl Contact {
    /// `before` are this contact's pushes in the last step. The bodies' speeds must be those they meet with.
    pub fn new(
        bodies: &[Body],
        pair: (usize, usize),
        pieces: (usize, usize),
        manifold: Manifold,
        weights: Weights,
        before: &[Pushes],
    ) -> Contact {
        let (first, second) = (&bodies[pair.0], &bodies[pair.1]);
        let radii = (first.pieces[pieces.0].radius(), second.pieces[pieces.1].radius());
        let mut contact = Contact {
            pair,
            pieces,
            radii,
            weights,
            friction: (first.friction * second.friction).sqrt(),
            normal: Vector::default(),
            points: Vec::with_capacity(manifold.points.len()),
            manifold,
        };
        let bounce = first.bounce.max(second.bounce);
        for (index, point) in contact.manifold.points.iter().enumerate() {
            let pressed = contact
                .manifold
                .pressed(index, (&first.place, radii.0), (&second.place, radii.1));
            contact.normal = pressed.normal;
            let arms = (pressed.at - first.middle, pressed.at - second.middle);
            let closing = dot(second.speed_at(arms.1) - first.speed_at(arms.0), pressed.normal);
            let one_over = |give: f64| if give > 0.0 { 1.0 / give } else { 0.0 };
            contact.points.push(Point {
                arms,
                pushes: Pushes {
                    name: point.name,
                    ..before
                        .iter()
                        .find(|pushes| pushes.name == point.name)
                        .copied()
                        .unwrap_or_default()
                },
                mass_into: one_over(weights.give(arms, pressed.normal)),
                mass_along: one_over(weights.give(arms, right_of(pressed.normal))),
                parting: if closing < -LEAST_BOUNCE_SPEED {
                    -bounce * closing
                } else {
                    0.0
                },
            });
        }
        contact
    }

    /// Starts with the pushes of the last step.
    pub fn start(&self, bodies: &mut [Body]) {
        for point in &self.points {
            let impulse = self.normal * point.pushes.into + right_of(self.normal) * point.pushes.along;
            self.weights.push(bodies, self.pair, point.arms, impulse);
        }
    }

    /// One round: rubs, then stops what goes into the surface.
    pub fn solve_speeds(&mut self, bodies: &mut [Body]) {
        let along = right_of(self.normal);
        let speed = |bodies: &[Body], pair: (usize, usize), point: &Point| {
            bodies[pair.1].speed_at(point.arms.1) - bodies[pair.0].speed_at(point.arms.0)
        };
        for point in &mut self.points {
            let most = self.friction * point.pushes.into;
            let sliding = dot(speed(bodies, self.pair, point), along);
            let wanted = (point.pushes.along - sliding * point.mass_along).max(-most).min(most);
            let added = wanted - point.pushes.along;
            point.pushes.along = wanted;
            self.weights.push(bodies, self.pair, point.arms, along * added);
        }
        for point in &mut self.points {
            let closing = dot(speed(bodies, self.pair, point), self.normal);
            let wanted = (point.pushes.into - (closing - point.parting) * point.mass_into).max(0.0);
            let added = wanted - point.pushes.into;
            point.pushes.into = wanted;
            self.weights.push(bodies, self.pair, point.arms, self.normal * added);
        }
    }

    /// Moves the bodies apart where they still overlap.
    pub fn solve_places(&self, bodies: &mut [Body]) {
        for index in 0..self.points.len() {
            let (first, second) = (&bodies[self.pair.0], &bodies[self.pair.1]);
            let pressed = self
                .manifold
                .pressed(index, (&first.place, self.radii.0), (&second.place, self.radii.1));
            let arms = (pressed.at - first.middle, pressed.at - second.middle);
            let give = self.weights.give(arms, pressed.normal);
            let by = (CORRECTED_SHARE * (pressed.apart + SLOP)).clamp(-MOST_CORRECTED, 0.0);
            if by < 0.0 && give > 0.0 {
                self.weights
                    .shift(bodies, self.pair, arms, pressed.normal * (-by / give));
            }
        }
    }

    pub fn pushes(&self) -> Vec<Pushes> {
        self.points.iter().map(|point| point.pushes).collect()
    }

    /// How hard they pressed in this step.
    pub fn strength(&self) -> f64 {
        self.points.iter().map(|point| point.pushes.into).sum()
    }
}
