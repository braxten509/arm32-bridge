//! `GKMeshGraph`: 2D triangulated navigation mesh graph around `GKPolygonObstacle` shapes.
//!
//! Used by `super::register` so GameplayKit apps can triangulate walkable space, exclude buffered
//! obstacles, inspect triangles, and pathfind through vertices, centers, and edge midpoints.
//! Uses `super::{graph_nodes, graphs, mesh_archive, mesh_nodes, paths, triangulation}`,
//! `core_data`, `services::system`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `GKTriangle` ABI layout, `MeshGraphState`, `register`, obstacle and node
//! ownership helpers, triangulation, and Objective-C method handlers.

#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::{float32x2_t, float32x4_t};

use super::graph_nodes::place_of_node;
use super::graphs::{add_nodes, nodes_of, remove_nodes};
use super::mesh_archive::{decode_mesh_from_coder, encode_mesh_to_coder};
use super::mesh_nodes::{build_mode_nodes, link_bidirectional, MODE_VERTICES};
use super::paths::{as_deep, from_flat};
use super::triangulation::{containing_triangle, triangulate_field};
use super::{allocated, array_of, handed_over, keep_list, list_of, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const OBSTACLES_KEY: &str = "gkMeshObstacles";

/// Apple's `GKTriangle`: three `vector_float3` points (each 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy)]
struct TriangleAbi {
    points: [float32x4_t; 3],
}

/// Owned snapshot of `MeshGraphState` exchanged with `mesh_archive`.
pub(super) struct MeshStateSnapshot {
    pub(super) buffer_radius: f32,
    pub(super) min_coordinate: [f32; 2],
    pub(super) max_coordinate: [f32; 2],
    pub(super) triangulation_mode: usize,
    pub(super) node_class: Class,
    pub(super) triangles: Vec<[[f32; 2]; 3]>,
    pub(super) triangle_nodes: Vec<Vec<Id>>,
}

struct MeshGraphState {
    buffer_radius: f32,
    min_coordinate: [f32; 2],
    max_coordinate: [f32; 2],
    triangulation_mode: usize,
    node_class: Class,
    triangles: Vec<[[f32; 2]; 3]>,
    triangle_nodes: Vec<Vec<Id>>,
}

impl Default for MeshGraphState {
    fn default() -> Self {
        Self {
            buffer_radius: 0.0,
            min_coordinate: [0.0, 0.0],
            max_coordinate: [0.0, 0.0],
            triangulation_mode: MODE_VERTICES,
            node_class: 0,
            triangles: Vec::new(),
            triangle_nodes: Vec::new(),
        }
    }
}

static MESH_GRAPHS: PerObject<MeshGraphState> = PerObject::new();

/// Registers the `GKMeshGraph` subclass of `GKGraph`.
pub(super) fn register() {
    let graph = define_class("GKMeshGraph", "GKGraph", INSTANCE_SIZE);
    class_methods(
        graph,
        &[
            (
                "graphWithBufferRadius:minCoordinate:maxCoordinate:",
                make_mesh_graph as usize,
            ),
            (
                "graphWithBufferRadius:minCoordinate:maxCoordinate:nodeClass:",
                make_mesh_graph_class as usize,
            ),
            ("supportsSecureCoding", stubs::return_true as usize),
        ],
    );
    methods(
        graph,
        &[
            (
                "initWithBufferRadius:minCoordinate:maxCoordinate:",
                init_mesh_graph as usize,
            ),
            (
                "initWithBufferRadius:minCoordinate:maxCoordinate:nodeClass:",
                init_mesh_graph_class as usize,
            ),
            ("initWithCoder:", init_mesh_graph_coder as usize),
            ("encodeWithCoder:", encode_mesh_graph as usize),
            ("obstacles", graph_obstacles as usize),
            ("bufferRadius", graph_buffer_radius as usize),
            ("triangulationMode", graph_mode as usize),
            ("setTriangulationMode:", graph_set_mode as usize),
            ("triangleCount", graph_triangle_count as usize),
            ("triangleAtIndex:", gives_vectors!(graph_triangle_at)),
            ("addObstacles:", graph_add_obstacles as usize),
            ("removeObstacles:", graph_remove_obstacles as usize),
            ("connectNodeUsingObstacles:", graph_connect_node as usize),
            ("triangulate", graph_triangulate as usize),
            ("classForGenericArgumentAtIndex:", graph_node_class as usize),
        ],
    );
    runtime::on_object_finished(|dead| {
        if let Some(state) = MESH_GRAPHS.forget(dead) {
            release_triangle_nodes(state.triangle_nodes);
        }
    });
}

// ----- Obstacle snapshots, triangle-node retention, and triangulation -----

fn retain_triangle_nodes(groups: &[Vec<Id>]) {
    for group in groups {
        for &node in group {
            if node != 0 {
                counted::retain(node);
            }
        }
    }
}

fn release_triangle_nodes(groups: Vec<Vec<Id>>) {
    for group in groups {
        for node in group {
            if node != 0 {
                counted::release(node);
            }
        }
    }
}

/// Copies the current mesh graph state for archiving.
pub(super) fn snapshot_state(this: Id) -> MeshStateSnapshot {
    MESH_GRAPHS.with(this, |state| MeshStateSnapshot {
        buffer_radius: state.buffer_radius,
        min_coordinate: state.min_coordinate,
        max_coordinate: state.max_coordinate,
        triangulation_mode: state.triangulation_mode,
        node_class: state.node_class,
        triangles: state.triangles.clone(),
        triangle_nodes: state.triangle_nodes.clone(),
    })
}

/// Replaces the stored mesh state while balancing strong retains on `triangle_nodes`.
pub(super) fn replace_state(this: Id, next: MeshStateSnapshot) {
    retain_triangle_nodes(&next.triangle_nodes);
    let previous = MESH_GRAPHS.with(this, |state| {
        state.buffer_radius = next.buffer_radius;
        state.min_coordinate = next.min_coordinate;
        state.max_coordinate = next.max_coordinate;
        state.triangulation_mode = next.triangulation_mode;
        state.node_class = next.node_class;
        state.triangles = next.triangles;
        std::mem::replace(&mut state.triangle_nodes, next.triangle_nodes)
    });
    release_triangle_nodes(previous);
}

fn polygon_vertices(obstacle: Id) -> Vec<[f32; 2]> {
    let count = runtime::send(obstacle, "vertexCount", &[]);
    let selector = runtime::sel("vertexAtIndex:");
    let Some(implementation) = runtime::imp_for(obstacle, selector) else {
        return Vec::new();
    };
    // SAFETY: `GKPolygonObstacle -vertexAtIndex:` returns a `vector_float2`.
    let call: extern "C" fn(Id, Sel, usize) -> float32x2_t = unsafe { std::mem::transmute(implementation) };
    (0..count)
        .map(|index| {
            let place = from_flat(call(obstacle, selector, index));
            [place[0], place[1]]
        })
        .collect()
}

/// Reads every obstacle polygon while retaining each obstacle for the duration of vertex access.
pub(super) fn snapshot_obstacle_polygons(this: Id) -> Vec<Vec<[f32; 2]>> {
    let obstacles = list_of(this, OBSTACLES_KEY);
    for &obstacle in &obstacles {
        if obstacle != 0 {
            counted::retain(obstacle);
        }
    }
    let polygons: Vec<Vec<[f32; 2]>> = obstacles.iter().map(|&obstacle| polygon_vertices(obstacle)).collect();
    for obstacle in obstacles {
        if obstacle != 0 {
            counted::release(obstacle);
        }
    }
    polygons
}

fn rebuild_triangulation(this: Id) {
    let (buffer_radius, min_coordinate, max_coordinate, mode, node_class) = MESH_GRAPHS.with(this, |state| {
        (
            state.buffer_radius,
            state.min_coordinate,
            state.max_coordinate,
            state.triangulation_mode,
            state.node_class,
        )
    });
    let polygons: Vec<Vec<[f32; 2]>> = snapshot_obstacle_polygons(this)
        .into_iter()
        .filter(|polygon| polygon.len() >= 3)
        .collect();
    let existing = nodes_of(this);
    if !existing.is_empty() {
        remove_nodes(this, &existing);
    }

    let mesh = triangulate_field(min_coordinate, max_coordinate, buffer_radius, &polygons);
    let effective_class = if node_class != 0 {
        node_class
    } else {
        runtime::class_named("GKGraphNode2D")
    };
    let mark = counted::pool_mark();
    let (all_nodes, triangle_nodes) = build_mode_nodes(&mesh, mode, effective_class);
    add_nodes(this, &all_nodes);
    retain_triangle_nodes(&triangle_nodes);
    counted::pool_drain(mark);

    let triangles: Vec<[[f32; 2]; 3]> = mesh
        .triangles
        .iter()
        .map(|&corners| corners.map(|vertex| mesh.vertices[vertex]))
        .collect();
    let previous = MESH_GRAPHS.with(this, |state| {
        state.triangles = triangles;
        std::mem::replace(&mut state.triangle_nodes, triangle_nodes)
    });
    release_triangle_nodes(previous);
}

// ----- Objective-C handlers -----

extern "C" fn make_mesh_graph(
    class: Class,
    _: Sel,
    buffer_radius: f32,
    min_coordinate: float32x2_t,
    max_coordinate: float32x2_t,
) -> Id {
    make_mesh_graph_class(
        class,
        0,
        buffer_radius,
        min_coordinate,
        max_coordinate,
        runtime::class_named("GKGraphNode2D"),
    )
}

extern "C" fn make_mesh_graph_class(
    class: Class,
    _: Sel,
    buffer_radius: f32,
    min_coordinate: float32x2_t,
    max_coordinate: float32x2_t,
    node_class: Class,
) -> Id {
    let instance = allocated(class);
    handed_over(init_mesh_graph_class(
        instance,
        0,
        buffer_radius,
        min_coordinate,
        max_coordinate,
        node_class,
    ))
}

extern "C" fn init_mesh_graph(
    this: Id,
    _: Sel,
    buffer_radius: f32,
    min_coordinate: float32x2_t,
    max_coordinate: float32x2_t,
) -> Id {
    init_mesh_graph_class(
        this,
        0,
        buffer_radius,
        min_coordinate,
        max_coordinate,
        runtime::class_named("GKGraphNode2D"),
    )
}

extern "C" fn init_mesh_graph_class(
    this: Id,
    _: Sel,
    buffer_radius: f32,
    min_coordinate: float32x2_t,
    max_coordinate: float32x2_t,
    node_class: Class,
) -> Id {
    let min_place = from_flat(min_coordinate);
    let max_place = from_flat(max_coordinate);
    let effective_class = if node_class != 0 {
        node_class
    } else {
        runtime::class_named("GKGraphNode2D")
    };
    replace_state(
        this,
        MeshStateSnapshot {
            buffer_radius,
            min_coordinate: [min_place[0], min_place[1]],
            max_coordinate: [max_place[0], max_place[1]],
            triangulation_mode: MODE_VERTICES,
            node_class: effective_class,
            triangles: Vec::new(),
            triangle_nodes: Vec::new(),
        },
    );
    keep_list(this, OBSTACLES_KEY, &[]);
    this
}

extern "C" fn encode_mesh_graph(this: Id, _: Sel, coder: Id) {
    encode_mesh_to_coder(this, coder);
}

extern "C" fn init_mesh_graph_coder(this: Id, _: Sel, coder: Id) -> Id {
    match decode_mesh_from_coder(this, coder) {
        Some(true) => return this,
        None => {
            counted::release(this);
            return 0;
        }
        Some(false) => {}
    }
    keep_list(this, OBSTACLES_KEY, &[]);
    replace_state(
        this,
        MeshStateSnapshot {
            buffer_radius: 0.0,
            min_coordinate: [0.0, 0.0],
            max_coordinate: [0.0, 0.0],
            triangulation_mode: MODE_VERTICES,
            node_class: runtime::class_named("GKGraphNode2D"),
            triangles: Vec::new(),
            triangle_nodes: Vec::new(),
        },
    );
    let saved_nodes = Saved::of(coder).objects("_nodes");
    if !saved_nodes.is_empty() {
        add_nodes(this, &saved_nodes);
    }
    this
}

extern "C" fn graph_obstacles(this: Id, _: Sel) -> Id {
    array_of(this, OBSTACLES_KEY)
}

extern "C" fn graph_buffer_radius(this: Id, _: Sel) -> f32 {
    MESH_GRAPHS.with(this, |state| state.buffer_radius)
}

extern "C" fn graph_mode(this: Id, _: Sel) -> usize {
    MESH_GRAPHS.with(this, |state| state.triangulation_mode)
}

extern "C" fn graph_set_mode(this: Id, _: Sel, mode: usize) {
    MESH_GRAPHS.with(this, |state| state.triangulation_mode = mode);
}

extern "C" fn graph_triangle_count(this: Id, _: Sel) -> usize {
    MESH_GRAPHS.with(this, |state| state.triangles.len())
}

extern "C" fn graph_triangle_at(this: Id, _: Sel, index: usize) -> TriangleAbi {
    let points = MESH_GRAPHS.with(this, |state| {
        state
            .triangles
            .get(index)
            .copied()
            .unwrap_or([[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]])
    });
    TriangleAbi {
        points: [
            as_deep([points[0][0], points[0][1], 0.0]),
            as_deep([points[1][0], points[1][1], 0.0]),
            as_deep([points[2][0], points[2][1], 0.0]),
        ],
    }
}

extern "C" fn graph_add_obstacles(this: Id, _: Sel, obstacles: Id) {
    let mut list = list_of(this, OBSTACLES_KEY);
    for item in collections::array_items(obstacles) {
        if item != 0 && !list.contains(&item) {
            list.push(item);
        }
    }
    keep_list(this, OBSTACLES_KEY, &list);
}

extern "C" fn graph_remove_obstacles(this: Id, _: Sel, obstacles: Id) {
    let remove = collections::array_items(obstacles);
    let mut list = list_of(this, OBSTACLES_KEY);
    list.retain(|item| !remove.contains(item));
    keep_list(this, OBSTACLES_KEY, &list);
}

extern "C" fn graph_connect_node(this: Id, _: Sel, node: Id) {
    if node == 0 {
        return;
    }
    add_nodes(this, &[node]);
    let place = place_of_node(node);
    let point = [place[0], place[1]];
    if !point[0].is_finite() || !point[1].is_finite() {
        return;
    }
    let targets = MESH_GRAPHS.with(this, |state| {
        let items = containing_triangle(&state.triangles, point)
            .and_then(|index| state.triangle_nodes.get(index))
            .cloned()
            .unwrap_or_default();
        for &target in &items {
            if target != 0 {
                counted::retain(target);
            }
        }
        items
    });
    for &target in &targets {
        link_bidirectional(node, target);
    }
    for target in targets {
        if target != 0 {
            counted::release(target);
        }
    }
}

extern "C" fn graph_triangulate(this: Id, _: Sel) {
    rebuild_triangulation(this);
}

extern "C" fn graph_node_class(this: Id, _: Sel, _index: usize) -> Class {
    MESH_GRAPHS.with(this, |state| state.node_class)
}
