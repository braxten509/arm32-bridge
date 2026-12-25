//! `SCNPhysicsWorld` rigid-body simulation loop, collision solver, and contact callbacks.
//!
//! Used by `super::register`, `super::scene`, and `super::scene_view`. Integrates gravity,
//! forces, torques, damping, AABB collision impulses, and `SCNPhysicsContactDelegate` begin,
//! update, and end notifications.
//!
//! Uses `super::math`, `super::node`, `super::node_hierarchy`, `super::physics`,
//! `crate::apple::core_data::collections`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: gravity constant and world table, `WorldState`, public `register`,
//! `attach_world_root`, `scene_root`, and `step_physics_world`, collision helpers, and
//! `SCNPhysicsWorld` Objective-C methods (queries live in `super::physics_queries`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::force_fields::{fields_among, pull_of_fields};
use super::joints;
use super::math::{
    matrix4_transform_point, quaternion_from_axis_angle, quaternion_multiply, vector3_add, vector3_dot, vector3_length,
    vector3_scale, vector3_sub, ScnBoundingBox, ScnVector3, ScnVector4, VECTOR3_ZERO,
};
use super::newer_values::{by_parts, factors};
use super::node::{
    box_corners, expand_bounds, node_local_bounds, node_set_orientation, node_set_world_position, node_state_snapshot,
    node_world_matrix,
};
use super::node_hierarchy::collect_subtree_nodes;
use super::physics::{body_snapshot, make_contact, shape_bounds, with_body_mut, BodyState, ContactState, BODY_DYNAMIC};
use super::physics_queries::{world_contact_between, world_contact_with_body, world_ray_test};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_GRAVITY_Y: f32 = -9.8;

static WORLD_TABLE: Mutex<Option<HashMap<Id, WorldState>>> = Mutex::new(None);

#[derive(Clone)]
struct WorldState {
    scene_root: Id,
    gravity: ScnVector3,
    speed: f64,
    contact_delegate: Id,
    behaviors: Vec<Id>,
    active_contacts: HashSet<(Id, Id)>,
}

impl Default for WorldState {
    fn default() -> Self {
        Self {
            scene_root: 0,
            gravity: ScnVector3 {
                x: 0.0,
                y: DEFAULT_GRAVITY_Y,
                z: 0.0,
            },
            speed: 1.0,
            contact_delegate: 0,
            behaviors: Vec::new(),
            active_contacts: HashSet::new(),
        }
    }
}

/// Registers `SCNPhysicsWorld` and its simulation/query Objective-C methods.
pub(super) fn register() {
    let world_class = define_class("SCNPhysicsWorld", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        world_class,
        &[
            ("gravity", world_gravity as usize),
            ("setGravity:", world_set_gravity as usize),
            ("speed", world_speed as usize),
            ("setSpeed:", world_set_speed as usize),
            ("contactDelegate", world_contact_delegate as usize),
            ("setContactDelegate:", world_set_contact_delegate as usize),
            ("addBehavior:", world_add_behavior as usize),
            ("removeBehavior:", world_remove_behavior as usize),
            ("removeAllBehaviors", world_remove_all_behaviors as usize),
            ("allBehaviors", world_all_behaviors as usize),
            ("rayTestWithSegmentFromPoint:toPoint:options:", world_ray_test as usize),
            (
                "contactTestBetweenBody:andBody:options:",
                world_contact_between as usize,
            ),
            ("contactTestWithBody:options:", world_contact_with_body as usize),
            ("updateCollisionPairs", world_update_collision_pairs as usize),
        ],
    );
    stored_settings(world_class, &[("timeStep", Setting::Number(1.0 / 60.0))]);
}

/// Associates `world` with its owning scene's `root_node`.
pub fn attach_world_root(world: Id, root_node: Id) {
    with_world_mut(world, |state| {
        state.scene_root = root_node;
    });
}

/// The root node of the scene `world` belongs to, or 0.
pub(super) fn scene_root(world: Id) -> Id {
    with_world(world, |state| state.scene_root)
}

/// What everything in this world falls with.
pub(super) fn gravity_of(world: Id) -> ScnVector3 {
    with_world(world, |state| state.gravity)
}

/// Advances rigid-body physics for `world` over `delta_seconds` and dispatches contact callbacks.
pub fn step_physics_world(world: Id, root_node: Id, delta_seconds: f64) {
    if world == 0 || root_node == 0 || delta_seconds <= 0.0 {
        return;
    }
    let (gravity, speed, delegate, behaviors) = with_world_mut(world, |state| {
        state.scene_root = root_node;
        (
            state.gravity,
            state.speed,
            state.contact_delegate,
            state.behaviors.clone(),
        )
    });
    let step = (delta_seconds * speed.max(0.0)).min(0.05) as f32;
    if step <= 0.0 {
        return;
    }
    let mut body_nodes = Vec::new();
    let nodes = collect_subtree_nodes(root_node);
    let fields = fields_among(&nodes);
    for node in nodes {
        let body = node_state_snapshot(node).physics_body;
        if body != 0 {
            body_nodes.push((node, body));
        }
    }
    integrate_bodies(&body_nodes, &fields, gravity, step);
    joints::hold(&behaviors, &body_nodes, step);
    let (began, updated, ended) = solve_collisions_and_contacts(world, &body_nodes);
    dispatch_contact_delegate(world, delegate, began, updated, ended);
}

fn integrate_bodies(body_nodes: &[(Id, Id)], fields: &[(Id, Id)], gravity: ScnVector3, step: f32) {
    for &(node, body) in body_nodes {
        let snapshot = body_snapshot(body);
        if snapshot.body_type != BODY_DYNAMIC || snapshot.mass <= 0.0 {
            continue;
        }
        let inv_mass = (1.0 / snapshot.mass) as f32;
        let mut acceleration = vector3_scale(snapshot.accumulated_force, inv_mass);
        if snapshot.affected_by_gravity {
            acceleration = vector3_add(acceleration, gravity);
        }
        if !fields.is_empty() {
            let at = matrix4_transform_point(node_world_matrix(node), VECTOR3_ZERO);
            acceleration = vector3_add(acceleration, pull_of_fields(fields, body, &snapshot, at));
        }
        let linear_decay = (1.0 - snapshot.damping as f32 * step).clamp(0.0, 1.0);
        let next_velocity = vector3_scale(
            vector3_add(snapshot.velocity, vector3_scale(acceleration, step)),
            linear_decay,
        );
        let [move_parts, spin_parts] = factors(body);
        let next_velocity = by_parts(next_velocity, move_parts);
        let world_matrix = node_world_matrix(node);
        let world_position = ScnVector3 {
            x: world_matrix.values[12],
            y: world_matrix.values[13],
            z: world_matrix.values[14],
        };
        node_set_world_position(node, vector3_add(world_position, vector3_scale(next_velocity, step)));

        let angular_decay = (1.0 - snapshot.angular_damping as f32 * step).clamp(0.0, 1.0);
        let mut angular = snapshot.angular_velocity;
        let torque_delta = vector3_scale(snapshot.accumulated_torque, inv_mass * step);
        if vector3_length(torque_delta) > 1e-6 {
            let current_vec = vector3_scale(
                ScnVector3 {
                    x: angular.x,
                    y: angular.y,
                    z: angular.z,
                },
                angular.w,
            );
            let combined = vector3_add(current_vec, torque_delta);
            let magnitude = vector3_length(combined);
            if magnitude > 1e-6 {
                let axis = vector3_scale(combined, 1.0 / magnitude);
                angular = ScnVector4 {
                    x: axis.x,
                    y: axis.y,
                    z: axis.z,
                    w: magnitude,
                };
            }
        }
        angular.w *= angular_decay;
        [angular.x, angular.y, angular.z] = [
            angular.x * spin_parts.x,
            angular.y * spin_parts.y,
            angular.z * spin_parts.z,
        ];
        if angular.w.abs() > 1e-6 {
            let spin = quaternion_from_axis_angle(ScnVector4 {
                x: angular.x,
                y: angular.y,
                z: angular.z,
                w: angular.w * step,
            });
            node_set_orientation(node, quaternion_multiply(spin, node_state_snapshot(node).orientation));
        }
        with_body_mut(body, |state| {
            state.velocity = next_velocity;
            state.angular_velocity = angular;
            state.accumulated_force = VECTOR3_ZERO;
            state.accumulated_torque = VECTOR3_ZERO;
        });
    }
}

fn solve_collisions_and_contacts(world: Id, body_nodes: &[(Id, Id)]) -> (Vec<Id>, Vec<Id>, Vec<(Id, Id)>) {
    let mut current_contacts = HashSet::new();
    let mut began = Vec::new();
    let mut updated = Vec::new();
    for i in 0..body_nodes.len() {
        for j in (i + 1)..body_nodes.len() {
            let (node_first, body_first) = body_nodes[i];
            let (node_second, body_second) = body_nodes[j];
            let first = body_snapshot(body_first);
            let second = body_snapshot(body_second);
            let should_collide = (first.collision_bit_mask & second.category_bit_mask) != 0
                && (second.collision_bit_mask & first.category_bit_mask) != 0;
            let should_contact = (first.contact_test_bit_mask & second.category_bit_mask) != 0
                || (second.contact_test_bit_mask & first.category_bit_mask) != 0;
            // Two bodies that cannot be pushed only matter if someone asked to hear of them.
            let pushable = first.body_type == BODY_DYNAMIC || second.body_type == BODY_DYNAMIC;
            if !(should_contact || should_collide && pushable) {
                continue;
            }
            let Some((normal, penetration, point)) = aabb_overlap(
                node_world_aabb(node_first, first.shape),
                node_world_aabb(node_second, second.shape),
            ) else {
                continue;
            };
            let impulse = if should_collide {
                resolve_collision_pair(
                    node_first,
                    body_first,
                    &first,
                    node_second,
                    body_second,
                    &second,
                    normal,
                    penetration,
                )
            } else {
                0.0
            };
            if should_contact {
                let pair = ordered_pair(node_first, node_second);
                current_contacts.insert(pair);
                let contact = make_contact(ContactState {
                    node_first,
                    node_second,
                    contact_point: point,
                    contact_normal: normal,
                    collision_impulse: impulse as f64,
                    penetration_distance: penetration as f64,
                });
                if with_world(world, |state| state.active_contacts.contains(&pair)) {
                    updated.push(contact);
                } else {
                    began.push(contact);
                }
            }
        }
    }
    let ended: Vec<(Id, Id)> = with_world_mut(world, |state| {
        let removed = state.active_contacts.difference(&current_contacts).copied().collect();
        state.active_contacts = current_contacts;
        removed
    });
    (began, updated, ended)
}

fn dispatch_contact_delegate(world: Id, delegate: Id, began: Vec<Id>, updated: Vec<Id>, ended: Vec<(Id, Id)>) {
    // The contacts last until the pool drains, for a delegate that holds none of them.
    for &contact in began.iter().chain(updated.iter()) {
        counted::autorelease(contact);
    }
    if delegate == 0 {
        return;
    }
    if runtime::responds(delegate, "physicsWorld:didBeginContact:") {
        for &contact in &began {
            runtime::send(delegate, "physicsWorld:didBeginContact:", &[world, contact]);
        }
    }
    if runtime::responds(delegate, "physicsWorld:didUpdateContact:") {
        for &contact in &updated {
            runtime::send(delegate, "physicsWorld:didUpdateContact:", &[world, contact]);
        }
    }
    if runtime::responds(delegate, "physicsWorld:didEndContact:") {
        for (first, second) in ended {
            let contact = make_contact(ContactState {
                node_first: first,
                node_second: second,
                ..ContactState::default()
            });
            counted::autorelease(contact);
            runtime::send(delegate, "physicsWorld:didEndContact:", &[world, contact]);
        }
    }
}

fn with_world<ResultType>(world: Id, operation: impl FnOnce(&WorldState) -> ResultType) -> ResultType {
    let mut guard = WORLD_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    operation(table.entry(world).or_default())
}

fn with_world_mut<ResultType>(world: Id, operation: impl FnOnce(&mut WorldState) -> ResultType) -> ResultType {
    let mut guard = WORLD_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    operation(table.entry(world).or_default())
}

fn ordered_pair(first: Id, second: Id) -> (Id, Id) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

/// The box a body's node fills in world space, from its physics shape or else its own bounds.
pub(super) fn node_world_aabb(node: Id, shape: Id) -> ScnBoundingBox {
    let local = shape_bounds(shape)
        .or_else(|| node_local_bounds(node))
        .unwrap_or(ScnBoundingBox {
            minimum: ScnVector3 {
                x: -0.5,
                y: -0.5,
                z: -0.5,
            },
            maximum: ScnVector3 { x: 0.5, y: 0.5, z: 0.5 },
        });
    let world = node_world_matrix(node);
    let mut combined = None;
    for corner in box_corners(local) {
        combined = Some(expand_bounds(combined, matrix4_transform_point(world, corner)));
    }
    combined.unwrap_or(local)
}

/// Where two boxes overlap: the shallowest axis from the first, its depth, and the middle point.
pub(super) fn aabb_overlap(first: ScnBoundingBox, second: ScnBoundingBox) -> Option<(ScnVector3, f32, ScnVector3)> {
    let overlap_x = first.maximum.x.min(second.maximum.x) - first.minimum.x.max(second.minimum.x);
    let overlap_y = first.maximum.y.min(second.maximum.y) - first.minimum.y.max(second.minimum.y);
    let overlap_z = first.maximum.z.min(second.maximum.z) - first.minimum.z.max(second.minimum.z);
    if overlap_x <= 0.0 || overlap_y <= 0.0 || overlap_z <= 0.0 {
        return None;
    }
    let center_first = ScnVector3 {
        x: (first.minimum.x + first.maximum.x) * 0.5,
        y: (first.minimum.y + first.maximum.y) * 0.5,
        z: (first.minimum.z + first.maximum.z) * 0.5,
    };
    let center_second = ScnVector3 {
        x: (second.minimum.x + second.maximum.x) * 0.5,
        y: (second.minimum.y + second.maximum.y) * 0.5,
        z: (second.minimum.z + second.maximum.z) * 0.5,
    };
    let (normal, penetration) = if overlap_x <= overlap_y && overlap_x <= overlap_z {
        let sign = if center_second.x >= center_first.x { 1.0 } else { -1.0 };
        (
            ScnVector3 {
                x: sign,
                y: 0.0,
                z: 0.0,
            },
            overlap_x,
        )
    } else if overlap_y <= overlap_z {
        let sign = if center_second.y >= center_first.y { 1.0 } else { -1.0 };
        (
            ScnVector3 {
                x: 0.0,
                y: sign,
                z: 0.0,
            },
            overlap_y,
        )
    } else {
        let sign = if center_second.z >= center_first.z { 1.0 } else { -1.0 };
        (
            ScnVector3 {
                x: 0.0,
                y: 0.0,
                z: sign,
            },
            overlap_z,
        )
    };
    let point = ScnVector3 {
        x: (first.minimum.x.max(second.minimum.x) + first.maximum.x.min(second.maximum.x)) * 0.5,
        y: (first.minimum.y.max(second.minimum.y) + first.maximum.y.min(second.maximum.y)) * 0.5,
        z: (first.minimum.z.max(second.minimum.z) + first.maximum.z.min(second.maximum.z)) * 0.5,
    };
    Some((normal, penetration, point))
}

#[allow(clippy::too_many_arguments)]
fn resolve_collision_pair(
    node_first: Id,
    body_first: Id,
    first: &BodyState,
    node_second: Id,
    body_second: Id,
    second: &BodyState,
    normal: ScnVector3,
    penetration: f32,
) -> f32 {
    let inv_first = if first.body_type == BODY_DYNAMIC && first.mass > 0.0 {
        (1.0 / first.mass) as f32
    } else {
        0.0
    };
    let inv_second = if second.body_type == BODY_DYNAMIC && second.mass > 0.0 {
        (1.0 / second.mass) as f32
    } else {
        0.0
    };
    let total_inv = inv_first + inv_second;
    if total_inv <= 0.0 {
        return 0.0;
    }
    let correction = penetration / total_inv;
    if inv_first > 0.0 {
        let world_first = node_world_matrix(node_first);
        let position = ScnVector3 {
            x: world_first.values[12],
            y: world_first.values[13],
            z: world_first.values[14],
        };
        node_set_world_position(
            node_first,
            vector3_sub(position, vector3_scale(normal, correction * inv_first)),
        );
    }
    if inv_second > 0.0 {
        let world_second = node_world_matrix(node_second);
        let position = ScnVector3 {
            x: world_second.values[12],
            y: world_second.values[13],
            z: world_second.values[14],
        };
        node_set_world_position(
            node_second,
            vector3_add(position, vector3_scale(normal, correction * inv_second)),
        );
    }
    let approach = vector3_dot(vector3_sub(second.velocity, first.velocity), normal);
    if approach > 0.0 {
        return 0.0;
    }
    let restitution = first.restitution.min(second.restitution).clamp(0.0, 1.0) as f32;
    let impulse_scalar = -(1.0 + restitution) * approach / total_inv;
    let impulse = vector3_scale(normal, impulse_scalar);
    if inv_first > 0.0 {
        with_body_mut(body_first, |state| {
            state.velocity = vector3_sub(state.velocity, vector3_scale(impulse, inv_first));
        });
    }
    if inv_second > 0.0 {
        with_body_mut(body_second, |state| {
            state.velocity = vector3_add(state.velocity, vector3_scale(impulse, inv_second));
        });
    }
    impulse_scalar
}

extern "C" fn world_gravity(this: Id, _: Sel) -> ScnVector3 {
    with_world(this, |state| state.gravity)
}
extern "C" fn world_set_gravity(this: Id, _: Sel, value: ScnVector3) {
    with_world_mut(this, |state| state.gravity = value);
}
extern "C" fn world_speed(this: Id, _: Sel) -> f64 {
    with_world(this, |state| state.speed)
}
extern "C" fn world_set_speed(this: Id, _: Sel, value: f64) {
    with_world_mut(this, |state| state.speed = value);
}
extern "C" fn world_contact_delegate(this: Id, _: Sel) -> Id {
    with_world(this, |state| state.contact_delegate)
}
extern "C" fn world_set_contact_delegate(this: Id, _: Sel, delegate: Id) {
    with_world_mut(this, |state| state.contact_delegate = delegate);
}
extern "C" fn world_add_behavior(this: Id, _: Sel, behavior: Id) {
    if behavior != 0 {
        counted::keep(behavior);
        with_world_mut(this, |state| state.behaviors.push(behavior));
    }
}
extern "C" fn world_remove_behavior(this: Id, _: Sel, behavior: Id) {
    let removed = with_world_mut(this, |state| {
        let before = state.behaviors.len();
        state.behaviors.retain(|&entry| entry != behavior);
        before - state.behaviors.len()
    });
    for _ in 0..removed {
        counted::release(behavior);
    }
}
extern "C" fn world_remove_all_behaviors(this: Id, _: Sel) {
    let removed = with_world_mut(this, |state| std::mem::take(&mut state.behaviors));
    removed.into_iter().for_each(counted::release);
}
extern "C" fn world_all_behaviors(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&with_world(this, |state| state.behaviors.clone()))
}
extern "C" fn world_update_collision_pairs(_this: Id, _: Sel) {}
