//! 2D rigid-body physics integration, elastic impulse resolution, and contact dispatch.
//!
//! Used by `view` (to step `SKPhysicsWorld` every frame) and `physics_queries` (sharing `SimBody`
//! and `CollisionHit` geometry).
//!
//! Uses `super::{node_query, physics, physics_queries, physics_world, state}`,
//! `crate::apple::graphics::geometry`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: simulation constants, `SimBody` and `CollisionHit` types, public
//! `step_world` pipeline, integration helpers, and impulse-based collision resolution.

use std::collections::{HashMap, HashSet};

use super::node_query::world_transform;
use super::physics::{BodyShape, BODIES};
use super::physics_queries::detect_collision;
use super::physics_world::{make_contact, PhysicsContactState, WORLDS};
use super::state::{ACTIVE_CONTACT_TRACKER, NODES};
use super::{bounded, Vector};
use crate::apple::graphics::geometry::{self, Point, IDENTITY};
use crate::apple_objects::runtime::{self, Id};

/// Points per meter used to scale SpriteKit's metric gravity (`(0, -9.8)` m/s^2) into points/s^2.
const GRAVITY_POINTS_PER_METER: f64 = 150.0;
const MAX_PHYSICS_STEP_SECONDS: f64 = 1.0 / 20.0;
const POSITION_CORRECTION_PERCENT: f64 = 0.8;
const PENETRATION_SLOP: f64 = 0.01;

/// Transient per-step snapshot of a simulated `SKPhysicsBody`.
pub(super) struct SimBody {
    pub(super) body: Id,
    pub(super) node: Id,
    pub(super) world_x: f64,
    pub(super) world_y: f64,
    pub(super) rotation: f64,
    /// World rotation before this step, so that only the change is written back.
    start_rotation: f64,
    pub(super) velocity_x: f64,
    pub(super) velocity_y: f64,
    pub(super) angular_velocity: f64,
    pub(super) inverse_mass: f64,
    pub(super) restitution: f64,
    pub(super) friction: f64,
    pub(super) dynamic: bool,
    pub(super) pinned: bool,
    pub(super) allows_rotation: bool,
    pub(super) category_mask: u32,
    pub(super) collision_mask: u32,
    pub(super) contact_mask: u32,
    pub(super) shape: BodyShape,
}

/// Contact manifold produced by `physics_queries::detect_collision`.
pub(super) struct CollisionHit {
    pub(super) normal_x: f64,
    pub(super) normal_y: f64,
    pub(super) penetration: f64,
    pub(super) contact_point: Point,
}

/// Steps `world` for `delta_time` seconds, integrating bodies, resolving collisions, and firing contacts.
pub(super) fn step_world(world: Id, delta_time: f64) {
    if world == 0 || delta_time <= 0.0 {
        return;
    }
    let Some((scene, gravity, speed, contact_delegate)) = WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&world))
        .map(|state| (state.scene, state.gravity, state.speed, state.contact_delegate))
    else {
        return;
    };
    let step = (delta_time * speed).clamp(0.0, MAX_PHYSICS_STEP_SECONDS);
    if step <= 0.0 || scene == 0 {
        return;
    }

    let mut bodies = collect_scene_bodies(scene, gravity, step);
    let mut current_pairs: HashSet<(Id, Id)> = HashSet::new();
    let mut contact_events: HashMap<(Id, Id), PhysicsContactState> = HashMap::new();
    let mut touched_by: HashMap<Id, Vec<Id>> = HashMap::new();

    for first_index in 0..bodies.len() {
        for second_index in (first_index + 1)..bodies.len() {
            let (left_slice, right_slice) = bodies.split_at_mut(second_index);
            let first = &mut left_slice[first_index];
            let second = &mut right_slice[0];
            if !first.dynamic && !second.dynamic {
                continue;
            }
            // Each body's own collision mask says whether the other one can push it.
            let first_pushed = (first.collision_mask & second.category_mask) != 0;
            let second_pushed = (second.collision_mask & first.category_mask) != 0;
            let can_collide = first_pushed || second_pushed;
            let wants_contact =
                (first.contact_mask & second.category_mask) != 0 || (second.contact_mask & first.category_mask) != 0;
            if !can_collide && !wants_contact {
                continue;
            }
            let Some(hit) = detect_collision(first, second) else {
                continue;
            };
            let impulse = if can_collide {
                resolve_collision(first, second, &hit, first_pushed, second_pushed)
            } else {
                0.0
            };
            let pair = ordered_pair(first.body, second.body);
            touched_by.entry(first.body).or_default().push(second.body);
            touched_by.entry(second.body).or_default().push(first.body);
            if wants_contact {
                current_pairs.insert(pair);
                contact_events.insert(
                    pair,
                    PhysicsContactState {
                        body_first: first.body,
                        body_second: second.body,
                        contact_point: hit.contact_point,
                        contact_normal: Vector {
                            x: hit.normal_x,
                            y: hit.normal_y,
                        },
                        collision_impulse: impulse,
                    },
                );
            }
        }
    }

    write_back_bodies(&bodies, &touched_by);
    dispatch_contacts(world, contact_delegate, current_pairs, &contact_events);
}

fn dispatch_contacts(
    world: Id,
    contact_delegate: Id,
    current_pairs: HashSet<(Id, Id)>,
    contact_events: &HashMap<(Id, Id), PhysicsContactState>,
) {
    let (began_pairs, ended_pairs) = {
        let mut tracker = ACTIVE_CONTACT_TRACKER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = tracker.get_or_insert_with(HashMap::new).entry(world).or_default();
        let began: Vec<(Id, Id)> = current_pairs
            .iter()
            .filter(|pair| !previous.contains(*pair))
            .copied()
            .collect();
        let ended: Vec<(Id, Id)> = previous
            .iter()
            .filter(|pair| !current_pairs.contains(*pair))
            .copied()
            .collect();
        *previous = current_pairs;
        (began, ended)
    };

    if contact_delegate == 0 {
        return;
    }
    if runtime::responds(contact_delegate, "didBeginContact:") {
        for pair in began_pairs {
            if let Some(state) = contact_events.get(&pair).copied() {
                let contact = make_contact(state);
                runtime::send(contact_delegate, "didBeginContact:", &[contact]);
            }
        }
    }
    if runtime::responds(contact_delegate, "didEndContact:") {
        for (first_body, second_body) in ended_pairs {
            let contact = make_contact(PhysicsContactState {
                body_first: first_body,
                body_second: second_body,
                contact_point: Point::default(),
                contact_normal: Vector::default(),
                collision_impulse: 0.0,
            });
            runtime::send(contact_delegate, "didEndContact:", &[contact]);
        }
    }
}

fn collect_scene_bodies(scene: Id, gravity: Vector, step: f64) -> Vec<SimBody> {
    let nodes_with_bodies: Vec<(Id, Id)> = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![scene];
        let mut found = Vec::new();
        while let Some(current) = stack.pop() {
            let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) else {
                continue;
            };
            if state.physics_body != 0 {
                found.push((current, state.physics_body));
            }
            for &child in &state.children {
                stack.push(child);
            }
        }
        found
    };

    let mut result = Vec::with_capacity(nodes_with_bodies.len());
    for (node, body) in nodes_with_bodies {
        let transform = world_transform(node);
        let rotation = transform.b.atan2(transform.a);
        let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) else {
            continue;
        };
        let mut world_x = transform.tx;
        let mut world_y = transform.ty;
        let mut next_rotation = rotation;
        if state.dynamic && !state.resting {
            let mass = state.mass.max(0.001);
            if !state.pinned {
                if state.affected_by_gravity {
                    state.velocity.x += gravity.x * GRAVITY_POINTS_PER_METER * step;
                    state.velocity.y += gravity.y * GRAVITY_POINTS_PER_METER * step;
                }
                state.velocity.x += (state.force.x * GRAVITY_POINTS_PER_METER / mass) * step;
                state.velocity.y += (state.force.y * GRAVITY_POINTS_PER_METER / mass) * step;
                let linear_decay = (1.0 - state.linear_damping * step).clamp(0.0, 1.0);
                state.velocity.x *= linear_decay;
                state.velocity.y *= linear_decay;
                world_x += state.velocity.x * step;
                world_y += state.velocity.y * step;
            }
            if state.allows_rotation {
                state.angular_velocity += (state.torque / mass) * step;
                let angular_decay = (1.0 - state.angular_damping * step).clamp(0.0, 1.0);
                state.angular_velocity *= angular_decay;
                next_rotation += state.angular_velocity * step;
            }
        }
        state.force = Vector::default();
        state.torque = 0.0;

        let inverse_mass = if state.dynamic && !state.pinned && state.mass > 0.0 {
            1.0 / state.mass
        } else {
            0.0
        };
        result.push(SimBody {
            body,
            node,
            world_x,
            world_y,
            rotation: next_rotation,
            start_rotation: rotation,
            velocity_x: state.velocity.x,
            velocity_y: state.velocity.y,
            angular_velocity: state.angular_velocity,
            inverse_mass,
            restitution: state.restitution,
            friction: state.friction,
            dynamic: state.dynamic,
            pinned: state.pinned,
            allows_rotation: state.allows_rotation,
            category_mask: state.category_bit_mask,
            collision_mask: state.collision_bit_mask,
            contact_mask: state.contact_test_bit_mask,
            shape: state.shape.clone(),
        });
    }
    result
}

fn write_back_bodies(bodies: &[SimBody], touched_by: &HashMap<Id, Vec<Id>>) {
    for simulated in bodies {
        {
            let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&simulated.body)) {
                state.velocity = Vector {
                    x: simulated.velocity_x,
                    y: simulated.velocity_y,
                };
                state.angular_velocity = simulated.angular_velocity;
                state.contacted_bodies = touched_by.get(&simulated.body).cloned().unwrap_or_default();
            }
        }
        if simulated.dynamic {
            let parent = {
                let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard
                    .as_ref()
                    .and_then(|map| map.get(&simulated.node))
                    .map_or(0, |state| state.parent)
            };
            let parent_inverse = if parent != 0 {
                geometry::invert(world_transform(parent)).unwrap_or(IDENTITY)
            } else {
                IDENTITY
            };
            let (local_x, local_y) = geometry::apply(parent_inverse, simulated.world_x, simulated.world_y);
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(node_state) = guard.as_mut().and_then(|map| map.get_mut(&simulated.node)) {
                if !simulated.pinned {
                    node_state.position = Point { x: local_x, y: local_y };
                }
                // Adding the change keeps parent rotation and mirrored scales out of the node.
                if simulated.allows_rotation {
                    node_state.z_rotation += simulated.rotation - simulated.start_rotation;
                }
            }
        }
    }
}

fn resolve_collision(
    first: &mut SimBody,
    second: &mut SimBody,
    hit: &CollisionHit,
    first_pushed: bool,
    second_pushed: bool,
) -> f64 {
    let first_inverse_mass = if first_pushed { first.inverse_mass } else { 0.0 };
    let second_inverse_mass = if second_pushed { second.inverse_mass } else { 0.0 };
    let inverse_mass_sum = first_inverse_mass + second_inverse_mass;
    if inverse_mass_sum <= 0.0 {
        return 0.0;
    }
    let correction = (hit.penetration - PENETRATION_SLOP).max(0.0) / inverse_mass_sum * POSITION_CORRECTION_PERCENT;
    first.world_x -= hit.normal_x * correction * first_inverse_mass;
    first.world_y -= hit.normal_y * correction * first_inverse_mass;
    second.world_x += hit.normal_x * correction * second_inverse_mass;
    second.world_y += hit.normal_y * correction * second_inverse_mass;

    let relative_vx = second.velocity_x - first.velocity_x;
    let relative_vy = second.velocity_y - first.velocity_y;
    let normal_velocity = relative_vx * hit.normal_x + relative_vy * hit.normal_y;
    if normal_velocity > 0.0 {
        return 0.0;
    }
    let restitution = first.restitution.min(second.restitution);
    let impulse_scalar = -(1.0 + restitution) * normal_velocity / inverse_mass_sum;
    let impulse_x = impulse_scalar * hit.normal_x;
    let impulse_y = impulse_scalar * hit.normal_y;
    first.velocity_x -= impulse_x * first_inverse_mass;
    first.velocity_y -= impulse_y * first_inverse_mass;
    second.velocity_x += impulse_x * second_inverse_mass;
    second.velocity_y += impulse_y * second_inverse_mass;

    let tangent_x = relative_vx - normal_velocity * hit.normal_x;
    let tangent_y = relative_vy - normal_velocity * hit.normal_y;
    let tangent_length = (tangent_x * tangent_x + tangent_y * tangent_y).sqrt();
    if tangent_length > 1e-6 {
        let unit_tx = tangent_x / tangent_length;
        let unit_ty = tangent_y / tangent_length;
        let friction_factor = (first.friction * second.friction).sqrt();
        let max_friction = impulse_scalar * friction_factor;
        let friction_impulse = bounded(-tangent_length / inverse_mass_sum, -max_friction, max_friction);
        first.velocity_x -= unit_tx * friction_impulse * first_inverse_mass;
        first.velocity_y -= unit_ty * friction_impulse * first_inverse_mass;
        second.velocity_x += unit_tx * friction_impulse * second_inverse_mass;
        second.velocity_y += unit_ty * friction_impulse * second_inverse_mass;
    }
    impulse_scalar.abs()
}

fn ordered_pair(first: Id, second: Id) -> (Id, Id) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}
