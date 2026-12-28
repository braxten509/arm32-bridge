//! Node and connection generation for all seven `GKMeshGraphTriangulationMode` flag combinations.
//!
//! Used by `super::mesh_graph` after triangulation to instantiate vertices, triangle centers, and
//! edge midpoints of the graph's node class and wire their bidirectional connections.
//! Uses `super::{delaunay_mesh, graph_nodes, triangulation}` and `rustc_hash`.
//!
//! Main parts, in order: mode bitflags, bidirectional linking, and `build_mode_nodes`.

use rustc_hash::FxHashMap;

use super::delaunay_mesh::NONE;
use super::graph_nodes::{connect, make_flat_node};
use super::triangulation::Triangulation;
use crate::apple_objects::runtime::{Class, Id};

/// `GKMeshGraphTriangulationMode` bitflags.
pub(super) const MODE_VERTICES: usize = 1;
const MODE_CENTERS: usize = 2;
const MODE_EDGE_MIDPOINTS: usize = 4;

/// Links `first` and `second` in both directions when both are distinct live nodes.
pub(super) fn link_bidirectional(first: Id, second: Id) {
    if first != 0 && second != 0 && first != second {
        connect(first, second);
        connect(second, first);
    }
}

/// Builds all nodes and per-triangle node groups for `mesh` according to `mode`.
pub(super) fn build_mode_nodes(mesh: &Triangulation, mode: usize, node_class: Class) -> (Vec<Id>, Vec<Vec<Id>>) {
    let use_vertices = mode & MODE_VERTICES != 0;
    let use_centers = mode & MODE_CENTERS != 0;
    let use_midpoints = mode & MODE_EDGE_MIDPOINTS != 0;
    let triangle_count = mesh.triangles.len();

    let mut all_nodes = Vec::new();
    let mut vertex_nodes = vec![0 as Id; mesh.vertices.len()];
    let mut center_nodes = vec![0 as Id; triangle_count];
    for (triangle_index, &corners) in mesh.triangles.iter().enumerate() {
        if use_vertices {
            for vertex_index in corners {
                if vertex_nodes[vertex_index] == 0 {
                    let point = mesh.vertices[vertex_index];
                    let made = make_flat_node(node_class, [point[0], point[1], 0.0]);
                    vertex_nodes[vertex_index] = made;
                    all_nodes.push(made);
                }
            }
        }
        if use_centers {
            let first = mesh.vertices[corners[0]];
            let second = mesh.vertices[corners[1]];
            let third = mesh.vertices[corners[2]];
            let center = [
                (first[0] + second[0] + third[0]) / 3.0,
                (first[1] + second[1] + third[1]) / 3.0,
                0.0,
            ];
            let made = make_flat_node(node_class, center);
            center_nodes[triangle_index] = made;
            all_nodes.push(made);
        }
    }

    let mut edge_nodes: FxHashMap<(usize, usize), Id> = FxHashMap::default();
    let mut triangle_edge_nodes = vec![[0 as Id; 3]; triangle_count];
    if use_midpoints {
        for (triangle_index, &corners) in mesh.triangles.iter().enumerate() {
            for slot in 0..3 {
                let start = corners[(slot + 1) % 3];
                let end = corners[(slot + 2) % 3];
                let key = (start.min(end), start.max(end));
                let midpoint_node = *edge_nodes.entry(key).or_insert_with(|| {
                    let first = mesh.vertices[start];
                    let second = mesh.vertices[end];
                    let made = make_flat_node(
                        node_class,
                        [(first[0] + second[0]) * 0.5, (first[1] + second[1]) * 0.5, 0.0],
                    );
                    all_nodes.push(made);
                    made
                });
                triangle_edge_nodes[triangle_index][slot] = midpoint_node;
            }
        }
    }

    let mut triangle_nodes = vec![Vec::new(); triangle_count];
    for (triangle_index, &corners) in mesh.triangles.iter().enumerate() {
        if use_vertices {
            for vertex_index in corners {
                triangle_nodes[triangle_index].push(vertex_nodes[vertex_index]);
            }
        }
        if use_centers {
            triangle_nodes[triangle_index].push(center_nodes[triangle_index]);
        }
        if use_midpoints {
            triangle_nodes[triangle_index].extend(triangle_edge_nodes[triangle_index]);
        }
        if use_vertices && !use_midpoints {
            link_bidirectional(vertex_nodes[corners[0]], vertex_nodes[corners[1]]);
            link_bidirectional(vertex_nodes[corners[1]], vertex_nodes[corners[2]]);
            link_bidirectional(vertex_nodes[corners[2]], vertex_nodes[corners[0]]);
        }
        if use_centers && !use_midpoints {
            for slot in 0..3 {
                let neighbor = mesh.neighbors[triangle_index][slot];
                if neighbor != NONE && neighbor > triangle_index {
                    link_bidirectional(center_nodes[triangle_index], center_nodes[neighbor]);
                }
            }
        }
        if use_vertices && use_centers {
            for vertex_index in corners {
                link_bidirectional(center_nodes[triangle_index], vertex_nodes[vertex_index]);
            }
        }
        if use_midpoints {
            let [first_mid, second_mid, third_mid] = triangle_edge_nodes[triangle_index];
            link_bidirectional(first_mid, second_mid);
            link_bidirectional(second_mid, third_mid);
            link_bidirectional(third_mid, first_mid);
        }
        if use_midpoints && use_vertices {
            for (slot, &mid) in triangle_edge_nodes[triangle_index].iter().enumerate() {
                let start = corners[(slot + 1) % 3];
                let end = corners[(slot + 2) % 3];
                link_bidirectional(mid, vertex_nodes[start]);
                link_bidirectional(mid, vertex_nodes[end]);
            }
        }
        if use_midpoints && use_centers {
            for &mid in &triangle_edge_nodes[triangle_index] {
                link_bidirectional(center_nodes[triangle_index], mid);
            }
        }
    }
    (all_nodes, triangle_nodes)
}
