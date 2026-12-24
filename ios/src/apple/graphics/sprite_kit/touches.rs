//! Touch routing from an `SKView` to scene nodes, and `SKNode`'s default responder behaviour.
//!
//! Used by `view` (which forwards its `touches...:withEvent:` calls here) and by
//! `sprite_kit::register`, which adds the default touch methods to `SKNode`.
//!
//! Uses `super::{bridge, node_query, scene, state}`, `crate::apple::core_data::collections`,
//! `crate::apple::screens::views`, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table of which node each finger started on, `register`,
//! `forward_touches`, hit testing, and `SKNode`'s touch methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bridge::{class_is, send_point_for_object};
use super::node_query::{nodes_at_point_in, parent_of, scene_of};
use super::scene::{convert_point_from_view, scene_view};
use super::state::NODES;
use crate::apple::core_data::collections;
use crate::apple::screens::views::pass_touch;
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const BEGAN: &str = "touchesBegan:withEvent:";
const MOVED: &str = "touchesMoved:withEvent:";
const ENDED: &str = "touchesEnded:withEvent:";
const CANCELLED: &str = "touchesCancelled:withEvent:";

/// The node each finger started on: later events of that finger go to the same node.
static TOUCH_TARGETS: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

/// Gives `SKNode` touch methods that pass unhandled touches up the node tree and into UIKit.
pub(super) fn register() {
    methods(
        runtime::class_named("SKNode"),
        &[
            (BEGAN, node_touches_began as usize),
            (MOVED, node_touches_moved as usize),
            (ENDED, node_touches_ended as usize),
            (CANCELLED, node_touches_cancelled as usize),
        ],
    );
}

/// Delivers `view`'s touches to the nodes of `scene`, or on up UIKit's chain without one.
pub(super) fn forward_touches(view: Id, scene: Id, selector_name: &'static str, touches: Id, event: Id) {
    if scene == 0 {
        pass_touch(view, selector_name, touches, event);
        return;
    }
    let members = collections::array_items(runtime::send(touches, "allObjects", &[]));
    let mut groups: Vec<(Id, Vec<Id>)> = Vec::new();
    for touch in members {
        let target = target_of(view, scene, selector_name, touch);
        match groups.iter_mut().find(|(node, _)| *node == target) {
            Some((_, list)) => list.push(touch),
            None => groups.push((target, vec![touch])),
        }
    }
    let single_group = groups.len() == 1;
    for (target, list) in groups {
        let set = if single_group { touches } else { extras::set_from(&list) };
        if runtime::responds(target, selector_name) {
            runtime::send(target, selector_name, &[set, event]);
        }
    }
}

fn target_of(view: Id, scene: Id, selector_name: &str, touch: Id) -> Id {
    let remembered = {
        let mut guard = TOUCH_TARGETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let targets = guard.get_or_insert_with(HashMap::new);
        match selector_name {
            BEGAN => None,
            MOVED => targets.get(&touch).copied(),
            _ => targets.remove(&touch),
        }
    };
    // A node left behind by a scene change no longer takes the finger's events.
    if let Some(node) = remembered.filter(|&node| scene_of(node) == scene) {
        return node;
    }
    let target = hit_target(view, scene, touch);
    if selector_name == BEGAN {
        TOUCH_TARGETS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(touch, target);
    }
    target
}

/// The frontmost node under `touch` that accepts interaction, else the scene.
fn hit_target(view: Id, scene: Id, touch: Id) -> Id {
    let view_point = send_point_for_object(touch, "locationInView:", view);
    let scene_point = convert_point_from_view(scene, view, view_point);
    for candidate in nodes_at_point_in(scene, scene_point) {
        let interactive = NODES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|map| map.get(&candidate))
            .is_some_and(|state| state.user_interaction_enabled);
        if interactive {
            return candidate;
        }
    }
    scene
}

/// What `UIResponder` does by default: hand the touches to the parent, then to the view's chain.
fn pass_up(node: Id, selector_name: &'static str, touches: Id, event: Id) {
    let parent = parent_of(node);
    if parent != 0 {
        if runtime::responds(parent, selector_name) {
            runtime::send(parent, selector_name, &[touches, event]);
        }
    } else if class_is(node, "SKScene") {
        let view = scene_view(node);
        if view != 0 {
            pass_touch(view, selector_name, touches, event);
        }
    }
}

extern "C" fn node_touches_began(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_up(this, BEGAN, touches, event);
}

extern "C" fn node_touches_moved(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_up(this, MOVED, touches, event);
}

extern "C" fn node_touches_ended(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_up(this, ENDED, touches, event);
}

extern "C" fn node_touches_cancelled(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_up(this, CANCELLED, touches, event);
}
