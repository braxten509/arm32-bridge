//! `SCNNode` hierarchy management, search, block enumeration, coordinate conversion, and cloning.
//!
//! Used by `super::node` (`register_methods`) and `super::renderer`/`super::physics` for walking
//! scene trees. Implements parent/child linking, recursive name and predicate lookup, coordinate
//! space conversion between arbitrary nodes, and `clone` / `flattenedClone`.
//!
//! Uses `super::math`, `super::node`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `register_methods`, shared hierarchy helpers (`collect_subtree_nodes`,
//! `walk_subtree`, `detach_from_parent`), and Objective-C hierarchy, search, conversion, and
//! cloning methods.

use std::collections::HashSet;

use super::math::{
    matrix4_invert, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point, ScnMatrix4, ScnVector3,
    MATRIX4_IDENTITY,
};
use super::node::{node_state_snapshot, node_world_matrix, with_node, with_node_mut, NodeState};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Attaches hierarchy, search, enumeration, coordinate conversion, and cloning methods to `SCNNode`.
pub(super) fn register_methods(node_class: Class) {
    methods(
        node_class,
        &[
            ("parentNode", node_parent as usize),
            ("childNodes", node_child_nodes as usize),
            ("addChildNode:", node_add_child as usize),
            ("insertChildNode:atIndex:", node_insert_child as usize),
            ("removeFromParentNode", node_remove_from_parent as usize),
            ("replaceChildNode:with:", node_replace_child as usize),
            ("childNodeWithName:recursively:", node_child_with_name as usize),
            ("childNodesPassingTest:", node_children_passing_test as usize),
            ("enumerateChildNodesUsingBlock:", node_enumerate_child_nodes as usize),
            ("enumerateHierarchyUsingBlock:", node_enumerate_hierarchy as usize),
            ("convertPosition:toNode:", node_convert_position_to as usize),
            ("convertPosition:fromNode:", node_convert_position_from as usize),
            ("convertVector:toNode:", node_convert_vector_to as usize),
            ("convertVector:fromNode:", node_convert_vector_from as usize),
            ("convertTransform:toNode:", node_convert_transform_to as usize),
            ("convertTransform:fromNode:", node_convert_transform_from as usize),
            ("clone", node_clone as usize),
            ("flattenedClone", node_flattened_clone as usize),
            ("copyWithZone:", node_copy_with_zone as usize),
        ],
    );
}

/// Collects `root` and all descendants in pre-order traversal, guarding against cycles.
pub fn collect_subtree_nodes(root: Id) -> Vec<Id> {
    let mut found = Vec::new();
    walk_subtree(root, (), |node, _, _| {
        found.push(node);
        Some(())
    });
    found
}

/// Visits `root` and its descendants in pre-order, handing each parent's answer to its children.
///
/// When `visit` gives `None`, that node's whole subtree is left out.
pub fn walk_subtree<Inherited: Clone>(
    root: Id,
    initial: Inherited,
    mut visit: impl FnMut(Id, &NodeState, &Inherited) -> Option<Inherited>,
) {
    let mut visited = HashSet::new();
    let mut stack = vec![(root, initial)];
    while let Some((current, inherited)) = stack.pop() {
        if current == 0 || !visited.insert(current) {
            continue;
        }
        let state = node_state_snapshot(current);
        if let Some(passed_on) = visit(current, &state, &inherited) {
            for &child in state.children.iter().rev() {
                stack.push((child, passed_on.clone()));
            }
        }
    }
}

/// Detaches `child` from its current parent node if it has one.
pub fn detach_from_parent(child: Id) {
    if child == 0 {
        return;
    }
    let old_parent = with_node_mut(child, |state| {
        let previous = state.parent;
        state.parent = 0;
        previous
    });
    if old_parent != 0 {
        with_node_mut(old_parent, |state| {
            state.children.retain(|&entry| entry != child);
        });
        counted::release(child);
    }
}

fn attach_child_at(parent: Id, child: Id, index: Option<usize>) {
    // Apple refuses to make a node a child of itself or of one of its own descendants.
    if parent == 0 || child == 0 || is_self_or_ancestor(child, parent) {
        return;
    }
    // Kept before leaving the old parent, whose release could otherwise be the last one.
    counted::keep(child);
    detach_from_parent(child);
    with_node_mut(child, |state| {
        state.parent = parent;
    });
    with_node_mut(parent, |state| {
        let clamped = match index {
            Some(position) => position.min(state.children.len()),
            None => state.children.len(),
        };
        state.children.insert(clamped, child);
    });
}

fn is_self_or_ancestor(candidate: Id, node: Id) -> bool {
    let mut current = node;
    let mut seen = HashSet::new();
    while current != 0 && seen.insert(current) {
        if current == candidate {
            return true;
        }
        current = with_node(current, |state| state.parent);
    }
    false
}

fn node_name_text(node: Id) -> String {
    let name_object = property_get(node, "scnNodeName").unwrap_or(0) as Id;
    if name_object == 0 {
        String::new()
    } else {
        string::get(name_object)
    }
}

fn convert_matrix_between(source: Id, target: Id) -> ScnMatrix4 {
    let source_world = if source == 0 {
        MATRIX4_IDENTITY
    } else {
        node_world_matrix(source)
    };
    if target == 0 {
        source_world
    } else {
        matrix4_multiply(source_world, matrix4_invert(node_world_matrix(target)))
    }
}

fn clone_single_node(source: Id, recursive: bool) -> Id {
    let node_class = runtime::lock().class_of(source);
    let cloned = runtime::send(runtime::send(node_class, "alloc", &[]), "init", &[]);
    let snapshot = node_state_snapshot(source);
    with_node_mut(cloned, |state| {
        state.position = snapshot.position;
        state.orientation = snapshot.orientation;
        (state.euler, state.rotation) = (snapshot.euler, snapshot.rotation);
        state.scale = snapshot.scale;
        state.pivot = snapshot.pivot;
        state.custom_transform = snapshot.custom_transform;
        state.geometry = snapshot.geometry;
        state.camera = snapshot.camera;
        state.light = snapshot.light;
        state.physics_body = snapshot.physics_body;
        state.hidden = snapshot.hidden;
        state.opacity = snapshot.opacity;
        state.rendering_order = snapshot.rendering_order;
        state.casts_shadow = snapshot.casts_shadow;
        state.category_bit_mask = snapshot.category_bit_mask;
        state.paused = snapshot.paused;
        state.custom_bounds = snapshot.custom_bounds;
    });
    for key in [
        "scnNodeName",
        "scnNodeGeometry",
        "scnNodeCamera",
        "scnNodeLight",
        "scnNodePhysicsBody",
        "scnNodeFilters",
        "scnNodeConstraints",
    ] {
        let value = property_get(source, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(cloned, key, value);
        }
    }
    if recursive {
        for child in snapshot.children {
            let child_clone = clone_single_node(child, true);
            attach_child_at(cloned, child_clone, None);
            counted::release(child_clone);
        }
    }
    cloned
}

extern "C" fn node_parent(this: Id, _: Sel) -> Id {
    with_node(this, |state| state.parent)
}

extern "C" fn node_child_nodes(this: Id, _: Sel) -> Id {
    let children = with_node(this, |state| state.children.clone());
    collections::array_autoreleased(&children)
}

extern "C" fn node_add_child(this: Id, _: Sel, child: Id) {
    attach_child_at(this, child, None);
}

extern "C" fn node_insert_child(this: Id, _: Sel, child: Id, index: usize) {
    attach_child_at(this, child, Some(index));
}

extern "C" fn node_remove_from_parent(this: Id, _: Sel) {
    detach_from_parent(this);
}

extern "C" fn node_replace_child(this: Id, _: Sel, old_child: Id, new_child: Id) {
    if this == 0 || old_child == 0 || new_child == 0 || old_child == new_child {
        return;
    }
    let position = with_node(this, |state| {
        state.children.iter().position(|&entry| entry == old_child)
    });
    if let Some(index) = position {
        detach_from_parent(old_child);
        attach_child_at(this, new_child, Some(index));
    }
}

extern "C" fn node_child_with_name(this: Id, _: Sel, name: Id, recursively: u8) -> Id {
    if this == 0 || name == 0 {
        return 0;
    }
    let wanted = string::get(name);
    let children = with_node(this, |state| state.children.clone());
    for child in &children {
        if node_name_text(*child) == wanted {
            return *child;
        }
    }
    if recursively != 0 {
        for child in children {
            let found = node_child_with_name(child, 0, name, 1);
            if found != 0 {
                return found;
            }
        }
    }
    0
}

extern "C" fn node_children_passing_test(this: Id, _: Sel, predicate: usize) -> Id {
    if this == 0 || predicate == 0 {
        return collections::array_autoreleased(&[]);
    }
    let header = predicate as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let descendants = collect_subtree_nodes(this);
    let mut matches = Vec::new();
    let mut stop = 0u8;
    for candidate in descendants.into_iter().skip(1) {
        if invoke(predicate, candidate, &mut stop) != 0 {
            matches.push(candidate);
        }
        if stop != 0 {
            break;
        }
    }
    collections::array_autoreleased(&matches)
}

extern "C" fn node_enumerate_child_nodes(this: Id, _: Sel, block: usize) {
    if this == 0 || block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let descendants = collect_subtree_nodes(this);
    let mut stop = 0u8;
    for candidate in descendants.into_iter().skip(1) {
        invoke(block, candidate, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn node_enumerate_hierarchy(this: Id, _: Sel, block: usize) {
    if this == 0 || block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let nodes = collect_subtree_nodes(this);
    let mut stop = 0u8;
    for candidate in nodes {
        invoke(block, candidate, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

pub(super) extern "C" fn node_convert_position_to(this: Id, _: Sel, position: ScnVector3, target: Id) -> ScnVector3 {
    matrix4_transform_point(convert_matrix_between(this, target), position)
}

pub(super) extern "C" fn node_convert_position_from(this: Id, _: Sel, position: ScnVector3, source: Id) -> ScnVector3 {
    matrix4_transform_point(convert_matrix_between(source, this), position)
}

pub(super) extern "C" fn node_convert_vector_to(this: Id, _: Sel, vector: ScnVector3, target: Id) -> ScnVector3 {
    matrix4_transform_direction(convert_matrix_between(this, target), vector)
}

pub(super) extern "C" fn node_convert_vector_from(this: Id, _: Sel, vector: ScnVector3, source: Id) -> ScnVector3 {
    matrix4_transform_direction(convert_matrix_between(source, this), vector)
}

pub(super) extern "C" fn node_convert_transform_to(this: Id, _: Sel, transform: ScnMatrix4, target: Id) -> ScnMatrix4 {
    matrix4_multiply(transform, convert_matrix_between(this, target))
}

pub(super) extern "C" fn node_convert_transform_from(
    this: Id,
    _: Sel,
    transform: ScnMatrix4,
    source: Id,
) -> ScnMatrix4 {
    matrix4_multiply(transform, convert_matrix_between(source, this))
}

extern "C" fn node_clone(this: Id, _: Sel) -> Id {
    counted::autorelease(clone_single_node(this, true))
}

extern "C" fn node_flattened_clone(this: Id, _: Sel) -> Id {
    counted::autorelease(clone_single_node(this, true))
}

extern "C" fn node_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    clone_single_node(this, false)
}
