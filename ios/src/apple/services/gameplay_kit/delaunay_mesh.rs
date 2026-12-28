//! Incremental constrained Delaunay fallback mesh for degenerate or pinched obstacle layouts.
//!
//! Used by `super::triangulation` when the advancing-front sweep cannot accept a domain directly
//! (for example touching corners or collinear vertices). Uses `super::{polygon_clip, triangulation}`.
//!
//! Main parts, in order: mesh structures, mesh construction, vertex location and splitting, and
//! Lawson Delaunay edge flips.

use super::polygon_clip::planarize_constraints;
use super::triangulation::{in_circle_status, orient, snap_tolerance_for, BoxBounds, Contour, SpatialSnap};

pub(super) const NONE: usize = usize::MAX;
const WALK_SLACK_FACTOR: f64 = 1e-11;

/// One counter-clockwise triangle in the fallback triangulation mesh.
pub(super) struct MeshTriangle {
    pub(super) vertices: [usize; 3],
    pub(super) neighbors: [usize; 3],
    pub(super) constrained: [bool; 3],
}

enum Location {
    Inside(usize),
    OnEdge(usize, usize),
}

/// Mutable constrained Delaunay mesh covering a bounding rectangle.
pub(super) struct DelaunayMesh {
    pub(super) points: Vec<[f64; 2]>,
    pub(super) triangles: Vec<MeshTriangle>,
    pub(super) vertex_triangle: Vec<usize>,
    pub(super) area_epsilon: f64,
}

impl DelaunayMesh {
    /// Builds a constrained Delaunay mesh over `bounds` respecting every contour edge.
    pub(super) fn build(bounds: BoxBounds, contours: &[Contour]) -> Self {
        let tolerance = snap_tolerance_for(bounds);
        let max_coord = bounds
            .min_x
            .abs()
            .max(bounds.max_x.abs())
            .max(bounds.min_y.abs())
            .max(bounds.max_y.abs());
        let mut snap = SpatialSnap::with_coordinate_scale(tolerance, max_coord);
        let top_left = snap.insert([bounds.min_x, bounds.max_y]);
        let bottom_left = snap.insert([bounds.min_x, bounds.min_y]);
        let bottom_right = snap.insert([bounds.max_x, bounds.min_y]);
        let top_right = snap.insert([bounds.max_x, bounds.max_y]);

        let constraints = planarize_constraints(&mut snap, contours);
        let points = snap.points;
        let vertex_count = points.len();
        let width = (bounds.max_x - bounds.min_x).max(1e-9);
        let height = (bounds.max_y - bounds.min_y).max(1e-9);
        let mut mesh = Self {
            points,
            triangles: vec![
                MeshTriangle {
                    vertices: [top_left, bottom_right, top_right],
                    neighbors: [NONE, NONE, 1],
                    constrained: [true, true, false],
                },
                MeshTriangle {
                    vertices: [top_left, bottom_left, bottom_right],
                    neighbors: [NONE, 0, NONE],
                    constrained: [true, false, true],
                },
            ],
            vertex_triangle: vec![0; vertex_count],
            area_epsilon: (width * height) * WALK_SLACK_FACTOR,
        };
        mesh.vertex_triangle[top_left] = 0;
        mesh.vertex_triangle[bottom_left] = 1;
        mesh.vertex_triangle[bottom_right] = 0;
        mesh.vertex_triangle[top_right] = 0;

        let mut order: Vec<usize> = (4..vertex_count).collect();
        let bins = ((order.len() as f64).sqrt().ceil() as i64).max(1);
        order.sort_by(|&left, &right| {
            let left_point = mesh.points[left];
            let right_point = mesh.points[right];
            let left_row = (((left_point[1] - bounds.min_y) / height) * bins as f64) as i64;
            let right_row = (((right_point[1] - bounds.min_y) / height) * bins as f64) as i64;
            left_row.cmp(&right_row).then_with(|| {
                if left_row % 2 == 0 {
                    left_point[0].total_cmp(&right_point[0])
                } else {
                    right_point[0].total_cmp(&left_point[0])
                }
            })
        });

        let mut hint = 0usize;
        for vertex in order {
            hint = mesh.insert_vertex(vertex, hint);
        }
        for (start, end, _) in constraints {
            mesh.enforce_constraint(start, end);
        }
        mesh.legalize_all();
        mesh
    }

    // ----- Vertex location and splitting -----

    fn classify_point(&self, triangle_index: usize, point: [f64; 2]) -> ([f64; 3], Option<Location>) {
        let corners = self.triangles[triangle_index]
            .vertices
            .map(|vertex| self.points[vertex]);
        let areas = [
            orient(corners[1], corners[2], point),
            orient(corners[2], corners[0], point),
            orient(corners[0], corners[1], point),
        ];
        if areas.iter().all(|&area| area >= -self.area_epsilon) {
            for slot in 0..3 {
                if areas[slot] <= self.area_epsilon {
                    return (areas, Some(Location::OnEdge(triangle_index, slot)));
                }
            }
            return (areas, Some(Location::Inside(triangle_index)));
        }
        (areas, None)
    }

    fn locate_point(&self, point: [f64; 2], start: usize) -> Option<Location> {
        let mut current = start.min(self.triangles.len().saturating_sub(1));
        for _ in 0..(self.triangles.len() + 4) {
            let (areas, hit) = self.classify_point(current, point);
            let mut worst_slot = NONE;
            let mut worst_area = -self.area_epsilon;
            for (slot, &area) in areas.iter().enumerate() {
                if area < worst_area && self.triangles[current].neighbors[slot] != NONE {
                    worst_area = area;
                    worst_slot = slot;
                }
            }
            if worst_slot != NONE {
                current = self.triangles[current].neighbors[worst_slot];
                continue;
            }
            if hit.is_some() {
                return hit;
            }
            break;
        }
        let mut best_triangle = NONE;
        let mut best_min_area = f64::NEG_INFINITY;
        for index in 0..self.triangles.len() {
            let (areas, hit) = self.classify_point(index, point);
            if hit.is_some() {
                return hit;
            }
            let min_area = areas[0].min(areas[1]).min(areas[2]);
            if min_area > best_min_area {
                best_min_area = min_area;
                best_triangle = index;
            }
        }
        (best_triangle != NONE).then_some(Location::Inside(best_triangle))
    }

    fn insert_vertex(&mut self, vertex: usize, hint: usize) -> usize {
        let Some(location) = self.locate_point(self.points[vertex], hint) else {
            return hint;
        };
        let mut flip_stack = Vec::with_capacity(8);
        let next_hint = match location {
            Location::Inside(triangle_index) => {
                self.split_interior(triangle_index, vertex, &mut flip_stack);
                triangle_index
            }
            Location::OnEdge(triangle_index, slot) => {
                self.split_edge(triangle_index, slot, vertex, &mut flip_stack);
                triangle_index
            }
        };
        self.legalize_stack(&mut flip_stack);
        next_hint
    }

    fn split_interior(&mut self, first_index: usize, vertex: usize, stack: &mut Vec<(usize, usize)>) {
        let original = &self.triangles[first_index];
        let [corner0, corner1, corner2] = original.vertices;
        let [neighbor0, neighbor1, neighbor2] = original.neighbors;
        let [locked0, locked1, locked2] = original.constrained;
        let second_index = self.triangles.len();
        let third_index = second_index + 1;

        self.triangles[first_index] = MeshTriangle {
            vertices: [vertex, corner0, corner1],
            neighbors: [neighbor2, second_index, third_index],
            constrained: [locked2, false, false],
        };
        self.triangles.push(MeshTriangle {
            vertices: [vertex, corner1, corner2],
            neighbors: [neighbor0, third_index, first_index],
            constrained: [locked0, false, false],
        });
        self.triangles.push(MeshTriangle {
            vertices: [vertex, corner2, corner0],
            neighbors: [neighbor1, first_index, second_index],
            constrained: [locked1, false, false],
        });
        self.replace_neighbor(neighbor0, first_index, second_index);
        self.replace_neighbor(neighbor1, first_index, third_index);
        for triangle_index in [first_index, second_index, third_index] {
            self.record_triangle_vertices(triangle_index);
            stack.push((triangle_index, 0));
        }
    }

    fn split_edge(&mut self, first_index: usize, slot: usize, vertex: usize, stack: &mut Vec<(usize, usize)>) {
        let first_triangle = &self.triangles[first_index];
        let apex = first_triangle.vertices[slot];
        let start = first_triangle.vertices[(slot + 1) % 3];
        let end = first_triangle.vertices[(slot + 2) % 3];
        let neighbor_after = first_triangle.neighbors[(slot + 1) % 3];
        let neighbor_before = first_triangle.neighbors[(slot + 2) % 3];
        let locked_after = first_triangle.constrained[(slot + 1) % 3];
        let locked_before = first_triangle.constrained[(slot + 2) % 3];
        let edge_locked = first_triangle.constrained[slot];
        let opposite_index = first_triangle.neighbors[slot];

        if opposite_index == NONE {
            let second_index = self.triangles.len();
            self.triangles[first_index] = MeshTriangle {
                vertices: [vertex, apex, start],
                neighbors: [neighbor_before, NONE, second_index],
                constrained: [locked_before, edge_locked, false],
            };
            self.triangles.push(MeshTriangle {
                vertices: [vertex, end, apex],
                neighbors: [neighbor_after, first_index, NONE],
                constrained: [locked_after, false, edge_locked],
            });
            self.replace_neighbor(neighbor_after, first_index, second_index);
            for triangle_index in [first_index, second_index] {
                self.record_triangle_vertices(triangle_index);
                stack.push((triangle_index, 0));
            }
            return;
        }

        let opposite_slot = self.neighbor_slot(opposite_index, first_index);
        let opposite_triangle = &self.triangles[opposite_index];
        let other_apex = opposite_triangle.vertices[opposite_slot];
        let other_after = opposite_triangle.neighbors[(opposite_slot + 1) % 3];
        let other_before = opposite_triangle.neighbors[(opposite_slot + 2) % 3];
        let other_locked_after = opposite_triangle.constrained[(opposite_slot + 1) % 3];
        let other_locked_before = opposite_triangle.constrained[(opposite_slot + 2) % 3];

        let third_index = self.triangles.len();
        let fourth_index = third_index + 1;
        self.triangles[first_index] = MeshTriangle {
            vertices: [vertex, apex, start],
            neighbors: [neighbor_before, opposite_index, third_index],
            constrained: [locked_before, edge_locked, false],
        };
        self.triangles.push(MeshTriangle {
            vertices: [vertex, end, apex],
            neighbors: [neighbor_after, first_index, fourth_index],
            constrained: [locked_after, false, edge_locked],
        });
        self.triangles[opposite_index] = MeshTriangle {
            vertices: [vertex, start, other_apex],
            neighbors: [other_after, fourth_index, first_index],
            constrained: [other_locked_after, false, edge_locked],
        };
        self.triangles.push(MeshTriangle {
            vertices: [vertex, other_apex, end],
            neighbors: [other_before, third_index, opposite_index],
            constrained: [other_locked_before, edge_locked, false],
        });
        self.replace_neighbor(neighbor_after, first_index, third_index);
        self.replace_neighbor(other_before, opposite_index, fourth_index);
        for triangle_index in [first_index, third_index, opposite_index, fourth_index] {
            self.record_triangle_vertices(triangle_index);
            stack.push((triangle_index, 0));
        }
    }

    // ----- Lawson flips -----

    fn legalize_all(&mut self) {
        let mut stack = Vec::new();
        for triangle_index in 0..self.triangles.len() {
            for slot in 0..3 {
                let neighbor = self.triangles[triangle_index].neighbors[slot];
                if neighbor != NONE && triangle_index < neighbor && self.should_flip(triangle_index, slot) {
                    stack.push((triangle_index, slot));
                }
            }
        }
        let mut remaining = self.triangles.len() * 16 + 1024;
        while let Some((triangle_index, slot)) = stack.pop() {
            if remaining == 0 || !self.should_flip(triangle_index, slot) {
                continue;
            }
            remaining -= 1;
            let opposite_index = self.triangles[triangle_index].neighbors[slot];
            self.flip_edge(triangle_index, slot);
            stack.push((triangle_index, 0));
            stack.push((triangle_index, 2));
            stack.push((opposite_index, 0));
            stack.push((opposite_index, 1));
        }
    }

    fn legalize_stack(&mut self, stack: &mut Vec<(usize, usize)>) {
        let mut remaining = self.triangles.len() * 16 + 1024;
        while let Some((triangle_index, slot)) = stack.pop() {
            if remaining == 0 || !self.should_flip(triangle_index, slot) {
                continue;
            }
            remaining -= 1;
            let opposite_index = self.triangles[triangle_index].neighbors[slot];
            self.flip_edge(triangle_index, slot);
            stack.push((triangle_index, 0));
            stack.push((opposite_index, 0));
        }
    }

    pub(super) fn quad_is_convex(&self, triangle_index: usize, slot: usize) -> Option<(usize, usize, usize, usize)> {
        let triangle = &self.triangles[triangle_index];
        let opposite_index = triangle.neighbors[slot];
        if opposite_index == NONE {
            return None;
        }
        let opposite_slot = self.neighbor_slot(opposite_index, triangle_index);
        let apex = triangle.vertices[slot];
        let first = triangle.vertices[(slot + 1) % 3];
        let second = triangle.vertices[(slot + 2) % 3];
        let other = self.triangles[opposite_index].vertices[opposite_slot];
        let strictly_convex = orient(self.points[apex], self.points[first], self.points[other]) > self.area_epsilon
            && orient(self.points[apex], self.points[other], self.points[second]) > self.area_epsilon;
        strictly_convex.then_some((apex, first, second, other))
    }

    fn should_flip(&self, triangle_index: usize, slot: usize) -> bool {
        if self.triangles[triangle_index].constrained[slot] {
            return false;
        }
        let Some((apex, first, second, other)) = self.quad_is_convex(triangle_index, slot) else {
            return false;
        };
        in_circle_status(
            self.points[apex],
            self.points[first],
            self.points[second],
            self.points[other],
        ) > 0
    }

    pub(super) fn flip_edge(&mut self, first_index: usize, slot: usize) -> (usize, usize) {
        let first_triangle = &self.triangles[first_index];
        let opposite_index = first_triangle.neighbors[slot];
        let opposite_slot = self.neighbor_slot(opposite_index, first_index);

        let apex = first_triangle.vertices[slot];
        let start = first_triangle.vertices[(slot + 1) % 3];
        let end = first_triangle.vertices[(slot + 2) % 3];
        let neighbor_after = first_triangle.neighbors[(slot + 1) % 3];
        let neighbor_before = first_triangle.neighbors[(slot + 2) % 3];
        let locked_after = first_triangle.constrained[(slot + 1) % 3];
        let locked_before = first_triangle.constrained[(slot + 2) % 3];

        let opposite_triangle = &self.triangles[opposite_index];
        let other_apex = opposite_triangle.vertices[opposite_slot];
        let other_after = opposite_triangle.neighbors[(opposite_slot + 1) % 3];
        let other_before = opposite_triangle.neighbors[(opposite_slot + 2) % 3];
        let other_locked_after = opposite_triangle.constrained[(opposite_slot + 1) % 3];
        let other_locked_before = opposite_triangle.constrained[(opposite_slot + 2) % 3];

        self.triangles[first_index] = MeshTriangle {
            vertices: [apex, start, other_apex],
            neighbors: [other_after, opposite_index, neighbor_before],
            constrained: [other_locked_after, false, locked_before],
        };
        self.triangles[opposite_index] = MeshTriangle {
            vertices: [apex, other_apex, end],
            neighbors: [other_before, neighbor_after, first_index],
            constrained: [other_locked_before, locked_after, false],
        };
        self.replace_neighbor(other_after, opposite_index, first_index);
        self.replace_neighbor(neighbor_after, first_index, opposite_index);
        self.record_triangle_vertices(first_index);
        self.record_triangle_vertices(opposite_index);
        (apex, other_apex)
    }

    pub(super) fn neighbor_slot(&self, triangle_index: usize, target_neighbor: usize) -> usize {
        self.triangles[triangle_index]
            .neighbors
            .iter()
            .position(|&neighbor| neighbor == target_neighbor)
            .unwrap_or(0)
    }

    fn replace_neighbor(&mut self, triangle_index: usize, old_neighbor: usize, new_neighbor: usize) {
        if triangle_index == NONE {
            return;
        }
        for neighbor in &mut self.triangles[triangle_index].neighbors {
            if *neighbor == old_neighbor {
                *neighbor = new_neighbor;
                return;
            }
        }
    }

    fn record_triangle_vertices(&mut self, triangle_index: usize) {
        for vertex in self.triangles[triangle_index].vertices {
            self.vertex_triangle[vertex] = triangle_index;
        }
    }
}
