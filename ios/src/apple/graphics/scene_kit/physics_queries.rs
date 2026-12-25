//! What `SCNPhysicsWorld` is asked: what a line hits, what a moved shape hits, and which bodies touch.
//!
//! Used by `super::physics_world`, which gives these methods to the class. Uses `super::{body_shapes, math, node,
//! node_hierarchy, physics, scene_names}` and `super::solid_bodies`.
//!
//! Main parts, in order: a game's options, the bodies of a scene, lines, and touches.

use super::body_shapes::{given_shape, narrow, place_and_scale, shape_of_body, wide};
use super::math::{
    matrix4_invert, matrix4_transform_direction, matrix4_transform_point, matrix4_transpose, vector3_normalize,
    ScnMatrix4, ScnVector3,
};
use super::newer_values::mass_offset_of;
use super::node::{node_state_snapshot, node_world_matrix};
use super::node_hierarchy::collect_subtree_nodes;
use super::physics::{body_snapshot, make_contact, make_hit_test_result, ContactState, HitTestState};
use super::physics_world::scene_root;
use super::scene_names::{bits_option, flag_option, option};
use super::solid_bodies::{ray, sweep, touching, Place, Shape};
use super::world_step::falls;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Id, Sel};
use std::sync::Arc;

/// Bodies nearer than this touch.
const NEAR: f64 = 0.0;

struct Wishes {
    /// The kinds of bodies looked for.
    kinds: usize,
    all: bool,
    both_faces: bool,
}

impl Wishes {
    fn read(options: Id, all: bool) -> Wishes {
        let all = match option(options, "SCNPhysicsTestSearchModeKey") {
            0 => all,
            mode => string::get(mode) == "SCNPhysicsTestSearchModeAll",
        };
        Wishes {
            kinds: bits_option(options, "SCNPhysicsTestCollisionBitMaskKey"),
            all,
            both_faces: !flag_option(options, "SCNPhysicsTestBackfaceCullingKey", true),
        }
    }
}

/// The body of a node, where it is now.
struct Standing {
    node: Id,
    body: Id,
    kind: usize,
    place: Place,
    shape: Arc<Shape>,
}

fn standing(world: Id) -> Vec<Standing> {
    let nodes = collect_subtree_nodes(scene_root(world)).into_iter();
    let bodies = nodes.map(|node| (node, node_state_snapshot(node).physics_body));
    let bodies = bodies.filter(|(_, body)| *body != 0);
    bodies
        .map(|(node, body)| {
            let state = body_snapshot(body);
            let is_falling = falls(&state);
            let offset = mass_offset_of(body);
            let (place, _) = place_and_scale(node_world_matrix(node));
            Standing {
                node,
                body,
                kind: state.category_bit_mask,
                place: Place {
                    at: place.out(wide(offset)),
                    ..place
                },
                shape: shape_of_body(node, body, state.shape, is_falling, offset),
            }
        })
        .collect()
}

/// A list of new objects, the nearest first; only that one unless all are wanted.
fn listed(mut found: Vec<(f64, Id)>, all: bool) -> Id {
    found.sort_by(|first, second| first.0.total_cmp(&second.0));
    let objects: Vec<Id> = found
        .into_iter()
        .map(|(_, object)| counted::autorelease(object))
        .collect();
    let shown = if all { objects.len() } else { objects.len().min(1) };
    collections::array_autoreleased(&objects[..shown])
}

pub(super) extern "C" fn world_ray_test(this: Id, _: Sel, origin: ScnVector3, target: ScnVector3, options: Id) -> Id {
    let wishes = Wishes::read(options, false);
    let (from, to) = (wide(origin), wide(target));
    if !(from.is_finite() && to.is_finite()) {
        return collections::array_autoreleased(&[]);
    }
    let mut hits = Vec::new();
    for standing in standing(this)
        .iter()
        .filter(|standing| standing.kind & wishes.kinds != 0)
    {
        let Some(strike) = ray(&standing.shape, &standing.place, from, to, wishes.both_faces) else {
            continue;
        };
        let world = node_world_matrix(standing.node);
        let into_node = matrix4_invert(world);
        let (at, normal) = (narrow(strike.at), narrow(strike.normal));
        let result = make_hit_test_result(HitTestState {
            node: standing.node,
            geometry_index: 0,
            face_index: 0,
            local_coordinates: matrix4_transform_point(into_node, at),
            world_coordinates: at,
            local_normal: vector3_normalize(matrix4_transform_direction(matrix4_transpose(world), normal)),
            world_normal: normal,
            model_transform: world,
            texture_coordinates: [0.0, 0.0],
        });
        hits.push((strike.part, result));
    }
    listed(hits, wishes.all)
}

/// The touches of two bodies, the deepest first.
fn touches(first: &Standing, second: &Standing) -> Vec<(f64, Id)> {
    let found = touching(&first.shape, &first.place, &second.shape, &second.place, NEAR);
    let contacts = found.into_iter().map(|touch| {
        let contact = make_contact(ContactState {
            node_first: first.node,
            node_second: second.node,
            contact_point: narrow(touch.at),
            contact_normal: narrow(touch.normal),
            penetration_distance: touch.depth,
            ..ContactState::default()
        });
        (-touch.depth, contact)
    });
    contacts.collect()
}

pub(super) extern "C" fn world_contact_between(this: Id, _: Sel, first: Id, second: Id, options: Id) -> Id {
    let wishes = Wishes::read(options, true);
    let all = standing(this);
    let find = |body: Id| all.iter().find(|standing| standing.body == body);
    let contacts = find(first)
        .zip(find(second))
        .map(|(first, second)| touches(first, second));
    listed(contacts.unwrap_or_default(), wishes.all)
}

pub(super) extern "C" fn world_contact_with_body(this: Id, _: Sel, target: Id, options: Id) -> Id {
    let wishes = Wishes::read(options, true);
    let all = standing(this);
    let Some(first) = all.iter().find(|standing| standing.body == target) else {
        return collections::array_autoreleased(&[]);
    };
    let others = all
        .iter()
        .filter(|other| other.body != target && other.kind & wishes.kinds != 0);
    listed(others.flat_map(|other| touches(first, other)).collect(), wishes.all)
}

/// What a shape hits on its way from one place to another.
pub(super) extern "C" fn world_sweep(this: Id, _: Sel, shape: Id, from: ScnMatrix4, to: ScnMatrix4, options: Id) -> Id {
    let wishes = Wishes::read(options, false);
    let Some(moving) = given_shape(shape) else {
        return collections::array_autoreleased(&[]);
    };
    let [from, to] = [from, to].map(|matrix| place_and_scale(matrix).0);
    let mut found = Vec::new();
    for other in standing(this).iter().filter(|other| other.kind & wishes.kinds != 0) {
        if let Some(strike) = sweep(&moving, &from, &to, &other.shape, &other.place) {
            let contact = make_contact(ContactState {
                node_first: other.node,
                contact_point: narrow(strike.at),
                contact_normal: narrow(strike.normal),
                sweep_fraction: strike.part,
                ..ContactState::default()
            });
            found.push((strike.part, contact));
        }
    }
    listed(found, wishes.all)
}
