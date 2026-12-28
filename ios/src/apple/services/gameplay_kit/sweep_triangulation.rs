//! Sweep-line constrained Delaunay triangulation following Domiter and Zalik (2008).
//!
//! Used by `super::triangulation` as the primary triangulator for valid walkable domains,
//! matching Apple's advancing-front sweep, helper-point placement, and flood-fill ordering.
//! Uses `super::delaunay_mesh::NONE`, `super::sweep_edges`, `super::triangulation`, and `rustc_hash`.
//!
//! Main parts, in order: front and triangle structures, `sweep_domain`, interior flood-fill
//! extraction, and advancing-front point events with basin filling.

use super::delaunay_mesh::NONE;
use super::triangulation::{orient, signed_twice_area, Triangulation, AREA_EPSILON};
use rustc_hash::FxHashMap;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

const HELPER_MARGIN_FACTOR: f64 = 0.3;
pub(super) const SWEEP_EPSILON: f64 = 1e-12;
const DUPLICATE_EPSILON: f64 = 1e-9;

#[derive(Clone, Copy)]
pub(super) struct SweepTriangle {
    pub(super) vertices: [usize; 3],
    pub(super) neighbors: [usize; 3],
    pub(super) constrained: [bool; 3],
    pub(super) interior: bool,
}

pub(super) struct FrontNode {
    pub(super) point: usize,
    pub(super) triangle: usize,
    pub(super) previous: usize,
    pub(super) next: usize,
    pub(super) alive: bool,
}

pub(super) struct SweepState {
    pub(super) points: Vec<[f64; 2]>,
    pub(super) triangles: Vec<SweepTriangle>,
    pub(super) front: Vec<FrontNode>,
    pub(super) head: usize,
    pub(super) search: usize,
    pub(super) point_front: Vec<usize>,
    pub(super) vertex_triangle: Vec<usize>,
    pub(super) edges_at: Vec<Vec<usize>>,
    pub(super) step_budget: usize,
}

/// Triangulates a single walkable domain via the Domiter-Zalik sweep, returning `None` if degenerate.
pub(super) fn sweep_domain(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>]) -> Option<Triangulation> {
    let mut points = Vec::new();
    let mut raw_edges = Vec::new();
    let mut expected_area = signed_twice_area(outer) * 0.5;
    append_polygon(outer, &mut points, &mut raw_edges);
    for hole in holes {
        expected_area -= signed_twice_area(hole).abs() * 0.5;
        append_polygon(hole, &mut points, &mut raw_edges);
    }
    let count = points.len();
    if count < 3 || expected_area <= AREA_EPSILON {
        return None;
    }

    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&left, &right| {
        points[left][1]
            .total_cmp(&points[right][1])
            .then_with(|| points[left][0].total_cmp(&points[right][0]))
    });
    let mut rank = vec![0usize; count];
    let mut sorted_points = Vec::with_capacity(count + 2);
    for (sorted_index, &original) in order.iter().enumerate() {
        rank[original] = sorted_index;
        sorted_points.push(points[original]);
    }
    for index in 1..count {
        if (sorted_points[index][0] - sorted_points[index - 1][0]).abs() < DUPLICATE_EPSILON
            && (sorted_points[index][1] - sorted_points[index - 1][1]).abs() < DUPLICATE_EPSILON
        {
            return None;
        }
    }

    let mut edges_at = vec![Vec::new(); count + 2];
    for (first, second) in raw_edges {
        let first_rank = rank[first];
        let second_rank = rank[second];
        if first_rank == second_rank {
            return None;
        }
        let (lower, upper) = if first_rank < second_rank {
            (first_rank, second_rank)
        } else {
            (second_rank, first_rank)
        };
        edges_at[upper].push(lower);
    }

    let (mut min_x, mut max_x) = (sorted_points[0][0], sorted_points[0][0]);
    let (mut min_y, mut max_y) = (sorted_points[0][1], sorted_points[0][1]);
    for &point in &sorted_points {
        min_x = min_x.min(point[0]);
        max_x = max_x.max(point[0]);
        min_y = min_y.min(point[1]);
        max_y = max_y.max(point[1]);
    }
    let offset_x = HELPER_MARGIN_FACTOR * (max_x - min_x);
    let offset_y = HELPER_MARGIN_FACTOR * (max_y - min_y);
    if offset_x <= SWEEP_EPSILON || offset_y <= SWEEP_EPSILON {
        return None;
    }
    let head_point = sorted_points.len();
    sorted_points.push([min_x - offset_x, min_y - offset_y]);
    let tail_point = sorted_points.len();
    sorted_points.push([max_x + offset_x, min_y - offset_y]);

    let initial = SweepTriangle {
        vertices: [0, head_point, tail_point],
        neighbors: [NONE; 3],
        constrained: [false; 3],
        interior: false,
    };
    let front = vec![
        FrontNode {
            point: head_point,
            triangle: 0,
            previous: NONE,
            next: 1,
            alive: true,
        },
        FrontNode {
            point: 0,
            triangle: 0,
            previous: 0,
            next: 2,
            alive: true,
        },
        FrontNode {
            point: tail_point,
            triangle: NONE,
            previous: 1,
            next: NONE,
            alive: true,
        },
    ];
    let mut point_front = vec![NONE; count + 2];
    point_front[head_point] = 0;
    point_front[0] = 1;
    point_front[tail_point] = 2;
    let mut vertex_triangle = vec![NONE; count + 2];
    vertex_triangle[0] = 0;
    vertex_triangle[head_point] = 0;
    vertex_triangle[tail_point] = 0;

    let mut state = SweepState {
        points: sorted_points,
        triangles: vec![initial],
        front,
        head: 0,
        search: 1,
        point_front,
        vertex_triangle,
        edges_at,
        step_budget: count.saturating_mul(64).saturating_add(4096),
    };

    for point_index in 1..count {
        let node = state.point_event(point_index)?;
        let lower_endpoints = std::mem::take(&mut state.edges_at[point_index]);
        for lower in lower_endpoints {
            state.edge_event(lower, point_index, node)?;
        }
    }
    state.extract_interior(count, expected_area)
}

fn append_polygon(polygon: &[[f64; 2]], points: &mut Vec<[f64; 2]>, edges: &mut Vec<(usize, usize)>) {
    let base = points.len();
    points.extend_from_slice(polygon);
    for index in 0..polygon.len() {
        edges.push((base + index, base + (index + 1) % polygon.len()));
    }
}

impl SweepState {
    fn extract_interior(&mut self, real_count: usize, expected_area: f64) -> Option<Triangulation> {
        let first_node = self.front[self.head].next;
        let top_left = self.front[first_node].point;
        let mut seed = self.front[first_node].triangle;
        let mut current = seed;
        for _ in 0..(self.triangles.len() + 4) {
            if current == NONE {
                break;
            }
            let triangle = self.triangles[current];
            let Some(offset) = triangle.vertices.iter().position(|&vertex| vertex == top_left) else {
                break;
            };
            let clockwise_slot = (offset + 1) % 3;
            if triangle.constrained[clockwise_slot] {
                seed = current;
                break;
            }
            current = triangle.neighbors[clockwise_slot];
        }
        if seed == NONE {
            return None;
        }

        let mut stack = vec![seed];
        let mut ordered = Vec::new();
        let mut total_area = 0.0;
        while let Some(triangle_index) = stack.pop() {
            if triangle_index == NONE || self.triangles[triangle_index].interior {
                continue;
            }
            let vertices = self.triangles[triangle_index].vertices;
            if vertices.iter().any(|&vertex| vertex >= real_count) {
                return None;
            }
            let area = orient(
                self.points[vertices[0]],
                self.points[vertices[1]],
                self.points[vertices[2]],
            ) * 0.5;
            if area <= 0.0 {
                return None;
            }
            total_area += area;
            self.triangles[triangle_index].interior = true;
            ordered.push(triangle_index);
            for slot in 0..3 {
                if !self.triangles[triangle_index].constrained[slot] {
                    let neighbor = self.triangles[triangle_index].neighbors[slot];
                    if neighbor != NONE && !self.triangles[neighbor].interior {
                        stack.push(neighbor);
                    }
                }
            }
        }
        let area_tolerance = expected_area * 1e-3 + 1e-4;
        if (total_area - expected_area).abs() > area_tolerance {
            return None;
        }

        let mut old_to_new = vec![NONE; self.triangles.len()];
        for (new_index, &old_index) in ordered.iter().enumerate() {
            old_to_new[old_index] = new_index;
        }
        let mut vertex_remap: FxHashMap<usize, usize> = FxHashMap::default();
        let mut out_vertices = Vec::new();
        let mut out_triangles = Vec::with_capacity(ordered.len());
        let mut out_neighbors = Vec::with_capacity(ordered.len());
        for old_index in ordered {
            let triangle = self.triangles[old_index];
            let mapped_vertices = triangle.vertices.map(|old_vertex| {
                *vertex_remap.entry(old_vertex).or_insert_with(|| {
                    let point = self.points[old_vertex];
                    let index = out_vertices.len();
                    out_vertices.push([point[0] as f32, point[1] as f32]);
                    index
                })
            });
            let mapped_neighbors = [0, 1, 2].map(|slot| {
                if triangle.constrained[slot] || triangle.neighbors[slot] == NONE {
                    NONE
                } else {
                    old_to_new[triangle.neighbors[slot]]
                }
            });
            out_triangles.push(mapped_vertices);
            out_neighbors.push(mapped_neighbors);
        }
        Some(Triangulation {
            vertices: out_vertices,
            triangles: out_triangles,
            neighbors: out_neighbors,
        })
    }

    // ----- Advancing-front point events and basin filling -----

    fn locate_front(&mut self, coordinate_x: f64) -> usize {
        let mut node = self.search;
        if !self.front[node].alive {
            node = self.head;
        }
        if coordinate_x < self.points[self.front[node].point][0] {
            while self.front[node].previous != NONE {
                node = self.front[node].previous;
                if coordinate_x >= self.points[self.front[node].point][0] {
                    break;
                }
            }
        } else {
            while self.front[node].next != NONE {
                let next_node = self.front[node].next;
                if coordinate_x < self.points[self.front[next_node].point][0] {
                    break;
                }
                node = next_node;
            }
        }
        self.search = node;
        node
    }

    pub(super) fn add_triangle(&mut self, first: usize, second: usize, third: usize) -> usize {
        let index = self.triangles.len();
        self.triangles.push(SweepTriangle {
            vertices: [first, second, third],
            neighbors: [NONE; 3],
            constrained: [false; 3],
            interior: false,
        });
        self.record_vertices(index);
        index
    }

    pub(super) fn record_vertices(&mut self, triangle_index: usize) {
        for vertex in self.triangles[triangle_index].vertices {
            self.vertex_triangle[vertex] = triangle_index;
        }
    }

    fn link_triangles(&mut self, first: usize, second: usize) {
        if first == NONE || second == NONE {
            return;
        }
        let first_vertices = self.triangles[first].vertices;
        let second_vertices = self.triangles[second].vertices;
        for first_slot in 0..3 {
            let start = first_vertices[(first_slot + 1) % 3];
            let end = first_vertices[(first_slot + 2) % 3];
            for second_slot in 0..3 {
                if second_vertices[(second_slot + 1) % 3] == end && second_vertices[(second_slot + 2) % 3] == start {
                    self.triangles[first].neighbors[first_slot] = second;
                    self.triangles[second].neighbors[second_slot] = first;
                    let locked = self.triangles[first].constrained[first_slot]
                        || self.triangles[second].constrained[second_slot];
                    self.triangles[first].constrained[first_slot] = locked;
                    self.triangles[second].constrained[second_slot] = locked;
                    return;
                }
            }
        }
    }

    fn point_event(&mut self, point: usize) -> Option<usize> {
        let node = self.locate_front(self.points[point][0]);
        if self.front[node].next == NONE {
            return None;
        }
        let new_node = self.new_front_triangle(point, node);
        if self.points[point][0] <= self.points[self.front[node].point][0] + SWEEP_EPSILON {
            self.fill(node);
        }
        self.fill_advancing_front(new_node);
        Some(new_node)
    }

    fn new_front_triangle(&mut self, point: usize, node: usize) -> usize {
        let next_node = self.front[node].next;
        let triangle = self.add_triangle(point, self.front[node].point, self.front[next_node].point);
        let below = self.front[node].triangle;
        self.link_triangles(triangle, below);
        let new_id = self.front.len();
        self.front.push(FrontNode {
            point,
            triangle,
            previous: node,
            next: next_node,
            alive: true,
        });
        self.front[node].next = new_id;
        self.front[next_node].previous = new_id;
        self.front[node].triangle = triangle;
        self.point_front[point] = new_id;
        self.search = new_id;
        if !self.legalize(triangle) {
            self.map_triangle_to_nodes(triangle);
        }
        new_id
    }

    pub(super) fn fill(&mut self, node: usize) {
        let previous = self.front[node].previous;
        let next = self.front[node].next;
        if previous == NONE || next == NONE {
            return;
        }
        let triangle = self.add_triangle(
            self.front[previous].point,
            self.front[node].point,
            self.front[next].point,
        );
        let left_triangle = self.front[previous].triangle;
        let right_triangle = self.front[node].triangle;
        self.link_triangles(triangle, left_triangle);
        self.link_triangles(triangle, right_triangle);
        self.front[previous].next = next;
        self.front[next].previous = previous;
        self.front[node].alive = false;
        self.point_front[self.front[node].point] = NONE;
        self.front[previous].triangle = triangle;
        if self.search == node {
            self.search = previous;
        }
        if !self.legalize(triangle) {
            self.map_triangle_to_nodes(triangle);
        }
    }

    fn fill_advancing_front(&mut self, node: usize) {
        let mut right = self.front[node].next;
        while right != NONE && self.front[right].next != NONE {
            if self.large_hole_dont_fill(right) {
                break;
            }
            let next = self.front[right].next;
            self.fill(right);
            right = next;
        }
        let mut left = self.front[node].previous;
        while left != NONE && self.front[left].previous != NONE {
            if self.large_hole_dont_fill(left) {
                break;
            }
            let previous = self.front[left].previous;
            self.fill(left);
            left = previous;
        }
        if self.front[node].next != NONE && self.front[self.front[node].next].next != NONE {
            let far_node = self.front[self.front[node].next].next;
            let delta_x = self.points[self.front[node].point][0] - self.points[self.front[far_node].point][0];
            let delta_y = self.points[self.front[node].point][1] - self.points[self.front[far_node].point][1];
            if delta_y.atan2(delta_x) < 3.0 * FRAC_PI_4 {
                self.fill_basin(node);
            }
        }
    }

    fn large_hole_dont_fill(&self, node: usize) -> bool {
        let next = self.front[node].next;
        let previous = self.front[node].previous;
        if !self.angle_exceeds_right(
            self.front[node].point,
            self.front[next].point,
            self.front[previous].point,
        ) {
            return false;
        }
        let next_two = self.front[next].next;
        if next_two != NONE
            && !self.angle_exceeds_positive_right(
                self.front[node].point,
                self.front[next_two].point,
                self.front[previous].point,
            )
        {
            return false;
        }
        let previous_two = self.front[previous].previous;
        if previous_two != NONE
            && !self.angle_exceeds_positive_right(
                self.front[node].point,
                self.front[next].point,
                self.front[previous_two].point,
            )
        {
            return false;
        }
        true
    }

    fn angle_at(&self, origin: usize, first: usize, second: usize) -> f64 {
        let first_x = self.points[first][0] - self.points[origin][0];
        let first_y = self.points[first][1] - self.points[origin][1];
        let second_x = self.points[second][0] - self.points[origin][0];
        let second_y = self.points[second][1] - self.points[origin][1];
        (first_x * second_y - first_y * second_x).atan2(first_x * second_x + first_y * second_y)
    }

    fn angle_exceeds_right(&self, origin: usize, first: usize, second: usize) -> bool {
        let angle = self.angle_at(origin, first, second);
        !(-FRAC_PI_2..=FRAC_PI_2).contains(&angle)
    }

    fn angle_exceeds_positive_right(&self, origin: usize, first: usize, second: usize) -> bool {
        let angle = self.angle_at(origin, first, second);
        !(0.0..=FRAC_PI_2).contains(&angle)
    }

    fn fill_basin(&mut self, node: usize) {
        let middle = self.front[node].next;
        let far = self.front[middle].next;
        let left = if orient(
            self.points[self.front[node].point],
            self.points[self.front[middle].point],
            self.points[self.front[far].point],
        ) <= 0.0
        {
            middle
        } else {
            node
        };
        let mut bottom = left;
        while self.front[bottom].next != NONE
            && self.points[self.front[bottom].point][1] >= self.points[self.front[self.front[bottom].next].point][1]
        {
            bottom = self.front[bottom].next;
        }
        if bottom == left {
            return;
        }
        let mut right = bottom;
        while self.front[right].next != NONE
            && self.points[self.front[right].point][1] < self.points[self.front[self.front[right].next].point][1]
        {
            right = self.front[right].next;
        }
        if right == bottom {
            return;
        }
        let width = self.points[self.front[right].point][0] - self.points[self.front[left].point][0];
        let left_highest = self.points[self.front[left].point][1] > self.points[self.front[right].point][1];
        let mut current = bottom;
        while self.step_budget > 0 {
            self.step_budget -= 1;
            let height = if left_highest {
                self.points[self.front[left].point][1] - self.points[self.front[current].point][1]
            } else {
                self.points[self.front[right].point][1] - self.points[self.front[current].point][1]
            };
            if width > height {
                break;
            }
            self.fill(current);
            let previous = self.front[current].previous;
            let next = self.front[current].next;
            if previous == left && next == right {
                break;
            }
            if previous == left {
                let beyond = self.front[next].next;
                if beyond == NONE
                    || orient(
                        self.points[self.front[left].point],
                        self.points[self.front[next].point],
                        self.points[self.front[beyond].point],
                    ) <= 0.0
                {
                    break;
                }
                current = next;
            } else if next == right {
                let before = self.front[previous].previous;
                if before == NONE
                    || orient(
                        self.points[self.front[right].point],
                        self.points[self.front[previous].point],
                        self.points[self.front[before].point],
                    ) >= 0.0
                {
                    break;
                }
                current = previous;
            } else {
                current = if self.points[self.front[previous].point][1] < self.points[self.front[next].point][1] {
                    previous
                } else {
                    next
                };
            }
        }
    }
}
