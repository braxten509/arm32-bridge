//! Per-frame `SKAction` runner tree, composite stepping, timing curves, and sound playback.
//!
//! Used by `node` (creating `ActionRunner`s when `runAction:` is called) and `view` (stepping
//! every active node's actions during each frame's `didEvaluateActions` phase).
//!
//! Uses `super::{action, action_effects, more_actions, node_actions, node_query, state}`,
//! `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `ActionRunner` state struct, public `step_tree_actions`, composite
//! action steppers (sequence, group, repeat, sound), timing evaluation, and audio helper.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::action::{ActionKind, ActionSpec};
use super::action_effects::{apply_leaf_effect, capture_start_state};
use super::more_actions::{Began, Progress};
use super::node_actions::run_spec;
use super::node_query::find_child_by_name;
use super::sound_nodes::sound_file;
use super::state::{RunningAction, NODES};
use super::{TIMING_EASE_IN, TIMING_EASE_IN_OUT, TIMING_EASE_OUT, TIMING_LINEAR};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// Less than this is no time at all.
const LEAST_TIME: f64 = 1e-9;
const MAX_REPEAT_STEPS_PER_FRAME: usize = 64;

static WAIT_SEED: AtomicU64 = AtomicU64::new(0xA5A5_1234_9876_5432);
/// Sound players that may still be audible, so they are released only once silent.
static PLAYING_SOUNDS: Mutex<Vec<Arc<SoundPlayer>>> = Mutex::new(Vec::new());

/// An `AVAudioPlayer` started by an action, released when nothing needs it any more.
struct SoundPlayer(Id);

impl SoundPlayer {
    fn is_playing(&self) -> bool {
        runtime::send(self.0, "isPlaying", &[]) & 0xFF != 0
    }
}

impl Drop for SoundPlayer {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// Mutable execution state for one running instance of an `SKAction`.
#[derive(Clone)]
pub(super) struct ActionRunner {
    pub(super) spec: ActionSpec,
    effective_duration: f64,
    elapsed: f64,
    last_curved: f64,
    seen: bool,
    started: bool,
    pub(super) began: Began,
    pub(super) start_point: Point,
    pub(super) start_angle: f64,
    pub(super) start_scale_x: f64,
    pub(super) start_scale_y: f64,
    pub(super) start_alpha: f64,
    pub(super) start_color: [f64; 4],
    pub(super) start_blend: f64,
    pub(super) saved_texture: Id,
    pub(super) saved_size: Size,
    pub(super) last_frame_index: Option<usize>,
    sequence_index: usize,
    child_runners: Vec<ActionRunner>,
    repeat_completed: usize,
    sound_started: bool,
    sound_player: Option<Arc<SoundPlayer>>,
    done: bool,
}

impl ActionRunner {
    /// Creates a fresh runner from an `ActionSpec`.
    pub(super) fn from_spec(spec: ActionSpec) -> Self {
        let effective_duration = match &spec.kind {
            ActionKind::Wait { duration_range } if *duration_range > 0.0 => {
                let offset = (next_unit_random() - 0.5) * *duration_range;
                (spec.duration + offset).max(0.0)
            }
            _ => spec.duration.max(0.0),
        };
        Self {
            spec,
            effective_duration,
            elapsed: 0.0,
            last_curved: 0.0,
            seen: false,
            started: false,
            began: Began::default(),
            start_point: Point::default(),
            start_angle: 0.0,
            start_scale_x: 1.0,
            start_scale_y: 1.0,
            start_alpha: 1.0,
            start_color: [1.0, 1.0, 1.0, 1.0],
            start_blend: 0.0,
            saved_texture: 0,
            saved_size: Size::default(),
            last_frame_index: None,
            sequence_index: 0,
            child_runners: Vec::new(),
            repeat_completed: 0,
            sound_started: false,
            sound_player: None,
            done: false,
        }
    }
}

/// Steps all active `SKAction`s across the unpaused subtree rooted at `root`.
///
/// Never holds any internal lock across Objective-C callbacks (`runBlock:`, `customAction`,
/// `timingFunction`, or completion blocks) so game callbacks can freely mutate the scene.
pub(super) fn step_tree_actions(root: Id, delta_time: f64) {
    if root == 0 || delta_time < 0.0 || delta_time.is_nan() {
        return;
    }
    let active_nodes = collect_active_nodes(root, 1.0);
    for (node, combined_speed) in active_nodes {
        if combined_speed <= 0.0 {
            continue;
        }
        let scaled_delta = delta_time * combined_speed;
        // Actions a callback adds during this frame start on the next one.
        for serial in action_serials(node) {
            step_one_action(node, serial, scaled_delta);
        }
    }
}

/// Steps one action, leaving its entry on the node so callbacks can see, replace, or remove it.
fn step_one_action(node: Id, serial: u64, delta_time: f64) {
    let Some(mut runner) = with_running(node, serial, |running| running.runtime.take()).flatten() else {
        return;
    };
    // An action's time starts at the first frame that sees it.
    let delta_time = if std::mem::replace(&mut runner.seen, true) {
        delta_time
    } else {
        0.0
    };
    let (finished, _leftover) = step_runner(&mut runner, node, delta_time);
    if !finished {
        // An entry removed by a callback stays removed: its runner is simply dropped.
        // That happens here, after the table is unlocked, since it lets go of the action's blocks.
        let mut kept = Some(runner);
        with_running(node, serial, |running| running.runtime = kept.take());
        return;
    }
    let removed = {
        let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(|map| map.get_mut(&node)).and_then(|state| {
            let at = state
                .running_actions
                .iter()
                .position(|running| running.serial == serial)?;
            Some(state.running_actions.remove(at))
        })
    };
    // Outside the lock: the completion block may run or release anything.
    if let Some(completion) = removed.and_then(|running: RunningAction| running.completion) {
        completion.call_void();
    }
}

fn action_serials(node: Id) -> Vec<u64> {
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(|state| state.running_actions.iter().map(|running| running.serial).collect())
        .unwrap_or_default()
}

fn with_running<ResultType>(
    node: Id,
    serial: u64,
    update: impl FnOnce(&mut RunningAction) -> ResultType,
) -> Option<ResultType> {
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_mut()
        .and_then(|map| map.get_mut(&node))
        .and_then(|state| {
            state
                .running_actions
                .iter_mut()
                .find(|running| running.serial == serial)
        })
        .map(update)
}

fn collect_active_nodes(node: Id, inherited_speed: f64) -> Vec<(Id, f64)> {
    let mut collected = Vec::new();
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(map) = guard.as_ref() else {
        return collected;
    };
    let mut stack = vec![(node, inherited_speed)];
    while let Some((current, parent_speed)) = stack.pop() {
        let Some(state) = map.get(&current) else {
            continue;
        };
        if state.paused {
            continue;
        }
        let speed = parent_speed * state.speed.max(0.0);
        collected.push((current, speed));
        for &child in state.children.iter().rev() {
            stack.push((child, speed));
        }
    }
    collected
}

/// Steps `runner`, returning whether it finished and the unused time in the caller's units.
fn step_runner(runner: &mut ActionRunner, node: Id, delta_time: f64) -> (bool, f64) {
    // A finished member of a group must not apply its effect (or block) again.
    if runner.done {
        return (true, delta_time);
    }
    let speed = runner.spec.speed.max(0.0);
    let scaled_delta = bend_time(runner, delta_time * speed);
    let (finished, leftover) = match &runner.spec.kind {
        ActionKind::Sequence { .. } => step_sequence(runner, node, scaled_delta),
        ActionKind::Group { .. } => step_group(runner, node, scaled_delta),
        ActionKind::Repeat { .. } => step_repeat(runner, node, scaled_delta),
        ActionKind::RunActionOnChild { action, child_name } => {
            let target = find_child_by_name(node, child_name);
            run_spec(target, (**action).clone());
            (true, scaled_delta)
        }
        ActionKind::PlaySound { .. } => step_play_sound(runner, scaled_delta),
        _ => step_leaf(runner, node, scaled_delta),
    };
    runner.done = finished;
    (finished, if speed > 0.0 { leftover / speed } else { delta_time })
}

/// Bends the time that a list of actions sees, when the list itself starts or ends slowly.
///
/// How long the list lasts is what its actions add up to, even when it was told another duration. Time
/// after its end is not bent, so that the actions finish when a curve stops short of the whole.
fn bend_time(runner: &mut ActionRunner, seconds: f64) -> f64 {
    let lists = matches!(
        runner.spec.kind,
        ActionKind::Sequence { .. } | ActionKind::Group { .. } | ActionKind::Repeat { .. }
    );
    let straight = runner.spec.timing_mode == TIMING_LINEAR && runner.spec.timing_function.is_none();
    let whole = runner.spec.length_of_parts();
    if !lists || straight || whole <= 0.0 || !whole.is_finite() {
        return seconds;
    }
    let reached = runner.elapsed + seconds;
    runner.elapsed = reached.min(whole);
    let bent = whole * evaluate_timing(&runner.spec, runner.elapsed / whole);
    let before = std::mem::replace(&mut runner.last_curved, bent);
    bent - before + (reached - whole).max(0.0)
}

fn step_sequence(runner: &mut ActionRunner, node: Id, mut remaining: f64) -> (bool, f64) {
    if !runner.started {
        runner.started = true;
        if let ActionKind::Sequence { actions } = &runner.spec.kind {
            runner.child_runners = actions.iter().cloned().map(ActionRunner::from_spec).collect();
        }
        runner.sequence_index = 0;
    }
    while runner.sequence_index < runner.child_runners.len() {
        let index = runner.sequence_index;
        let (done, leftover) = step_runner(&mut runner.child_runners[index], node, remaining);
        if done {
            runner.sequence_index += 1;
            remaining = leftover;
            if remaining <= 0.0
                && runner.sequence_index < runner.child_runners.len()
                && runner.child_runners[runner.sequence_index].effective_duration > 0.0
            {
                return (false, 0.0);
            }
        } else {
            return (false, 0.0);
        }
    }
    (true, remaining)
}

fn step_group(runner: &mut ActionRunner, node: Id, delta_time: f64) -> (bool, f64) {
    if !runner.started {
        runner.started = true;
        if let ActionKind::Group { actions } = &runner.spec.kind {
            runner.child_runners = actions.iter().cloned().map(ActionRunner::from_spec).collect();
        }
    }
    if runner.child_runners.is_empty() {
        return (true, delta_time);
    }
    let mut all_done = true;
    let mut min_leftover = delta_time;
    for child in &mut runner.child_runners {
        let (done, leftover) = step_runner(child, node, delta_time);
        if !done {
            all_done = false;
        } else {
            min_leftover = min_leftover.min(leftover);
        }
    }
    (all_done, if all_done { min_leftover } else { 0.0 })
}

fn step_repeat(runner: &mut ActionRunner, node: Id, mut remaining: f64) -> (bool, f64) {
    let (inner_spec, target_count) = match &runner.spec.kind {
        ActionKind::Repeat { action, count } => ((**action).clone(), *count),
        _ => return (true, remaining),
    };
    if target_count == Some(0) {
        return (true, remaining);
    }
    if !runner.started {
        runner.started = true;
        runner.repeat_completed = 0;
        runner.child_runners = vec![ActionRunner::from_spec(inner_spec.clone())];
    }
    for _ in 0..MAX_REPEAT_STEPS_PER_FRAME {
        if let Some(limit) = target_count {
            if runner.repeat_completed >= limit {
                return (true, remaining);
            }
        }
        let (done, leftover) = step_runner(&mut runner.child_runners[0], node, remaining);
        if !done {
            return (false, 0.0);
        }
        runner.repeat_completed += 1;
        if let Some(limit) = target_count {
            if runner.repeat_completed >= limit {
                return (true, leftover);
            }
        }
        runner.child_runners[0] = ActionRunner::from_spec(inner_spec.clone());
        let used_no_time = leftover >= remaining;
        remaining = leftover;
        // An endless repeat of an instant action runs once per frame, as on Apple; a counted one
        // runs all its times at once.
        if used_no_time && target_count.is_none() || !used_no_time && remaining <= 0.0 {
            return (false, 0.0);
        }
    }
    (false, 0.0)
}

fn step_play_sound(runner: &mut ActionRunner, delta_time: f64) -> (bool, f64) {
    let (file_name, wait_for_completion) = match &runner.spec.kind {
        ActionKind::PlaySound {
            file_name,
            wait_for_completion,
        } => (file_name.clone(), *wait_for_completion),
        _ => return (true, delta_time),
    };
    if !runner.sound_started {
        runner.sound_started = true;
        runner.sound_player = start_bundle_sound(&file_name);
    }
    let still_playing = wait_for_completion && runner.sound_player.as_ref().is_some_and(|player| player.is_playing());
    if still_playing {
        (false, 0.0)
    } else if wait_for_completion && runner.sound_player.is_some() {
        (true, 0.0)
    } else {
        (true, delta_time)
    }
}

fn step_leaf(runner: &mut ActionRunner, node: Id, delta_time: f64) -> (bool, f64) {
    if !runner.started {
        runner.started = true;
        capture_start_state(runner, node);
    }
    let duration = runner.effective_duration;
    let next_elapsed = runner.elapsed + delta_time;
    let (clamped_elapsed, finished, leftover) = if duration <= 0.0 {
        (0.0, true, delta_time)
    } else if next_elapsed + LEAST_TIME >= duration {
        // The sum of many small steps may stop a hair before the end.
        (duration, true, (next_elapsed - duration).max(0.0))
    } else {
        (next_elapsed, false, 0.0)
    };
    let linear_progress = if duration <= 0.0 {
        1.0
    } else {
        (clamped_elapsed / duration).clamp(0.0, 1.0)
    };
    let curved = evaluate_timing(&runner.spec, linear_progress);
    let (finished, leftover) =
        if finished && duration > 0.0 && runner.spec.timing_function.is_some() && curved < 1.0 - 1e-6 {
            (false, 0.0)
        } else {
            (finished, leftover)
        };
    let delta_curved = curved - runner.last_curved;
    let before = std::mem::replace(&mut runner.elapsed, clamped_elapsed);
    runner.last_curved = curved;

    let seconds_added = clamped_elapsed - before;
    if let ActionKind::More(kind) = &runner.spec.kind {
        let progress = Progress {
            share: curved,
            share_added: delta_curved,
            seconds_added,
        };
        kind.apply(&mut runner.began, node, progress);
        return (finished, leftover);
    }
    apply_leaf_effect(runner, node, curved, delta_curved, clamped_elapsed, finished);
    (finished, leftover)
}

/// Apple's slow start.
fn ease_in(linear: f64) -> f64 {
    linear * linear * (2.0 - linear)
}

fn evaluate_timing(spec: &ActionSpec, linear: f64) -> f64 {
    if let Some(block) = spec.timing_function.as_ref() {
        return block.call_timing(linear as f32) as f64;
    }
    match spec.timing_mode {
        TIMING_EASE_IN => ease_in(linear),
        TIMING_EASE_OUT => 1.0 - ease_in(1.0 - linear),
        TIMING_EASE_IN_OUT => linear * linear * (3.0 - 2.0 * linear),
        _ => linear,
    }
}

/// A number from 0 up to 1, not 1 itself.
pub(super) fn next_unit_random() -> f64 {
    let mut state = WAIT_SEED.load(Ordering::Relaxed);
    state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    WAIT_SEED.store(state, Ordering::Relaxed);
    ((state >> 11) as f64) / ((1u64 << 53) as f64)
}

fn start_bundle_sound(file_name: &str) -> Option<Arc<SoundPlayer>> {
    release_silent_sounds();
    let candidate = sound_file(file_name)?;
    let url_class = runtime::class_named("NSURL");
    let player_class = runtime::class_named("AVAudioPlayer");
    if url_class == 0 || player_class == 0 {
        return None;
    }
    let path_string = string::make(&candidate.to_string_lossy());
    let file_url = runtime::send(url_class, "fileURLWithPath:", &[path_string]);
    if file_url == 0 {
        return None;
    }
    let allocated = runtime::send(player_class, "alloc", &[]);
    let player = runtime::send(allocated, "initWithContentsOfURL:error:", &[file_url, 0]);
    if player == 0 {
        return None;
    }
    runtime::send(player, "play", &[]);
    let shared = Arc::new(SoundPlayer(player));
    PLAYING_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(shared.clone());
    Some(shared)
}

/// Releases finished players; without this every sound effect would stay in memory.
fn release_silent_sounds() {
    let players = std::mem::take(&mut *PLAYING_SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    // Asked outside the lock, because `isPlaying` is a message.
    let audible: Vec<Arc<SoundPlayer>> = players.into_iter().filter(|player| player.is_playing()).collect();
    PLAYING_SOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extend(audible);
}
