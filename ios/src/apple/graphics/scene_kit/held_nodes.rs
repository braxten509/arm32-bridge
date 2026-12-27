//! Nodes that constraints hold: works out, once a frame, where each is shown.
//!
//! Used by `super::register`, `super::scene_view` (`step`), and `super::node_animations`, which shows held nodes
//! where they are held. Uses `super::{constraints, math, node, node_animations, node_hierarchy, quaternion,
//! scene_queries}`, `crate::apple::core_data::collections`, `crate::apple::shared::properties` and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `Pose` and the table of held nodes, `step`, then one function for each kind of rule.
//!
//! As on Apple's system a held node keeps its own place and turn; only what is shown of it changes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::constraints::{self, most_turn_of, rule_of, Changes, Constraint, Rule};
use super::math::{
    matrix4_compose, matrix4_decompose, matrix4_invert, matrix4_multiply, matrix4_transform_point,
    quaternion_from_axis_angle, quaternion_from_matrix4, quaternion_inverse, quaternion_multiply, quaternion_normalize,
    quaternion_rotate, quaternion_slerp, vector3_add, vector3_cross, vector3_dot, vector3_length, vector3_lerp,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, ScnVector4, MATRIX4_IDENTITY,
};
use super::node::{node_world_matrix, with_node, NodeState};
use super::node_animations::{animated_states, refresh_presentations, show_also, show_while};
use super::node_hierarchy::collect_subtree_nodes;
use super::scene_queries::find_first_camera_node;
use crate::apple::core_data::collections;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

const NODE_CONSTRAINTS: &str = "scnNodeConstraints";
const SHORTEST: f32 = 1e-6;
/// How often a chain of joints is gone through for one frame, and how near its end must come.
const REACH_ROUNDS: usize = 12;
const MOST_JOINTS: usize = 256;
const NEAR_ENOUGH: f32 = 1e-4;
/// Frames a second `damping` is meant for.
const DAMPED_FRAMES: f64 = 60.0;
const FORWARD: ScnVector3 = ScnVector3 {
    x: 0.0,
    y: 0.0,
    z: -1.0,
};
const BACKWARD: ScnVector3 = ScnVector3 { x: 0.0, y: 0.0, z: 1.0 };
const UP: ScnVector3 = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
const RIGHT: ScnVector3 = ScnVector3 { x: 1.0, y: 0.0, z: 0.0 };

/// Where a node stands in its parent.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Pose {
    place: ScnVector3,
    turn: ScnVector4,
    size: ScnVector3,
}

impl Pose {
    fn of(state: &NodeState) -> Self {
        let own = Self {
            place: state.position,
            turn: state.orientation,
            size: state.scale,
        };
        state.custom_transform.map_or(own, Self::of_matrix)
    }

    fn of_matrix(matrix: ScnMatrix4) -> Self {
        let (place, turn, size) = matrix4_decompose(matrix);
        Self { place, turn, size }
    }

    fn matrix(&self) -> ScnMatrix4 {
        matrix4_compose(self.place, self.turn, self.size)
    }

    fn write_to(&self, state: &mut NodeState) {
        (state.position, state.orientation, state.scale) = (self.place, self.turn, self.size);
        (state.euler, state.rotation, state.custom_transform) = (None, None, None);
    }

    fn towards(&self, other: &Self, share: f32) -> Self {
        Self {
            place: vector3_lerp(self.place, other.place, share),
            turn: quaternion_slerp(self.turn, other.turn, share),
            size: vector3_lerp(self.size, other.size, share),
        }
    }
}

/// What is kept of a held node from frame to frame.
#[derive(Clone, Copy)]
struct Held {
    /// Its own pose at the last frame: a part the game or an animation changed starts anew.
    own: Pose,
    shown: Pose,
    /// Its place in the scene and how fast it moved there, by the second.
    world_place: ScnVector3,
    velocity: ScnVector3,
}

type Table = Option<HashMap<Id, Held>>;
static HELD: Mutex<Table> = Mutex::new(None);
/// How many are in `HELD`, so that most scenes look no further.
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn held() -> MutexGuard<'static, Table> {
    HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn any() -> bool {
    COUNT.load(Ordering::Relaxed) != 0
}

pub(super) fn is_held(node: Id) -> bool {
    any() && held().as_ref().is_some_and(|table| table.contains_key(&node))
}

/// Puts `state` where its node is held, if it is.
pub(super) fn hold(node: Id, state: &mut NodeState) {
    if any() {
        let shown = held()
            .as_ref()
            .and_then(|table| table.get(&node))
            .map(|held| held.shown);
        if let Some(shown) = shown {
            shown.write_to(state);
        }
    }
}

/// Adds the held nodes to those that look different from what the game set.
pub(super) fn add_held(states: &mut HashMap<Id, NodeState>) {
    if !any() {
        return;
    }
    let shown: Vec<(Id, Pose)> = held()
        .iter()
        .flatten()
        .map(|(&node, held)| (node, held.shown))
        .collect();
    for (node, pose) in shown {
        let state = states.entry(node).or_insert_with(|| with_node(node, NodeState::clone));
        pose.write_to(state);
    }
}

/// Lets go of what was kept of an object that is gone.
pub(super) fn forget(object: Id) {
    if any() {
        let mut held = held();
        if let Some(table) = held.as_mut() {
            table.remove(&object);
            COUNT.store(table.len(), Ordering::Relaxed);
        }
    }
}

// ----- Every frame -----

/// One frame: the scene's camera and how long the frame lasts.
struct Frame {
    camera: Id,
    seconds: f64,
}

/// Works out where the constraints below `root` hold their nodes, parents first.
pub(super) fn step(root: Id, point_of_view: Id, seconds: f64) {
    if root == 0 || !constraints::any() {
        return;
    }
    let nodes = collect_subtree_nodes(root);
    let bound: Vec<(Id, Vec<(Id, Constraint)>)> = nodes
        .iter()
        .filter_map(|&node| {
            let list = property_get(node, NODE_CONSTRAINTS).filter(|&list| list != 0)?;
            let rules: Vec<(Id, Constraint)> = collections::array_items(list as Id)
                .into_iter()
                .filter_map(|constraint| Some((constraint, rule_of(constraint)?)))
                .collect();
            (!rules.is_empty()).then_some((node, rules))
        })
        .collect();
    // The table stays as it is meanwhile, for a constraint's own block to look at.
    let before: HashMap<Id, Held> = match held().as_ref() {
        Some(table) => nodes
            .iter()
            .filter_map(|node| Some((*node, *table.get(node)?)))
            .collect(),
        None => HashMap::new(),
    };
    let frame = Frame {
        camera: if point_of_view == 0 {
            find_first_camera_node(root)
        } else {
            point_of_view
        },
        seconds,
    };
    let mut after = HashMap::new();
    if !bound.is_empty() {
        // Shown as they are worked out, so that what hangs on a held node follows it.
        show_while(animated_states(), || {
            for (node, rules) in &bound {
                hold_node(*node, rules, &frame, &before, &mut after);
            }
        });
    }
    {
        let mut held = held();
        let table = held.get_or_insert_with(HashMap::new);
        for (&node, &previous) in &before {
            if !after.contains_key(&node) {
                let own = Pose::of(&with_node(node, NodeState::clone));
                if own != previous.own {
                    table.remove(&node);
                }
            }
        }
        table.extend(after);
        COUNT.store(table.len(), Ordering::Relaxed);
    }
    refresh_presentations();
}

fn hold_node(
    node: Id,
    rules: &[(Id, Constraint)],
    frame: &Frame,
    before: &HashMap<Id, Held>,
    after: &mut HashMap<Id, Held>,
) {
    let mut state = with_node(node, NodeState::clone);
    let own = Pose::of(&state);
    let last = before.get(&node);
    let parent = node_world_matrix(state.parent);
    let mut last_pose = own;
    if let Some(last) = last {
        if last.own.place == own.place {
            last_pose.place = last.shown.place;
        }
        if last.own.turn == own.turn {
            last_pose.turn = last.shown.turn;
        }
        if last.own.size == own.size {
            last_pose.size = last.shown.size;
        }
    }
    let mut pose = own;
    let mut touched = (false, false, false);
    for (
        constraint,
        Constraint {
            rule,
            influence,
            incremental,
        },
    ) in rules
    {
        let start = if *incremental {
            Pose {
                place: if touched.0 { pose.place } else { last_pose.place },
                turn: if touched.1 { pose.turn } else { last_pose.turn },
                size: if touched.2 { pose.size } else { last_pose.size },
            }
        } else {
            pose
        };
        if let Rule::Reach { root, place } = rule {
            start.write_to(&mut state);
            show_also(node, state.clone());
            reach(*constraint, node, *root, *place, *influence, before, after);
            pose = start;
            continue;
        }
        let asked = apply(rule, node, &start, parent, frame, last);
        let next = start.towards(&asked, *influence);
        let (changes_place, changes_turn, changes_size) = parts_of(rule);
        if changes_place {
            pose.place = next.place;
            touched.0 = true;
        }
        if changes_turn {
            pose.turn = next.turn;
            touched.1 = true;
        }
        if changes_size {
            pose.size = next.size;
            touched.2 = true;
        }
    }
    pose.write_to(&mut state);
    show_also(node, state);
    let world_place = matrix4_transform_point(parent, pose.place);
    let velocity = match last {
        Some(last) if frame.seconds > 0.0 => {
            vector3_scale(vector3_sub(world_place, last.world_place), (1.0 / frame.seconds) as f32)
        }
        Some(last) => last.velocity,
        None => ScnVector3::default(),
    };
    let kept = Held {
        own,
        shown: pose,
        world_place,
        velocity,
    };
    after.insert(node, kept);
}

/// Which parts of a pose (`place`, `turn`, `size`) a rule touches.
fn parts_of(rule: &Rule) -> (bool, bool, bool) {
    match rule {
        Rule::LookAt { .. } | Rule::Billboard { .. } => (false, true, false),
        Rule::Distance { .. } | Rule::Accelerate { .. } => (true, false, false),
        Rule::Replicate { place, turn, size, .. } => (place.is_some(), turn.is_some(), size.is_some()),
        Rule::Reach { .. } => (false, false, false),
        Rule::Block { changes, .. } => match changes {
            Changes::Transform => (true, true, true),
            Changes::Position => (true, false, false),
            Changes::Orientation => (false, true, false),
        },
    }
}

/// Where `rule` alone would have the node.
fn apply(rule: &Rule, node: Id, pose: &Pose, parent: ScnMatrix4, frame: &Frame, last: Option<&Held>) -> Pose {
    let to_parent = |place: ScnVector3| matrix4_transform_point(matrix4_invert(parent), place);
    let parent_turn = matrix4_decompose(parent).1;
    let turned = |world_turn: ScnVector4| Pose {
        turn: quaternion_normalize(quaternion_multiply(quaternion_inverse(parent_turn), world_turn)),
        ..*pose
    };
    let placed = |world_place: ScnVector3| Pose {
        place: to_parent(world_place),
        ..*pose
    };
    let world_place = matrix4_transform_point(parent, pose.place);
    let world_turn = quaternion_multiply(parent_turn, pose.turn);
    match rule {
        Rule::LookAt {
            target,
            offset,
            front,
            up,
        } => {
            let goal = matrix4_transform_point(node_world_matrix(*target), *offset);
            let way = vector3_sub(goal, world_place);
            if vector3_length(way) < SHORTEST {
                return *pose;
            }
            turned(look_along(vector3_normalize(way), *front, *up, world_turn))
        }
        Rule::Billboard { free_axes } if frame.camera != 0 => {
            let camera = matrix4_decompose(node_world_matrix(frame.camera)).1;
            turned(face_camera(camera, *free_axes))
        }
        Rule::Billboard { .. } => *pose,
        Rule::Distance { target, least, most } => {
            let center = matrix4_transform_point(node_world_matrix(*target), ScnVector3::default());
            let arm = vector3_sub(world_place, center);
            let length = vector3_length(arm);
            let wanted = f64::from(length).min(*most).max(*least) as f32;
            if wanted == length || !wanted.is_finite() {
                return *pose;
            }
            // On the target itself any way out is as good.
            let out = if length < SHORTEST {
                BACKWARD
            } else {
                vector3_scale(arm, 1.0 / length)
            };
            placed(vector3_add(center, vector3_scale(out, wanted)))
        }
        Rule::Replicate {
            target,
            turn,
            place,
            size,
        } => {
            let model = Pose::of_matrix(node_world_matrix(*target));
            let mut copy = Pose {
                place: place.map_or(world_place, |by| vector3_add(model.place, by)),
                turn: turn.map_or(world_turn, |by| quaternion_multiply(model.turn, by)),
                size: pose.size,
            };
            copy.turn = turned(copy.turn).turn;
            copy.place = to_parent(copy.place);
            if let Some(by) = size {
                let around = matrix4_decompose(parent).2;
                let share =
                    |whole: f32, by: f32, around: f32| if around == 0.0 { whole * by } else { whole * by / around };
                copy.size = ScnVector3 {
                    x: share(model.size.x, by.x, around.x),
                    y: share(model.size.y, by.y, around.y),
                    z: share(model.size.z, by.z, around.z),
                };
            }
            copy
        }
        Rule::Accelerate {
            most_acceleration,
            most_velocity,
            slow_down_within,
            damping,
        } => match last {
            Some(last) if frame.seconds > 0.0 => {
                let limits = [*most_acceleration, *most_velocity, *slow_down_within, *damping];
                placed(eased(last, world_place, frame.seconds, limits))
            }
            _ => *pose,
        },
        Rule::Block {
            changes,
            in_world,
            block,
        } => {
            let seen = if *in_world {
                Pose::of_matrix(matrix4_multiply(pose.matrix(), parent))
            } else {
                *pose
            };
            let answer = ask_block(*block, *changes, node, &seen);
            match changes {
                _ if !in_world => answer,
                Changes::Transform => Pose::of_matrix(matrix4_multiply(answer.matrix(), matrix4_invert(parent))),
                Changes::Position => placed(answer.place),
                Changes::Orientation => turned(answer.turn),
            }
        }
        Rule::Reach { .. } => *pose,
    }
}

// ----- Turning -----

/// The shortest turn that brings one direction onto another.
fn turn_between(from: ScnVector3, to: ScnVector3) -> ScnVector4 {
    let (from, to) = (vector3_normalize(from), vector3_normalize(to));
    let same = vector3_dot(from, to);
    if same < SHORTEST - 1.0 {
        // Opposite: half a turn around anything across.
        let across = vector3_cross(from, if from.x.abs() < 0.9 { RIGHT } else { UP });
        let axis = vector3_normalize(across);
        return ScnVector4 {
            x: axis.x,
            y: axis.y,
            z: axis.z,
            w: 0.0,
        };
    }
    let axis = vector3_cross(from, to);
    quaternion_normalize(ScnVector4 {
        x: axis.x,
        y: axis.y,
        z: axis.z,
        w: 1.0 + same,
    })
}

/// Turns so that `front` points along `way`: standing upright by `up`, or else as `now` with the least turn.
fn look_along(way: ScnVector3, front: ScnVector3, up: Option<ScnVector3>, now: ScnVector4) -> ScnVector4 {
    let right = up.map(|up| vector3_cross(way, up));
    match right.filter(|right| vector3_length(*right) > SHORTEST) {
        Some(right) => {
            let right = vector3_normalize(right);
            let upward = vector3_cross(right, way);
            let mut matrix = MATRIX4_IDENTITY;
            for (row, side) in [right, upward, vector3_scale(way, -1.0)].into_iter().enumerate() {
                matrix.values[row * 4..row * 4 + 3].copy_from_slice(&[side.x, side.y, side.z]);
            }
            quaternion_multiply(quaternion_from_matrix4(matrix), turn_between(front, FORWARD))
        }
        None => quaternion_multiply(turn_between(quaternion_rotate(now, front), way), now),
    }
}

/// How a node is turned that shows its front to a camera turned by `camera`, free around some axes only.
fn face_camera(camera: ScnVector4, free_axes: usize) -> ScnVector4 {
    const FREE_X: usize = 1;
    const FREE_Y: usize = 2;
    const FREE_Z: usize = 4;
    let mask = free_axes & (FREE_X | FREE_Y | FREE_Z);
    if mask == FREE_X | FREE_Y | FREE_Z {
        return camera;
    }
    let to_camera = quaternion_rotate(camera, BACKWARD);
    if mask == FREE_X {
        let up_axis = vector3_normalize(vector3_cross(RIGHT, to_camera));
        let back_axis = vector3_cross(RIGHT, up_axis);
        let mut matrix = MATRIX4_IDENTITY;
        for (row, side) in [RIGHT, up_axis, back_axis].into_iter().enumerate() {
            matrix.values[row * 4..row * 4 + 3].copy_from_slice(&[side.x, side.y, side.z]);
        }
        return quaternion_normalize(quaternion_from_matrix4(matrix));
    }
    if mask == FREE_Z {
        let camera_up = quaternion_rotate(camera, UP);
        let right_axis = vector3_normalize(vector3_cross(BACKWARD, camera_up));
        let up_axis = vector3_cross(BACKWARD, right_axis);
        let mut matrix = MATRIX4_IDENTITY;
        for (row, side) in [right_axis, up_axis, BACKWARD].into_iter().enumerate() {
            matrix.values[row * 4..row * 4 + 3].copy_from_slice(&[side.x, side.y, side.z]);
        }
        return quaternion_normalize(quaternion_from_matrix4(matrix));
    }
    let around = |axis: ScnVector3, angle: f32| {
        quaternion_from_axis_angle(ScnVector4 {
            x: axis.x,
            y: axis.y,
            z: axis.z,
            w: angle,
        })
    };
    let mut turn = around(UP, 0.0);
    let mut flat = to_camera.z;
    if free_axes & FREE_Y != 0 {
        turn = around(UP, to_camera.x.atan2(to_camera.z));
        flat = to_camera.x.hypot(to_camera.z);
    }
    if free_axes & FREE_X != 0 {
        turn = quaternion_multiply(turn, around(RIGHT, -to_camera.y.atan2(flat)));
    }
    if free_axes & FREE_Z != 0 {
        // Seen from the turn made so far.
        let right = quaternion_rotate(quaternion_multiply(quaternion_inverse(turn), camera), RIGHT);
        turn = quaternion_multiply(turn, around(BACKWARD, right.y.atan2(right.x)));
    }
    turn
}

// ----- Moving gently -----

/// The way from the last place towards `goal`, no faster than allowed.
fn eased(last: &Held, goal: ScnVector3, seconds: f64, limits: [f64; 4]) -> ScnVector3 {
    let [most_acceleration, most_velocity, slow_down_within, damping] = limits;
    let way = vector3_sub(goal, last.world_place);
    let distance = f64::from(vector3_length(way));
    let mut wanted = vector3_scale(way, (1.0 / seconds) as f32);
    let shortened = |vector: ScnVector3, most: f64| {
        let length = f64::from(vector3_length(vector));
        if length > most.max(0.0) && length > 0.0 {
            vector3_scale(vector, (most.max(0.0) / length) as f32)
        } else {
            vector
        }
    };
    wanted = shortened(wanted, most_velocity);
    if slow_down_within > 0.0 && distance < slow_down_within {
        wanted = vector3_scale(wanted, (distance / slow_down_within) as f32);
    }
    let change = shortened(vector3_sub(wanted, last.velocity), most_acceleration * seconds);
    let kept = (1.0 - damping.clamp(0.0, 1.0)).powf(seconds * DAMPED_FRAMES);
    // Only a move that is still held back loses speed: one free to follow just arrives.
    let velocity = vector3_add(last.velocity, change);
    let velocity = if f64::from(vector3_length(vector3_sub(velocity, wanted))) > f64::from(SHORTEST) {
        vector3_scale(velocity, kept as f32)
    } else {
        velocity
    };
    vector3_add(last.world_place, vector3_scale(velocity, seconds as f32))
}

// ----- The game's own block -----

fn ask_block(block: usize, changes: Changes, node: Id, seen: &Pose) -> Pose {
    // SAFETY: the constraint holds the block, and its kind tells what the block takes and gives.
    unsafe {
        let invoke = (*(block as *const BlockHeader)).invoke;
        match changes {
            Changes::Transform => {
                let ask: extern "C" fn(usize, Id, ScnMatrix4) -> ScnMatrix4 = std::mem::transmute(invoke);
                Pose::of_matrix(ask(block, node, seen.matrix()))
            }
            Changes::Position => {
                let ask: extern "C" fn(usize, Id, ScnVector3) -> ScnVector3 = std::mem::transmute(invoke);
                Pose {
                    place: ask(block, node, seen.place),
                    ..*seen
                }
            }
            Changes::Orientation => {
                let ask: extern "C" fn(usize, Id, ScnVector4) -> ScnVector4 = std::mem::transmute(invoke);
                Pose {
                    turn: ask(block, node, seen.turn),
                    ..*seen
                }
            }
        }
    }
}

// ----- Chains of joints -----

/// Turns the joints from the node's parent up to `root`, over and over, until the node is at `goal`.
fn reach(
    constraint: Id,
    node: Id,
    root: Id,
    goal: ScnVector3,
    influence: f32,
    before: &HashMap<Id, Held>,
    after: &mut HashMap<Id, Held>,
) {
    let mut joints = Vec::new();
    let mut joint = with_node(node, |state| state.parent);
    while joint != 0 && joint != root && joints.len() < MOST_JOINTS {
        joints.push((joint, Pose::of(&with_node(joint, NodeState::clone))));
        joint = with_node(joint, |state| state.parent);
    }
    if joint != root {
        return;
    }
    let place_of = |node: Id| matrix4_transform_point(node_world_matrix(node), ScnVector3::default());
    let show = |joint: Id, pose: &Pose| {
        let mut state = with_node(joint, NodeState::clone);
        pose.write_to(&mut state);
        show_also(joint, state);
    };
    'rounds: for _ in 0..REACH_ROUNDS {
        for &(joint, start) in &joints {
            let end = place_of(node);
            if vector3_length(vector3_sub(end, goal)) < NEAR_ENOUGH {
                break 'rounds;
            }
            let here = place_of(joint);
            let (arm, wanted) = (vector3_sub(end, here), vector3_sub(goal, here));
            if vector3_length(arm) < SHORTEST || vector3_length(wanted) < SHORTEST {
                continue;
            }
            let (now, parent) = with_node(joint, |state| (Pose::of(state), state.parent));
            let around = matrix4_decompose(node_world_matrix(parent)).1;
            let world = quaternion_multiply(turn_between(arm, wanted), quaternion_multiply(around, now.turn));
            let turn = quaternion_multiply(quaternion_inverse(around), world);
            let turn = limited(start.turn, quaternion_normalize(turn), most_turn_of(constraint, joint));
            show(joint, &Pose { turn, ..now });
        }
    }
    for (joint, start) in joints {
        let solved = Pose::of(&with_node(joint, NodeState::clone));
        // A joint may be held by constraints of its own as well.
        let known = after.get(&joint).copied();
        let own = known.map_or(start, |known| known.own);
        let from = before
            .get(&joint)
            .filter(|last| last.own == own)
            .map_or(start, |last| last.shown);
        let pose = from.towards(&solved, influence);
        show(joint, &pose);
        after.insert(
            joint,
            Held {
                own,
                shown: pose,
                world_place: place_of(joint),
                velocity: known.map_or_else(ScnVector3::default, |known| known.velocity),
            },
        );
    }
}

/// `turn`, but no further from `start` than `degrees`.
fn limited(start: ScnVector4, turn: ScnVector4, degrees: f64) -> ScnVector4 {
    let same = (start.x * turn.x + start.y * turn.y + start.z * turn.z + start.w * turn.w).abs();
    let angle = f64::from(same.min(1.0).acos()) * 2.0;
    let most = degrees.to_radians().max(0.0);
    if angle <= most || angle == 0.0 {
        turn
    } else {
        quaternion_slerp(start, turn, (most / angle) as f32)
    }
}
