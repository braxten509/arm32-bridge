//! `GKQuadtree`, `GKOctree` and `GKRTree`: which things lie where.
//!
//! Used by `super::register`. Uses `super::steering`'s places and `crate::apple::shared`.
//!
//! All three keep a plain list here. It answers the same questions, and is fast enough for the few
//! thousand things games put in.
//!
//! Main parts, in order: `register`, the list of boxes, and the calls of each kind of tree.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::paths::{from_deep, from_flat};
use super::steering::{plus, times, Place, ORIGIN};
use super::{allocated, handed_over, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::arch::aarch64::{float32x2_t, float32x4_t};

/// Halvings after which a cell counts as small enough, whatever was asked.
const MOST_HALVINGS: usize = 24;

type Flat = float32x2_t;
type Deep = float32x4_t;

/// Two opposite corners of a box, the lower one first.
#[derive(Clone, Copy, Default, PartialEq)]
struct Bounds {
    low: Place,
    high: Place,
}

#[derive(Clone, Copy)]
struct Thing {
    element: Id,
    bounds: Bounds,
    node: Id,
}

#[derive(Default)]
struct Tree {
    whole: Bounds,
    cell: f32,
    things: Vec<Thing>,
}

/// Two `vector_float2` in the registers they travel in: `GKQuad`.
#[repr(C)]
struct Quad(f64, f64);

static TREES: PerObject<Tree> = PerObject::new();
static NODES: PerObject<Bounds> = PerObject::new();

impl Bounds {
    fn new(first: Place, second: Place) -> Self {
        Bounds {
            low: std::array::from_fn(|axis| first[axis].min(second[axis])),
            high: std::array::from_fn(|axis| first[axis].max(second[axis])),
        }
    }

    fn touches(&self, other: &Bounds) -> bool {
        (0..3).all(|axis| self.low[axis] <= other.high[axis] && other.low[axis] <= self.high[axis])
    }
}

impl Tree {
    /// The smallest cell of the tree around `place`.
    fn cell_around(&self, place: Place) -> Bounds {
        let mut cell = self.whole;
        for _ in 0..MOST_HALVINGS {
            let longest = (0..3).map(|axis| cell.high[axis] - cell.low[axis]).fold(0.0, f32::max);
            if longest / 2.0 < self.cell.max(f32::MIN_POSITIVE) {
                break;
            }
            let middle = times(plus(cell.low, cell.high), 0.5);
            for axis in 0..3 {
                if place[axis] < middle[axis] {
                    cell.high[axis] = middle[axis];
                } else {
                    cell.low[axis] = middle[axis];
                }
            }
        }
        cell
    }
}

pub(super) fn register() {
    let node = define_class("GKQuadtreeNode", "NSObject", INSTANCE_SIZE);
    methods(node, &[("quad", node_quad as usize)]);
    define_class("GKOctreeNode", "NSObject", INSTANCE_SIZE);
    let flat = define_class("GKQuadtree", "NSObject", INSTANCE_SIZE);
    class_methods(
        flat,
        &[("quadtreeWithBoundingQuad:minimumCellSize:", make_flat as usize)],
    );
    methods(
        flat,
        &[
            ("initWithBoundingQuad:minimumCellSize:", init_flat as usize),
            ("addElement:withPoint:", flat_add_point as usize),
            ("addElement:withQuad:", flat_add_quad as usize),
            ("elementsAtPoint:", flat_at_point as usize),
            ("elementsInQuad:", flat_in_quad as usize),
            ("removeElement:", remove as usize),
            ("removeElement:withNode:", remove_with_node as usize),
        ],
    );
    let deep = define_class("GKOctree", "NSObject", INSTANCE_SIZE);
    class_methods(deep, &[("octreeWithBoundingBox:minimumCellSize:", make_deep as usize)]);
    methods(
        deep,
        &[
            ("initWithBoundingBox:minimumCellSize:", init_deep as usize),
            ("addElement:withPoint:", deep_add_point as usize),
            ("addElement:withBox:", deep_add_box as usize),
            ("elementsAtPoint:", deep_at_point as usize),
            ("elementsInBox:", deep_in_box as usize),
            ("removeElement:", remove as usize),
            ("removeElement:withNode:", remove_with_node as usize),
        ],
    );
    let boxes = define_class("GKRTree", "NSObject", INSTANCE_SIZE);
    class_methods(boxes, &[("treeWithMaxNumberOfChildren:", make_boxes as usize)]);
    methods(
        boxes,
        &[
            ("initWithMaxNumberOfChildren:", init_boxes as usize),
            ("queryReserve", reserve as usize),
            ("setQueryReserve:", set_reserve as usize),
            (
                "addElement:boundingRectMin:boundingRectMax:splitStrategy:",
                boxes_add as usize,
            ),
            ("removeElement:boundingRectMin:boundingRectMax:", boxes_remove as usize),
            ("elementsInBoundingRectMin:rectMax:", flat_in_quad as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        NODES.forget(object);
        for thing in TREES.forget(object).unwrap_or_default().things {
            counted::release(thing.element);
            counted::release(thing.node);
        }
    });
}

define_property!(reserve, set_reserve, "gkReserve", isize, 0);

fn start(this: Id, whole: Bounds, cell: f32) -> Id {
    TREES.with(this, |tree| {
        tree.whole = whole;
        tree.cell = cell;
    });
    this
}

/// Puts an element in and answers with its node.
fn add(this: Id, element: Id, bounds: Bounds, node_class: &str) -> Id {
    if element == 0 {
        return 0;
    }
    let node = runtime::alloc_instance(runtime::class_named(node_class));
    NODES.with(node, |kept| *kept = bounds);
    counted::keep(element);
    let thing = Thing { element, bounds, node };
    TREES.with(this, |tree| tree.things.push(thing));
    node
}

fn found(this: Id, wanted: Bounds) -> Id {
    let elements: Vec<Id> = TREES.with(this, |tree| {
        let touching = tree.things.iter().filter(|thing| thing.bounds.touches(&wanted));
        touching.map(|thing| thing.element).collect()
    });
    handed_over(collections::array_from(&elements))
}

fn found_around(this: Id, place: Place) -> Id {
    let spot = Bounds::new(place, place);
    if !TREES.with(this, |tree| tree.whole.touches(&spot)) {
        return handed_over(collections::array_from(&[]));
    }
    found(this, TREES.with(this, |tree| tree.cell_around(place)))
}

/// Takes out the first thing that fits and equals `element`, and says whether there was one.
fn take(this: Id, element: Id, fits: impl Fn(&Thing) -> bool) -> bool {
    // Compared outside: the game's own `isEqual:` may use the tree again.
    let things = TREES.with(this, |tree| tree.things.clone());
    let wanted = things
        .into_iter()
        .filter(fits)
        .find(|thing| thing.element == element || runtime::send(thing.element, "isEqual:", &[element]) & 0xFF != 0);
    let taken = wanted.and_then(|wanted| {
        TREES.with(this, |tree| {
            let place = tree.things.iter().position(|thing| thing.node == wanted.node)?;
            Some(tree.things.remove(place))
        })
    });
    if let Some(thing) = taken {
        counted::release(thing.element);
        counted::release(thing.node);
    }
    taken.is_some()
}

extern "C" fn remove(this: Id, _: Sel, element: Id) -> bool {
    take(this, element, |_| true)
}

extern "C" fn remove_with_node(this: Id, _: Sel, element: Id, node: Id) -> bool {
    take(this, element, |thing| thing.node == node)
}

fn as_double(place: Place) -> f64 {
    // SAFETY: both are 64 bits.
    unsafe { std::mem::transmute([place[0], place[1]]) }
}

extern "C" fn node_quad(this: Id, _: Sel) -> Quad {
    let bounds = NODES.with(this, |bounds| *bounds);
    Quad(as_double(bounds.low), as_double(bounds.high))
}

fn flat_bounds(low: Flat, high: Flat) -> Bounds {
    Bounds::new(from_flat(low), from_flat(high))
}

fn deep_bounds(low: Deep, high: Deep) -> Bounds {
    Bounds::new(from_deep(low), from_deep(high))
}

extern "C" fn make_flat(class: Class, selector: Sel, low: Flat, high: Flat, cell: f32) -> Id {
    handed_over(init_flat(allocated(class), selector, low, high, cell))
}

extern "C" fn init_flat(this: Id, _: Sel, low: Flat, high: Flat, cell: f32) -> Id {
    start(this, flat_bounds(low, high), cell)
}

extern "C" fn flat_add_point(this: Id, _: Sel, element: Id, point: Flat) -> Id {
    add(this, element, flat_bounds(point, point), "GKQuadtreeNode")
}

extern "C" fn flat_add_quad(this: Id, _: Sel, element: Id, low: Flat, high: Flat) -> Id {
    add(this, element, flat_bounds(low, high), "GKQuadtreeNode")
}

extern "C" fn flat_at_point(this: Id, _: Sel, point: Flat) -> Id {
    found_around(this, from_flat(point))
}

extern "C" fn flat_in_quad(this: Id, _: Sel, low: Flat, high: Flat) -> Id {
    found(this, flat_bounds(low, high))
}

extern "C" fn make_deep(class: Class, selector: Sel, low: Deep, high: Deep, cell: f32) -> Id {
    handed_over(init_deep(allocated(class), selector, low, high, cell))
}

extern "C" fn init_deep(this: Id, _: Sel, low: Deep, high: Deep, cell: f32) -> Id {
    start(this, deep_bounds(low, high), cell)
}

extern "C" fn deep_add_point(this: Id, _: Sel, element: Id, point: Deep) -> Id {
    add(this, element, deep_bounds(point, point), "GKOctreeNode")
}

extern "C" fn deep_add_box(this: Id, _: Sel, element: Id, low: Deep, high: Deep) -> Id {
    add(this, element, deep_bounds(low, high), "GKOctreeNode")
}

extern "C" fn deep_at_point(this: Id, _: Sel, point: Deep) -> Id {
    found_around(this, from_deep(point))
}

extern "C" fn deep_in_box(this: Id, _: Sel, low: Deep, high: Deep) -> Id {
    found(this, deep_bounds(low, high))
}

extern "C" fn make_boxes(class: Class, selector: Sel, children: usize) -> Id {
    handed_over(init_boxes(allocated(class), selector, children))
}

extern "C" fn init_boxes(this: Id, _: Sel, _children: usize) -> Id {
    start(this, Bounds::new(ORIGIN, ORIGIN), 0.0)
}

extern "C" fn boxes_add(this: Id, _: Sel, element: Id, low: Flat, high: Flat, _split: isize) {
    add(this, element, flat_bounds(low, high), "GKQuadtreeNode");
}

extern "C" fn boxes_remove(this: Id, _: Sel, element: Id, low: Flat, high: Flat) {
    let bounds = flat_bounds(low, high);
    take(this, element, |thing| thing.bounds == bounds);
}
