//! Live per-node `SCNAction` queue, easing curves, and frame-by-frame stepping engine.
//!
//! Used by `super::actions`, `super::node`, and `super::scene_view`. Executes move, rotate,
//! scale, fade, hide, wait, remove, block, custom, sequence, group, and repeat actions on
//! `SCNNode` trees and dispatches completion blocks when actions finish.
//!
//! Uses `super::actions`, `super::math`, `super::node`, `super::node_hierarchy`,
//! `crate::apple::core_data::string`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: the action table, `ActionSlot` and `RunningAction`, public
//! `step_tree_actions`, `forget_node_actions`, and `node_*` action methods, and stepping helpers.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::actions::{
    action_definition, ActionDefinition, ActionKind, TIMING_EASE_IN, TIMING_EASE_IN_OUT, TIMING_EASE_OUT,
};
use super::math::{
    quaternion_from_axis_angle, quaternion_multiply, vector3_add, vector3_lerp, vector3_scale, ScnVector3, ScnVector4,
};
use super::node::{
    node_euler, node_set_euler, node_set_hidden, node_set_opacity, node_set_orientation, node_set_position,
    node_set_scale, node_state_snapshot,
};
use super::node_animations;
use super::node_hierarchy::{detach_from_parent, walk_subtree};
use super::scene_sounds;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

static NODE_ACTIONS: Mutex<Option<ActionTable>> = Mutex::new(None);
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// Less than this is no time at all.
const LEAST_TIME: f64 = 1e-9;
/// How often a repeated action may start again within one frame; the rest waits for the next one.
const MOST_REPEATS: usize = 1000;

type ActionTable = HashMap<Id, Vec<ActionSlot>>;

/// One `runAction:` call on a node, listed until it finishes or is removed.
///
/// `running` is empty only while the action is being stepped, outside the table's lock.
struct ActionSlot {
    serial: u64,
    key: Option<String>,
    action_object: Id,
    completion_block: usize,
    running: Option<RunningAction>,
    /// Whether a frame saw it before: its time starts at the first one.
    seen: bool,
}

struct RunningAction {
    definition: ActionDefinition,
    elapsed: f64,
    previous_fraction: f64,
    initial_position: Option<ScnVector3>,
    initial_euler: Option<ScnVector3>,
    initial_scale: Option<ScnVector3>,
    initial_opacity: Option<f64>,
    sequence_index: usize,
    repeat_done: usize,
    children: Vec<RunningAction>,
    started: bool,
    done: bool,
}

impl RunningAction {
    fn new(definition: ActionDefinition) -> Self {
        let children = match &definition.kind {
            ActionKind::Group(items) => items.iter().cloned().map(RunningAction::new).collect(),
            _ => Vec::new(),
        };
        Self {
            definition,
            elapsed: 0.0,
            previous_fraction: 0.0,
            initial_position: None,
            initial_euler: None,
            initial_scale: None,
            initial_opacity: None,
            sequence_index: 0,
            repeat_done: 0,
            children,
            started: false,
            done: false,
        }
    }
}

/// Advances every active `SCNAction` and animation on `root` and its non-paused descendants.
pub fn step_tree_actions(root: Id, delta_seconds: f64) {
    if root == 0 || delta_seconds < 0.0 || delta_seconds.is_nan() {
        return;
    }
    let mut nodes = Vec::new();
    walk_subtree(root, (), |node, state, _| (!state.paused).then(|| nodes.push(node)));
    for &node in &nodes {
        // Actions added by a block during this pass start on the next one.
        let serials: Vec<u64> = with_actions(|table| {
            table
                .get(&node)
                .map(|list| list.iter().map(|slot| slot.serial).collect())
                .unwrap_or_default()
        });
        for serial in serials {
            step_slot(node, serial, delta_seconds);
        }
    }
    node_animations::step(&nodes, delta_seconds);
}

/// Drops all running actions associated with a deallocated node.
pub fn forget_node_actions(node: Id) {
    let removed = with_actions(|table| table.remove(&node));
    release_completions(removed.unwrap_or_default());
}

pub(super) extern "C" fn node_run_action(this: Id, _: Sel, action: Id) {
    enqueue_node_action(this, action, None, 0);
}

pub(super) extern "C" fn node_run_action_completion(this: Id, _: Sel, action: Id, completion: usize) {
    enqueue_node_action(this, action, None, completion);
}

pub(super) extern "C" fn node_run_action_for_key(this: Id, _: Sel, action: Id, key: Id) {
    enqueue_node_action(this, action, (key != 0).then(|| string::get(key)), 0);
}

pub(super) extern "C" fn node_run_action_for_key_completion(this: Id, _: Sel, action: Id, key: Id, completion: usize) {
    enqueue_node_action(this, action, (key != 0).then(|| string::get(key)), completion);
}

pub(super) extern "C" fn node_has_actions(this: Id, _: Sel) -> bool {
    with_actions(|table| table.get(&this).is_some_and(|list| !list.is_empty()))
}

pub(super) extern "C" fn node_action_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let wanted = string::get(key);
    with_actions(|table| {
        table
            .get(&this)
            .and_then(|list| list.iter().find(|slot| slot.key.as_deref() == Some(wanted.as_str())))
            .map_or(0, |slot| slot.action_object)
    })
}

pub(super) extern "C" fn node_action_keys(this: Id, _: Sel) -> Id {
    let keys = with_actions(|table| {
        let running = table.get(&this).into_iter().flatten();
        running.filter_map(|slot| slot.key.clone()).collect::<Vec<String>>()
    });
    let keys: Vec<Id> = keys.iter().map(|key| string::hand_out(key)).collect();
    counted::autorelease(collections::array_from(&keys))
}

pub(super) extern "C" fn node_remove_action_for_key(this: Id, _: Sel, key: Id) {
    if key == 0 {
        return;
    }
    let wanted = string::get(key);
    let removed = with_actions(|table| table.get_mut(&this).map(|list| take_keyed(list, &wanted)));
    release_completions(removed.unwrap_or_default());
}

pub(super) extern "C" fn node_remove_all_actions(this: Id, _: Sel) {
    forget_node_actions(this);
}

fn with_actions<ResultType>(operation: impl FnOnce(&mut ActionTable) -> ResultType) -> ResultType {
    let mut guard = NODE_ACTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    operation(guard.get_or_insert_with(HashMap::new))
}

fn take_keyed(list: &mut Vec<ActionSlot>, key: &str) -> Vec<ActionSlot> {
    let (removed, kept) = std::mem::take(list)
        .into_iter()
        .partition(|slot| slot.key.as_deref() == Some(key));
    *list = kept;
    removed
}

/// Lets go of the completion blocks of removed actions; called without the table's lock.
fn release_completions(removed: Vec<ActionSlot>) {
    for slot in removed {
        block_release(slot.completion_block as *mut BlockHeader);
    }
}

fn enqueue_node_action(node: Id, action: Id, key: Option<String>, completion: usize) {
    if node == 0 || action == 0 {
        return;
    }
    let Some(definition) = action_definition(action) else {
        return;
    };
    let slot = ActionSlot {
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        key,
        action_object: action,
        completion_block: block_copy(completion as *mut BlockHeader) as usize,
        running: Some(RunningAction::new(definition)),
        seen: false,
    };
    let replaced = with_actions(|table| {
        let list = table.entry(node).or_default();
        let replaced = slot.key.as_deref().map(|key| take_keyed(list, key));
        list.push(slot);
        replaced
    });
    release_completions(replaced.unwrap_or_default());
}

/// Steps one listed action without holding the table's lock, since it may call the game's blocks.
fn step_slot(node: Id, serial: u64, delta_seconds: f64) {
    let taken = with_actions(|table| {
        let slot = table.get_mut(&node)?.iter_mut().find(|slot| slot.serial == serial)?;
        let seen = std::mem::replace(&mut slot.seen, true);
        Some((slot.running.take()?, seen))
    });
    let Some((mut running, seen)) = taken else {
        return;
    };
    let seconds = if seen { delta_seconds } else { 0.0 };
    let finished = step_running_action(node, &mut running, seconds).is_some();
    // A block run by the step may have removed this action; then there is nothing to put back.
    let completion = with_actions(|table| {
        let list = table.get_mut(&node)?;
        let index = list.iter().position(|slot| slot.serial == serial)?;
        if finished {
            Some(list.remove(index).completion_block)
        } else {
            list[index].running = Some(running);
            None
        }
    });
    if let Some(block) = completion {
        invoke_void_block(block);
        block_release(block as *mut BlockHeader);
    }
}

fn apply_timing(mode: isize, raw_fraction: f64) -> f64 {
    let clamped = raw_fraction.clamp(0.0, 1.0);
    let slow_start = |fraction: f64| fraction * fraction * (2.0 - fraction);
    match mode {
        TIMING_EASE_IN => slow_start(clamped),
        TIMING_EASE_OUT => 1.0 - slow_start(1.0 - clamped),
        TIMING_EASE_IN_OUT => clamped * clamped * (3.0 - 2.0 * clamped),
        _ => clamped,
    }
}

/// Moves an action on by `seconds`; gives how much of them it did not need, once it is done.
fn step_running_action(node: Id, running: &mut RunningAction, seconds: f64) -> Option<f64> {
    if running.done {
        return Some(seconds);
    }
    let speed = running.definition.speed.max(0.0);
    if speed == 0.0 {
        return None;
    }
    let left = step_kind(node, running, seconds * speed)?;
    running.done = true;
    Some(left / speed)
}

fn step_kind(node: Id, running: &mut RunningAction, seconds: f64) -> Option<f64> {
    match running.definition.kind.clone() {
        ActionKind::Sequence(items) => {
            let mut left = seconds;
            while let Some(item) = items.get(running.sequence_index) {
                if running.children.is_empty() {
                    running.children.push(RunningAction::new(item.clone()));
                }
                // The next one goes on with the time this one did not need.
                left = step_running_action(node, &mut running.children[0], left)?;
                running.children.clear();
                running.sequence_index += 1;
            }
            Some(left)
        }
        ActionKind::Group(_) => {
            // Every one goes on, also after one that is not done yet.
            let mut least = Some(seconds);
            for child in &mut running.children {
                let left = step_running_action(node, child, seconds);
                least = least.zip(left).map(|(least, left)| least.min(left));
            }
            least
        }
        ActionKind::Repeat { inner, count } => {
            let mut left = seconds;
            for _ in 0..MOST_REPEATS {
                if count.is_some_and(|limit| running.repeat_done >= limit) {
                    return Some(left);
                }
                if running.children.is_empty() {
                    running.children.push(RunningAction::new((*inner).clone()));
                }
                let after = step_running_action(node, &mut running.children[0], left)?;
                running.children.clear();
                running.repeat_done += 1;
                // An endless repeat of something that takes no time happens once a frame.
                if count.is_none() && after + LEAST_TIME >= left {
                    return None;
                }
                left = after;
            }
            None
        }
        ActionKind::SetHidden(hidden) => {
            node_set_hidden(node, hidden);
            Some(seconds)
        }
        ActionKind::RemoveFromParent => {
            detach_from_parent(node);
            Some(seconds)
        }
        ActionKind::RunBlock(block) => {
            invoke_node_block(block, node);
            Some(seconds)
        }
        ActionKind::PlaySound(source) => {
            if !std::mem::replace(&mut running.started, true) && source != 0 {
                scene_sounds::play_at(node, source);
            }
            advance(running, seconds)
        }
        ActionKind::Wait => advance(running, seconds),
        ActionKind::CustomBlock(block) => {
            let left = advance(running, seconds);
            invoke_custom_action_block(block, node, running.elapsed);
            left
        }
        kind => step_interpolated_action(node, running, seconds, kind),
    }
}

/// Adds time to an action; gives the time that is too much, once its end is reached.
fn advance(running: &mut RunningAction, seconds: f64) -> Option<f64> {
    let duration = running.definition.duration.max(0.0);
    let reached = running.elapsed + seconds;
    running.elapsed = reached.min(duration);
    // The sum of many small steps may stop a hair before the end.
    (reached + LEAST_TIME >= duration).then(|| (reached - duration).max(0.0))
}

fn step_interpolated_action(node: Id, running: &mut RunningAction, seconds: f64, kind: ActionKind) -> Option<f64> {
    let snapshot = node_state_snapshot(node);
    if !running.started {
        running.started = true;
        running.initial_position = Some(snapshot.position);
        running.initial_euler = Some(node_euler(node));
        running.initial_scale = Some(snapshot.scale);
        running.initial_opacity = Some(snapshot.opacity);
    }
    let left = advance(running, seconds);
    let raw_fraction = match left {
        Some(_) => 1.0,
        None => running.elapsed / running.definition.duration,
    };
    let mut eased = apply_timing(running.definition.timing_mode, raw_fraction);
    if running.definition.timing_function != 0 {
        eased = invoke_timing_function(running.definition.timing_function, eased);
    }
    let step_fraction = (eased - running.previous_fraction) as f32;
    running.previous_fraction = eased;
    match kind {
        ActionKind::MoveBy(delta) => {
            node_set_position(
                node,
                vector3_add(snapshot.position, vector3_scale(delta, step_fraction)),
            );
        }
        ActionKind::MoveTo(target) => {
            node_set_position(
                node,
                vector3_lerp(
                    running.initial_position.unwrap_or(snapshot.position),
                    target,
                    eased as f32,
                ),
            );
        }
        ActionKind::RotateByEuler(delta) => {
            node_set_euler(node, vector3_add(node_euler(node), vector3_scale(delta, step_fraction)));
        }
        ActionKind::RotateToEuler(target, short) => {
            let start = running.initial_euler.unwrap_or(target);
            let way = |from: f32, to: f32| match short {
                true => (to - from + PI).rem_euclid(TAU) - PI,
                false => to - from,
            };
            let turn = ScnVector3 {
                x: way(start.x, target.x),
                y: way(start.y, target.y),
                z: way(start.z, target.z),
            };
            node_set_euler(node, vector3_add(start, vector3_scale(turn, eased as f32)));
        }
        ActionKind::RotateByAxisAngle { axis, angle } => {
            let increment = quaternion_from_axis_angle(ScnVector4 {
                x: axis.x,
                y: axis.y,
                z: axis.z,
                w: angle * step_fraction,
            });
            node_set_orientation(node, quaternion_multiply(increment, snapshot.orientation));
        }
        ActionKind::ScaleBy(factor) => {
            let start = running.initial_scale.unwrap_or(snapshot.scale);
            node_set_scale(node, vector3_lerp(start, vector3_scale(start, factor), eased as f32));
        }
        ActionKind::ScaleTo(factor) => {
            let start = running.initial_scale.unwrap_or(snapshot.scale);
            node_set_scale(
                node,
                vector3_lerp(
                    start,
                    ScnVector3 {
                        x: factor,
                        y: factor,
                        z: factor,
                    },
                    eased as f32,
                ),
            );
        }
        ActionKind::FadeOpacityBy(delta) => {
            node_set_opacity(node, snapshot.opacity + delta * step_fraction as f64);
        }
        ActionKind::FadeOpacityTo(target) => {
            let start = running.initial_opacity.unwrap_or(snapshot.opacity);
            node_set_opacity(node, start + (target - start) * eased);
        }
        _ => {}
    }
    left
}

fn invoke_void_block(block: usize) {
    if block != 0 {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block);
    }
}

/// Runs the game's `float (^)(float)` timing curve, keeping the plain value if it answers NaN.
fn invoke_timing_function(block: usize, fraction: f64) -> f64 {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, f32) -> f32 = unsafe { std::mem::transmute((*header).invoke) };
    let shaped = invoke(block, fraction as f32);
    if shaped.is_finite() {
        shaped as f64
    } else {
        fraction
    }
}

fn invoke_node_block(block: usize, node: Id) {
    if block != 0 {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, node);
    }
}

fn invoke_custom_action_block(block: usize, node: Id, elapsed: f64) {
    if block != 0 {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, f64) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, node, elapsed);
    }
}
