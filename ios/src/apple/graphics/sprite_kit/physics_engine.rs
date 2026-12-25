//! 2D rigid-body physics integration, elastic impulse resolution, and contact dispatch.
//!
//! Used by `view` (to step `SKPhysicsWorld` every frame) and `physics_queries` (sharing `SimBody`
//! and `CollisionHit` geometry).
//!
//! Uses `super::{node_query, physics, physics_queries, physics_world, state}`,
//! `crate::apple::graphics::geometry`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: simulation constants, `SimBody` and `CollisionHit` types, public
//! `step_world` pipeline in small steps, impulse-based collision resolution, and rubbing.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use super::node_query::world_transform;
use super::physics::{BodyShape, BODIES, PIXELS_PER_METER};
use super::physics_queries::detect_collision;
use super::physics_world::{make_contact, PhysicsContactState, WORLDS};
use super::state::{ACTIVE_CONTACT_TRACKER, NODES};
use super::{bounded, Vector};
use crate::apple::graphics::geometry::{self, Point, IDENTITY};
use crate::apple_objects::runtime::{self, Id};

/// The longest frame that physics follows; a longer one slows it down.
const MAX_FRAME_SECONDS: f64 = 1.0 / 20.0;
/// How many small steps Apple takes in a second.
const STEPS_PER_SECOND: f64 = 120.0;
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
    /// How easily rubbing starts it rolling: only for round bodies, the others hit as if never turned.
    rolls: f64,
    /// Speed and spin added in a second by gravity and the forces of this frame.
    pull: Vector,
    twist: f64,
    linear_damping: f64,
    angular_damping: f64,
    resting: bool,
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
    let whole = (delta_time * speed).clamp(0.0, MAX_FRAME_SECONDS);
    if whole <= 0.0 || scene == 0 {
        return;
    }
    let steps = (whole * STEPS_PER_SECOND).round().max(1.0);

    let mut bodies = collect_scene_bodies(scene, gravity);
    let mut current_pairs: HashSet<(Id, Id)> = HashSet::new();
    let mut contact_events: HashMap<(Id, Id), PhysicsContactState> = HashMap::new();
    let mut touched_by: HashMap<Id, Vec<Id>> = HashMap::new();

    for _ in 0..steps as usize {
        for body in &mut bodies {
            body.advance(whole / steps);
        }
        collide(&mut bodies, &mut current_pairs, &mut contact_events, &mut touched_by);
    }

    write_back_bodies(&bodies, &touched_by);
    dispatch_contacts(world, contact_delegate, current_pairs, &contact_events);
}

type Pair = (Id, Id);

impl SimBody {
    /// Moves on by one small step, before anything is in the way.
    fn advance(&mut self, step: f64) {
        if !self.dynamic || self.resting {
            return;
        }
        if !self.pinned {
            let kept = 1.0 / (1.0 + step * self.linear_damping);
            self.velocity_x = (self.velocity_x + self.pull.x * step) * kept;
            self.velocity_y = (self.velocity_y + self.pull.y * step) * kept;
            self.world_x += self.velocity_x * step;
            self.world_y += self.velocity_y * step;
        }
        if self.allows_rotation {
            let kept = 1.0 / (1.0 + step * self.angular_damping);
            self.angular_velocity = (self.angular_velocity + self.twist * step) * kept;
            self.rotation += self.angular_velocity * step;
        }
    }
}

/// Pushes bodies that overlap apart, and notes who touched whom.
fn collide(
    bodies: &mut [SimBody],
    current_pairs: &mut HashSet<Pair>,
    contact_events: &mut HashMap<Pair, PhysicsContactState>,
    touched_by: &mut HashMap<Id, Vec<Id>>,
) {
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
            note_touch(touched_by, first.body, second.body);
            note_touch(touched_by, second.body, first.body);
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
}

fn note_touch(touched_by: &mut HashMap<Id, Vec<Id>>, body: Id, other: Id) {
    let others = touched_by.entry(body).or_default();
    if !others.contains(&other) {
        others.push(other);
    }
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

fn collect_scene_bodies(scene: Id, gravity: Vector) -> Vec<SimBody> {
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
        let mut pull = Vector::default();
        if state.mass > 0.0 {
            pull = Vector {
                x: state.force.x / state.mass,
                y: state.force.y / state.mass,
            };
        }
        if state.affected_by_gravity {
            pull.x += gravity.x * PIXELS_PER_METER;
            pull.y += gravity.y * PIXELS_PER_METER;
        }
        let twist = state.spin_from(state.torque);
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
            world_x: transform.tx,
            world_y: transform.ty,
            rotation,
            start_rotation: rotation,
            velocity_x: state.velocity.x,
            velocity_y: state.velocity.y,
            angular_velocity: state.angular_velocity,
            inverse_mass,
            rolls: match state.shape {
                BodyShape::Circle { .. } => state.inverse_inertia(),
                _ => 0.0,
            },
            pull,
            twist,
            linear_damping: state.linear_damping,
            angular_damping: state.angular_damping,
            resting: state.resting,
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
                // A body that turned gives an angle within half a turn either way, as Apple's does.
                let turned = simulated.rotation - simulated.start_rotation;
                if simulated.allows_rotation && turned != 0.0 {
                    let angle = node_state.z_rotation + turned;
                    node_state.z_rotation = angle - TAU * (angle / TAU).round();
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
    let restitution = first.restitution.max(second.restitution);
    let impulse_scalar = -(1.0 + restitution) * normal_velocity / inverse_mass_sum;
    let impulse_x = impulse_scalar * hit.normal_x;
    let impulse_y = impulse_scalar * hit.normal_y;
    first.velocity_x -= impulse_x * first_inverse_mass;
    first.velocity_y -= impulse_y * first_inverse_mass;
    second.velocity_x += impulse_x * second_inverse_mass;
    second.velocity_y += impulse_y * second_inverse_mass;

    let friction = (first.friction * second.friction).sqrt();
    rub(
        first,
        second,
        hit,
        impulse_scalar * friction,
        (first_pushed, second_pushed),
    );
    impulse_scalar.abs()
}

/// Slows two touching bodies sideways, at most by `limit`, and sets round ones rolling.
fn rub(first: &mut SimBody, second: &mut SimBody, hit: &CollisionHit, limit: f64, pushed: (bool, bool)) {
    // Along the surface, a quarter turn from the way the bodies press.
    let (along_x, along_y) = (-hit.normal_y, hit.normal_x);
    // How far the push goes past the middle: what it turns the body by.
    let arm = |body: &SimBody| {
        (hit.contact_point.x - body.world_x) * along_y - (hit.contact_point.y - body.world_y) * along_x
    };
    let (first_arm, second_arm) = (arm(first), arm(second));
    let sliding = |body: &SimBody, arm: f64| {
        let turning = if body.rolls > 0.0 {
            body.angular_velocity * arm
        } else {
            0.0
        };
        body.velocity_x * along_x + body.velocity_y * along_y + turning
    };
    let slide = sliding(second, second_arm) - sliding(first, first_arm);
    let ease = |body: &SimBody, arm: f64, pushed: bool| match pushed {
        true => body.inverse_mass + arm * arm * body.rolls,
        false => 0.0,
    };
    let give = ease(first, first_arm, pushed.0) + ease(second, second_arm, pushed.1);
    if give <= 0.0 {
        return;
    }
    let impulse = bounded(-slide / give, -limit, limit);
    for (body, arm, pushed, way) in [
        (first, first_arm, pushed.0, -impulse),
        (second, second_arm, pushed.1, impulse),
    ] {
        if pushed {
            body.velocity_x += along_x * way * body.inverse_mass;
            body.velocity_y += along_y * way * body.inverse_mass;
            body.angular_velocity += arm * way * body.rolls;
        }
    }
}

fn ordered_pair(first: Id, second: Id) -> (Id, Id) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}
