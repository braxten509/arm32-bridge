//! `-[SKNode copyWithZone:]`: a deep copy of a node, its subclass state, and its children.
//!
//! Used by `sprite_kit::register`, which calls `register` after `node` has defined `SKNode`; games
//! copy template sprites, emitters, and physics bodies this way.
//!
//! Uses `super::{node, state, tile_maps}`, `crate::apple::graphics::drawing`, `crate::apple::shared::object`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the table copy helper, the copy method itself, and the check
//! that says a copy equals its original.

use std::collections::HashMap;
use std::sync::Mutex;

use super::node::{ensure_node, node_add_child, node_set_physics_body, read_node};
use super::sound_nodes::copy_sound;
use super::state::{NodeState, EMITTERS, LABELS, NODES, SHAPES, SPRITES};
use super::tile_maps::copy_map;
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Adds `copyWithZone:` and `isEqualToNode:` to `SKNode`.
pub(super) fn register() {
    methods(
        runtime::class_named("SKNode"),
        &[
            ("copyWithZone:", node_copy_with_zone as usize),
            ("isEqualToNode:", node_is_equal as usize),
        ],
    );
}

/// Duplicates `source`'s row of `table` for `copy`, never holding the lock twice.
fn copy_row<Row: Clone>(table: &Mutex<Option<HashMap<Id, Row>>>, source: Id, copy: Id, adjust: impl FnOnce(&mut Row)) {
    let row = table
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&source).cloned());
    if let Some(mut row) = row {
        adjust(&mut row);
        table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(copy, row);
    }
}

extern "C" fn node_copy_with_zone(this: Id, _selector: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copy = ensure_node(runtime::alloc_instance(class));
    let mut copied_state = read_node(this, Clone::clone, NodeState::default());
    let original_children = std::mem::take(&mut copied_state.children);
    let original_body = std::mem::replace(&mut copied_state.physics_body, 0);
    copied_state.parent = 0;
    copied_state.running_actions.retain(|running| running.runtime.is_some());
    NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(copy, copied_state);
    copy_row(&SPRITES, this, copy, |_| {});
    copy_row(&LABELS, this, copy, |_| {});
    copy_row(&SHAPES, this, copy, |shape| {
        // Each shape owns its path, because `setPath:` releases the one it replaces.
        if shape.path != 0 {
            shape.path = drawing::path_copy(shape.path);
        }
    });
    copy_row(&EMITTERS, this, copy, |emitter| {
        emitter.particles.clear();
        emitter.emitted_count = 0;
        emitter.emit_accumulator = 0.0;
    });
    copy_map(this, copy);
    copy_sound(this, copy);
    if original_body != 0 {
        let body_copy = runtime::send(original_body, "copy", &[]);
        node_set_physics_body(copy, 0, body_copy);
    }
    for child in original_children {
        let child_copy = runtime::send(child, "copy", &[]);
        if child_copy != 0 {
            node_add_child(copy, 0, child_copy);
            // The copy's parent holds it now.
            counted::release(child_copy);
        }
    }
    copy
}

/// Whether two nodes, and everything below them, are of the same kind and stand the same way.
fn alike(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let same_class = {
        let known = runtime::lock();
        known.class_of(first) == known.class_of(second)
    };
    if !same_class {
        return false;
    }
    let [one, other] = [first, second].map(|node| read_node(node, Clone::clone, NodeState::default()));
    let place = |state: &NodeState| {
        let turned = [state.z_position, state.z_rotation, state.x_scale, state.y_scale];
        (state.position.x, state.position.y, turned, state.alpha, state.speed)
    };
    place(&one) == place(&other)
        && one.name == other.name
        && one.hidden == other.hidden
        && one.children.len() == other.children.len()
        && one
            .children
            .iter()
            .zip(&other.children)
            .all(|(&first, &second)| alike(first, second))
}

extern "C" fn node_is_equal(this: Id, _selector: Sel, other: Id) -> bool {
    alike(this, other)
}
