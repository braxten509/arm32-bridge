//! Moves all bodies on by a moment: falling, bumping, rubbing, rolling and resting.
//!
//! Used by `super::super::world_step`. Uses `super::{links, moving, touches, vectors}`.
//!
//! A moment is cut into a few small steps. In each, every touch and joint pushes just enough that things stop going
//! into each other or apart; pushes from the last small step are the first guess for the next, so piles stay still.
//!
//! Main parts, in order: `Memory`, `Meeting`, `step`, finding touches, resting, and pushing.

use std::collections::HashMap;

use super::links::{Hold, Link};
use super::moving::{Body, Motion};
use super::touches::{touching, Touch};
use super::vectors::{Extent, Place, Turn, Vector, NOWHERE};

/// Small steps in one moment.
const SMALL_STEPS: usize = 4;
/// Times joints are looked at in each small step, as holding one moves the next.
const JOINT_ROUNDS: usize = 4;
/// How often the points of bodies that bump are gone over at a time. With only one round, the corner that
/// is looked at first takes the whole bump, and a box that fell flat goes off sideways.
const BUMP_ROUNDS: usize = 16;
/// The rounds a bump takes to be even at all corners, before the bodies rub.
const RUBS_AFTER: usize = 6;

/// Whether two bodies matter to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pairing {
    Ignore,
    /// They go through each other, but someone wants to hear of it.
    Notice,
    /// They bump; whether the other pushes the first, and the second.
    Bump([bool; 2]),
}

/// Two bodies that touched in this moment.
#[derive(Clone, Debug)]
pub(crate) struct Meeting {
    pub(crate) first: usize,
    pub(crate) second: usize,
    /// Where they were deepest in each other.
    pub(crate) touch: Touch,
    /// How hard they pushed each other apart.
    pub(crate) push: f64,
}

/// A point where two bodies touch, with its pushes.
#[derive(Clone, Debug)]
struct Point {
    /// The points, each from its own body, before their roundings.
    first: Vector,
    second: Vector,
    roundings: [f64; 2],
    normal: Vector,
    pushes: [f64; 3],
    roll: Vector,
    /// How fast they came together, and whether they ever pushed.
    approach: f64,
    total: f64,
    /// How hard they are to move there, along the normal and both ways across.
    heavy: [f64; 3],
}

#[derive(Clone, Debug)]
struct Pair {
    first: usize,
    second: usize,
    /// Which of the two the other can push.
    moved: [bool; 2],
    friction: f64,
    rolling: f64,
    bounce: f64,
    /// Overlap that is left alone, and the fastest that overlap is undone.
    slop: f64,
    fastest: f64,
    /// How often its points are gone over at a time.
    rounds: usize,
    points: Vec<Point>,
}

/// What is kept from one moment to the next.
#[derive(Clone, Debug, Default)]
pub(crate) struct Memory {
    pairs: HashMap<(u64, u64), Vec<Point>>,
    /// How long the steps are whose falling is followed; see `fall_as_far`.
    pub(crate) whole_step: f64,
}

impl Memory {
    /// Wakes whatever leaned on bodies that are gone or no longer near.
    fn wake_left(&self, pairs: &[Pair], bodies: &mut [Body]) {
        let now: std::collections::HashSet<(u64, u64)> = pairs
            .iter()
            .map(|pair| (bodies[pair.first].name, bodies[pair.second].name))
            .collect();
        let lost = self
            .pairs
            .keys()
            .filter(|key| !now.contains(key) && !now.contains(&(key.1, key.0)));
        let names: std::collections::HashSet<u64> = lost.flat_map(|&(first, second)| [first, second]).collect();
        for body in bodies
            .iter_mut()
            .filter(|body| body.ease > 0.0 && names.contains(&body.name))
        {
            body.quiet = 0.0;
        }
    }
}

/// How softly a gap is closed, so that a pile does not jump.
#[derive(Clone, Copy)]
struct Softness {
    rate: f64,
    share: f64,
    fade: f64,
}

impl Softness {
    fn new(swings: f64, damping: f64, seconds: f64) -> Softness {
        let omega = std::f64::consts::TAU * swings;
        let first = 2.0 * damping + seconds * omega;
        let second = seconds * omega * first;
        Softness {
            rate: omega / first,
            share: second / (1.0 + second),
            fade: 1.0 / (1.0 + second),
        }
    }
}

/// Moves everything on by `seconds` and says which bodies touched.
pub(crate) fn step(
    bodies: &mut [Body],
    links: &mut [Link],
    memory: &mut Memory,
    seconds: f64,
    pairing: &dyn Fn(usize, usize) -> Pairing,
) -> Vec<Meeting> {
    let mut pairs = find_pairs(bodies, memory, seconds, pairing);
    memory.wake_left(&pairs, bodies);
    let asleep = asleep(bodies, &pairs, links);
    let mut motions: Vec<Motion> = bodies
        .iter()
        .zip(&asleep)
        .map(|(body, asleep)| Motion::new(body, *asleep))
        .collect();
    motions.push(Motion::WORLD);
    let small = seconds / SMALL_STEPS as f64;
    for pair in &mut pairs {
        prepare(pair, bodies, &motions);
        let bump = -bump_speed(pair, bodies, seconds);
        if pair.points.len() > 1 && pair.points.iter().any(|point| point.approach < bump) {
            pair.rounds = BUMP_ROUNDS;
        }
    }
    let touch_softness = Softness::new((0.25 / small).min(30.0), 10.0, small);
    let link_softness = Softness::new(0.125 / small, 2.0, small);
    let awake =
        |pair: &&mut Pair| pair.moved[0] && motions[pair.first].moves || pair.moved[1] && motions[pair.second].moves;
    let mut active: Vec<&mut Pair> = pairs.iter_mut().filter(awake).collect();
    for _ in 0..SMALL_STEPS {
        for (body, motion) in bodies.iter().zip(&mut motions).filter(|(_, motion)| motion.moves) {
            motion.speed += body.pull.by_parts(body.move_parts) * small;
            motion.spin += body.twist.by_parts(body.spin_parts) * small;
            motion.speed = motion.speed * (1.0 - body.damping).max(0.0).powf(small);
            motion.spin = motion.spin * (1.0 - body.spin_damping).max(0.0).powf(small);
        }
        for pair in &mut active {
            start_from_last(pair, bodies, &mut motions);
        }
        hold(links, bodies, &mut motions, small, Some(link_softness), true);
        for pair in &mut active {
            push_apart(pair, bodies, &mut motions, small, Some(touch_softness));
        }
        for (body, motion) in bodies.iter_mut().zip(&mut motions) {
            body.place.at += motion.speed * small;
            if motion.spin != NOWHERE {
                body.place.turn = Turn::from_spin(motion.spin * small).after(body.place.turn);
                motion.turn = body.place.turn;
            }
        }
        hold(links, bodies, &mut motions, small, None, false);
        for pair in &mut active {
            push_apart(pair, bodies, &mut motions, small, None);
            pair.points.iter_mut().for_each(|point| point.total += point.pushes[0]);
        }
    }
    fall_as_far(bodies, &motions, &active, links, memory.whole_step - small, seconds);
    for pair in &mut active {
        bounce(pair, bodies, &mut motions, seconds);
    }
    for ((body, motion), asleep) in bodies.iter_mut().zip(&motions).zip(&asleep) {
        if !motion.speed.is_finite() || !motion.spin.is_finite() {
            continue;
        }
        (body.speed, body.spin) = (motion.speed, motion.spin);
        let slow = body
            .rest_below
            .is_some_and(|(speed, spin)| body.speed.length() < speed && body.spin.length() < spin);
        body.quiet = if slow || *asleep || body.ease <= 0.0 {
            body.quiet + seconds
        } else {
            0.0
        };
    }
    finish(pairs, bodies, memory)
}

/// Lets bodies in the air fall as far as on an iPhone.
///
/// There each whole step moves a body by the speed it has at the step's end, which is a little farther than real
/// falling, and more so the longer the steps. Ours are shorter by `shorter`.
fn fall_as_far(
    bodies: &mut [Body],
    motions: &[Motion],
    active: &[&mut Pair],
    links: &[Link],
    shorter: f64,
    seconds: f64,
) {
    if shorter <= 0.0 {
        return;
    }
    let mut is_free: Vec<bool> = motions.iter().map(|motion| motion.moves).collect();
    for pair in active {
        (is_free[pair.first], is_free[pair.second]) = (false, false);
    }
    for link in links {
        is_free[link.first] = false;
        if let Some(second) = link.second {
            is_free[second] = false;
        }
    }
    for (body, _) in bodies.iter_mut().zip(is_free).filter(|(_, is_free)| *is_free) {
        body.place.at += body.pull.by_parts(body.move_parts) * (shorter * 0.5 * seconds);
    }
}

fn finish(pairs: Vec<Pair>, bodies: &[Body], memory: &mut Memory) -> Vec<Meeting> {
    memory.pairs.clear();
    let mut meetings = Vec::new();
    for pair in pairs {
        let (first, second) = (&bodies[pair.first], &bodies[pair.second]);
        let push = pair.points.iter().map(|point| point.total).sum::<f64>();
        let touches = pair.points.iter().map(|point| touch_of(point, first, second));
        let deepest = touches.max_by(|one, other| one.depth.total_cmp(&other.depth));
        if let Some(touch) = deepest.filter(|touch| push > 0.0 || touch.depth >= -pair.slop) {
            meetings.push(Meeting {
                first: pair.first,
                second: pair.second,
                touch,
                push,
            });
        }
        memory.pairs.insert((first.name, second.name), pair.points);
    }
    meetings
}

fn touch_of(point: &Point, first: &Body, second: &Body) -> Touch {
    let from = first.place.out(point.first) + point.normal * point.roundings[0];
    let to = second.place.out(point.second) - point.normal * point.roundings[1];
    Touch {
        at: (from + to) * 0.5,
        normal: point.normal,
        depth: (from - to).dot(point.normal),
        roundings: point.roundings,
    }
}

fn find_pairs(bodies: &[Body], memory: &Memory, seconds: f64, pairing: &dyn Fn(usize, usize) -> Pairing) -> Vec<Pair> {
    let sizes: Vec<f64> = bodies.iter().map(|body| body.shape.thinnest()).collect();
    let way = |body: &Body| (body.speed.length() + body.pull.length() * seconds) * seconds;
    let extents: Vec<Extent> = bodies
        .iter()
        .zip(&sizes)
        .map(|(body, size)| body.shape.extent(&body.place).wider(way(body) + near(*size)))
        .collect();
    let mut order: Vec<usize> = (0..bodies.len()).collect();
    order.sort_by(|&one, &other| extents[one].low.x.total_cmp(&extents[other].low.x));
    let mut open: Vec<usize> = Vec::new();
    let mut pairs = Vec::new();
    for &here in &order {
        open.retain(|&other| extents[other].high.x >= extents[here].low.x);
        for &other in &open {
            if !extents[here].meets(&extents[other]) {
                continue;
            }
            let (first, second) = (here.min(other), here.max(other));
            let pairing = pairing(first, second);
            if pairing == Pairing::Ignore {
                continue;
            }
            let (one, two) = (&bodies[first], &bodies[second]);
            let kept = memory.pairs.get(&(one.name, two.name));
            let size = sizes[first].min(sizes[second]);
            let points = match kept {
                Some(points) if one.is_still() && two.is_still() => points.clone(),
                _ => {
                    let apart = way(one) + way(two) + near(size);
                    let touches = touching(&one.shape, &one.place, &two.shape, &two.place, apart);
                    points_from(touches, one, two, kept, size)
                }
            };
            if !points.is_empty() {
                let one_or = |size: f64| if size.is_finite() { size } else { 1.0 };
                pairs.push(Pair {
                    first,
                    second,
                    moved: match pairing {
                        Pairing::Bump(moved) => moved,
                        _ => [false; 2],
                    },
                    friction: (one.friction * two.friction).max(0.0),
                    rolling: (one.rolling * two.friction + two.rolling * one.friction).max(0.0) * one_or(size),
                    bounce: (one.bounce * two.bounce).max(0.0),
                    slop: near(size) * 0.25,
                    fastest: one_or(size) * 5.0,
                    rounds: 1,
                    points,
                });
            }
        }
        open.push(here);
    }
    // Always the same order, whatever stands where.
    pairs.sort_by_key(|pair| (pair.first, pair.second));
    pairs
}

/// The gap from which on two things count as near, for a thing of this size.
fn near(size: f64) -> f64 {
    (size * 0.02).min(0.02)
}

fn points_from(touches: Vec<Touch>, one: &Body, two: &Body, kept: Option<&Vec<Point>>, size: f64) -> Vec<Point> {
    let same = if size.is_finite() { size * 0.05 } else { 0.05 };
    touches
        .into_iter()
        .map(|touch| {
            let half = touch.normal * (touch.depth / 2.0);
            let [round_first, round_second] = touch.roundings.map(|rounding| touch.normal * rounding);
            let first = one.place.own_point(touch.at + half - round_first);
            let second = two.place.own_point(touch.at - half + round_second);
            let known = kept.and_then(|kept| {
                let near = kept.iter().map(|point| {
                    (
                        (point.second - second).length().min((point.first - first).length()),
                        point,
                    )
                });
                near.filter(|(apart, point)| *apart < same && point.normal.dot(touch.normal) > 0.95)
                    .min_by(|one, other| one.0.total_cmp(&other.0))
            });
            Point {
                first,
                second,
                roundings: touch.roundings,
                normal: touch.normal,
                pushes: known.map_or([0.0; 3], |(_, point)| point.pushes),
                roll: known.map_or(NOWHERE, |(_, point)| point.roll),
                approach: 0.0,
                total: 0.0,
                heavy: [0.0; 3],
            }
        })
        .collect()
}

/// Which bodies rest: only whole piles do, as each body leans on the others.
fn asleep(bodies: &[Body], pairs: &[Pair], links: &[Link]) -> Vec<bool> {
    let mut pile: Vec<usize> = (0..bodies.len()).collect();
    fn top(pile: &mut [usize], mut of: usize) -> usize {
        while pile[of] != of {
            pile[of] = pile[pile[of]];
            of = pile[of];
        }
        of
    }
    let mut rests: Vec<bool> = bodies
        .iter()
        .map(|body| body.ease <= 0.0 || body.is_resting())
        .collect();
    let touching = pairs
        .iter()
        .filter(|pair| pair.moved != [false; 2])
        .map(|pair| (pair.first, pair.second));
    let linked = links.iter().filter_map(|link| Some((link.first, link.second?)));
    for (first, second) in touching.chain(linked) {
        match (bodies[first].ease > 0.0, bodies[second].ease > 0.0) {
            (true, true) => {
                let (one, two) = (top(&mut pile, first), top(&mut pile, second));
                pile[one] = two;
            }
            // Whatever is carried along or was put elsewhere takes along what lies on it.
            (true, false) => rests[first] &= bodies[second].is_still(),
            (false, true) => rests[second] &= bodies[first].is_still(),
            (false, false) => {}
        }
    }
    let mut whole = vec![true; bodies.len()];
    for (body, rests) in rests.into_iter().enumerate() {
        let top = top(&mut pile, body);
        whole[top] &= rests;
    }
    (0..bodies.len())
        .map(|body| bodies[body].ease > 0.0 && whole[top(&mut pile, body)])
        .collect()
}

fn arms(point: &Point, pair: &Pair, bodies: &[Body]) -> (Vector, Vector) {
    (
        bodies[pair.first].place.turn.of(point.first) + point.normal * point.roundings[0],
        bodies[pair.second].place.turn.of(point.second) - point.normal * point.roundings[1],
    )
}

fn prepare(pair: &mut Pair, bodies: &[Body], motions: &[Motion]) {
    let (one, two) = (&motions[pair.first], &motions[pair.second]);
    let mut points = std::mem::take(&mut pair.points);
    for point in &mut points {
        let (first, second) = arms(point, pair, bodies);
        let [across, beside] = point.normal.across();
        point.heavy = [point.normal, across, beside].map(|way| {
            let ease_of = |moved: bool, ease: f64| if moved { ease } else { 0.0 };
            let ease =
                ease_of(pair.moved[0], one.ease_at(first, way)) + ease_of(pair.moved[1], two.ease_at(second, way));
            if ease > 0.0 {
                1.0 / ease
            } else {
                0.0
            }
        });
        point.approach = (two.at(second) - one.at(first)).dot(point.normal);
        point.total = 0.0;
    }
    pair.points = points;
}

fn push_both(motions: &mut [Motion], pair: &Pair, arms: (Vector, Vector), push: Vector) {
    if pair.moved[0] {
        motions[pair.first].push(arms.0, -push);
    }
    if pair.moved[1] {
        motions[pair.second].push(arms.1, push);
    }
}

/// How much each of a pair turns by a twist between them.
fn turns(motions: &[Motion], pair: &Pair, twist: Vector) -> [Vector; 2] {
    let turn = |place: usize, body: usize| match pair.moved[place] {
        true => motions[body].turned_by(twist),
        false => NOWHERE,
    };
    [turn(0, pair.first), turn(1, pair.second)]
}

fn twist_both(motions: &mut [Motion], pair: &Pair, twist: Vector) {
    let [first, second] = turns(motions, pair, twist);
    motions[pair.first].spin -= first;
    motions[pair.second].spin += second;
}

fn start_from_last(pair: &Pair, bodies: &[Body], motions: &mut [Motion]) {
    for point in &pair.points {
        let [across, beside] = point.normal.across();
        let push = point.normal * point.pushes[0] + across * point.pushes[1] + beside * point.pushes[2];
        push_both(motions, pair, arms(point, pair, bodies), push);
        if pair.rolling > 0.0 {
            twist_both(motions, pair, point.roll);
        }
    }
}

/// How fast two bodies must come together to bump, rather than only lie on one another.
///
/// What a body gains by falling for a few moments is no bump, or things would never lie still.
fn bump_speed(pair: &Pair, bodies: &[Body], seconds: f64) -> f64 {
    let pull = |body: usize| bodies[body].pull.length();
    pull(pair.first).max(pull(pair.second)) * seconds * 2.0
}

/// Pushes at every point of a pair: first against rolling and sliding, then apart, since that matters most.
fn push_apart(pair: &mut Pair, bodies: &[Body], motions: &mut [Motion], seconds: f64, soft: Option<Softness>) {
    let both = (pair.first, pair.second);
    let mut points = std::mem::take(&mut pair.points);
    for point in &mut points {
        push_against(point, pair, arms(point, pair, bodies), motions);
    }
    for round in 0..pair.rounds {
        // How hard bodies rub in a bump is only known once they have bumped.
        if round >= RUBS_AFTER {
            for point in &mut points {
                push_against(point, pair, arms(point, pair, bodies), motions);
            }
        }
        for point in &mut points {
            let arms = arms(point, pair, bodies);
            let coming = (motions[both.1].at(arms.1) - motions[both.0].at(arms.0)).dot(point.normal);
            let gap = -touch_of(point, &bodies[both.0], &bodies[both.1]).depth;
            if soft.is_some() && point.total == 0.0 && point.pushes[0] == 0.0 {
                // Still falling until now, so this is how fast they really meet.
                point.approach = point.approach.min(coming);
            }
            let (bias, share, fade) = match soft {
                _ if gap > 0.0 => (gap / seconds, 1.0, 0.0),
                Some(soft) => {
                    let undo = (soft.rate * (gap + pair.slop).min(0.0)).max(-pair.fastest);
                    (undo, soft.share, soft.fade)
                }
                None => (0.0, 1.0, 0.0),
            };
            let push = (point.pushes[0] - point.heavy[0] * share * (coming + bias) - fade * point.pushes[0]).max(0.0);
            push_both(motions, pair, arms, point.normal * (push - point.pushes[0]));
            point.pushes[0] = push;
        }
    }
    pair.points = points;
}

/// Pushes at one point against rolling and sliding, as hard as the bodies press on each other there.
fn push_against(point: &mut Point, pair: &Pair, arms: (Vector, Vector), motions: &mut [Motion]) {
    let both = (pair.first, pair.second);
    let [across, beside] = point.normal.across();
    if pair.rolling > 0.0 {
        let turning = motions[both.1].spin - motions[both.0].spin;
        if let Some(way) = turning.unit() {
            let [first, second] = turns(motions, pair, way);
            let ease = way.dot(first + second);
            let wanted = point.roll - turning * if ease > 0.0 { 1.0 / ease } else { 0.0 };
            let most = pair.rolling * point.pushes[0];
            let roll = wanted * (most / wanted.length().max(1e-300)).min(1.0);
            twist_both(motions, pair, roll - point.roll);
            point.roll = roll;
        }
    }
    let sliding = motions[both.1].at(arms.1) - motions[both.0].at(arms.0);
    let wanted = [
        point.pushes[1] - point.heavy[1] * sliding.dot(across),
        point.pushes[2] - point.heavy[2] * sliding.dot(beside),
    ];
    let most = pair.friction * point.pushes[0];
    let share = (most / wanted[0].hypot(wanted[1]).max(1e-300)).min(1.0);
    let push = across * (wanted[0] * share - point.pushes[1]) + beside * (wanted[1] * share - point.pushes[2]);
    [point.pushes[1], point.pushes[2]] = wanted.map(|wanted| wanted * share);
    push_both(motions, pair, arms, push);
}

/// Lets bodies that came together fast spring back.
fn bounce(pair: &mut Pair, bodies: &[Body], motions: &mut [Motion], seconds: f64) {
    if pair.bounce <= 0.0 {
        return;
    }
    let both = (pair.first, pair.second);
    let least = bump_speed(pair, bodies, seconds);
    let mut points = std::mem::take(&mut pair.points);
    for _ in 0..pair.rounds {
        for point in points
            .iter_mut()
            .filter(|point| point.approach < -least && point.total > 0.0)
        {
            let arms = arms(point, pair, bodies);
            let coming = (motions[both.1].at(arms.1) - motions[both.0].at(arms.0)).dot(point.normal);
            let more = -point.heavy[0] * (coming + pair.bounce * point.approach);
            let push = (point.pushes[0] + more).max(0.0);
            push_both(motions, pair, arms, point.normal * (push - point.pushes[0]));
            point.total += push - point.pushes[0];
            point.pushes[0] = push;
        }
    }
    // They part now, so the next moment must not start from these pushes.
    for point in points
        .iter_mut()
        .filter(|point| point.approach < -least && point.total > 0.0)
    {
        point.pushes = [0.0; 3];
        point.roll = NOWHERE;
    }
    pair.points = points;
}

/// Pushes at every joint.
fn hold(
    links: &mut [Link],
    bodies: &[Body],
    motions: &mut [Motion],
    seconds: f64,
    soft: Option<Softness>,
    is_first: bool,
) {
    let world = motions.len() - 1;
    let still = Place::default();
    let mut all: Vec<(usize, usize, Vec<Hold>)> = Vec::with_capacity(links.len());
    for link in &mut *links {
        let second = link.second.map_or(&still, |second| &bodies[second].place);
        let holds = link.holds(&bodies[link.first].place, second);
        link.pushes.resize(holds.len(), 0.0);
        all.push((link.first, link.second.unwrap_or(world), holds));
    }
    let push = |motions: &mut [Motion], (first, second): (usize, usize), hold: &Hold, push: f64| {
        let (one, two) = (motions[first], motions[second]);
        motions[first].speed -= (hold.way * push).by_parts(one.ease);
        motions[first].spin -= one.turned_by(hold.first_arm * push);
        motions[second].speed += (hold.way * push).by_parts(two.ease);
        motions[second].spin += two.turned_by(hold.second_arm * push);
    };
    if is_first {
        for (link, (first, second, holds)) in links.iter().zip(&all) {
            for (hold, &last) in holds.iter().zip(&link.pushes) {
                push(motions, (*first, *second), hold, last);
            }
        }
    }
    for _ in 0..JOINT_ROUNDS {
        for (link, (first, second, holds)) in links.iter_mut().zip(&all) {
            for (hold, last) in holds.iter().zip(&mut link.pushes) {
                let both = (*first, *second);
                let (one, two) = (motions[both.0], motions[both.1]);
                let ease = hold.way.by_parts(one.ease + two.ease).dot(hold.way)
                    + hold.first_arm.dot(one.turned_by(hold.first_arm))
                    + hold.second_arm.dot(two.turned_by(hold.second_arm));
                if ease <= 1e-300 || !hold.off.is_finite() {
                    continue;
                }
                let speed =
                    hold.way.dot(two.speed - one.speed) + hold.second_arm.dot(two.spin) - hold.first_arm.dot(one.spin);
                let is_open = (hold.least == 0.0 && hold.off > 0.0) || (hold.most == 0.0 && hold.off < 0.0);
                let (bias, share, fade) = match soft {
                    _ if hold.motor => (-hold.speed, 1.0, 0.0),
                    _ if is_open => (hold.off / seconds, 1.0, 0.0),
                    Some(soft) => (soft.rate * hold.off, soft.share, soft.fade),
                    None => (0.0, 1.0, 0.0),
                };
                let range = if hold.motor { seconds } else { 1.0 };
                let wanted = *last - share * (speed + bias) / ease - fade * *last;
                let wanted = wanted.clamp(hold.least * range, hold.most * range);
                push(motions, both, hold, wanted - *last);
                *last = wanted;
            }
        }
    }
}
