//! `SCNPhysicsWorld` ray and contact queries (`rayTest...` and `contactTest...`).
//!
//! Used by `super::physics_world`, which attaches these methods to the class. Answers from the
//! bodies' bounding boxes in the scene the world belongs to.
//!
//! Uses `super::math`, `super::node`, `super::node_hierarchy`, `super::physics`,
//! `super::physics_world`, `crate::apple::core_data::collections`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the Objective-C query methods, then segment-against-box testing.

use super::math::{
    matrix4_invert, matrix4_transform_direction, matrix4_transform_point, vector3_add, vector3_normalize,
    vector3_scale, vector3_sub, ScnBoundingBox, ScnVector3,
};
use super::node::{node_state_snapshot, node_world_matrix};
use super::node_hierarchy::collect_subtree_nodes;
use super::physics::{make_contact, make_hit_test_result, with_body, ContactState, HitTestState};
use super::physics_world::{aabb_overlap, node_world_aabb, scene_root};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{Id, Sel};

pub(super) extern "C" fn world_ray_test(this: Id, _: Sel, origin: ScnVector3, target: ScnVector3, _options: Id) -> Id {
    let root = scene_root(this);
    let delta = vector3_sub(target, origin);
    let mut hits: Vec<(f32, Id)> = Vec::new();
    for node in collect_subtree_nodes(root) {
        let body = node_state_snapshot(node).physics_body;
        if body == 0 {
            continue;
        }
        let bounds = node_world_aabb(node, with_body(body, |state| state.shape));
        if let Some((fraction, normal)) = ray_aabb_hit(origin, delta, bounds) {
            let world_point = vector3_add(origin, vector3_scale(delta, fraction));
            let world = node_world_matrix(node);
            let into_node = matrix4_invert(world);
            let result = make_hit_test_result(HitTestState {
                node,
                geometry_index: 0,
                face_index: 0,
                local_coordinates: matrix4_transform_point(into_node, world_point),
                world_coordinates: world_point,
                local_normal: vector3_normalize(matrix4_transform_direction(into_node, normal)),
                world_normal: normal,
                model_transform: world,
                texture_coordinates: [0.0, 0.0],
            });
            hits.push((fraction, result));
        }
    }
    hits.sort_by(|first, second| first.0.total_cmp(&second.0));
    let items: Vec<Id> = hits.into_iter().map(|(_, item)| item).collect();
    collections::array_autoreleased(&items)
}

pub(super) extern "C" fn world_contact_between(this: Id, _: Sel, first_body: Id, second_body: Id, _options: Id) -> Id {
    let root = scene_root(this);
    let nodes = collect_subtree_nodes(root);
    let first_node = nodes
        .iter()
        .copied()
        .find(|&node| node_state_snapshot(node).physics_body == first_body)
        .unwrap_or(0);
    let second_node = nodes
        .iter()
        .copied()
        .find(|&node| node_state_snapshot(node).physics_body == second_body)
        .unwrap_or(0);
    if first_node == 0 || second_node == 0 {
        return collections::array_autoreleased(&[]);
    }
    let first_box = node_world_aabb(first_node, with_body(first_body, |state| state.shape));
    let second_box = node_world_aabb(second_node, with_body(second_body, |state| state.shape));
    let Some((normal, penetration, point)) = aabb_overlap(first_box, second_box) else {
        return collections::array_autoreleased(&[]);
    };
    let contact = make_contact(ContactState {
        node_first: first_node,
        node_second: second_node,
        contact_point: point,
        contact_normal: normal,
        collision_impulse: 0.0,
        penetration_distance: penetration as f64,
    });
    collections::array_autoreleased(&[contact])
}

pub(super) extern "C" fn world_contact_with_body(this: Id, _: Sel, target_body: Id, _options: Id) -> Id {
    let root = scene_root(this);
    let nodes = collect_subtree_nodes(root);
    let Some(target_node) = nodes
        .iter()
        .copied()
        .find(|&node| node_state_snapshot(node).physics_body == target_body)
    else {
        return collections::array_autoreleased(&[]);
    };
    let target_box = node_world_aabb(target_node, with_body(target_body, |state| state.shape));
    let mut contacts = Vec::new();
    for node in nodes {
        let other_body = node_state_snapshot(node).physics_body;
        if other_body == 0 || other_body == target_body {
            continue;
        }
        if let Some((normal, penetration, point)) = aabb_overlap(
            target_box,
            node_world_aabb(node, with_body(other_body, |state| state.shape)),
        ) {
            contacts.push(make_contact(ContactState {
                node_first: target_node,
                node_second: node,
                contact_point: point,
                contact_normal: normal,
                collision_impulse: 0.0,
                penetration_distance: penetration as f64,
            }));
        }
    }
    collections::array_autoreleased(&contacts)
}

fn ray_aabb_hit(origin: ScnVector3, delta: ScnVector3, bounds: ScnBoundingBox) -> Option<(f32, ScnVector3)> {
    // A segment given with NaN or infinity hits nothing.
    if [origin.x, origin.y, origin.z, delta.x, delta.y, delta.z]
        .iter()
        .any(|value| !value.is_finite())
    {
        return None;
    }
    let mut minimum_fraction = 0.0f32;
    let mut maximum_fraction = 1.0f32;
    let mut hit_normal = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
    let axes = [
        (origin.x, delta.x, bounds.minimum.x, bounds.maximum.x, [1.0, 0.0, 0.0]),
        (origin.y, delta.y, bounds.minimum.y, bounds.maximum.y, [0.0, 1.0, 0.0]),
        (origin.z, delta.z, bounds.minimum.z, bounds.maximum.z, [0.0, 0.0, 1.0]),
    ];
    for (start, span, low, high, axis) in axes {
        if span.abs() <= 1e-7 {
            if start < low || start > high {
                return None;
            }
            continue;
        }
        let inv = 1.0 / span;
        let mut enter = (low - start) * inv;
        let mut exit = (high - start) * inv;
        let mut sign = -1.0f32;
        if enter > exit {
            std::mem::swap(&mut enter, &mut exit);
            sign = 1.0;
        }
        if enter > minimum_fraction {
            minimum_fraction = enter;
            hit_normal = ScnVector3 {
                x: axis[0] * sign,
                y: axis[1] * sign,
                z: axis[2] * sign,
            };
        }
        maximum_fraction = maximum_fraction.min(exit);
        if minimum_fraction > maximum_fraction {
            return None;
        }
    }
    Some((minimum_fraction, hit_normal))
}
