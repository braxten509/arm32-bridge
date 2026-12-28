//! Moves the nodes of a scene by its physics world, and tells the contact delegate what touched.
//!
//! Used by `view` (to step `SKPhysicsWorld` every frame). Uses `super::rigid_bodies` for the physics
//! itself, `super::{node_query, physics, physics_joints, physics_world, state}`,
//! `crate::apple::graphics::geometry`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the frame's length and small steps, `step_world`, reading the scene's
//! bodies, writing them back, and the calls to the contact delegate.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::Mutex;

use super::node_query::world_transform;
use super::physics::{PhysicsBodyState, BODIES, PIXELS_PER_METER};
use super::physics_fields::{fields_of, Field, Pulled};
use super::physics_joints::{joints_between, note_reactions};
use super::physics_shapes::metres;
use super::physics_world::{make_contact, PhysicsContactState, WORLDS};
use super::rigid_bodies::bodies::{Body, Masks};
use super::rigid_bodies::shapes::Extent;
use super::rigid_bodies::solver::{step, Memory, Touching};
use super::rigid_bodies::vectors::{cross, length, vector, Place, Turn};
use super::state::{ACTIVE_CONTACT_TRACKER, NODES};
use super::Vector;
use crate::apple::graphics::geometry::{self, Point, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The longest frame that physics follows; a longer one slows it down.
const MAX_FRAME_SECONDS: f64 = 1.0;
/// How much of a step a frame may lack and still get it.
const STEP_SLACK: f64 = 1e-3;
/// How many small steps Apple takes in a second.
const STEPS_PER_SECOND: f64 = 120.0;
/// A node this much (in metres, or in turns) from where physics left it was moved by the game.
const MOVED: f64 = 1e-6;

/// What each world keeps between frames, with its leftover sub-step time and the gravity it had.
static MEMORIES: Mutex<Option<HashMap<Id, (Memory, f64, Vector)>>> = Mutex::new(None);
/// Current elapsed simulation time per world, kept readable while a step is running.
static STEP_TIMES: Mutex<Option<HashMap<Id, f64>>> = Mutex::new(None);

type Pair = (Id, Id);

/// Returns the elapsed physics simulation time for `world`, in seconds.
pub(super) fn world_time(world: Id) -> f64 {
    STEP_TIMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&world))
        .copied()
        .unwrap_or(0.0)
}

/// Forgets a world that is gone.
pub(super) fn forget_world(world: Id) {
    if let Some(map) = MEMORIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&world);
    }
    if let Some(map) = STEP_TIMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&world);
    }
}

/// Moves `world` on by `delta_time` seconds and tells its delegate what began and ended to touch.
pub(super) fn step_world(world: Id, delta_time: f64) {
    if world == 0 || delta_time.is_nan() || delta_time <= 0.0 {
        return;
    }
    let Some((scene, gravity, speed, contact_delegate, joints)) = WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&world))
        .map(|state| {
            (
                state.scene,
                state.gravity,
                state.speed,
                state.contact_delegate,
                state.joints.clone(),
            )
        })
    else {
        return;
    };
    let whole = (delta_time * speed).clamp(0.0, MAX_FRAME_SECONDS);
    if whole.is_nan() || whole <= 0.0 || scene == 0 {
        return;
    }
    let small = 1.0 / STEPS_PER_SECOND;
    let (mut memory, leftover, old_gravity) = MEMORIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .remove(&world)
        .unwrap_or_default();
    let total = leftover + whole;
    // Frame times are rounded, so a step that is all but complete counts.
    let steps = (total / small + STEP_SLACK).floor() as usize;
    let next_leftover = total - steps as f64 * small;

    let nodes = nodes_with_bodies(scene);
    let fields = fields_of(scene);
    let (mut bodies, felt) = bodies_of(&nodes, gravity, !fields.is_empty());
    if gravity != old_gravity {
        bodies.iter_mut().for_each(Body::wake);
    }
    let mut joints = joints_between(&joints, &bodies);
    let mut touches: HashMap<Pair, PhysicsContactState> = HashMap::new();
    let mut touched_by: HashMap<Id, Vec<Id>> = HashMap::new();
    for _ in 0..steps {
        memory.time += small;
        STEP_TIMES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(world, memory.time);
        for felt in &felt {
            felt.feel(&mut bodies[felt.index], &fields, small, memory.time);
        }
        for touching in step(&mut bodies, &mut joints, &mut memory, small) {
            note_touch(&bodies, &touching, &mut touches, &mut touched_by);
        }
    }
    if steps > 0 {
        note_reactions(&joints, &bodies, small);
        write_back(&nodes, &bodies, &touched_by);
    }
    MEMORIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(world, (memory, next_leftover, gravity));
    if steps > 0 {
        dispatch_contacts(world, contact_delegate, &touches);
    }
}

/// Every node of the scene that has a body, with it.
pub(super) fn nodes_with_bodies(scene: Id) -> Vec<(Id, Id)> {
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
        stack.extend(&state.children);
    }
    found
}

/// Where a node is in its scene, in metres, and its angle.
pub(super) fn place_of(node: Id) -> (Place, f64) {
    let transform = world_transform(node);
    let angle = angle_of(node, transform);
    let place = Place {
        turn: Turn::by(angle),
        origin: metres(transform.tx, transform.ty),
    };
    (place, angle)
}

/// How far a node is turned in its scene. One mirrored left to right isn't turned by that.
fn angle_of(node: Id, transform: Transform) -> f64 {
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut mirrored = false;
    let mut current = node;
    while let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) {
        mirrored ^= state.x_scale < 0.0;
        current = state.parent;
    }
    if mirrored {
        (-transform.b).atan2(-transform.a)
    } else {
        transform.b.atan2(transform.a)
    }
}

/// The bodies, and what the fields have to know of them if there are any.
fn bodies_of(nodes: &[(Id, Id)], gravity: Vector, any_fields: bool) -> (Vec<Body>, Vec<Felt>) {
    let mut found = Vec::with_capacity(nodes.len());
    let mut felt = Vec::new();
    for &(node, key) in nodes {
        let (place, angle) = place_of(node);
        let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&key)) {
            let body = body_of(key, state, place, angle, gravity);
            if any_fields && body.inverse_mass > 0.0 {
                felt.push(Felt::new(found.len(), &body, state, gravity));
            }
            found.push(body);
        }
    }
    (found, felt)
}

/// The body as the physics has it; the forces on it are used up.
fn body_of(key: Id, state: &mut PhysicsBodyState, place: Place, angle: f64, gravity: Vector) -> Body {
    let moves = state.dynamic && !state.is_edge;
    state.said_to_rest = false;
    // A pinned body turns about its node's place, others about their middle.
    let own_middle = if state.pinned {
        Vector::default()
    } else {
        state.shape.weight.middle
    };
    let free = moves && !state.pinned && state.mass > 0.0;
    let inverse_mass = if free { 1.0 / state.mass } else { 0.0 };
    let inverse_inertia = state.inverse_inertia();
    let (force, twist) = (
        std::mem::take(&mut state.force) * (1.0 / PIXELS_PER_METER),
        std::mem::take(&mut state.torque),
    );
    let gravity = if state.affected_by_gravity {
        gravity
    } else {
        Vector::default()
    };
    let hanging = if state.pinned {
        cross(place.turn.apply(state.shape.weight.middle), gravity * state.mass)
    } else {
        0.0
    };
    let was_moved = state.last_place.is_some_and(|(last, last_angle)| {
        length(place.origin - last) > MOVED || ((angle - last_angle) / 2.0).sin().abs() > MOVED
    });
    let pull = if free {
        force * inverse_mass + gravity
    } else {
        Vector::default()
    };
    Body {
        key,
        pieces: state.shape.pieces.clone(),
        masks: Masks {
            category: state.category_bit_mask,
            collides: state.collision_bit_mask,
            hears: state.contact_test_bit_mask,
        },
        own_middle,
        middle: place.apply(own_middle),
        angle,
        // What nothing can push doesn't move either.
        velocity: if inverse_mass > 0.0 {
            state.velocity * (1.0 / PIXELS_PER_METER)
        } else {
            Vector::default()
        },
        spin: if inverse_inertia > 0.0 {
            state.angular_velocity
        } else {
            0.0
        },
        moves,
        inverse_mass,
        inverse_inertia,
        pull,
        twist: (twist + hanging) * inverse_inertia,
        linear_damping: state.linear_damping,
        angular_damping: state.angular_damping,
        friction: state.friction,
        bounce: state.restitution,
        precise: state.precise_collision,
        resting: state.resting,
        calm_for: state.calm_for,
        was_moved,
        touched: std::mem::take(&mut state.leaned_on),
        place,
        corners: Vec::new(),
        extents: Vec::new(),
        extent: Extent::NOTHING,
    }
}

/// A body that the scene's fields may pull at.
struct Felt {
    index: usize,
    mass: f64,
    charge: f64,
    mask: u32,
    /// What gravity and forces do to it, and the forces alone.
    pull: Vector,
    forced: Vector,
}

impl Felt {
    fn new(index: usize, body: &Body, state: &PhysicsBodyState, gravity: Vector) -> Felt {
        let gravity = match state.affected_by_gravity {
            true => gravity,
            false => Vector::default(),
        };
        Felt {
            index,
            mass: state.mass,
            charge: state.charge,
            mask: state.field_bit_mask,
            pull: body.pull,
            forced: body.pull - gravity,
        }
    }

    /// Sets the body's pull for a small step; an exclusive field does it alone, without gravity.
    fn feel(&self, body: &mut Body, fields: &[Field], seconds: f64, time: f64) {
        let at = body.middle * PIXELS_PER_METER;
        let pulled = Pulled {
            at: body.middle,
            velocity: body.velocity,
            mass: self.mass,
            charge: self.charge,
            mask: self.mask,
            seconds,
        };
        body.pull = self.pull;
        for field in fields {
            let Some(pull) = field.pull(&pulled, Point { x: at.x, y: at.y }, time) else {
                continue;
            };
            if pull != Vector::default() {
                body.wake();
            }
            if field.exclusive {
                body.pull = pull + self.forced;
                return;
            }
            body.pull += pull;
        }
    }
}

fn note_touch(
    bodies: &[Body],
    touching: &Touching,
    touches: &mut HashMap<Pair, PhysicsContactState>,
    touched_by: &mut HashMap<Id, Vec<Id>>,
) {
    let (first, second) = (&bodies[touching.pair.0], &bodies[touching.pair.1]);
    for (body, other) in [(first.key, second.key), (second.key, first.key)] {
        let others = touched_by.entry(body).or_default();
        if !others.contains(&other) {
            others.push(other);
        }
    }
    if !touching.heard {
        return;
    }
    let at = touching.at * PIXELS_PER_METER;
    let swapped = first.key > second.key;
    let pair = if swapped {
        (second.key, first.key)
    } else {
        (first.key, second.key)
    };
    let normal = if swapped { -touching.normal } else { touching.normal };
    let state = PhysicsContactState {
        body_first: pair.0,
        body_second: pair.1,
        contact_point: Point { x: at.x, y: at.y },
        contact_normal: normal,
        collision_impulse: touching.strength * PIXELS_PER_METER,
    };
    // The hardest hit of the frame's small steps is the one told.
    let known = touches.entry(pair).or_insert(state);
    if state.collision_impulse > known.collision_impulse {
        *known = state;
    }
}

fn write_back(nodes: &[(Id, Id)], bodies: &[Body], touched_by: &HashMap<Id, Vec<Id>>) {
    let node_of: HashMap<Id, Id> = nodes.iter().map(|&(node, body)| (body, node)).collect();
    for body in bodies {
        let node = node_of.get(&body.key).copied().unwrap_or(0);
        // One that came to rest in this very frame moved before.
        let rested = BODIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|map| map.get(&body.key))
            .is_some_and(|state| state.resting);
        if body.is_awake() || body.moves && !rested {
            move_node(node, body);
        }
        let (place, angle) = place_of(node);
        let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body.key)) else {
            continue;
        };
        if body.moves {
            let velocity = body.velocity * PIXELS_PER_METER;
            state.velocity = vector(velocity.x, velocity.y);
            state.angular_velocity = body.spin;
            state.resting = body.resting;
            state.calm_for = body.calm_for;
        }
        state.leaned_on = body.touched.clone();
        state.last_place = Some((place.origin, angle));
        state.contacted_bodies = touched_by.get(&body.key).cloned().unwrap_or_default();
    }
}

/// Puts the node where its body went, and turns it as far as the body turned.
fn move_node(node: Id, body: &Body) {
    let parent = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node))
        .map_or(0, |state| state.parent);
    let above = world_transform(parent);
    let to_parent = geometry::invert(above).unwrap_or(IDENTITY);
    let before = angle_of(node, world_transform(node));
    let at = body.place.origin * PIXELS_PER_METER;
    let (x, y) = geometry::apply(to_parent, at.x, at.y);
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) else {
        return;
    };
    if body.inverse_mass > 0.0 {
        state.position = Point { x, y };
    }
    // Adding the change keeps parent rotation and mirrored scales out of the node.
    // A body that turned gives an angle within half a turn either way, as Apple's does.
    // In a mirrored parent it turns the other way round.
    let mirrored = above.a * above.d - above.b * above.c < 0.0;
    let turned = (body.angle - before) * if mirrored { -1.0 } else { 1.0 };
    if body.inverse_inertia > 0.0 && turned != 0.0 {
        let angle = state.z_rotation + turned;
        state.z_rotation = angle - TAU * (angle / TAU).round();
    }
}

fn dispatch_contacts(world: Id, contact_delegate: Id, touches: &HashMap<Pair, PhysicsContactState>) {
    let (mut began, mut ended) = {
        let mut tracker = ACTIVE_CONTACT_TRACKER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = tracker.get_or_insert_with(HashMap::new).entry(world).or_default();
        let current: HashSet<Pair> = touches.keys().copied().collect();
        let began: Vec<Pair> = current.difference(previous).copied().collect();
        let ended: Vec<Pair> = previous.difference(&current).copied().collect();
        *previous = current;
        (began, ended)
    };
    // In the same order every time.
    began.sort_unstable();
    ended.sort_unstable();
    if contact_delegate == 0 {
        return;
    }
    // The game may take a body away in one of these calls: it lives on until the last.
    let told: Vec<Id> = began.iter().chain(&ended).flat_map(|pair| [pair.0, pair.1]).collect();
    told.iter().for_each(|&body| counted::keep(body));
    if runtime::responds(contact_delegate, "didBeginContact:") {
        for pair in began {
            let contact = make_contact(touches[&pair]);
            runtime::send(contact_delegate, "didBeginContact:", &[contact]);
            counted::release(contact);
        }
    }
    if runtime::responds(contact_delegate, "didEndContact:") {
        for (first_body, second_body) in ended {
            let contact = make_contact(PhysicsContactState {
                body_first: first_body,
                body_second: second_body,
                contact_point: Point::default(),
                contact_normal: Vector::default(),
                collision_impulse: 0.0,
            });
            runtime::send(contact_delegate, "didEndContact:", &[contact]);
            counted::release(contact);
        }
    }
    told.into_iter().for_each(counted::release);
}
