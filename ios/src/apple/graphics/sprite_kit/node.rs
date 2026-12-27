//! `SKNode` class registration, properties, hierarchy management, actions, and copying.
//!
//! Used by `sprite_kit::register` and all node subclasses (`sprites`, `shapes_and_labels`,
//! `emitters`, `extra_nodes`, `scene`) as the base `UIResponder` scene-graph class. Its action,
//! copy, and touch methods live in `node_actions`, `node_copy`, and `touches`.
//!
//! Uses `super::{bridge, node_query, physics, scene, state}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: shared node mutation helpers (`ensure_node`, `remove_node_from_parent`),
//! `register`, and `SKNode` Objective-C method implementations.

use std::collections::HashMap;

use super::bridge::{attach_protocols, class_is};
use super::node_query::{
    accumulated_frame, children_of, find_child_by_name, local_content_rect, matching_nodes, node_frame,
    nodes_at_point_in, parent_of, point_in_rect, rects_intersect, scene_of, transform_rect, world_transform,
    MAX_TREE_DEPTH,
};
use super::physics;
use super::state::{NodeState, NODES};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Point, Rect, IDENTITY};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Ensures `node` has an entry in `NODES` and returns `node`.
pub(super) fn ensure_node(node: Id) -> Id {
    if node != 0 {
        NODES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(node)
            .or_default();
    }
    node
}

/// Detaches `node` from its parent's child list and clears `node`'s parent link.
pub(super) fn remove_node_from_parent(node: Id) {
    if node == 0 {
        return;
    }
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(map) = guard.as_mut() else {
        return;
    };
    let parent = match map.get_mut(&node) {
        Some(state) => {
            let old_parent = state.parent;
            state.parent = 0;
            old_parent
        }
        None => 0,
    };
    if parent != 0 {
        if let Some(parent_state) = map.get_mut(&parent) {
            parent_state.children.retain(|&child| child != node);
        }
        drop(guard);
        // Its parent held it.
        counted::release(node);
    }
}

/// One of the game's own nodes has ended: its children are let go. `state::cleanup_object` drops the rest.
fn node_ended(node: Id) {
    let ended = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|map| map.contains_key(&node));
    if !ended {
        return;
    }
    node_remove_all_children(node, 0);
    if read_node(node, |state| state.physics_body, 0) != 0 {
        node_set_physics_body(node, 0, 0);
    }
}

/// Registers `SKNode` as a subclass of `UIResponder` conforming to `NSCopying` and `NSCoding`.
pub(super) fn register() {
    runtime::on_object_finished(node_ended);
    let node_class = define_class("SKNode", "UIResponder", OBJECT_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(node_class, |_| {});
    attach_protocols(node_class, &["NSCopying", "NSCoding"]);
    class_methods(node_class, &[("node", node_factory as usize)]);
    methods(
        node_class,
        &[
            ("init", node_init as usize),
            ("encodeWithCoder:", node_encode_with_coder as usize),
            ("nextResponder", node_next_responder as usize),
            ("position", node_position as usize),
            ("setPosition:", node_set_position as usize),
            ("zPosition", node_z_position as usize),
            ("setZPosition:", node_set_z_position as usize),
            ("zRotation", node_z_rotation as usize),
            ("setZRotation:", node_set_z_rotation as usize),
            ("xScale", node_x_scale as usize),
            ("setXScale:", node_set_x_scale as usize),
            ("yScale", node_y_scale as usize),
            ("setYScale:", node_set_y_scale as usize),
            ("setScale:", node_set_scale as usize),
            ("speed", node_speed as usize),
            ("setSpeed:", node_set_speed as usize),
            ("alpha", node_alpha as usize),
            ("setAlpha:", node_set_alpha as usize),
            ("isHidden", node_is_hidden as usize),
            ("setHidden:", node_set_hidden as usize),
            ("isPaused", node_is_paused as usize),
            ("setPaused:", node_set_paused as usize),
            ("isUserInteractionEnabled", node_user_interaction as usize),
            ("setUserInteractionEnabled:", node_set_user_interaction as usize),
            ("name", node_name as usize),
            ("setName:", node_set_name as usize),
            ("userData", node_user_data as usize),
            ("setUserData:", node_set_user_data as usize),
            ("parent", node_parent as usize),
            ("scene", node_scene as usize),
            ("children", node_children as usize),
            ("addChild:", node_add_child as usize),
            ("insertChild:atIndex:", node_insert_child_at_index as usize),
            ("removeFromParent", node_remove_from_parent as usize),
            ("removeChildrenInArray:", node_remove_children_in_array as usize),
            ("removeAllChildren", node_remove_all_children as usize),
            ("moveToParent:", node_move_to_parent as usize),
            ("inParentHierarchy:", node_in_parent_hierarchy as usize),
            ("childNodeWithName:", node_child_with_name as usize),
            (
                "enumerateChildNodesWithName:usingBlock:",
                node_enumerate_children as usize,
            ),
            ("objectForKeyedSubscript:", node_object_for_keyed_subscript as usize),
            ("frame", node_get_frame as usize),
            ("calculateAccumulatedFrame", node_calculate_accumulated_frame as usize),
            ("convertPoint:fromNode:", node_convert_point_from as usize),
            ("convertPoint:toNode:", node_convert_point_to as usize),
            ("intersectsNode:", node_intersects_node as usize),
            ("containsPoint:", node_contains_point as usize),
            ("nodeAtPoint:", node_at_point as usize),
            ("nodesAtPoint:", nodes_at_point as usize),
            ("physicsBody", node_physics_body as usize),
            ("setPhysicsBody:", node_set_physics_body as usize),
            ("constraints", node_constraints as usize),
            ("setConstraints:", node_set_constraints as usize),
        ],
    );
}

pub(super) fn with_node_mut(node: Id, update: impl FnOnce(&mut NodeState)) {
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    update(state);
}

pub(super) fn read_node<ResultType>(
    node: Id,
    read: impl FnOnce(&NodeState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(read)
        .unwrap_or(fallback)
}

extern "C" fn node_factory(class: Class, _selector: Sel) -> Id {
    let allocated = runtime::alloc_instance(class);
    counted::autorelease(runtime::send(allocated, "init", &[]))
}

extern "C" fn node_init(this: Id, _selector: Sel) -> Id {
    ensure_node(this)
}

extern "C" fn node_encode_with_coder(_this: Id, _selector: Sel, _coder: Id) {}

extern "C" fn node_next_responder(this: Id, _selector: Sel) -> Id {
    let parent = parent_of(this);
    if parent != 0 {
        return parent;
    }
    if class_is(this, "SKScene") {
        return super::scene::scene_view(this);
    }
    0
}

extern "C" fn node_position(this: Id, _selector: Sel) -> Point {
    read_node(this, |state| state.position, Point::default())
}

extern "C" fn node_set_position(this: Id, _selector: Sel, position: Point) {
    with_node_mut(this, |state| state.position = position);
}

extern "C" fn node_z_position(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.z_position, 0.0)
}

extern "C" fn node_set_z_position(this: Id, _selector: Sel, value: f64) {
    with_node_mut(this, |state| state.z_position = value);
}

extern "C" fn node_z_rotation(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.z_rotation, 0.0)
}

extern "C" fn node_set_z_rotation(this: Id, _selector: Sel, angle: f64) {
    with_node_mut(this, |state| {
        state.z_rotation = angle;
        state.quaternion_angles = None;
    });
}

extern "C" fn node_x_scale(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.x_scale, 1.0)
}

extern "C" fn node_set_x_scale(this: Id, _selector: Sel, scale: f64) {
    with_node_mut(this, |state| state.x_scale = scale);
}

extern "C" fn node_y_scale(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.y_scale, 1.0)
}

extern "C" fn node_set_y_scale(this: Id, _selector: Sel, scale: f64) {
    with_node_mut(this, |state| state.y_scale = scale);
}

extern "C" fn node_set_scale(this: Id, _selector: Sel, scale: f64) {
    with_node_mut(this, |state| {
        state.x_scale = scale;
        state.y_scale = scale;
    });
}

extern "C" fn node_speed(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.speed, 1.0)
}

extern "C" fn node_set_speed(this: Id, _selector: Sel, speed: f64) {
    with_node_mut(this, |state| state.speed = speed);
}

extern "C" fn node_alpha(this: Id, _selector: Sel) -> f64 {
    read_node(this, |state| state.alpha, 1.0)
}

extern "C" fn node_set_alpha(this: Id, _selector: Sel, alpha: f64) {
    with_node_mut(this, |state| state.alpha = alpha.clamp(0.0, 1.0));
}

extern "C" fn node_is_hidden(this: Id, _selector: Sel) -> bool {
    read_node(this, |state| state.hidden, false)
}

extern "C" fn node_set_hidden(this: Id, _selector: Sel, hidden: u8) {
    with_node_mut(this, |state| state.hidden = hidden != 0);
}

extern "C" fn node_is_paused(this: Id, _selector: Sel) -> bool {
    // A pause also holds everything below the node.
    let above = std::iter::successors(Some(this), |&node| {
        Some(read_node(node, |state| state.parent, 0)).filter(|&parent| parent != 0)
    });
    above
        .take(MAX_TREE_DEPTH)
        .any(|node| read_node(node, |state| state.paused, false))
}

extern "C" fn node_set_paused(this: Id, _selector: Sel, paused: u8) {
    with_node_mut(this, |state| state.paused = paused != 0);
}

extern "C" fn node_user_interaction(this: Id, _selector: Sel) -> bool {
    read_node(this, |state| state.user_interaction_enabled, false)
}

extern "C" fn node_set_user_interaction(this: Id, _selector: Sel, enabled: u8) {
    with_node_mut(this, |state| state.user_interaction_enabled = enabled != 0);
}

extern "C" fn node_name(this: Id, _selector: Sel) -> Id {
    let (name, cached) = read_node(this, |state| (state.name.clone(), state.name_object), (None, 0));
    match name {
        Some(_) if cached != 0 => cached,
        Some(text) => {
            let made = string::make(&text);
            with_node_mut(this, |state| state.name_object = made);
            made
        }
        None => 0,
    }
}

extern "C" fn node_set_name(this: Id, _selector: Sel, name: Id) {
    let text = if name == 0 { None } else { Some(string::get(name)) };
    with_node_mut(this, |state| {
        if state.name != text {
            state.name_object = 0;
        }
        state.name = text;
    });
}

extern "C" fn node_user_data(this: Id, _selector: Sel) -> Id {
    read_node(this, |state| state.user_data, 0)
}

extern "C" fn node_set_user_data(this: Id, _selector: Sel, user_data: Id) {
    if user_data != 0 {
        counted::keep(user_data);
    }
    let mut previous = 0;
    with_node_mut(this, |state| {
        previous = std::mem::replace(&mut state.user_data, user_data);
    });
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn node_parent(this: Id, _selector: Sel) -> Id {
    parent_of(this)
}

extern "C" fn node_scene(this: Id, _selector: Sel) -> Id {
    scene_of(this)
}

extern "C" fn node_children(this: Id, _selector: Sel) -> Id {
    let list = children_of(this);
    collections::array_from(&list)
}

pub(super) extern "C" fn node_add_child(this: Id, _selector: Sel, child: Id) {
    // Adding an ancestor would make the tree a loop that traversals never leave.
    if this == 0 || child == 0 || this == child || node_in_parent_hierarchy(this, 0, child) {
        return;
    }
    // Kept before leaving the old parent, whose release could otherwise be the last one.
    counted::keep(child);
    remove_node_from_parent(child);
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.entry(child).or_default().parent = this;
    map.entry(this).or_default().children.push(child);
}

extern "C" fn node_insert_child_at_index(this: Id, _selector: Sel, child: Id, index: isize) {
    if this == 0 || child == 0 || this == child || node_in_parent_hierarchy(this, 0, child) {
        return;
    }
    // Kept before leaving the old parent, whose release could otherwise be the last one.
    counted::keep(child);
    remove_node_from_parent(child);
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.entry(child).or_default().parent = this;
    let list = &mut map.entry(this).or_default().children;
    let clamped = (index.max(0) as usize).min(list.len());
    list.insert(clamped, child);
}

extern "C" fn node_remove_from_parent(this: Id, _selector: Sel) {
    remove_node_from_parent(this);
}

extern "C" fn node_remove_children_in_array(this: Id, _selector: Sel, array: Id) {
    let targets = collections::array_items(array);
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(map) = guard.as_mut() else {
        return;
    };
    let mut removed = Vec::new();
    if let Some(parent_state) = map.get_mut(&this) {
        parent_state.children.retain(|child| {
            let leaves = targets.contains(child);
            if leaves {
                removed.push(*child);
            }
            !leaves
        });
    }
    leave_parent(map, this, &removed);
    drop(guard);
    removed.into_iter().for_each(counted::release);
}

/// Children just taken off `parent`'s list have no parent now.
fn leave_parent(map: &mut HashMap<Id, NodeState>, parent: Id, removed: &[Id]) {
    for child in removed {
        if let Some(state) = map.get_mut(child).filter(|state| state.parent == parent) {
            state.parent = 0;
        }
    }
}

extern "C" fn node_remove_all_children(this: Id, _selector: Sel) {
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(map) = guard.as_mut() else {
        return;
    };
    let removed = map
        .get_mut(&this)
        .map(|state| std::mem::take(&mut state.children))
        .unwrap_or_default();
    leave_parent(map, this, &removed);
    drop(guard);
    removed.into_iter().for_each(counted::release);
}

extern "C" fn node_move_to_parent(this: Id, _selector: Sel, new_parent: Id) {
    if this == 0 || new_parent == 0 || this == new_parent || node_in_parent_hierarchy(new_parent, 0, this) {
        return;
    }
    let to_world = world_transform(this);
    let target_inverse = geometry::invert(world_transform(new_parent)).unwrap_or(IDENTITY);
    let (local_x, local_y) = geometry::apply(target_inverse, to_world.tx, to_world.ty);
    node_add_child(new_parent, 0, this);
    with_node_mut(this, |state| {
        state.position = Point { x: local_x, y: local_y };
    });
}

extern "C" fn node_in_parent_hierarchy(this: Id, _selector: Sel, ancestor: Id) -> bool {
    if this == 0 || ancestor == 0 {
        return false;
    }
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut current = this;
    for _ in 0..MAX_TREE_DEPTH {
        let parent = guard
            .as_ref()
            .and_then(|map| map.get(&current))
            .map_or(0, |state| state.parent);
        if parent == ancestor {
            return true;
        }
        if parent == 0 {
            return false;
        }
        current = parent;
    }
    false
}

extern "C" fn node_child_with_name(this: Id, _selector: Sel, name: Id) -> Id {
    find_child_by_name(this, &string::get(name))
}

extern "C" fn node_enumerate_children(this: Id, _selector: Sel, name: Id, block: usize) {
    if block == 0 {
        return;
    }
    let matches = matching_nodes(this, &string::get(name));
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let function: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop: u8 = 0;
    for matched in matches {
        function(block, matched, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn node_object_for_keyed_subscript(this: Id, _selector: Sel, name: Id) -> Id {
    let matches = matching_nodes(this, &string::get(name));
    collections::array_from(&matches)
}

extern "C" fn node_get_frame(this: Id, _selector: Sel) -> Rect {
    node_frame(this)
}

extern "C" fn node_calculate_accumulated_frame(this: Id, _selector: Sel) -> Rect {
    accumulated_frame(this)
}

extern "C" fn node_convert_point_from(this: Id, _selector: Sel, point: Point, source: Id) -> Point {
    let (world_x, world_y) = geometry::apply(world_transform(source), point.x, point.y);
    let to_local = geometry::invert(world_transform(this)).unwrap_or(IDENTITY);
    let (local_x, local_y) = geometry::apply(to_local, world_x, world_y);
    Point { x: local_x, y: local_y }
}

extern "C" fn node_convert_point_to(this: Id, _selector: Sel, point: Point, target: Id) -> Point {
    let (world_x, world_y) = geometry::apply(world_transform(this), point.x, point.y);
    let to_local = geometry::invert(world_transform(target)).unwrap_or(IDENTITY);
    let (local_x, local_y) = geometry::apply(to_local, world_x, world_y);
    Point { x: local_x, y: local_y }
}

extern "C" fn node_intersects_node(this: Id, _selector: Sel, other: Id) -> bool {
    if this == 0 || other == 0 {
        return false;
    }
    let first = transform_rect(local_content_rect(this), world_transform(this));
    let second = transform_rect(local_content_rect(other), world_transform(other));
    rects_intersect(first, second)
}

extern "C" fn node_contains_point(this: Id, _selector: Sel, point: Point) -> bool {
    point_in_rect(point, node_frame(this))
}

extern "C" fn node_at_point(this: Id, _selector: Sel, point: Point) -> Id {
    nodes_at_point_in(this, point).into_iter().next().unwrap_or(this)
}

extern "C" fn nodes_at_point(this: Id, _selector: Sel, point: Point) -> Id {
    let hits = nodes_at_point_in(this, point);
    collections::array_from(&hits)
}

extern "C" fn node_physics_body(this: Id, _selector: Sel) -> Id {
    read_node(this, |state| state.physics_body, 0)
}

pub(super) extern "C" fn node_set_physics_body(this: Id, _selector: Sel, body: Id) {
    let previous = read_node(this, |state| state.physics_body, 0);
    if previous != 0 && previous != body {
        physics::detach_body_node(previous);
    }
    // A body belongs to one node: take it away from the node that had it.
    let owner = physics::body_node_of(body);
    if owner != 0 && owner != this {
        with_node_mut(owner, |state| state.physics_body = 0);
    }
    with_node_mut(this, |state| state.physics_body = body);
    if body != 0 {
        physics::attach_body_node(body, this);
    }
}

extern "C" fn node_constraints(this: Id, _selector: Sel) -> Id {
    let list = read_node(this, |state| state.constraints.clone(), Vec::new());
    collections::array_from(&list)
}

pub(super) extern "C" fn node_set_constraints(this: Id, _selector: Sel, constraints: Id) {
    let list = collections::array_items(constraints);
    with_node_mut(this, |state| state.constraints = list);
}
