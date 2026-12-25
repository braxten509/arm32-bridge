//! `SCNNode` seen from the whole scene: its directions and turn there, small moves, and straight-line hits.
//!
//! Used by `super::node` (`register`), and by `super::node_vectors`, which offers the same calls with
//! vector registers.
//!
//! Uses `super::{math, node, node_hierarchy, node_methods, line_hits}` and `crate::apple::shared`.
//!
//! Main parts, in order: `register_methods`, the directions, the turn and matrix in the scene, moves
//! and turns from where the node is, and the hit test.

use super::line_hits::hits_between;
use super::math::{
    matrix4_decompose, matrix4_invert, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point,
    quaternion_inverse, quaternion_multiply, quaternion_normalize, quaternion_rotate, vector3_add, vector3_normalize,
    vector3_sub, ScnMatrix4, ScnVector3, ScnVector4, QUATERNION_IDENTITY,
};
use super::node::{node_set_orientation, node_set_position, node_world_matrix, with_node};
use super::node_methods::node_set_transform;
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{Class, Id, Sel};

const FRONT: ScnVector3 = ScnVector3 {
    x: 0.0,
    y: 0.0,
    z: -1.0,
};
const UP: ScnVector3 = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
const RIGHT: ScnVector3 = ScnVector3 { x: 1.0, y: 0.0, z: 0.0 };

/// Gives `SCNNode` its methods for places and turns in the whole scene.
pub(super) fn register_methods(node_class: Class) {
    class_methods(
        node_class,
        &[
            ("localFront", local_front as usize),
            ("localUp", local_up as usize),
            ("localRight", local_right as usize),
        ],
    );
    methods(
        node_class,
        &[
            ("worldFront", world_front as usize),
            ("worldUp", world_up as usize),
            ("worldRight", world_right as usize),
            ("worldOrientation", world_orientation as usize),
            ("setWorldOrientation:", set_world_orientation as usize),
            ("setWorldTransform:", set_world_transform as usize),
            ("localTranslateBy:", local_translate as usize),
            ("localRotateBy:", local_rotate as usize),
            ("rotateBy:aroundTarget:", rotate_around as usize),
            (
                "hitTestWithSegmentFromPoint:toPoint:options:",
                hit_test_segment as usize,
            ),
        ],
    );
    stored_settings(
        node_class,
        &[
            ("movabilityHint", Setting::Integer(0)),
            ("focusBehavior", Setting::Integer(0)),
        ],
    );
}

pub(super) extern "C" fn local_front(_: Class, _: Sel) -> ScnVector3 {
    FRONT
}

pub(super) extern "C" fn local_up(_: Class, _: Sel) -> ScnVector3 {
    UP
}

pub(super) extern "C" fn local_right(_: Class, _: Sel) -> ScnVector3 {
    RIGHT
}

fn in_world(node: Id, direction: ScnVector3) -> ScnVector3 {
    vector3_normalize(matrix4_transform_direction(node_world_matrix(node), direction))
}

pub(super) extern "C" fn world_front(this: Id, _: Sel) -> ScnVector3 {
    in_world(this, FRONT)
}

pub(super) extern "C" fn world_up(this: Id, _: Sel) -> ScnVector3 {
    in_world(this, UP)
}

pub(super) extern "C" fn world_right(this: Id, _: Sel) -> ScnVector3 {
    in_world(this, RIGHT)
}

fn parent_of(node: Id) -> Id {
    with_node(node, |state| state.parent)
}

/// How the node's parent is turned in the scene.
fn parent_turn(node: Id) -> ScnVector4 {
    match parent_of(node) {
        0 => QUATERNION_IDENTITY,
        parent => world_orientation(parent, 0),
    }
}

pub(super) extern "C" fn world_orientation(this: Id, _: Sel) -> ScnVector4 {
    let (_, turn, _) = matrix4_decompose(node_world_matrix(this));
    turn
}

pub(super) extern "C" fn set_world_orientation(this: Id, _: Sel, turn: ScnVector4) {
    let undone = quaternion_inverse(parent_turn(this));
    node_set_orientation(this, quaternion_multiply(undone, turn));
}

pub(super) extern "C" fn set_world_transform(this: Id, selector: Sel, matrix: ScnMatrix4) {
    let own = match parent_of(this) {
        0 => matrix,
        parent => matrix4_multiply(matrix, matrix4_invert(node_world_matrix(parent))),
    };
    node_set_transform(this, selector, own);
}

/// Moves the node along its own directions; how big it is changes nothing.
pub(super) extern "C" fn local_translate(this: Id, _: Sel, by: ScnVector3) {
    let (place, turn) = with_node(this, |state| (state.position, state.orientation));
    node_set_position(this, vector3_add(place, quaternion_rotate(turn, by)));
}

pub(super) extern "C" fn local_rotate(this: Id, _: Sel, by: ScnVector4) {
    let turn = with_node(this, |state| state.orientation);
    node_set_orientation(this, quaternion_multiply(turn, by));
}

/// Swings the node around a point of the scene, turning it along.
///
/// The node's own place and turn swing, whatever its `pivot`, so turning by nothing moves nothing.
pub(super) extern "C" fn rotate_around(this: Id, selector: Sel, by: ScnVector4, target: ScnVector3) {
    let by = quaternion_normalize(by);
    let (place, own_turn) = with_node(this, |state| (state.position, state.orientation));
    let place = match parent_of(this) {
        0 => place,
        parent => matrix4_transform_point(node_world_matrix(parent), place),
    };
    let arm = vector3_sub(place, target);
    let turn = quaternion_multiply(parent_turn(this), own_turn);
    let place = vector3_add(target, quaternion_rotate(by, arm));
    let place = match parent_of(this) {
        0 => place,
        parent => matrix4_transform_point(matrix4_invert(node_world_matrix(parent)), place),
    };
    node_set_position(this, place);
    set_world_orientation(this, selector, quaternion_multiply(by, turn));
}

/// What a straight line between two points, seen from this node, goes through in the tree below it.
extern "C" fn hit_test_segment(this: Id, _: Sel, from: ScnVector3, to: ScnVector3, options: Id) -> Id {
    let world = node_world_matrix(this);
    let [from, to] = [from, to].map(|point| matrix4_transform_point(world, point));
    collections::array_autoreleased(&hits_between(this, from, to, options))
}
