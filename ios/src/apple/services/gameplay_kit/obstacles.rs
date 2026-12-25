//! `GKObstacle` and its kinds, `GKObstacleGraph` for ways around them, and obstacles made from sprites.
//!
//! Used by `super::register` and `super::goals`. Uses `super::graphs`, `super::graph_nodes`,
//! `super::steering`, `super::paths` and `crate::apple::graphics`' sprite nodes by message.
//!
//! A way leads from corner to corner: each shape is grown by the graph's buffer, its corners become nodes,
//! and two nodes are connected when no grown shape lies between them.
//!
//! Main parts, in order: `register`, obstacles, obstacles from sprite nodes, grown shapes, and the graph.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::graph_nodes::{connect, disconnect, make_flat_node, place_of_node};
use super::graphs::{add_nodes, remove_nodes};
use super::paths::{as_deep, as_flat, from_deep, from_flat, read_flat};
use super::steering::{direction, length, lines_cross, minus, plus, times, Hindrance, Place, AGENTS, ORIGIN};
use super::{allocated, array_of, handed_over, is_kind, keep_list, list_of, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::{FxHashMap, FxHashSet};
use std::arch::aarch64::{float32x2_t, float32x4_t};

const OBSTACLES: &str = "gkObstacles";
const BUFFER: &str = "gkBufferRadius";
/// Corners sharper than this many times the buffer are cut off there.
const LONGEST_CORNER: f32 = 4.0;
/// A line that only touches a grown shape passes it.
const TOUCH: f32 = 1e-3;

/// The corners of a `GKPolygonObstacle`.
static SHAPES: PerObject<Vec<Place>> = PerObject::new();

/// What an obstacle graph knows of its nodes.
#[derive(Default)]
struct Knowledge {
    corners: FxHashMap<Id, Vec<Id>>,
    locked: FxHashSet<(Id, Id)>,
}

static KNOWLEDGE: PerObject<Knowledge> = PerObject::new();

pub(super) fn register() {
    define_class("GKObstacle", "NSObject", INSTANCE_SIZE);
    let circle = define_class("GKCircleObstacle", "GKObstacle", INSTANCE_SIZE);
    class_methods(circle, &[("obstacleWithRadius:", make_round as usize)]);
    methods(
        circle,
        &[
            ("initWithRadius:", init_round as usize),
            ("radius", radius as usize),
            ("setRadius:", set_radius as usize),
            ("position", flat_position as usize),
            ("setPosition:", set_flat_position as usize),
        ],
    );
    let sphere = define_class("GKSphereObstacle", "GKObstacle", INSTANCE_SIZE);
    class_methods(sphere, &[("obstacleWithRadius:", make_round as usize)]);
    methods(
        sphere,
        &[
            ("initWithRadius:", init_round as usize),
            ("radius", radius as usize),
            ("setRadius:", set_radius as usize),
            ("position", deep_position as usize),
            ("setPosition:", set_deep_position as usize),
        ],
    );
    let shape = define_class("GKPolygonObstacle", "GKObstacle", INSTANCE_SIZE);
    class_methods(shape, &[("obstacleWithPoints:count:", make_shape as usize)]);
    methods(
        shape,
        &[
            ("initWithPoints:count:", init_shape as usize),
            ("vertexCount", corner_count as usize),
            ("vertexAtIndex:", corner_at as usize),
        ],
    );
    register_graph();
    class_methods(
        runtime::class_named("SKNode"),
        &[("obstaclesFromNodeBounds:", from_bounds as usize)],
    );
    runtime::on_object_finished(|object| {
        SHAPES.forget(object);
        KNOWLEDGE.forget(object);
    });
}

fn register_graph() {
    let graph = define_class("GKObstacleGraph", "GKGraph", INSTANCE_SIZE);
    class_methods(
        graph,
        &[
            ("graphWithObstacles:bufferRadius:", make_graph as usize),
            ("graphWithObstacles:bufferRadius:nodeClass:", make_graph_of as usize),
        ],
    );
    methods(
        graph,
        &[
            ("initWithObstacles:bufferRadius:", init_graph as usize),
            ("initWithObstacles:bufferRadius:nodeClass:", init_graph_of as usize),
            ("obstacles", obstacles as usize),
            ("bufferRadius", buffer_radius as usize),
            ("addObstacles:", add_obstacles as usize),
            ("removeObstacles:", remove_obstacles as usize),
            ("removeAllObstacles", remove_all as usize),
            ("connectNodeUsingObstacles:", connect_node as usize),
            (
                "connectNodeUsingObstacles:ignoringObstacles:",
                connect_ignoring as usize,
            ),
            (
                "connectNodeUsingObstacles:ignoringBufferRadiusOfObstacles:",
                connect_ignoring_buffer as usize,
            ),
            ("nodesForObstacle:", nodes_for as usize),
            ("lockConnectionFromNode:toNode:", lock_connection as usize),
            ("unlockConnectionFromNode:toNode:", unlock_connection as usize),
            ("isConnectionLockedFromNode:toNode:", is_locked as usize),
            ("classForGenericArgumentAtIndex:", node_class as usize),
        ],
    );
}

/// What an agent has to keep clear of when `obstacle` is in its way.
pub(super) fn hindrance_of(obstacle: Id) -> Option<Hindrance> {
    if obstacle == 0 {
        return None;
    }
    if is_kind(obstacle, "GKPolygonObstacle") {
        return Some(Hindrance::Shape(corners(obstacle)));
    }
    let (center, radius) = AGENTS.with(obstacle, |round| (round.position, round.radius));
    Some(Hindrance::Round { center, radius })
}

extern "C" fn make_round(class: Class, selector: Sel, radius: f32) -> Id {
    handed_over(init_round(allocated(class), selector, radius))
}

extern "C" fn init_round(this: Id, selector: Sel, radius: f32) -> Id {
    set_radius(this, selector, radius);
    this
}

extern "C" fn radius(this: Id, _: Sel) -> f32 {
    AGENTS.with(this, |round| round.radius)
}

extern "C" fn set_radius(this: Id, _: Sel, radius: f32) {
    AGENTS.with(this, |round| round.radius = radius);
}

extern "C" fn flat_position(this: Id, _: Sel) -> float32x2_t {
    as_flat(AGENTS.with(this, |round| round.position))
}

extern "C" fn set_flat_position(this: Id, _: Sel, place: float32x2_t) {
    AGENTS.with(this, |round| round.position = from_flat(place));
}

extern "C" fn deep_position(this: Id, _: Sel) -> float32x4_t {
    as_deep(AGENTS.with(this, |round| round.position))
}

extern "C" fn set_deep_position(this: Id, _: Sel, place: float32x4_t) {
    AGENTS.with(this, |round| round.position = from_deep(place));
}

fn corners(shape: Id) -> Vec<Place> {
    SHAPES.with(shape, |corners| corners.clone())
}

extern "C" fn make_shape(class: Class, selector: Sel, points: *const [f32; 2], count: usize) -> Id {
    handed_over(init_shape(allocated(class), selector, points, count))
}

extern "C" fn init_shape(this: Id, _: Sel, points: *const [f32; 2], count: usize) -> Id {
    let points = read_flat(points, count);
    SHAPES.with(this, |corners| *corners = points);
    this
}

extern "C" fn corner_count(this: Id, _: Sel) -> usize {
    corners(this).len()
}

extern "C" fn corner_at(this: Id, _: Sel, index: usize) -> float32x2_t {
    as_flat(corners(this).get(index).copied().unwrap_or(ORIGIN))
}

/// One four-cornered obstacle for each sprite node, as large as all it shows.
extern "C" fn from_bounds(_: Class, _: Sel, nodes: Id) -> Id {
    let class = runtime::class_named("GKPolygonObstacle");
    let made: Vec<Id> = collections::array_items(nodes)
        .into_iter()
        .map(|node| {
            let frame = frame_of(node);
            let (left, bottom) = (frame.origin.x as f32, frame.origin.y as f32);
            let (right, top) = (left + frame.size.width as f32, bottom + frame.size.height as f32);
            let obstacle = allocated(class);
            let corners = [[left, bottom], [right, bottom], [right, top], [left, top]];
            init_shape(obstacle, 0, corners.as_ptr(), corners.len())
        })
        .collect();
    let list = collections::array_from(&made);
    for obstacle in made {
        runtime::send(obstacle, "release", &[]);
    }
    handed_over(list)
}

fn frame_of(node: Id) -> Rect {
    let selector = runtime::sel("calculateAccumulatedFrame");
    match runtime::imp_for(node, selector) {
        Some(implementation) => {
            // SAFETY: this method of a sprite node answers with a rectangle.
            let call: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            call(node, selector)
        }
        None => Rect::default(),
    }
}

/// Twice the area a shape goes around, above 0 when it goes around to the left.
fn turning(corners: &[Place]) -> f32 {
    (0..corners.len())
        .map(|index| {
            let (this, next) = (corners[index], corners[(index + 1) % corners.len()]);
            this[0] * next[1] - next[0] * this[1]
        })
        .sum()
}

/// `corners` moved out so that every side lies `buffer` further off.
fn grown(corners: &[Place], buffer: f32) -> Vec<Place> {
    let count = corners.len();
    if count < 3 || buffer == 0.0 {
        return corners.to_vec();
    }
    let outside = if turning(corners) >= 0.0 { 1.0 } else { -1.0 };
    let out = |start: Place, end: Place| {
        let along = direction(minus(end, start));
        [along[1] * outside, -along[0] * outside, 0.0]
    };
    (0..count)
        .map(|index| {
            let (before, here) = (corners[(index + count - 1) % count], corners[index]);
            let after = corners[(index + 1) % count];
            let (first, second) = (out(before, here), out(here, after));
            let both = plus(first, second);
            let across = direction(both);
            let share = length(both) / 2.0;
            let reach = (1.0 / share.max(1.0 / LONGEST_CORNER)) * buffer;
            plus(here, times(across, reach))
        })
        .collect()
}

fn is_inside(place: Place, corners: &[Place]) -> bool {
    let mut inside = false;
    for index in 0..corners.len() {
        let (start, end) = (corners[index], corners[(index + 1) % corners.len()]);
        if (start[1] > place[1]) != (end[1] > place[1])
            && place[0] < (end[0] - start[0]) * (place[1] - start[1]) / (end[1] - start[1]) + start[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// Reports whether the straight way from `start` to `end` goes through the shape.
fn blocks(corners: &[Place], start: Place, end: Place) -> bool {
    // A little shorter at both ends: ways start at the shape's own corners.
    let along = times(direction(minus(end, start)), TOUCH);
    let (start, end) = (plus(start, along), minus(end, along));
    let crossed = (0..corners.len()).any(|index| {
        let next = corners[(index + 1) % corners.len()];
        lines_cross(start, end, corners[index], next)
    });
    if crossed {
        return true;
    }
    // Between the corners it passes right through, the way is either all inside or all outside.
    let way = minus(end, start);
    let whole = length(way);
    let mut stops: Vec<f32> = corners
        .iter()
        .filter(|&&corner| length(minus(super::steering::nearest_on_line(corner, start, end).0, corner)) <= TOUCH)
        .map(|&corner| length(minus(corner, start)) / whole.max(f32::MIN_POSITIVE))
        .collect();
    stops.extend([0.0, 1.0]);
    stops.sort_by(f32::total_cmp);
    stops.windows(2).any(|pair| {
        let middle = plus(start, times(way, (pair[0] + pair[1]) / 2.0));
        is_strictly_inside(middle, corners)
    })
}

/// Inside, and not just on the edge.
fn is_strictly_inside(place: Place, corners: &[Place]) -> bool {
    is_inside(place, corners)
        && (0..corners.len()).all(|index| {
            let next = corners[(index + 1) % corners.len()];
            let (near, _) = super::steering::nearest_on_line(place, corners[index], next);
            length(minus(near, place)) > TOUCH
        })
}

const NODE_CLASS: &str = "gkNodeClass";

extern "C" fn make_graph(class: Class, selector: Sel, list: Id, buffer: f32) -> Id {
    handed_over(init_graph(allocated(class), selector, list, buffer))
}

extern "C" fn make_graph_of(class: Class, selector: Sel, list: Id, buffer: f32, nodes: Class) -> Id {
    handed_over(init_graph_of(allocated(class), selector, list, buffer, nodes))
}

extern "C" fn init_graph(this: Id, selector: Sel, list: Id, buffer: f32) -> Id {
    init_graph_of(this, selector, list, buffer, runtime::class_named("GKGraphNode2D"))
}

extern "C" fn init_graph_of(this: Id, selector: Sel, list: Id, buffer: f32, nodes: Class) -> Id {
    property_set(this, BUFFER, buffer.to_bits() as u64);
    property_set(this, NODE_CLASS, nodes as u64);
    add_obstacles(this, selector, list);
    this
}

extern "C" fn node_class(this: Id, _: Sel, _index: usize) -> Class {
    property_get(this, NODE_CLASS).unwrap_or(0) as Class
}

extern "C" fn obstacles(this: Id, _: Sel) -> Id {
    array_of(this, OBSTACLES)
}

fn buffer(graph: Id) -> f32 {
    f32::from_bits(property_get(graph, BUFFER).unwrap_or(0) as u32)
}

extern "C" fn buffer_radius(this: Id, _: Sel) -> f32 {
    buffer(this)
}

extern "C" fn add_obstacles(this: Id, _: Sel, list: Id) {
    let mut all = list_of(this, OBSTACLES);
    let class = match property_get(this, NODE_CLASS).unwrap_or(0) as Class {
        0 => runtime::class_named("GKGraphNode2D"),
        class => class,
    };
    for obstacle in collections::array_items(list) {
        if all.contains(&obstacle) {
            continue;
        }
        all.push(obstacle);
        let made: Vec<Id> = grown(&corners(obstacle), buffer(this))
            .into_iter()
            .map(|place| make_flat_node(class, place))
            .collect();
        add_nodes(this, &made);
        KNOWLEDGE.with(this, |known| known.corners.insert(obstacle, made));
    }
    keep_list(this, OBSTACLES, &all);
    connect_corners(this);
}

extern "C" fn remove_obstacles(this: Id, _: Sel, list: Id) {
    let gone = collections::array_items(list);
    let mut all = list_of(this, OBSTACLES);
    for obstacle in &gone {
        let nodes = KNOWLEDGE.with(this, |known| known.corners.remove(obstacle));
        remove_nodes(this, &nodes.unwrap_or_default());
    }
    all.retain(|obstacle| !gone.contains(obstacle));
    keep_list(this, OBSTACLES, &all);
    connect_corners(this);
}

extern "C" fn remove_all(this: Id, selector: Sel) {
    remove_obstacles(this, selector, array_of(this, OBSTACLES));
}

/// The grown shapes of the graph's obstacles, each with its obstacle.
fn grown_shapes(graph: Id) -> Vec<(Id, Vec<Place>)> {
    let buffer = buffer(graph);
    list_of(graph, OBSTACLES)
        .into_iter()
        .map(|obstacle| (obstacle, grown(&corners(obstacle), buffer)))
        .collect()
}

fn is_free(shapes: &[(Id, Vec<Place>)], start: Place, end: Place) -> bool {
    !shapes.iter().any(|(_, corners)| blocks(corners, start, end))
}

/// Connects each two corners that see each other and parts the others, but for locked connections.
fn connect_corners(graph: Id) {
    let shapes = grown_shapes(graph);
    let nodes: Vec<Id> = KNOWLEDGE.with(graph, |known| {
        shapes
            .iter()
            .flat_map(|(obstacle, _)| known.corners.get(obstacle).cloned().unwrap_or_default())
            .collect()
    });
    let places: Vec<Place> = nodes.iter().map(|&node| place_of_node(node)).collect();
    let locked = KNOWLEDGE.with(graph, |known| known.locked.clone());
    for first in 0..nodes.len() {
        for second in first + 1..nodes.len() {
            let free = is_free(&shapes, places[first], places[second]);
            for (from, to) in [(first, second), (second, first)] {
                let (from, to) = (nodes[from], nodes[to]);
                if locked.contains(&(from, to)) {
                    continue;
                }
                if free {
                    connect(from, to);
                } else {
                    disconnect(from, to);
                }
            }
        }
    }
}

/// Adds `node` and connects it with all nodes of the graph it sees past `shapes`.
fn connect_past(graph: Id, node: Id, shapes: &[(Id, Vec<Place>)]) {
    let here = place_of_node(node);
    let others = super::graphs::nodes_of(graph);
    add_nodes(graph, &[node]);
    for other in others {
        if other != node && is_free(shapes, here, place_of_node(other)) {
            connect(node, other);
            connect(other, node);
        }
    }
}

extern "C" fn connect_node(this: Id, _: Sel, node: Id) {
    connect_past(this, node, &grown_shapes(this));
}

extern "C" fn connect_ignoring(this: Id, _: Sel, node: Id, ignored: Id) {
    let ignored = collections::array_items(ignored);
    let mut shapes = grown_shapes(this);
    shapes.retain(|(obstacle, _)| !ignored.contains(obstacle));
    connect_past(this, node, &shapes);
}

extern "C" fn connect_ignoring_buffer(this: Id, _: Sel, node: Id, ignored: Id) {
    let ignored = collections::array_items(ignored);
    let mut shapes = grown_shapes(this);
    for (obstacle, shape) in &mut shapes {
        if ignored.contains(obstacle) {
            *shape = corners(*obstacle);
        }
    }
    connect_past(this, node, &shapes);
}

extern "C" fn nodes_for(this: Id, _: Sel, obstacle: Id) -> Id {
    let nodes = KNOWLEDGE.with(this, |known| known.corners.get(&obstacle).cloned());
    handed_over(collections::array_from(&nodes.unwrap_or_default()))
}

extern "C" fn lock_connection(this: Id, _: Sel, from: Id, to: Id) {
    KNOWLEDGE.with(this, |known| known.locked.insert((from, to)));
}

extern "C" fn unlock_connection(this: Id, _: Sel, from: Id, to: Id) {
    KNOWLEDGE.with(this, |known| known.locked.remove(&(from, to)));
}

extern "C" fn is_locked(this: Id, _: Sel, from: Id, to: Id) -> bool {
    KNOWLEDGE.with(this, |known| known.locked.contains(&(from, to)))
}
