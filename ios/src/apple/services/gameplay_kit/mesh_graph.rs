//! `GKMeshGraph`: 2D triangulated navigation mesh graph around `GKPolygonObstacle` shapes.
//!
//! Used by `super::register` so GameplayKit apps can triangulate walkable space inside bounds, exclude buffered
//! polygon obstacles, inspect triangles, and pathfind through `GKGraphNode2D` vertices, edge midpoints, and
//! triangle centers. Uses `super::{graphs, graph_nodes, obstacles, paths, steering}`,
//! `crate::apple::core_data::collections`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `GKTriangle` ABI layout, `MeshGraphState`, `register`, triangulation and
//! obstacle clipping helpers, and Objective-C method handlers.

#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::{float32x2_t, float32x4_t};

use super::graph_nodes::{connect, make_flat_node, place_of_node};
use super::graphs::{add_nodes, remove_nodes};
use super::paths::{as_deep, from_flat};
use super::steering::{lines_cross, Place};
use super::{allocated, array_of, handed_over, keep_list, list_of, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `GKMeshGraphTriangulationMode` bitflags.
const MODE_VERTICES: usize = 1;
const MODE_CENTERS: usize = 2;
const MODE_EDGE_MIDPOINTS: usize = 4;

const OBSTACLES_KEY: &str = "gkMeshObstacles";

/// Apple's `GKTriangle`: three `vector_float3` points (each 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy)]
struct TriangleAbi {
    points: [float32x4_t; 3],
}

#[derive(Default)]
struct MeshGraphState {
    buffer_radius: f32,
    min_coord: [f32; 2],
    max_coord: [f32; 2],
    triangulation_mode: usize,
    node_class: Class,
    triangles: Vec<[[f32; 2]; 3]>,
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
        MESH_GRAPHS.forget(dead);
    });
}

fn polygon_vertices(obstacle: Id) -> Vec<[f32; 2]> {
    let count = runtime::send(obstacle, "vertexCount", &[]);
    let selector = runtime::sel("vertexAtIndex:");
    let Some(implementation) = runtime::imp_for(obstacle, selector) else {
        return Vec::new();
    };
    let call: extern "C" fn(Id, Sel, usize) -> float32x2_t = unsafe { std::mem::transmute(implementation) };
    (0..count)
        .map(|index| {
            let place = from_flat(call(obstacle, selector, index));
            [place[0], place[1]]
        })
        .collect()
}

fn point_in_polygon(point: [f32; 2], polygon: &[[f32; 2]]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for current in 0..polygon.len() {
        let first = polygon[current];
        let second = polygon[previous];
        let crosses = (first[1] > point[1]) != (second[1] > point[1])
            && point[0] < (second[0] - first[0]) * (point[1] - first[1]) / (second[1] - first[1] + 1e-12) + first[0];
        if crosses {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn point_to_segment_distance(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let delta_x = end[0] - start[0];
    let delta_y = end[1] - start[1];
    let len_sq = delta_x * delta_x + delta_y * delta_y;
    let fraction = if len_sq > 1e-12 {
        (((point[0] - start[0]) * delta_x + (point[1] - start[1]) * delta_y) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let near_x = start[0] + delta_x * fraction;
    let near_y = start[1] + delta_y * fraction;
    ((point[0] - near_x).powi(2) + (point[1] - near_y).powi(2)).sqrt()
}

fn point_blocked(point: [f32; 2], polygons: &[Vec<[f32; 2]>], buffer: f32) -> bool {
    for polygon in polygons {
        if point_in_polygon(point, polygon) {
            return true;
        }
        for index in 0..polygon.len() {
            let next = (index + 1) % polygon.len();
            if point_to_segment_distance(point, polygon[index], polygon[next]) < buffer {
                return true;
            }
        }
    }
    false
}

fn segment_blocked(start: [f32; 2], end: [f32; 2], polygons: &[Vec<[f32; 2]>]) -> bool {
    let first: Place = [start[0], start[1], 0.0];
    let second: Place = [end[0], end[1], 0.0];
    for polygon in polygons {
        for index in 0..polygon.len() {
            let next = (index + 1) % polygon.len();
            let edge0: Place = [polygon[index][0], polygon[index][1], 0.0];
            let edge1: Place = [polygon[next][0], polygon[next][1], 0.0];
            if lines_cross(first, second, edge0, edge1) {
                return true;
            }
        }
    }
    false
}

/// Generates a grid-subdivided triangulation of the walkable region avoiding buffered obstacles.
fn rebuild_triangulation(this: Id) {
    let (buffer, min_coord, max_coord, mode, node_class) = MESH_GRAPHS.with(this, |state| {
        (
            state.buffer_radius,
            state.min_coord,
            state.max_coord,
            state.triangulation_mode,
            state.node_class,
        )
    });
    let polygons: Vec<Vec<[f32; 2]>> = list_of(this, OBSTACLES_KEY)
        .into_iter()
        .map(polygon_vertices)
        .filter(|poly| poly.len() >= 3)
        .collect();
    let existing = collections::array_items(runtime::send(this, "nodes", &[]));
    if !existing.is_empty() {
        remove_nodes(this, &existing);
    }

    let divisions = if polygons.is_empty() { 1usize } else { 8usize };
    let width = (max_coord[0] - min_coord[0]).max(1e-3);
    let height = (max_coord[1] - min_coord[1]).max(1e-3);
    let mut triangles = Vec::new();
    for row in 0..divisions {
        let y0 = min_coord[1] + height * (row as f32 / divisions as f32);
        let y1 = min_coord[1] + height * ((row + 1) as f32 / divisions as f32);
        for col in 0..divisions {
            let x0 = min_coord[0] + width * (col as f32 / divisions as f32);
            let x1 = min_coord[0] + width * ((col + 1) as f32 / divisions as f32);
            for candidate in [[[x0, y0], [x1, y0], [x1, y1]], [[x0, y0], [x1, y1], [x0, y1]]] {
                let center = [
                    (candidate[0][0] + candidate[1][0] + candidate[2][0]) / 3.0,
                    (candidate[0][1] + candidate[1][1] + candidate[2][1]) / 3.0,
                ];
                if !point_blocked(center, &polygons, buffer) {
                    triangles.push(candidate);
                }
            }
        }
    }

    let mut created_nodes: Vec<(Id, [f32; 2])> = Vec::new();
    let effective_class = if node_class != 0 {
        node_class
    } else {
        runtime::class_named("GKGraphNode2D")
    };
    let mut add_unique_node = |point: [f32; 2]| -> Id {
        for &(existing_node, pos) in &created_nodes {
            if (pos[0] - point[0]).abs() < 1e-3 && (pos[1] - point[1]).abs() < 1e-3 {
                return existing_node;
            }
        }
        let made = make_flat_node(effective_class, [point[0], point[1], 0.0]);
        created_nodes.push((made, point));
        made
    };

    for triangle in &triangles {
        let mut local_nodes = Vec::new();
        if mode & MODE_VERTICES != 0 {
            for &corner in triangle {
                if !point_blocked(corner, &polygons, buffer * 0.5) {
                    local_nodes.push(add_unique_node(corner));
                }
            }
        }
        if mode & MODE_CENTERS != 0 {
            let center = [
                (triangle[0][0] + triangle[1][0] + triangle[2][0]) / 3.0,
                (triangle[0][1] + triangle[1][1] + triangle[2][1]) / 3.0,
            ];
            local_nodes.push(add_unique_node(center));
        }
        if mode & MODE_EDGE_MIDPOINTS != 0 {
            for edge in [(0, 1), (1, 2), (2, 0)] {
                let mid = [
                    (triangle[edge.0][0] + triangle[edge.1][0]) * 0.5,
                    (triangle[edge.0][1] + triangle[edge.1][1]) * 0.5,
                ];
                local_nodes.push(add_unique_node(mid));
            }
        }
        for first in 0..local_nodes.len() {
            for second in (first + 1)..local_nodes.len() {
                connect(local_nodes[first], local_nodes[second]);
                connect(local_nodes[second], local_nodes[first]);
            }
        }
    }

    let all_ids: Vec<Id> = created_nodes.iter().map(|&(node, _)| node).collect();
    add_nodes(this, &all_ids);
    MESH_GRAPHS.with(this, |state| state.triangles = triangles);
}

// ----- Objective-C handlers -----

extern "C" fn make_mesh_graph(
    class: Class,
    _: Sel,
    buffer_radius: f32,
    min_coord: float32x2_t,
    max_coord: float32x2_t,
) -> Id {
    make_mesh_graph_class(
        class,
        0,
        buffer_radius,
        min_coord,
        max_coord,
        runtime::class_named("GKGraphNode2D"),
    )
}

extern "C" fn make_mesh_graph_class(
    class: Class,
    _: Sel,
    buffer_radius: f32,
    min_coord: float32x2_t,
    max_coord: float32x2_t,
    node_class: Class,
) -> Id {
    let instance = allocated(class);
    handed_over(init_mesh_graph_class(
        instance,
        0,
        buffer_radius,
        min_coord,
        max_coord,
        node_class,
    ))
}

extern "C" fn init_mesh_graph(
    this: Id,
    _: Sel,
    buffer_radius: f32,
    min_coord: float32x2_t,
    max_coord: float32x2_t,
) -> Id {
    init_mesh_graph_class(
        this,
        0,
        buffer_radius,
        min_coord,
        max_coord,
        runtime::class_named("GKGraphNode2D"),
    )
}

extern "C" fn init_mesh_graph_class(
    this: Id,
    _: Sel,
    buffer_radius: f32,
    min_coord: float32x2_t,
    max_coord: float32x2_t,
    node_class: Class,
) -> Id {
    let min_place = from_flat(min_coord);
    let max_place = from_flat(max_coord);
    MESH_GRAPHS.with(this, |state| {
        state.buffer_radius = buffer_radius;
        state.min_coord = [min_place[0], min_place[1]];
        state.max_coord = [max_place[0], max_place[1]];
        state.triangulation_mode = MODE_VERTICES;
        state.node_class = if node_class != 0 {
            node_class
        } else {
            runtime::class_named("GKGraphNode2D")
        };
    });
    keep_list(this, OBSTACLES_KEY, &[]);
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
        if !list.contains(&item) {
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
    let place = place_of_node(node);
    let origin = [place[0], place[1]];
    let polygons: Vec<Vec<[f32; 2]>> = list_of(this, OBSTACLES_KEY)
        .into_iter()
        .map(polygon_vertices)
        .filter(|poly| poly.len() >= 3)
        .collect();
    let existing = collections::array_items(runtime::send(this, "nodes", &[]));
    add_nodes(this, &[node]);
    for other in existing {
        if other == node {
            continue;
        }
        let target_place = place_of_node(other);
        let target = [target_place[0], target_place[1]];
        if !segment_blocked(origin, target, &polygons) {
            connect(node, other);
            connect(other, node);
        }
    }
}

extern "C" fn graph_triangulate(this: Id, _: Sel) {
    rebuild_triangulation(this);
}

extern "C" fn graph_node_class(this: Id, _: Sel, _index: usize) -> Class {
    MESH_GRAPHS.with(this, |state| state.node_class)
}
