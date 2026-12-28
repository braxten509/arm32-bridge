//! `GKGraphNode` and its kinds: places and what they are connected to.
//!
//! Used by `super::register`, `super::graphs`, `super::obstacles` and `super::paths`. Uses
//! `super::steering`, `super::path_finding` and `crate::apple::shared`.
//!
//! Nodes do not keep each other: a graph keeps its nodes, and an ended node vanishes from its neighbors.
//!
//! Main parts, in order: `register`, connections, costs and ways, and nodes with a place.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::path_finding::find_way;
use super::paths::{as_deep, as_flat, from_deep, from_flat};
use super::steering::{length, minus, Place};
use super::{allocated, handed_over, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::arch::aarch64::{float32x2_t, float32x4_t};
use std::cell::Cell;

thread_local! {
    static SKIP_LINK_ARCHIVE: Cell<usize> = const { Cell::new(0) };
}

/// Runs `action` while node archiving omits `_connectedNodes` because the graph stores edges flat.
pub(super) fn without_node_link_archiving<R>(action: impl FnOnce() -> R) -> R {
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            SKIP_LINK_ARCHIVE.with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    SKIP_LINK_ARCHIVE.with(|depth| depth.set(depth.get() + 1));
    let _guard = ResetGuard;
    action()
}

/// What a node keeps.
#[derive(Clone, Default)]
pub(super) struct Node {
    pub(super) place: Option<Place>,
    /// The nodes a way leads to from here.
    pub(super) to: Vec<Id>,
    /// The nodes a way leads here from.
    from: Vec<Id>,
}

pub(super) static NODES: PerObject<Node> = PerObject::new();

pub(super) fn register() {
    let node = define_class("GKGraphNode", "NSObject", INSTANCE_SIZE);
    methods(
        node,
        &[
            ("initWithCoder:", init_node_coder as usize),
            ("encodeWithCoder:", encode_node as usize),
            ("connectedNodes", connected as usize),
            ("addConnectionsToNodes:bidirectional:", add_connections as usize),
            ("removeConnectionsToNodes:bidirectional:", remove_connections as usize),
            ("estimatedCostToNode:", cost as usize),
            ("costToNode:", cost as usize),
            ("findPathToNode:", way_to as usize),
            ("findPathFromNode:", way_from as usize),
        ],
    );
    let flat = define_class("GKGraphNode2D", "GKGraphNode", INSTANCE_SIZE);
    class_methods(flat, &[("nodeWithPoint:", make_flat as usize)]);
    methods(
        flat,
        &[
            ("initWithPoint:", init_flat as usize),
            ("encodeWithCoder:", encode_flat_node as usize),
            ("position", flat_position as usize),
            ("setPosition:", set_flat_position as usize),
        ],
    );
    let deep = define_class("GKGraphNode3D", "GKGraphNode", INSTANCE_SIZE);
    class_methods(deep, &[("nodeWithPoint:", make_deep as usize)]);
    methods(
        deep,
        &[
            ("initWithPoint:", init_deep as usize),
            ("position", deep_position as usize),
            ("setPosition:", set_deep_position as usize),
        ],
    );
    let square = define_class("GKGridGraphNode", "GKGraphNode", INSTANCE_SIZE);
    class_methods(square, &[("nodeWithGridPosition:", make_square as usize)]);
    methods(
        square,
        &[
            ("initWithGridPosition:", init_square as usize),
            ("gridPosition", grid_position as usize),
        ],
    );
    runtime::on_object_finished(leave);
}

/// Takes an ended node out of its neighbors.
fn leave(node: Id) {
    let Some(gone) = NODES.forget(node) else {
        return;
    };
    for next in gone.to {
        NODES.with(next, |other| other.from.retain(|&from| from != node));
    }
    for before in gone.from {
        NODES.with(before, |other| other.to.retain(|&to| to != node));
    }
}

/// Lets a way lead from one node to another.
pub(super) fn connect(from: Id, to: Id) {
    if from == 0 || to == 0 {
        return;
    }
    let new = NODES.with(from, |node| {
        let new = !node.to.contains(&to);
        if new {
            node.to.push(to);
        }
        new
    });
    if new {
        NODES.with(to, |node| node.from.push(from));
    }
}

pub(super) fn disconnect(from: Id, to: Id) {
    NODES.with(from, |node| node.to.retain(|&other| other != to));
    NODES.with(to, |node| node.from.retain(|&other| other != from));
}

/// Parts a node from all others.
pub(super) fn isolate(node: Id) {
    let (to, from) = NODES.with(node, |node| (node.to.clone(), node.from.clone()));
    to.into_iter().for_each(|other| disconnect(node, other));
    from.into_iter().for_each(|other| disconnect(other, node));
}

/// Where a node is; the origin for one without a place.
pub(super) fn place_of_node(node: Id) -> Place {
    NODES.with(node, |node| node.place).unwrap_or_default()
}

/// How far it is between two nodes: 1 when they have no place.
pub(super) fn distance(from: Id, to: Id) -> f32 {
    match [from, to].map(|node| NODES.with(node, |node| node.place)) {
        [Some(from), Some(to)] => length(minus(to, from)),
        _ => 1.0,
    }
}

extern "C" fn connected(this: Id, _: Sel) -> Id {
    let to = NODES.with(this, |node| node.to.clone());
    handed_over(collections::array_from(&to))
}

extern "C" fn init_node_coder(this: Id, _: Sel, coder: Id) -> Id {
    let next = Saved::of(coder).objects("_connectedNodes");
    for other in next {
        connect(this, other);
    }
    this
}

extern "C" fn encode_node(this: Id, _: Sel, coder: Id) {
    if SKIP_LINK_ARCHIVE.with(Cell::get) != 0 {
        return;
    }
    let to = NODES.with(this, |node| node.to.clone());
    if !to.is_empty() {
        let list = handed_over(collections::array_from(&to));
        let key = counted::autorelease(string::make("_connectedNodes"));
        runtime::send(coder, "encodeObject:forKey:", &[list, key]);
    }
}

extern "C" fn encode_flat_node(this: Id, _: Sel, coder: Id) {
    encode_node(this, 0, coder);
    let place = place_of_node(this);
    let selector = runtime::sel("encodeFloat:forKey:");
    let Some(implementation) = runtime::imp_for(coder, selector) else {
        return;
    };
    // SAFETY: `NSCoder -encodeFloat:forKey:` takes one `float` and one `NSString *`.
    let call: extern "C" fn(Id, Sel, f32, Id) = unsafe { std::mem::transmute(implementation) };
    let key_x = counted::autorelease(string::make("positionX"));
    let key_y = counted::autorelease(string::make("positionY"));
    call(coder, selector, place[0], key_x);
    call(coder, selector, place[1], key_y);
}

extern "C" fn add_connections(this: Id, _: Sel, nodes: Id, both: u8) {
    for other in collections::array_items(nodes) {
        connect(this, other);
        if both != 0 {
            connect(other, this);
        }
    }
}

extern "C" fn remove_connections(this: Id, _: Sel, nodes: Id, both: u8) {
    for other in collections::array_items(nodes) {
        disconnect(this, other);
        if both != 0 {
            disconnect(other, this);
        }
    }
}

/// What a step costs, and the least a longer way could cost, unless the game says otherwise.
pub(super) extern "C" fn cost(this: Id, _: Sel, other: Id) -> f32 {
    distance(this, other)
}

extern "C" fn way_to(this: Id, _: Sel, goal: Id) -> Id {
    handed_over(collections::array_from(&find_way(this, goal)))
}

extern "C" fn way_from(this: Id, _: Sel, start: Id) -> Id {
    handed_over(collections::array_from(&find_way(start, this)))
}

fn put(this: Id, place: Place) -> Id {
    NODES.with(this, |node| node.place = Some(place));
    this
}

/// A new node of `class` at `place`, handed over.
pub(super) fn make_flat_node(class: Class, place: Place) -> Id {
    let selector = runtime::sel("initWithPoint:");
    let node = allocated(class);
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: the initializer of a flat node takes a `vector_float2`.
            let call: extern "C" fn(Id, Sel, float32x2_t) -> Id = unsafe { std::mem::transmute(implementation) };
            handed_over(call(node, selector, as_flat(place)))
        }
        None => 0,
    }
}

extern "C" fn make_flat(class: Class, _: Sel, point: float32x2_t) -> Id {
    make_flat_node(class, from_flat(point))
}

/// Gives a node its place on the plane.
pub(super) fn place_flat(node: Id, x: f32, y: f32) -> Id {
    put(node, [x, y, 0.0])
}

extern "C" fn init_flat(this: Id, _: Sel, point: float32x2_t) -> Id {
    put(this, from_flat(point))
}

extern "C" fn flat_position(this: Id, _: Sel) -> float32x2_t {
    as_flat(place_of_node(this))
}

extern "C" fn set_flat_position(this: Id, _: Sel, point: float32x2_t) {
    put(this, from_flat(point));
}

extern "C" fn make_deep(class: Class, _: Sel, point: float32x4_t) -> Id {
    let selector = runtime::sel("initWithPoint:");
    let node = allocated(class);
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: the initializer of a deep node takes a `vector_float3`.
            let call: extern "C" fn(Id, Sel, float32x4_t) -> Id = unsafe { std::mem::transmute(implementation) };
            handed_over(call(node, selector, point))
        }
        None => 0,
    }
}

extern "C" fn init_deep(this: Id, _: Sel, point: float32x4_t) -> Id {
    put(this, from_deep(point))
}

extern "C" fn deep_position(this: Id, _: Sel) -> float32x4_t {
    as_deep(place_of_node(this))
}

extern "C" fn set_deep_position(this: Id, _: Sel, point: float32x4_t) {
    put(this, from_deep(point));
}

/// A square of a grid, in the register Apple's `vector_int2` travels in.
pub(super) type Square = float32x2_t;

pub(super) fn from_square(square: Square) -> [i32; 2] {
    // SAFETY: both are two 32-bit numbers.
    unsafe { std::mem::transmute(square) }
}

pub(super) fn as_square(square: [i32; 2]) -> Square {
    // SAFETY: both are two 32-bit numbers.
    unsafe { std::mem::transmute(square) }
}

/// A new node of `class` on a square, handed over.
pub(super) fn make_square_node(class: Class, square: [i32; 2]) -> Id {
    let selector = runtime::sel("initWithGridPosition:");
    let node = allocated(class);
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: the initializer of a grid's node takes a `vector_int2`.
            let call: extern "C" fn(Id, Sel, Square) -> Id = unsafe { std::mem::transmute(implementation) };
            handed_over(call(node, selector, as_square(square)))
        }
        None => 0,
    }
}

extern "C" fn make_square(class: Class, _: Sel, square: Square) -> Id {
    make_square_node(class, from_square(square))
}

extern "C" fn init_square(this: Id, _: Sel, square: Square) -> Id {
    let [across, up] = from_square(square);
    put(this, [across as f32, up as f32, 0.0])
}

pub(super) fn square_of(node: Id) -> [i32; 2] {
    let [across, up, _] = place_of_node(node);
    [across as i32, up as i32]
}

extern "C" fn grid_position(this: Id, _: Sel) -> Square {
    as_square(square_of(this))
}
