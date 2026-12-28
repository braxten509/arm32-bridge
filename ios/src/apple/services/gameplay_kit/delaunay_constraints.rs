//! Sloan constrained edge recovery for the fallback incremental Delaunay mesh.
//!
//! Used by `super::delaunay_mesh` after vertex insertion to flip intersecting mesh diagonals until
//! every obstacle and domain boundary edge is present and locked. Uses `super::{delaunay_mesh, triangulation}`.
//!
//! Main parts, in order: `enforce_constraint`, crossing traversal, incident-fan iteration, and edge lookup.

use super::delaunay_mesh::{DelaunayMesh, NONE};
use super::triangulation::{orient, point_between, segments_strictly_cross};
use std::collections::VecDeque;

impl DelaunayMesh {
    /// Flips non-constrained diagonals until the segment `(start_vertex, end_vertex)` is locked.
    pub(super) fn enforce_constraint(&mut self, start_vertex: usize, end_vertex: usize) {
        let mut pending = vec![(start_vertex, end_vertex)];
        let mut guard = self.points.len() * 4 + 64;
        while let Some((from, to)) = pending.pop() {
            if from == to || guard == 0 {
                continue;
            }
            guard -= 1;
            if let Some((triangle_index, slot)) = self.find_edge(from, to) {
                self.lock_edge(triangle_index, slot);
                continue;
            }
            let Some((crossings, split_vertex)) = self.trace_crossings(from, to) else {
                continue;
            };
            if let Some(middle) = split_vertex {
                pending.push((middle, to));
                pending.push((from, middle));
                continue;
            }
            let mut queue: VecDeque<(usize, usize)> = crossings.into_iter().collect();
            let mut step_limit = queue.len() * queue.len() * 4 + 64;
            while let Some((left_vertex, right_vertex)) = queue.pop_front() {
                if step_limit == 0 {
                    break;
                }
                step_limit -= 1;
                let Some((triangle_index, slot)) = self.find_edge(left_vertex, right_vertex) else {
                    continue;
                };
                if self.triangles[triangle_index].constrained[slot] {
                    continue;
                }
                if self.quad_is_convex(triangle_index, slot).is_none() {
                    queue.push_back((left_vertex, right_vertex));
                    continue;
                }
                let (new_first, new_second) = self.flip_edge(triangle_index, slot);
                if (new_first == from && new_second == to) || (new_first == to && new_second == from) {
                    continue;
                }
                if new_first != from
                    && new_first != to
                    && new_second != from
                    && new_second != to
                    && segments_strictly_cross(
                        self.points[new_first],
                        self.points[new_second],
                        self.points[from],
                        self.points[to],
                    )
                {
                    queue.push_back((new_first, new_second));
                }
            }
            if let Some((triangle_index, slot)) = self.find_edge(from, to) {
                self.lock_edge(triangle_index, slot);
            }
        }
    }

    fn lock_edge(&mut self, triangle_index: usize, slot: usize) {
        self.triangles[triangle_index].constrained[slot] = true;
        let opposite_index = self.triangles[triangle_index].neighbors[slot];
        if opposite_index != NONE {
            let opposite_slot = self.neighbor_slot(opposite_index, triangle_index);
            self.triangles[opposite_index].constrained[opposite_slot] = true;
        }
    }

    fn trace_crossings(&self, from: usize, to: usize) -> Option<(Vec<(usize, usize)>, Option<usize>)> {
        let origin = self.points[from];
        let target = self.points[to];
        let mut current = NONE;
        let mut enter_right = NONE;
        let mut enter_left = NONE;
        let mut split_hit = None;
        self.visit_incident(from, |triangle_index| {
            let triangle = &self.triangles[triangle_index];
            let Some(offset) = triangle.vertices.iter().position(|&vertex| vertex == from) else {
                return false;
            };
            let right_vertex = triangle.vertices[(offset + 1) % 3];
            let left_vertex = triangle.vertices[(offset + 2) % 3];
            let right_turn = orient(origin, self.points[right_vertex], target);
            let left_turn = orient(origin, self.points[left_vertex], target);
            if right_turn.abs() <= self.area_epsilon && point_between(origin, target, self.points[right_vertex]) {
                split_hit = Some(right_vertex);
                return true;
            }
            if left_turn.abs() <= self.area_epsilon && point_between(origin, target, self.points[left_vertex]) {
                split_hit = Some(left_vertex);
                return true;
            }
            if right_turn > self.area_epsilon && left_turn < -self.area_epsilon {
                current = triangle_index;
                enter_right = right_vertex;
                enter_left = left_vertex;
                return true;
            }
            false
        });
        if let Some(middle) = split_hit {
            return Some((Vec::new(), Some(middle)));
        }
        if current == NONE {
            return None;
        }
        let mut crossings = vec![(enter_right, enter_left)];
        let mut step_triangle = current;
        let mut right_vertex = enter_right;
        let mut left_vertex = enter_left;
        for _ in 0..(self.triangles.len() + 2) {
            let Some(slot) = self.edge_slot(step_triangle, right_vertex, left_vertex) else {
                break;
            };
            let next_triangle = self.triangles[step_triangle].neighbors[slot];
            if next_triangle == NONE {
                break;
            }
            let next_slot = self.neighbor_slot(next_triangle, step_triangle);
            let opposite_vertex = self.triangles[next_triangle].vertices[next_slot];
            if opposite_vertex == to {
                return Some((crossings, None));
            }
            let turn = orient(origin, target, self.points[opposite_vertex]);
            if turn.abs() <= self.area_epsilon && point_between(origin, target, self.points[opposite_vertex]) {
                return Some((Vec::new(), Some(opposite_vertex)));
            }
            if turn > 0.0 {
                left_vertex = opposite_vertex;
            } else {
                right_vertex = opposite_vertex;
            }
            crossings.push((right_vertex, left_vertex));
            step_triangle = next_triangle;
        }
        Some((crossings, None))
    }

    fn visit_incident(&self, vertex: usize, mut visitor: impl FnMut(usize) -> bool) {
        let start = self.vertex_triangle[vertex];
        if start < self.triangles.len() && self.triangles[start].vertices.contains(&vertex) {
            if visitor(start) {
                return;
            }
            let limit = self.triangles.len() + 2;
            let mut looped = false;
            for step in [1usize, 2usize] {
                if step == 2 && looped {
                    break;
                }
                let mut current = start;
                for _ in 0..limit {
                    let Some(offset) = self.triangles[current].vertices.iter().position(|&item| item == vertex) else {
                        break;
                    };
                    let next = self.triangles[current].neighbors[(offset + step) % 3];
                    if next == NONE {
                        break;
                    }
                    if next == start {
                        looped = true;
                        break;
                    }
                    if visitor(next) {
                        return;
                    }
                    current = next;
                }
            }
            return;
        }
        for (index, triangle) in self.triangles.iter().enumerate() {
            if triangle.vertices.contains(&vertex) && visitor(index) {
                return;
            }
        }
    }

    fn find_edge(&self, first: usize, second: usize) -> Option<(usize, usize)> {
        let mut found = None;
        self.visit_incident(first, |triangle_index| {
            if let Some(slot) = self.edge_slot(triangle_index, first, second) {
                found = Some((triangle_index, slot));
                return true;
            }
            false
        });
        found
    }

    fn edge_slot(&self, triangle_index: usize, first: usize, second: usize) -> Option<usize> {
        let vertices = self.triangles[triangle_index].vertices;
        for slot in 0..3 {
            let start = vertices[(slot + 1) % 3];
            let end = vertices[(slot + 2) % 3];
            if (start == first && end == second) || (start == second && end == first) {
                return Some(slot);
            }
        }
        None
    }
}
