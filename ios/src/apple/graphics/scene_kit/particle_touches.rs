//! What a 3D scene's particles bump into: the nodes a system names as its colliders.
//!
//! Used by `super::particles`. Uses `super::{body_shapes, math, node, particles, physics, solid_bodies}` and
//! `crate::apple::core_data::collections`.
//!
//! Measured on Apple's: with a friction of 1 a particle slides on freely, with 0 it stops; its bounce is the part of
//! its speed it goes back with. It moves first, and is pulled and slowed down after that.
//!
//! Main parts, in order: `Wall` and `walls_of`, `Touch`, and `bounce`.

use std::sync::Arc;

use super::body_shapes::{narrow, place_and_scale, shape_of_body, wide};
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, vector3_normalize, ScnMatrix4, ScnVector3, VECTOR3_ZERO,
};
use super::node::{node_world_matrix, with_node};
use super::particles::Particle;
use super::physics::body_snapshot;
use super::solid_bodies::{ray, Place, Shape, Strike, Vector};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::Id;

/// How far from what it hit a particle goes on, so that it is not inside.
const GAP: f64 = 1e-3;

pub(super) struct Wall {
    shape: Arc<Shape>,
    place: Place,
}

/// The first thing a particle bumped into: where, and which way is out of it, in the particle's own coordinates.
#[derive(Clone, Copy)]
pub(super) struct Touch {
    /// In the world.
    pub(super) at: ScnVector3,
    pub(super) point: ScnVector3,
    pub(super) normal: ScnVector3,
}

/// The colliders of a system, from its list of nodes.
pub(super) fn walls_of(nodes: Id) -> Vec<Wall> {
    if nodes == 0 {
        return Vec::new();
    }
    let wall = |node: Id| {
        let body = with_node(node, |state| state.physics_body);
        let shape = if body == 0 { 0 } else { body_snapshot(body).shape };
        Wall {
            // Kept under the node: the body itself may need a simpler shape.
            shape: shape_of_body(node, node, shape, false, VECTOR3_ZERO),
            place: place_and_scale(node_world_matrix(node)).0,
        }
    };
    collections::array_items(nodes).into_iter().map(wall).collect()
}

/// Lets a particle that moved on from `start` bounce off the first wall in its way: it goes back from there for the
/// whole step. One that `ends` there has no life left, and stays where it got to. `place` leads from the particle's
/// coordinates to the world, and back.
pub(super) fn bounce(
    particle: &mut Particle,
    start: ScnVector3,
    walls: &[Wall],
    (place, back): (ScnMatrix4, ScnMatrix4),
    seconds: f64,
    ends: bool,
) -> Option<Touch> {
    let from = wide(matrix4_transform_point(place, start));
    let to = wide(matrix4_transform_point(place, particle.at));
    let hit = walls
        .iter()
        .filter_map(|wall| ray(&wall.shape, &wall.place, from, to, true))
        .min_by(|one, other| one.part.total_cmp(&other.part))?;
    let normal = facing(&hit, to - from);
    if ends {
        particle.life = particle.age;
    } else {
        let velocity = wide(matrix4_transform_direction(place, particle.velocity));
        let into = normal * velocity.dot(normal);
        let velocity = (velocity - into) * particle.friction - into * particle.bounce;
        let at = hit.at + normal * GAP + velocity * seconds;
        particle.velocity = matrix4_transform_direction(back, narrow(velocity));
        particle.at = matrix4_transform_point(back, narrow(at));
    }
    Some(Touch {
        at: narrow(hit.at),
        point: matrix4_transform_point(back, narrow(hit.at)),
        normal: vector3_normalize(matrix4_transform_direction(back, narrow(normal))),
    })
}

/// The way out of what was hit, on the side the particle came from.
fn facing(hit: &Strike, velocity: Vector) -> Vector {
    if hit.normal.dot(velocity) > 0.0 {
        hit.normal * -1.0
    } else {
        hit.normal
    }
}
