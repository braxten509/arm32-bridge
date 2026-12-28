//! Moves the bodies of an `SCNPhysicsWorld` on: from nodes to solid bodies, a few steps, and back to nodes.
//!
//! Used by `super::physics_world`, once a frame. Uses `super::{body_shapes, force_fields, joints, node, physics,
//! vehicles}` and `super::solid_bodies`, which knows how things fall and bump.
//!
//! Between frames each body is remembered with more digits than a node has, unless someone moved its node meanwhile.
//!
//! Main parts, in order: what is remembered, `run`, taking bodies in, and handing them back.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use super::body_shapes::{narrow, place_and_scale, shape_of_body, turn_of, wide};
use super::force_fields::{pull_of_fields, Field, Pulled};
use super::joints::{self, Jointed};
use super::math::{
    matrix4_decompose, matrix4_invert, matrix4_transform_point, ScnMatrix4, ScnVector3, ScnVector4, VECTOR3_ZERO,
};
use super::newer_values::{factors, inertia_given, mass_offset_of};
use super::node::{node_set_orientation, node_set_position, node_state_snapshot, node_world_matrix, NodeState};
use super::physics::{body_snapshot, with_body_mut, BodyState, BODY_DYNAMIC, BODY_KINEMATIC};
use super::solid_bodies::{step, Body, Memory, Pairing, Place, Turn, Vector};
use super::vehicles;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// A body as it was after the last frame.
struct Kept {
    matrix: ScnMatrix4,
    /// Its middle of mass.
    place: Place,
    velocity: ScnVector3,
    spin: ScnVector4,
    quiet: f64,
    /// What pulled at it, and what the game was told about its rest.
    pull: Vector,
    rests: bool,
}

/// What a world remembers between frames.
#[derive(Default)]
struct Running {
    memory: Memory,
    kept: HashMap<Id, Kept>,
    joints: HashMap<Id, Jointed>,
    elapsed: f64,
}

static RUNNING: Mutex<Option<HashMap<Id, Running>>> = Mutex::new(None);
/// Elapsed simulation time per world, kept readable while a step is running.
static STEP_TIMES: Mutex<Option<HashMap<Id, f64>>> = Mutex::new(None);

fn running() -> MutexGuard<'static, Option<HashMap<Id, Running>>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns the elapsed physics simulation time for `world`, in seconds.
pub(super) fn world_time(world: Id) -> f64 {
    STEP_TIMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&world))
        .copied()
        .unwrap_or(0.0)
}

pub(super) fn forget(world: Id) {
    if let Some(running) = running().as_mut() {
        running.remove(&world);
    }
    if let Some(table) = STEP_TIMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&world);
    }
}

/// Two nodes whose bodies touched, first and second as they come in the scene.
#[derive(Clone, Copy)]
pub(super) struct Bump {
    pub(super) nodes: (Id, Id),
    pub(super) at: ScnVector3,
    pub(super) normal: ScnVector3,
    pub(super) push: f64,
    pub(super) depth: f64,
}

/// What acts on all bodies of a world.
pub(super) struct Around<'a> {
    pub(super) gravity: ScnVector3,
    pub(super) fields: &'a [Field],
    pub(super) behaviors: &'a [Id],
    /// The longest one step may be.
    pub(super) longest: f64,
}

/// Moves the bodies on by `seconds`. Gives, for each step, the touches someone asked to hear of.
pub(super) fn run(world: Id, nodes: &[(Id, Id)], around: &Around, seconds: f64) -> Vec<Vec<Bump>> {
    // Out of the table meanwhile, since reading a game's objects may lead anywhere.
    let mut own = running()
        .get_or_insert_with(HashMap::new)
        .remove(&world)
        .unwrap_or_default();
    own.memory.whole_step = around.longest;
    // Steps of the same length, so that a screen of any speed shows even motion.
    let steps = (seconds / around.longest.max(1e-4) - 0.01).ceil().clamp(1.0, 20.0);
    let step_seconds = seconds / steps;
    let first_time = own.elapsed + step_seconds;
    let states: Vec<BodyState> = nodes.iter().map(|&(_, body)| body_snapshot(body)).collect();
    let mut bodies = Vec::with_capacity(nodes.len());
    let mut base_pulls = Vec::with_capacity(nodes.len());
    for (&(node, body), state) in nodes.iter().zip(&states) {
        let (solid, base_pull) = taken_in((node, body), state, own.kept.get(&body), around, seconds, first_time);
        bodies.push(solid);
        base_pulls.push(base_pull);
    }
    let charges: Vec<f64> = if around.fields.is_empty() {
        Vec::new()
    } else {
        nodes
            .iter()
            .map(|&(_, body)| property_get(body, "charge").map_or(0.0, f64::from_bits))
            .collect()
    };
    let mut rides = vehicles::rides(around.behaviors, nodes);
    let mut links = joints::links(around.behaviors, nodes, &bodies, &mut own.joints);
    let linked: HashSet<(usize, usize)> = links
        .iter()
        .filter_map(|link| Some((link.first.min(link.second?), link.first.max(link.second?))))
        .collect();
    let asked = |one: &BodyState, other: &BodyState| one.contact_test_bit_mask & other.category_bit_mask != 0;
    let hits = |one: &BodyState, other: &BodyState| one.collision_bit_mask & other.category_bit_mask != 0;
    let is_heard = |first: usize, second: usize| {
        let (one, other) = (&states[first], &states[second]);
        asked(one, other) || asked(other, one)
    };
    let pairing = |first: usize, second: usize| {
        let (one, other) = (&states[first], &states[second]);
        // Each body says for itself whether the other can push it.
        let moved = [(one, other), (other, one)].map(|(body, by)| body.body_type == BODY_DYNAMIC && hits(body, by));
        if moved != [false; 2] && !linked.contains(&(first, second)) {
            Pairing::Bump(moved)
        } else if is_heard(first, second) {
            Pairing::Notice
        } else {
            Pairing::Ignore
        }
    };
    let bumps = (0..steps as usize)
        .map(|step_index| {
            own.elapsed += step_seconds;
            STEP_TIMES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(world, own.elapsed);
            if step_index > 0 && !around.fields.is_empty() {
                apply_step_fields(&mut bodies, &states, &base_pulls, &charges, around.fields, own.elapsed);
            }
            let carries = |car: usize, other: usize| hits(&states[car], &states[other]);
            vehicles::drive(&mut rides, &mut bodies, &carries, step_seconds);
            let meetings = step(&mut bodies, &mut links, &mut own.memory, step_seconds, &pairing);
            let heard = meetings
                .into_iter()
                .filter(|meeting| is_heard(meeting.first, meeting.second));
            heard
                .map(|meeting| Bump {
                    nodes: (nodes[meeting.first].0, nodes[meeting.second].0),
                    at: narrow(meeting.touch.at),
                    normal: narrow(meeting.touch.normal),
                    push: meeting.push,
                    depth: meeting.touch.depth.max(0.0),
                })
                .collect()
        })
        .collect();
    joints::remember(links, &mut own.joints);
    let mut kept = HashMap::with_capacity(nodes.len());
    for ((&(node, body), state), solid) in nodes.iter().zip(&states).zip(&bodies) {
        let before = own.kept.remove(&body);
        kept.insert(body, handed_back(node, body, state, solid, before));
    }
    vehicles::finish(rides);
    own.kept = kept;
    running().get_or_insert_with(HashMap::new).insert(world, own);
    bumps
}

// ----- Taking in -----

fn spin_of(angular: ScnVector4) -> Vector {
    let axis = Vector::new(f64::from(angular.x), f64::from(angular.y), f64::from(angular.z));
    axis.unit().unwrap_or_default() * f64::from(angular.w)
}

fn angular_of(spin: Vector) -> ScnVector4 {
    let axis = narrow(spin.unit().unwrap_or_default());
    ScnVector4 {
        x: axis.x,
        y: axis.y,
        z: axis.z,
        w: spin.length() as f32,
    }
}

fn real(object: Id, key: &'static str, usual: f64) -> f64 {
    property_get(object, key).map_or(usual, f64::from_bits)
}

/// Whether a body moves by itself. One that weighs nothing, or no number, can't.
pub(super) fn falls(state: &BodyState) -> bool {
    state.body_type == BODY_DYNAMIC && state.mass > 1e-12 && state.mass.is_finite()
}

fn apply_step_fields(
    bodies: &mut [Body],
    states: &[BodyState],
    base_pulls: &[Vector],
    charges: &[f64],
    fields: &[Field],
    time: f64,
) {
    for (((solid, state), &base_pull), &charge) in bodies.iter_mut().zip(states).zip(base_pulls).zip(charges) {
        if solid.ease <= 0.0 {
            continue;
        }
        let pulled = Pulled {
            velocity: narrow(solid.speed),
            mass: state.mass,
            charge,
            category: state.category_bit_mask,
        };
        let extra = wide(pull_of_fields(fields, &pulled, narrow(solid.place.at), time));
        let combined = base_pull + extra;
        solid.pull = if combined.is_finite() {
            combined
        } else {
            Vector::default()
        };
        if extra != Vector::default() {
            solid.quiet = 0.0;
        }
    }
}

fn taken_in(
    (node, body): (Id, Id),
    state: &BodyState,
    kept: Option<&Kept>,
    around: &Around,
    seconds: f64,
    first_time: f64,
) -> (Body, Vector) {
    let matrix = node_world_matrix(node);
    let offset = mass_offset_of(body);
    let stays = kept.filter(|kept| kept.matrix.values == matrix.values);
    let place = stays.map_or_else(
        || {
            let (place, _) = place_and_scale(matrix);
            Place {
                at: place.out(wide(offset)),
                ..place
            }
        },
        |kept| kept.place,
    );
    let is_falling = falls(state);
    let shape = shape_of_body(node, body, state.shape, is_falling, offset);
    let mut solid = Body {
        name: body as u64,
        place,
        speed: Vector::default(),
        spin: Vector::default(),
        ease: 0.0,
        turn_ease: Vector::default(),
        pull: Vector::default(),
        twist: Vector::default(),
        friction: state.friction,
        rolling: real(body, "rollingFriction", 0.0),
        bounce: state.restitution,
        damping: state.damping,
        spin_damping: state.angular_damping,
        move_parts: Vector::new(1.0, 1.0, 1.0),
        spin_parts: Vector::new(1.0, 1.0, 1.0),
        rest_below: None,
        // Something still that was put elsewhere wakes what lies on it.
        quiet: if stays.is_some() { 1.0 } else { 0.0 },
        shape,
    };
    let mut base_pull = Vector::default();
    if is_falling {
        let same = stays.filter(|kept| {
            let is_pushed = state.accumulated_force != VECTOR3_ZERO
                || state.accumulated_torque != VECTOR3_ZERO
                || state.torque_impulse != VECTOR3_ZERO
                || !state.pushes_at.is_empty();
            kept.velocity == state.velocity && kept.spin == state.angular_velocity && !is_pushed
        });
        solid.quiet = same.map_or(0.0, |kept| kept.quiet);
        let scale = place_and_scale(matrix).1;
        base_pull = push(&mut solid, body, state, around, scale, first_time);
        // Other weights and fields wake a body.
        if kept.is_none_or(|kept| kept.pull != solid.pull) {
            solid.quiet = 0.0;
        }
        // The game may have said itself whether it rests.
        if kept.is_some_and(|kept| kept.rests != state.is_resting) {
            solid.rest(state.is_resting);
        }
    } else if state.body_type == BODY_KINEMATIC && stays.is_none() {
        // It goes from where it was to where the game put it, taking along what it hits.
        if let Some(kept) = kept {
            solid.speed = (place.at - kept.place.at) * (1.0 / seconds);
            solid.spin = place.turn.after(kept.place.turn.back()).spin() * (1.0 / seconds);
            solid.place = kept.place;
        }
    }
    (solid, base_pull)
}

/// Gives a body that falls its weight, its speed and everything that pulls at it.
fn push(solid: &mut Body, body: Id, state: &BodyState, around: &Around, scale: Vector, time: f64) -> Vector {
    let ease = 1.0 / state.mass;
    let inertia = match inertia_given(body) {
        Some(given) => wide(given),
        None => solid.shape.inertia() * state.mass,
    };
    let easy = |hard: f64| if hard > 0.0 { 1.0 / hard } else { 0.0 };
    solid.ease = ease;
    solid.turn_ease = Vector::new(easy(inertia.x), easy(inertia.y), easy(inertia.z));
    let turned_by = |twist: Vector| {
        let own = solid.place.turn.back().of(twist).by_parts(solid.turn_ease);
        solid.place.turn.of(own)
    };
    let mut force = wide(state.accumulated_force);
    let mut torque = wide(state.accumulated_torque);
    let mut turned = wide(state.torque_impulse);
    for push in &state.pushes_at {
        let arm = solid
            .place
            .turn
            .of(wide(push.at).by_parts(scale) - wide(mass_offset_of(body)));
        let twist = arm.cross(wide(push.force));
        if push.at_once {
            // The speed itself was changed when the game pushed.
            turned += twist;
        } else {
            force += wide(push.force);
            torque += twist;
        }
    }
    let mut base_pull = force * ease;
    if state.affected_by_gravity {
        base_pull += wide(around.gravity);
    }
    let mut pull = base_pull;
    if !around.fields.is_empty() {
        let pulled = Pulled {
            velocity: state.velocity,
            mass: state.mass,
            charge: property_get(body, "charge").map_or(0.0, f64::from_bits),
            category: state.category_bit_mask,
        };
        pull += wide(pull_of_fields(around.fields, &pulled, narrow(solid.place.at), time));
    }
    let [move_parts, spin_parts] = factors(body).map(wide);
    let spin = spin_of(state.angular_velocity) + turned_by(turned);
    let twist = turned_by(torque);
    // What is no number would never go away again.
    let sound = |vector: Vector| if vector.is_finite() { vector } else { Vector::default() };
    // The factors slow what pushes the body, not the speed a game gives it.
    (solid.speed, solid.spin) = (sound(wide(state.velocity)), sound(spin));
    (solid.pull, solid.twist) = (sound(pull), sound(twist));
    (solid.move_parts, solid.spin_parts) = (move_parts, spin_parts);
    let may_rest = property_get(body, "allowsResting") != Some(0);
    solid.rest_below = may_rest.then(|| {
        (
            real(body, "linearRestingThreshold", 0.1),
            real(body, "angularRestingThreshold", 0.1),
        )
    });
    base_pull
}

// ----- Handing back -----

fn handed_back(node: Id, body: Id, state: &BodyState, solid: &Body, before: Option<Kept>) -> Kept {
    if solid.ease <= 0.0 {
        let matrix = node_world_matrix(node);
        let (place, _) = place_and_scale(matrix);
        return Kept {
            matrix,
            place: Place {
                at: place.out(wide(mass_offset_of(body))),
                ..place
            },
            velocity: state.velocity,
            spin: state.angular_velocity,
            quiet: 0.0,
            pull: Vector::default(),
            rests: state.is_resting,
        };
    }
    let (velocity, spin) = (narrow(solid.speed), angular_of(solid.spin));
    with_body_mut(body, |state| {
        (state.velocity, state.angular_velocity) = (velocity, spin);
        (state.accumulated_force, state.accumulated_torque) = (VECTOR3_ZERO, VECTOR3_ZERO);
        state.torque_impulse = VECTOR3_ZERO;
        state.pushes_at.clear();
        state.is_resting = solid.is_resting();
    });
    let unmoved = before.filter(|before| before.place == solid.place);
    let matrix = match unmoved {
        Some(before) => before.matrix,
        None => {
            let at = solid.place.at - solid.place.turn.of(wide(mass_offset_of(body)));
            put_node(node, at, solid.place.turn);
            node_world_matrix(node)
        }
    };
    Kept {
        matrix,
        place: solid.place,
        velocity,
        spin,
        quiet: solid.quiet,
        pull: solid.pull,
        rests: solid.is_resting(),
    }
}

/// Puts a node where its geometry has its middle at `at` and is turned by `turn`, whatever it hangs on.
fn put_node(node: Id, at: Vector, turn: Turn) {
    let NodeState {
        parent, pivot, scale, ..
    } = node_state_snapshot(node);
    let is_plain = pivot.values == super::math::MATRIX4_IDENTITY.values;
    let mut own = turn;
    let mut at = narrow(at);
    if parent != 0 {
        let outer = node_world_matrix(parent);
        let (_, outer_turn, _) = matrix4_decompose(outer);
        own = turn_of(outer_turn).back().after(own);
        at = matrix4_transform_point(matrix4_invert(outer), at);
    }
    if !is_plain {
        // The geometry sits beside the node's own place, by the pivot turned back.
        let (_, pivot_turn, _) = matrix4_decompose(pivot);
        own = own.after(turn_of(pivot_turn));
        let beside = matrix4_transform_point(matrix4_invert(pivot), VECTOR3_ZERO);
        at = narrow(wide(at) - own.of(wide(beside).by_parts(wide(scale))));
    }
    node_set_position(node, at);
    node_set_orientation(
        node,
        ScnVector4 {
            x: own.way.x as f32,
            y: own.way.y as f32,
            z: own.way.z as f32,
            w: own.w as f32,
        },
    );
}
