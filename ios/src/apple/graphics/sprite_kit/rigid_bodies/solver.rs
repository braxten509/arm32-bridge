//! One small step of a physics world: finds what touches, makes the speeds fit, and moves the bodies.
//!
//! Used by `sprite_kit::physics_engine`. Uses `super::{bodies, contacts, joints, pressing, sweeps}`.
//!
//! Main parts, in order: `Touching`, `Memory` (kept between steps), `step`, finding pairs, waking and
//! resting bodies that hang together, and moving.

use std::collections::{HashMap, HashSet};

use super::bodies::{Body, Weights};
use super::contacts::{is_swapped, touch, Placed};
use super::joints::{Held, Joint};
use super::pressing::{Contact, Pushes};
use super::shapes::SKIN;
use super::sweeps::{free_share, may_skip};
use super::vectors::{direction, length};
use crate::apple::graphics::sprite_kit::Vector;

/// How often the pushes and the places are gone over in a step.
const SPEED_ROUNDS: usize = 8;
const PLACE_ROUNDS: usize = 3;
/// The furthest a body moves and turns in a step.
const MOST_MOVED: f64 = 2.0;
const MOST_TURNED: f64 = std::f64::consts::FRAC_PI_2;
/// Bodies that hang together rest once all have been calm for this long.
const CALM_SECONDS: f64 = 0.5;

/// Two bodies that touch: where, the direction from the first to the second, and how hard.
#[derive(Clone, Copy, Debug)]
pub struct Touching {
    /// Their places in the list.
    pub pair: (usize, usize),
    pub at: Vector,
    pub normal: Vector,
    pub strength: f64,
    /// One of them asked to hear of it, and one can push the other.
    pub heard: bool,
    pub pushed: bool,
}

/// The two bodies' keys and the numbers of their pieces.
type PieceKey = (usize, usize, usize, usize);

/// What a world keeps from step to step.
#[derive(Default)]
pub struct Memory {
    pushes: HashMap<PieceKey, Vec<Pushes>>,
    pub joints: HashMap<usize, Held>,
    /// How long the world has gone on, in seconds.
    pub time: f64,
    /// Set while everything rests: nothing can change until this does.
    calm: Option<Calm>,
}

/// A world at rest: what it consists of, and what touches in it.
struct Calm {
    bodies: Vec<(usize, u32, u32, u32)>,
    joints: Vec<usize>,
    touching: Vec<Touching>,
}

impl Calm {
    fn of(bodies: &[Body], joints: &[Joint], touching: Vec<Touching>) -> Calm {
        Calm {
            bodies: bodies
                .iter()
                .map(|body| (body.key, body.masks.category, body.masks.collides, body.masks.hears))
                .collect(),
            joints: joints.iter().map(|joint| joint.key).collect(),
            touching,
        }
    }

    /// Whether these are still the same bodies and joints.
    fn is_of(&self, bodies: &[Body], joints: &[Joint]) -> bool {
        self.bodies.len() == bodies.len()
            && self.joints.len() == joints.len()
            && self.joints.iter().zip(joints).all(|(key, joint)| *key == joint.key)
            && self
                .bodies
                .iter()
                .zip(bodies)
                .all(|(known, body)| *known == (body.key, body.masks.category, body.masks.collides, body.masks.hears))
    }
}

/// Moves the world on by `step` seconds.
pub fn step(bodies: &mut [Body], joints: &mut [Joint], memory: &mut Memory, step: f64) -> Vec<Touching> {
    for joint in joints.iter_mut() {
        joint.held = memory.joints.get(&joint.key).copied().unwrap_or_default();
        joint.forget_unused();
    }
    let still = bodies.iter().all(|body| !body.is_awake() && !body.was_moved);
    if let Some(calm) = memory.calm.as_ref().filter(|calm| still && calm.is_of(bodies, joints)) {
        return calm.touching.clone();
    }
    memory.calm = None;
    for body in bodies.iter_mut() {
        body.spread();
    }
    let ordered = |(one, other): (usize, usize)| (one.min(other), one.max(other));
    let joined: HashSet<(usize, usize)> = joints.iter().map(|joint| ordered(joint.pair)).collect();
    let mut touching = Vec::new();
    let mut pressing = Vec::new();
    for pair in near_pairs(bodies) {
        if !joined.contains(&ordered(pair)) {
            find_touches(bodies, pair, &mut touching, &mut pressing);
        }
    }
    wake(bodies, &touching, joints);
    for body in bodies.iter_mut().filter(|body| body.is_awake()) {
        body.speed_up(step);
    }
    let mut contacts: Vec<Contact> = pressing
        .into_iter()
        .filter(|found: &Found| bodies[found.pair.0].is_awake() || bodies[found.pair.1].is_awake())
        .map(|found| {
            let before = memory.pushes.get(&found.key).map_or(&[][..], Vec::as_slice);
            Contact::new(bodies, found.pair, found.pieces, found.manifold, found.weights, before)
        })
        .collect();
    let mut moving: Vec<&mut Joint> = joints
        .iter_mut()
        .filter(|joint| bodies[joint.pair.0].is_awake() || bodies[joint.pair.1].is_awake())
        .collect();
    for joint in &mut moving {
        joint.start(bodies);
    }
    for contact in &contacts {
        contact.start(bodies);
    }
    for _ in 0..SPEED_ROUNDS {
        for joint in &mut moving {
            joint.solve_speeds(bodies, step);
        }
        for contact in &mut contacts {
            contact.solve_speeds(bodies);
        }
    }
    remember(bodies, &contacts, &moving, memory, &mut touching);
    move_all(bodies, &joined, step);
    for _ in 0..PLACE_ROUNDS {
        for contact in &contacts {
            contact.solve_places(bodies);
        }
        if moving.iter().filter(|joint| !joint.solve_places(bodies)).count() == 0 && contacts.is_empty() {
            break;
        }
    }
    rest(bodies, &touching, joints, step);
    let kept: HashSet<usize> = joints.iter().map(|joint| joint.key).collect();
    memory.joints.retain(|key, _| kept.contains(key));
    if bodies.iter().all(|body| !body.is_awake()) {
        memory.calm = Some(Calm::of(bodies, joints, touching.clone()));
    }
    touching
}

/// Two pieces that press on each other, before the speeds are known.
struct Found {
    pair: (usize, usize),
    pieces: (usize, usize),
    key: PieceKey,
    manifold: super::contacts::Manifold,
    weights: Weights,
}

/// The pairs whose boxes meet and at least one of which moves.
fn near_pairs(bodies: &[Body]) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|&one, &other| bodies[one].extent.low.x.total_cmp(&bodies[other].extent.low.x));
    let mut open: Vec<usize> = Vec::new();
    let mut pairs = Vec::new();
    for index in order {
        let extent = bodies[index].extent;
        open.retain(|&other| bodies[other].extent.high.x >= extent.low.x);
        for &other in &open {
            if (bodies[index].moves || bodies[other].moves) && extent.meets(&bodies[other].extent) {
                pairs.push((index.min(other), index.max(other)));
            }
        }
        open.push(index);
    }
    pairs.sort_unstable();
    pairs
}

/// Adds where the two bodies touch, and the pieces that push each other.
fn find_touches(bodies: &[Body], pair: (usize, usize), touching: &mut Vec<Touching>, pressing: &mut Vec<Found>) {
    let (first, second) = (&bodies[pair.0], &bodies[pair.1]);
    // Each body's own mask says whether the other one can push it.
    let pushed = (
        first.masks.collides & second.masks.category != 0,
        second.masks.collides & first.masks.category != 0,
    );
    let heard = first.masks.hears & second.masks.category != 0 || second.masks.hears & first.masks.category != 0;
    if !(pushed.0 || pushed.1 || heard) {
        return;
    }
    let mut deepest: Option<(f64, Touching)> = None;
    for (one, piece) in first.pieces.iter().enumerate() {
        if !first.extents[one].meets(&second.extent) {
            continue;
        }
        for (two, other) in second.pieces.iter().enumerate() {
            if !first.extents[one].meets(&second.extents[two]) {
                continue;
            }
            let swapped = is_swapped(piece, other);
            let (pair, pieces, pushed) = match swapped {
                true => ((pair.1, pair.0), (two, one), (pushed.1, pushed.0)),
                false => (pair, (one, two), pushed),
            };
            let (one, other) = (&bodies[pair.0], &bodies[pair.1]);
            let (at_first, at_second) = (at(one, pieces.0), at(other, pieces.1));
            let Some(manifold) = touch(at_first, at_second) else {
                continue;
            };
            let radii = (
                at_first.piece.radius_to(at_second.piece),
                at_second.piece.radius_to(at_first.piece),
            );
            for index in 0..manifold.points.len() {
                let pressed = manifold.pressed(index, (&one.place, radii.0), (&other.place, radii.1));
                if deepest.as_ref().is_none_or(|(apart, _)| pressed.apart < *apart) {
                    let normal = if swapped { -pressed.normal } else { pressed.normal };
                    deepest = Some((
                        pressed.apart,
                        Touching {
                            pair: if swapped { (pair.1, pair.0) } else { pair },
                            at: pressed.at,
                            normal,
                            strength: 0.0,
                            heard,
                            pushed: pushed.0 || pushed.1,
                        },
                    ));
                }
            }
            if pushed.0 || pushed.1 {
                let weights = Weights::of(one, other, pushed);
                pressing.push(Found {
                    pair,
                    pieces,
                    key: (one.key, other.key, pieces.0, pieces.1),
                    manifold,
                    weights,
                });
            }
        }
    }
    touching.extend(deepest.map(|(_, touching)| touching));
}

fn at(body: &Body, piece: usize) -> Placed<'_> {
    Placed {
        piece: &body.pieces[piece],
        corners: &body.corners[piece],
        place: &body.place,
    }
}

/// Groups of moving bodies that touch or are joined, as each body's lowest member.
fn groups(bodies: &[Body], touching: &[Touching], joints: &[Joint]) -> Vec<usize> {
    let mut leader: Vec<usize> = (0..bodies.len()).collect();
    fn top(leader: &mut [usize], mut index: usize) -> usize {
        while leader[index] != index {
            leader[index] = leader[leader[index]];
            index = leader[index];
        }
        index
    }
    let links = touching
        .iter()
        .filter(|touching| touching.pushed)
        .map(|touching| touching.pair)
        .chain(joints.iter().map(|joint| joint.pair));
    for (first, second) in links {
        if bodies[first].moves && bodies[second].moves {
            let (one, other) = (top(&mut leader, first), top(&mut leader, second));
            leader[one.max(other)] = one.min(other);
        }
    }
    (0..bodies.len()).map(|index| top(&mut leader, index)).collect()
}

/// Wakes resting bodies that something awake touches or that lost or were moved by what they lay on.
fn wake(bodies: &mut [Body], touching: &[Touching], joints: &[Joint]) {
    let mut now: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
    let mut nudged = vec![false; bodies.len()];
    for touching in touching.iter().filter(|touching| touching.pushed) {
        let (first, second) = touching.pair;
        now[first].push(bodies[second].key);
        now[second].push(bodies[first].key);
        nudged[first] |= bodies[second].was_moved;
        nudged[second] |= bodies[first].was_moved;
    }
    for joint in joints {
        nudged[joint.pair.0] |= bodies[joint.pair.1].was_moved;
        nudged[joint.pair.1] |= bodies[joint.pair.0].was_moved;
        // What it hangs from counts like what it lies on.
        now[joint.pair.0].push(bodies[joint.pair.1].key);
        now[joint.pair.1].push(bodies[joint.pair.0].key);
    }
    for (index, body) in bodies.iter_mut().enumerate() {
        let lost = body.touched.iter().any(|key| !now[index].contains(key));
        if body.resting && (lost || nudged[index] || body.was_moved) {
            body.wake();
        }
        body.touched = std::mem::take(&mut now[index]);
    }
    let groups = groups(bodies, touching, joints);
    let mut stirred = vec![false; bodies.len()];
    for (index, body) in bodies.iter().enumerate() {
        stirred[groups[index]] |= body.is_awake();
    }
    for (index, body) in bodies.iter_mut().enumerate() {
        body.was_moved = false;
        if body.moves && stirred[groups[index]] {
            body.wake();
        }
    }
}

/// Lets a group rest once all of it has been calm for a while.
fn rest(bodies: &mut [Body], touching: &[Touching], joints: &[Joint], step: f64) {
    let groups = groups(bodies, touching, joints);
    let mut calm = vec![f64::INFINITY; bodies.len()];
    for (index, body) in bodies.iter_mut().enumerate() {
        if body.is_awake() {
            body.count_calm(step);
            calm[groups[index]] = calm[groups[index]].min(body.calm_for);
        }
    }
    for (index, body) in bodies.iter_mut().enumerate() {
        if body.is_awake() && calm[groups[index]] >= CALM_SECONDS {
            body.resting = true;
            body.velocity = Vector::default();
            body.spin = 0.0;
        }
    }
}

/// Keeps the pushes for the next step, and notes how hard each pair pressed.
fn remember(
    bodies: &[Body],
    contacts: &[Contact],
    joints: &[&mut Joint],
    memory: &mut Memory,
    touching: &mut [Touching],
) {
    // Resting pairs keep theirs.
    let live: HashMap<usize, bool> = bodies.iter().map(|body| (body.key, body.resting)).collect();
    memory
        .pushes
        .retain(|key, _| match (live.get(&key.0), live.get(&key.1)) {
            (Some(first), Some(second)) => *first || *second,
            _ => false,
        });
    let mut strengths: HashMap<(usize, usize), f64> = HashMap::new();
    for contact in contacts {
        let (first, second) = contact.pair;
        *strengths.entry((first.min(second), first.max(second))).or_default() += contact.strength();
        let key = (
            bodies[first].key,
            bodies[second].key,
            contact.pieces.0,
            contact.pieces.1,
        );
        memory.pushes.insert(key, contact.pushes());
    }
    for touching in touching {
        touching.strength = strengths.get(&touching.pair).copied().unwrap_or(0.0);
    }
    for joint in joints {
        memory.joints.insert(joint.key, joint.held);
    }
}

/// Moves the awake bodies by their speeds, fast ones only until they meet something fixed.
fn move_all(bodies: &mut [Body], joined: &HashSet<(usize, usize)>, step: f64) {
    for body in bodies.iter_mut().filter(|body| body.is_awake()) {
        let fast = length(body.velocity * step);
        if fast > MOST_MOVED {
            body.velocity = direction(body.velocity).0 * (MOST_MOVED / step);
        }
        if (body.spin * step).abs() > MOST_TURNED {
            body.spin = MOST_TURNED * body.spin.signum() / step;
        }
    }
    // All ways are looked at from where the step starts, before anything moves.
    let way = |body: &Body| match body.is_awake() {
        true => body.velocity * step,
        false => Vector::default(),
    };
    let mut free = vec![1.0f64; bodies.len()];
    for (index, body) in bodies.iter().enumerate() {
        let by = way(body);
        if !body.is_awake() || !may_skip(body, by) {
            continue;
        }
        for (number, other) in bodies.iter().enumerate() {
            let stops = number != index
                && body.masks.collides & other.masks.category != 0
                && (!other.moves || body.precise)
                && !joined.contains(&(index.min(number), index.max(number)));
            let by = by - way(other);
            if stops && body.extent.wider(length(by) + SKIN).meets(&other.extent) {
                let share = free_share(body, by, body.spin * step, other);
                free[index] = free[index].min(share);
                if other.is_awake() {
                    free[number] = free[number].min(share);
                }
            }
        }
    }
    for (body, free) in bodies.iter_mut().zip(free).filter(|(body, _)| body.is_awake()) {
        body.middle += body.velocity * (step * free);
        body.angle += body.spin * (step * free);
        body.settle();
    }
}
