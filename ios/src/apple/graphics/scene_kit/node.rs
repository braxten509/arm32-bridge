//! `SCNNode` scene graph storage, synchronized 3D transform math, and bounding-box helpers.
//!
//! Used by `super::register`, `super::node_methods`, `super::node_hierarchy`, `super::actions`,
//! `super::physics`, `super::scene_queries`, and `super::renderer`. Owns the per-node state table
//! and exposes Rust helpers for computing local/world matrices and bounding volumes.
//!
//! Uses `super::actions`, `super::geometry`, `super::math`, `super::node_hierarchy`,
//! `super::{node_methods, node_vectors, node_world}`, `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: node table and `NodeState`, `register`, state/transform helpers
//! (`with_node`, `node_local_matrix`, `node_world_matrix`, `node_set_*`, `node_local_bounds`,
//! `box_corners`, `expand_bounds`, `forget_node`).

use std::collections::HashMap;
use std::sync::Mutex;

use super::action_runner;
use super::geometry;
use super::math::{
    matrix4_compose, matrix4_invert, matrix4_multiply, matrix4_transform_point, quaternion_from_euler,
    quaternion_normalize, quaternion_to_euler, vector3_length, vector3_sub, ScnBoundingBox, ScnMatrix4, ScnVector3,
    ScnVector4, MATRIX4_IDENTITY, QUATERNION_IDENTITY, VECTOR3_ONE, VECTOR3_ZERO,
};
use super::node_animations;
use super::node_hierarchy;
use super::{node_methods, node_vectors, node_world};
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::Id;

const NODE_INSTANCE_SIZE: usize = 8;
const DEFAULT_CATEGORY_MASK: usize = 1;

static NODE_TABLE: Mutex<Option<HashMap<Id, NodeState>>> = Mutex::new(None);

/// Per-node scene graph hierarchy, transform components, attachments, and visibility state.
#[derive(Clone)]
pub struct NodeState {
    pub parent: Id,
    pub children: Vec<Id>,
    pub position: ScnVector3,
    pub orientation: ScnVector4,
    /// The turn just as the game gave it, which it gets back: many angles give the same turn.
    pub euler: Option<ScnVector3>,
    pub rotation: Option<ScnVector4>,
    pub scale: ScnVector3,
    pub pivot: ScnMatrix4,
    pub custom_transform: Option<ScnMatrix4>,
    pub geometry: Id,
    pub camera: Id,
    pub light: Id,
    pub physics_body: Id,
    pub hidden: bool,
    pub opacity: f64,
    pub rendering_order: isize,
    pub casts_shadow: bool,
    pub category_bit_mask: usize,
    pub paused: bool,
    pub custom_bounds: Option<ScnBoundingBox>,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            parent: 0,
            children: Vec::new(),
            position: VECTOR3_ZERO,
            orientation: QUATERNION_IDENTITY,
            euler: None,
            rotation: None,
            scale: VECTOR3_ONE,
            pivot: MATRIX4_IDENTITY,
            custom_transform: None,
            geometry: 0,
            camera: 0,
            light: 0,
            physics_body: 0,
            hidden: false,
            opacity: 1.0,
            rendering_order: 0,
            casts_shadow: true,
            category_bit_mask: DEFAULT_CATEGORY_MASK,
            paused: false,
            custom_bounds: None,
        }
    }
}

/// Defines `SCNNode` and wires its transform, attachment, hierarchy, bounds, and action methods.
pub(super) fn register() {
    let node_class = define_class("SCNNode", "NSObject", NODE_INSTANCE_SIZE);
    node_methods::register_methods(node_class);
    node_world::register_methods(node_class);
    node_vectors::register_methods(node_class);
    node_hierarchy::register_methods(node_class);
}

/// Runs `operation` with read-only access to `node`'s state, creating a default entry if absent.
///
/// While `node_animations::presenting` runs, an animated node shows its moving values.
pub fn with_node<ResultType>(node: Id, operation: impl FnOnce(&NodeState) -> ResultType) -> ResultType {
    if let Some(state) = node_animations::shown(node) {
        return operation(&state);
    }
    let mut guard = NODE_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table.entry(node).or_default();
    operation(state)
}

/// Runs `operation` with mutable access to `node`'s state, creating a default entry if absent.
pub fn with_node_mut<ResultType>(node: Id, operation: impl FnOnce(&mut NodeState) -> ResultType) -> ResultType {
    let mut guard = NODE_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table.entry(node).or_default();
    operation(state)
}

/// Returns a cloned snapshot of `node`'s state.
pub fn node_state_snapshot(node: Id) -> NodeState {
    if node == 0 {
        return NodeState::default();
    }
    with_node(node, Clone::clone)
}

/// Returns `node`'s local `transform` matrix (without pivot).
pub fn node_local_matrix(node: Id) -> ScnMatrix4 {
    if node == 0 {
        return MATRIX4_IDENTITY;
    }
    with_node(node, |state| {
        state
            .custom_transform
            .unwrap_or_else(|| matrix4_compose(state.position, state.orientation, state.scale))
    })
}

/// Returns `node`'s effective local-to-parent matrix (`inverse(pivot) * transform`).
pub fn node_effective_local_matrix(node: Id) -> ScnMatrix4 {
    if node == 0 {
        return MATRIX4_IDENTITY;
    }
    state_effective_matrix(&node_state_snapshot(node))
}

/// The same for a node that looks like `state`.
pub(super) fn state_effective_matrix(state: &NodeState) -> ScnMatrix4 {
    let local = state
        .custom_transform
        .unwrap_or_else(|| matrix4_compose(state.position, state.orientation, state.scale));
    if state.pivot.values == MATRIX4_IDENTITY.values {
        local
    } else {
        matrix4_multiply(matrix4_invert(state.pivot), local)
    }
}

/// Computes `node`'s world transform matrix by walking its ancestor chain to the root.
pub fn node_world_matrix(node: Id) -> ScnMatrix4 {
    if node == 0 {
        return MATRIX4_IDENTITY;
    }
    let mut chain = Vec::new();
    let mut current = node;
    let mut depth = 0usize;
    while current != 0 && depth < 512 {
        chain.push(current);
        let parent = with_node(current, |state| state.parent);
        if parent == current {
            break;
        }
        current = parent;
        depth += 1;
    }
    let mut world = MATRIX4_IDENTITY;
    for ancestor in chain.into_iter().rev() {
        world = matrix4_multiply(node_effective_local_matrix(ancestor), world);
    }
    world
}

/// Updates `node`'s local position directly (used by actions and physics).
pub fn node_set_position(node: Id, position: ScnVector3) {
    if node == 0 {
        return;
    }
    with_node_mut(node, |state| {
        state.position = position;
        state.custom_transform = None;
    });
}

/// Updates `node`'s local quaternion orientation directly (used by actions and physics).
pub fn node_set_orientation(node: Id, orientation: ScnVector4) {
    if node == 0 {
        return;
    }
    with_node_mut(node, |state| {
        let orientation = quaternion_normalize(orientation);
        if orientation != state.orientation {
            (state.euler, state.rotation) = (None, None);
        }
        state.orientation = orientation;
        state.custom_transform = None;
    });
}

/// `node`'s turn as angles around X, Y and Z.
pub fn node_euler(node: Id) -> ScnVector3 {
    with_node(node, |state| {
        state.euler.unwrap_or_else(|| quaternion_to_euler(state.orientation))
    })
}

/// Turns `node` by angles around X, Y and Z, which it keeps as they are.
pub fn node_set_euler(node: Id, euler: ScnVector3) {
    node_set_orientation(node, quaternion_from_euler(euler));
    with_node_mut(node, |state| (state.euler, state.rotation) = (Some(euler), None));
}

/// Updates `node`'s local scale directly (used by actions).
pub fn node_set_scale(node: Id, scale: ScnVector3) {
    if node == 0 {
        return;
    }
    with_node_mut(node, |state| {
        state.scale = scale;
        state.custom_transform = None;
    });
}

/// Updates `node`'s opacity directly (used by actions).
pub fn node_set_opacity(node: Id, opacity: f64) {
    if node == 0 {
        return;
    }
    with_node_mut(node, |state| {
        state.opacity = opacity.clamp(0.0, 1.0);
    });
}

/// Updates `node`'s hidden flag directly (used by actions).
pub fn node_set_hidden(node: Id, hidden: bool) {
    if node == 0 {
        return;
    }
    with_node_mut(node, |state| {
        state.hidden = hidden;
    });
}

/// Sets `node`'s world-space position by converting into its parent's coordinate space.
pub fn node_set_world_position(node: Id, world_position: ScnVector3) {
    if node == 0 {
        return;
    }
    let parent = with_node(node, |state| state.parent);
    let local_position = if parent == 0 {
        world_position
    } else {
        matrix4_transform_point(matrix4_invert(node_world_matrix(parent)), world_position)
    };
    node_set_position(node, local_position);
}

/// Computes `node`'s local-space bounding box from its custom bounds, geometry, or children.
pub fn node_local_bounds(node: Id) -> Option<ScnBoundingBox> {
    if node == 0 {
        return None;
    }
    let state = node_state_snapshot(node);
    if let Some(custom) = state.custom_bounds {
        return Some(custom);
    }
    let mut combined = if state.geometry != 0 {
        geometry::geometry_bounds(state.geometry)
    } else {
        None
    };
    for child in state.children {
        if let Some(child_box) = node_local_bounds(child) {
            let child_matrix = node_effective_local_matrix(child);
            for corner in box_corners(child_box) {
                combined = Some(expand_bounds(combined, matrix4_transform_point(child_matrix, corner)));
            }
        }
    }
    combined
}

/// The ball around `node`'s own shape and everything below it, as a centre and a radius.
pub fn node_bounding_ball(node: Id) -> Option<(ScnVector3, f32)> {
    let bounds = node_local_bounds(node)?;
    let state = node_state_snapshot(node);
    if state.geometry != 0 && state.children.is_empty() && state.custom_bounds.is_none() {
        return geometry::geometry_ball(state.geometry);
    }
    let center = bounds_center(bounds);
    Some((center, vector3_length(vector3_sub(bounds.maximum, center))))
}

pub fn bounds_center(bounds: ScnBoundingBox) -> ScnVector3 {
    ScnVector3 {
        x: (bounds.minimum.x + bounds.maximum.x) * 0.5,
        y: (bounds.minimum.y + bounds.maximum.y) * 0.5,
        z: (bounds.minimum.z + bounds.maximum.z) * 0.5,
    }
}

/// Returns the 8 corner vertices of an axis-aligned bounding box.
pub fn box_corners(bounds: ScnBoundingBox) -> [ScnVector3; 8] {
    let (minimum, maximum) = (bounds.minimum, bounds.maximum);
    [
        ScnVector3 {
            x: minimum.x,
            y: minimum.y,
            z: minimum.z,
        },
        ScnVector3 {
            x: maximum.x,
            y: minimum.y,
            z: minimum.z,
        },
        ScnVector3 {
            x: minimum.x,
            y: maximum.y,
            z: minimum.z,
        },
        ScnVector3 {
            x: maximum.x,
            y: maximum.y,
            z: minimum.z,
        },
        ScnVector3 {
            x: minimum.x,
            y: minimum.y,
            z: maximum.z,
        },
        ScnVector3 {
            x: maximum.x,
            y: minimum.y,
            z: maximum.z,
        },
        ScnVector3 {
            x: minimum.x,
            y: maximum.y,
            z: maximum.z,
        },
        ScnVector3 {
            x: maximum.x,
            y: maximum.y,
            z: maximum.z,
        },
    ]
}

/// Expands an optional bounding box to include `point`.
pub fn expand_bounds(current: Option<ScnBoundingBox>, point: ScnVector3) -> ScnBoundingBox {
    match current {
        Some(bounds) => ScnBoundingBox {
            minimum: ScnVector3 {
                x: bounds.minimum.x.min(point.x),
                y: bounds.minimum.y.min(point.y),
                z: bounds.minimum.z.min(point.z),
            },
            maximum: ScnVector3 {
                x: bounds.maximum.x.max(point.x),
                y: bounds.maximum.y.max(point.y),
                z: bounds.maximum.z.max(point.z),
            },
        },
        None => ScnBoundingBox {
            minimum: point,
            maximum: point,
        },
    }
}

/// Removes stored `NodeState` when a node is deallocated.
pub(super) fn forget_node(node: Id) {
    if let Some(table) = NODE_TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&node);
    }
    action_runner::forget_node_actions(node);
}
