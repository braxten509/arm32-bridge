//! `SKNode` action methods: running, finding, and removing `SKAction`s on a node.
//!
//! Used by `sprite_kit::register`, which calls `register` after `node` has defined `SKNode`;
//! `action_engine` later steps the entries these methods add.
//!
//! Uses `super::{action, action_engine, bridge, node, state}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the entry serial counter, `register`, attaching and removing helpers,
//! and the Objective-C method implementations.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use super::action::{action_spec, ActionSpec};
use super::action_engine::ActionRunner;
use super::bridge::RetainedBlock;
use super::node::read_node;
use super::state::{RunningAction, NODES};
use crate::apple::core_data::string;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// Adds the action methods to `SKNode`.
pub(super) fn register() {
    methods(
        runtime::class_named("SKNode"),
        &[
            ("runAction:", node_run_action as usize),
            ("runAction:completion:", node_run_action_completion as usize),
            ("runAction:withKey:", node_run_action_with_key as usize),
            ("hasActions", node_has_actions as usize),
            ("actionForKey:", node_action_for_key as usize),
            ("removeActionForKey:", node_remove_action_for_key as usize),
            ("removeAllActions", node_remove_all_actions as usize),
        ],
    );
}

/// Attaches a running `SKAction` onto `node` with optional key and completion block.
pub(super) fn attach_action(node: Id, action: Id, key: Option<String>, completion: Option<usize>) {
    if node == 0 || action == 0 {
        return;
    }
    let Some(spec) = action_spec(action) else {
        return;
    };
    let running = RunningAction {
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        key: key.clone(),
        action_object: action,
        runtime: Some(ActionRunner::from_spec(spec)),
        completion: completion.and_then(RetainedBlock::capture),
    };
    if let Some(replace_key) = key.as_deref() {
        remove_actions(node, |existing| existing.key.as_deref() == Some(replace_key));
    }
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    state.running_actions.push(running);
}

/// Starts an action on `node` that no `SKAction` object stands for.
pub(super) fn run_spec(node: Id, spec: ActionSpec) {
    if node == 0 {
        return;
    }
    let running = RunningAction {
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        key: None,
        action_object: 0,
        runtime: Some(ActionRunner::from_spec(spec)),
        completion: None,
    };
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        state.running_actions.push(running);
    }
}

/// Removes the matching actions, releasing their blocks only after the node table is unlocked.
fn remove_actions(node: Id, matches: impl Fn(&RunningAction) -> bool) {
    let removed: Vec<RunningAction> = {
        let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) else {
            return;
        };
        let (removed, kept) = std::mem::take(&mut state.running_actions)
            .into_iter()
            .partition(|running| matches(running));
        state.running_actions = kept;
        removed
    };
    drop(removed);
}

extern "C" fn node_run_action(this: Id, _selector: Sel, action: Id) {
    attach_action(this, action, None, None);
}

extern "C" fn node_run_action_completion(this: Id, _selector: Sel, action: Id, completion: usize) {
    attach_action(this, action, None, Some(completion));
}

extern "C" fn node_run_action_with_key(this: Id, _selector: Sel, action: Id, key: Id) {
    let key_text = if key == 0 { None } else { Some(string::get(key)) };
    attach_action(this, action, key_text, None);
}

extern "C" fn node_has_actions(this: Id, _selector: Sel) -> bool {
    read_node(this, |state| !state.running_actions.is_empty(), false)
}

extern "C" fn node_action_for_key(this: Id, _selector: Sel, key: Id) -> Id {
    let key_text = string::get(key);
    read_node(
        this,
        |state| {
            state
                .running_actions
                .iter()
                .find(|running| running.key.as_deref() == Some(key_text.as_str()))
                .map_or(0, |running| running.action_object)
        },
        0,
    )
}

extern "C" fn node_remove_action_for_key(this: Id, _selector: Sel, key: Id) {
    let key_text = string::get(key);
    remove_actions(this, |running| running.key.as_deref() == Some(key_text.as_str()));
}

extern "C" fn node_remove_all_actions(this: Id, _selector: Sel) {
    remove_actions(this, |_| true);
}
