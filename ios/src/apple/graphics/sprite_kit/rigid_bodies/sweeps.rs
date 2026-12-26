//! Keeps fast bodies from going through thin ones within a step.
//!
//! Used by `super::solver`. Uses `super::{bodies, contacts, shapes, vectors}`.
//!
//! It goes forward by as much as the two shapes certainly can't meet in, until they touch or the
//! step is over (Box2D's "conservative advancement").
//!
//! Main parts, in order: `reach_of` (when a body moves far enough to matter), `free_share`, and the
//! search for one pair of pieces.

use super::bodies::Body;
use super::contacts::gap;
use super::shapes::{Extent, Piece, SLOP};
use super::vectors::{dot, length, Place, Turn};
use crate::apple::graphics::sprite_kit::Vector;

/// After so many tries a graze is taken for a miss.
const MOST_TRIES: usize = 24;

/// Whether `body`, moving by `by` in a step, may skip over something: by more than a quarter of its
/// thinnest piece.
pub fn may_skip(body: &Body, by: Vector) -> bool {
    let thinnest = body
        .extents
        .iter()
        .map(|extent| (extent.high.x - extent.low.x).min(extent.high.y - extent.low.y))
        .fold(f64::INFINITY, f64::min);
    length(by) > thinnest / 4.0
}

/// How much of a move by `by` (as seen from `other`) and a turn by `turned` the body can make before it
/// touches `other`: 1 for all of it.
pub fn free_share(body: &Body, by: Vector, turned: f64, other: &Body) -> f64 {
    let mut free = 1.0f64;
    for (index, piece) in body.pieces.iter().enumerate() {
        let start = body.extents[index];
        let end = Extent {
            low: start.low + by,
            high: start.high + by,
        };
        let reach = furthest(body, piece);
        let swept = start.with(end).wider(turned.abs() * reach);
        for (number, solid) in other.pieces.iter().enumerate() {
            if swept.meets(&other.extents[number]) {
                // A little into each other, but for tiny ones no more than half of what they have.
                let both = piece.radius_to(solid) + solid.radius_to(piece);
                let target = match both > 0.0 {
                    true => (both - SLOP).max(both / 2.0),
                    false => -SLOP,
                };
                free = free.min(share_until(
                    body,
                    piece,
                    by,
                    (turned, reach),
                    &other.corners[number],
                    target,
                ));
            }
        }
    }
    free
}

/// How far the piece goes from the body's middle.
fn furthest(body: &Body, piece: &Piece) -> f64 {
    piece
        .corners()
        .into_iter()
        .map(|corner| length(corner - body.own_middle))
        .fold(0.0, f64::max)
}

/// The share of the move after which the corners are `target` apart.
fn share_until(body: &Body, piece: &Piece, by: Vector, turned: (f64, f64), solid: &[Vector], target: f64) -> f64 {
    let ((angle, reach), corners) = (turned, piece.corners());
    let mut share = 0.0;
    for tries in 0..MOST_TRIES {
        let turn = Turn::by(body.angle + angle * share);
        let place = Place {
            turn,
            origin: body.middle + by * share - turn.apply(body.own_middle),
        };
        let now: Vec<Vector> = corners.iter().map(|&corner| place.apply(corner)).collect();
        let (apart, way) = gap(&now, solid);
        if apart <= target + SLOP.min(target.abs()) / 4.0 {
            // Touching from the start is for the pushes to settle.
            return if tries == 0 { 1.0 } else { share };
        }
        let closing = dot(by, way) + angle.abs() * reach;
        if closing <= 0.0 {
            return 1.0;
        }
        share += (apart - target) / closing;
        if share >= 1.0 {
            return 1.0;
        }
    }
    1.0
}
