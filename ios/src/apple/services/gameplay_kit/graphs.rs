//! `GKGraph` and `GKGridGraph`: the nodes of a map, and ways through it.
//!
//! Used by `super::register` and `super::obstacles`. Uses `super::graph_nodes`, `super::path_finding` and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register`, graphs and their nodes, connecting by cost, and grids.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::graph_nodes::{as_square, connect, from_square, isolate, make_square_node, square_of, Square};
use super::path_finding::find_way;
use super::{allocated, array_of, ask_float, handed_over, keep_list, list_of, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::{FxHashMap, FxHashSet};

const NODES: &str = "gkNodes";
/// The steps from a square to the four beside it and to the four at its corners.
const BESIDE: [[i32; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];
const AT_CORNERS: [[i32; 2]; 4] = [[-1, -1], [1, -1], [-1, 1], [1, 1]];

/// What a grid keeps besides its nodes.
#[derive(Default)]
struct Grid {
    origin: [i32; 2],
    width: usize,
    height: usize,
    diagonals: bool,
    class: Class,
    squares: FxHashMap<[i32; 2], Id>,
}

static GRIDS: PerObject<Grid> = PerObject::new();

pub(super) fn register() {
    let graph = define_class("GKGraph", "NSObject", INSTANCE_SIZE);
    class_methods(graph, &[("graphWithNodes:", make as usize)]);
    methods(
        graph,
        &[
            ("initWithNodes:", init as usize),
            ("copyWithZone:", copy as usize),
            ("nodes", nodes as usize),
            ("addNodes:", add as usize),
            ("removeNodes:", remove as usize),
            ("connectNodeToLowestCostNode:bidirectional:", connect_cheapest as usize),
            ("findPathFromNode:toNode:", way as usize),
        ],
    );
    let grid = define_class("GKGridGraph", "GKGraph", INSTANCE_SIZE);
    class_methods(
        grid,
        &[
            (
                "graphFromGridStartingAt:width:height:diagonalsAllowed:",
                make_grid as usize,
            ),
            (
                "graphFromGridStartingAt:width:height:diagonalsAllowed:nodeClass:",
                make_grid_of as usize,
            ),
        ],
    );
    methods(
        grid,
        &[
            (
                "initFromGridStartingAt:width:height:diagonalsAllowed:",
                init_grid as usize,
            ),
            (
                "initFromGridStartingAt:width:height:diagonalsAllowed:nodeClass:",
                init_grid_of as usize,
            ),
            ("gridOrigin", grid_origin as usize),
            ("gridWidth", grid_width as usize),
            ("gridHeight", grid_height as usize),
            ("diagonalsAllowed", diagonals_allowed as usize),
            ("nodeAtGridPosition:", node_at as usize),
            ("connectNodeToAdjacentNodes:", connect_adjacent as usize),
            ("classForGenericArgumentAtIndex:", grid_class as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        GRIDS.forget(object);
    });
}

pub(super) fn nodes_of(graph: Id) -> Vec<Id> {
    list_of(graph, NODES)
}

/// Puts nodes into a graph, each once.
pub(super) fn add_nodes(graph: Id, new: &[Id]) {
    let mut all = nodes_of(graph);
    let mut known: FxHashSet<Id> = all.iter().copied().collect();
    all.extend(new.iter().copied().filter(|&node| node != 0 && known.insert(node)));
    keep_list(graph, NODES, &all);
    GRIDS.with(graph, |grid| {
        if grid.class != 0 {
            for &node in new {
                grid.squares.entry(square_of(node)).or_insert(node);
            }
        }
    });
}

/// Takes nodes out of a graph and parts them from all others.
pub(super) fn remove_nodes(graph: Id, gone: &[Id]) {
    let gone: FxHashSet<Id> = gone.iter().copied().collect();
    gone.iter().for_each(|&node| isolate(node));
    GRIDS.with(graph, |grid| grid.squares.retain(|_, node| !gone.contains(node)));
    let mut all = nodes_of(graph);
    all.retain(|node| !gone.contains(node));
    keep_list(graph, NODES, &all);
}

extern "C" fn make(class: Class, _: Sel, list: Id) -> Id {
    handed_over(runtime::send(allocated(class), "initWithNodes:", &[list]))
}

extern "C" fn init(this: Id, _: Sel, list: Id) -> Id {
    add_nodes(this, &collections::array_items(list));
    this
}

/// A graph with the same nodes: the nodes themselves stay one.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copied = allocated(runtime::lock().class_of(this));
    let grid = GRIDS.with(this, |grid| Grid {
        squares: grid.squares.clone(),
        ..*grid
    });
    GRIDS.with(copied, |kept| *kept = grid);
    keep_list(copied, NODES, &nodes_of(this));
    copied
}

extern "C" fn nodes(this: Id, _: Sel) -> Id {
    array_of(this, NODES)
}

extern "C" fn add(this: Id, _: Sel, list: Id) {
    add_nodes(this, &collections::array_items(list));
}

extern "C" fn remove(this: Id, _: Sel, list: Id) {
    remove_nodes(this, &collections::array_items(list));
}

/// Adds a node and connects it with the one it costs least to reach.
extern "C" fn connect_cheapest(this: Id, _: Sel, node: Id, both: u8) {
    let nearest = nodes_of(this)
        .into_iter()
        .filter(|&other| other != node)
        .map(|other| (ask_float(node, "costToNode:", other), other))
        .min_by(|first, second| first.0.total_cmp(&second.0));
    add_nodes(this, &[node]);
    if let Some((_, other)) = nearest {
        connect(node, other);
        if both != 0 {
            connect(other, node);
        }
    }
}

extern "C" fn way(_this: Id, _: Sel, start: Id, goal: Id) -> Id {
    handed_over(collections::array_from(&find_way(start, goal)))
}

extern "C" fn make_grid(class: Class, selector: Sel, at: Square, width: i32, height: i32, diagonals: u8) -> Id {
    handed_over(init_grid(allocated(class), selector, at, width, height, diagonals))
}

extern "C" fn make_grid_of(
    class: Class,
    selector: Sel,
    at: Square,
    width: i32,
    height: i32,
    diagonals: u8,
    nodes: Class,
) -> Id {
    handed_over(init_grid_of(
        allocated(class),
        selector,
        at,
        width,
        height,
        diagonals,
        nodes,
    ))
}

extern "C" fn init_grid(this: Id, selector: Sel, at: Square, width: i32, height: i32, diagonals: u8) -> Id {
    let nodes = runtime::class_named("GKGridGraphNode");
    init_grid_of(this, selector, at, width, height, diagonals, nodes)
}

extern "C" fn init_grid_of(this: Id, _: Sel, at: Square, width: i32, height: i32, diagonals: u8, class: Class) -> Id {
    let origin = from_square(at);
    let (width, height) = (width.max(0), height.max(0));
    GRIDS.with(this, |grid| {
        *grid = Grid {
            origin,
            width: width as usize,
            height: height as usize,
            diagonals: diagonals != 0,
            class,
            squares: FxHashMap::default(),
        }
    });
    let mark = crate::apple::shared::counted::pool_mark();
    let squares = (0..width).flat_map(|across| (0..height).map(move |up| [across, up]));
    let made: Vec<Id> = squares
        .map(|[across, up]| make_square_node(class, [origin[0] + across, origin[1] + up]))
        .collect();
    add_nodes(this, &made);
    crate::apple::shared::counted::pool_drain(mark);
    for node in made {
        connect_beside(this, node, false);
    }
    this
}

/// The squares one step away.
fn beside(grid: &Grid, [across, up]: [i32; 2]) -> Vec<Id> {
    let corners = if grid.diagonals { &AT_CORNERS[..] } else { &[] };
    BESIDE
        .iter()
        .chain(corners)
        .filter_map(|step| grid.squares.get(&[across + step[0], up + step[1]]).copied())
        .collect()
}

fn connect_beside(graph: Id, node: Id, both: bool) {
    for other in GRIDS.with(graph, |grid| beside(grid, square_of(node))) {
        connect(node, other);
        if both {
            connect(other, node);
        }
    }
}

extern "C" fn connect_adjacent(this: Id, _: Sel, node: Id) {
    add_nodes(this, &[node]);
    connect_beside(this, node, true);
}

extern "C" fn grid_origin(this: Id, _: Sel) -> Square {
    as_square(GRIDS.with(this, |grid| grid.origin))
}

extern "C" fn grid_width(this: Id, _: Sel) -> usize {
    GRIDS.with(this, |grid| grid.width)
}

extern "C" fn grid_height(this: Id, _: Sel) -> usize {
    GRIDS.with(this, |grid| grid.height)
}

extern "C" fn diagonals_allowed(this: Id, _: Sel) -> bool {
    GRIDS.with(this, |grid| grid.diagonals)
}

extern "C" fn grid_class(this: Id, _: Sel, _index: usize) -> Class {
    GRIDS.with(this, |grid| grid.class)
}

extern "C" fn node_at(this: Id, _: Sel, square: Square) -> Id {
    let square = from_square(square);
    GRIDS.with(this, |grid| grid.squares.get(&square).copied().unwrap_or(0))
}
