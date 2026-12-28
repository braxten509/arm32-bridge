//! Delaunay legalization and constrained edge recovery for the sweep-line triangulator.
//!
//! Used by `super::sweep_triangulation` to maintain Delaunay triangles and enforce polygon
//! boundary segments as the advancing front moves upward. Uses `super::{delaunay_mesh, triangulation}`.
//!
//! Main parts, in order: Delaunay legalization, triangle pair rotation, constrained edge marking,
//! edge-event recovery with flip scanning, and circumcircle predicate.

use super::delaunay_mesh::NONE;
use super::sweep_triangulation::{SweepState, SWEEP_EPSILON};
use super::triangulation::orient;

impl SweepState {
    pub(super) fn legalize(&mut self, triangle: usize) -> bool {
        if self.step_budget == 0 {
            return false;
        }
        for slot in 0..3 {
            if self.triangles[triangle].constrained[slot] {
                continue;
            }
            let opposite = self.triangles[triangle].neighbors[slot];
            if opposite == NONE {
                continue;
            }
            let Some(opposite_slot) = self.triangles[opposite]
                .neighbors
                .iter()
                .position(|&item| item == triangle)
            else {
                continue;
            };
            let apex = self.triangles[triangle].vertices[slot];
            let first = self.triangles[triangle].vertices[(slot + 1) % 3];
            let second = self.triangles[triangle].vertices[(slot + 2) % 3];
            let other = self.triangles[opposite].vertices[opposite_slot];
            if sweep_in_circle(
                self.points[apex],
                self.points[first],
                self.points[second],
                self.points[other],
            ) {
                self.step_budget = self.step_budget.saturating_sub(1);
                self.rotate_triangle_pair(triangle, slot, opposite, opposite_slot);
                if !self.legalize(triangle) {
                    self.map_triangle_to_nodes(triangle);
                }
                if !self.legalize(opposite) {
                    self.map_triangle_to_nodes(opposite);
                }
                return true;
            }
        }
        false
    }

    pub(super) fn rotate_triangle_pair(&mut self, first: usize, slot: usize, second: usize, opposite_slot: usize) {
        let apex = self.triangles[first].vertices[slot];
        let other_apex = self.triangles[second].vertices[opposite_slot];
        let first_neighbor1 = self.triangles[first].neighbors[(slot + 1) % 3];
        let first_neighbor2 = self.triangles[first].neighbors[(slot + 2) % 3];
        let first_locked1 = self.triangles[first].constrained[(slot + 1) % 3];
        let first_locked2 = self.triangles[first].constrained[(slot + 2) % 3];
        let second_neighbor1 = self.triangles[second].neighbors[(opposite_slot + 1) % 3];
        let second_neighbor2 = self.triangles[second].neighbors[(opposite_slot + 2) % 3];
        let second_locked1 = self.triangles[second].constrained[(opposite_slot + 1) % 3];
        let second_locked2 = self.triangles[second].constrained[(opposite_slot + 2) % 3];

        self.triangles[first].vertices[(slot + 2) % 3] = other_apex;
        self.triangles[second].vertices[(opposite_slot + 2) % 3] = apex;

        self.triangles[first].neighbors[slot] = second_neighbor1;
        self.triangles[first].constrained[slot] = second_locked1;
        self.triangles[first].neighbors[(slot + 1) % 3] = second;
        self.triangles[first].constrained[(slot + 1) % 3] = false;
        self.triangles[first].neighbors[(slot + 2) % 3] = first_neighbor2;
        self.triangles[first].constrained[(slot + 2) % 3] = first_locked2;

        self.triangles[second].neighbors[opposite_slot] = first_neighbor1;
        self.triangles[second].constrained[opposite_slot] = first_locked1;
        self.triangles[second].neighbors[(opposite_slot + 1) % 3] = first;
        self.triangles[second].constrained[(opposite_slot + 1) % 3] = false;
        self.triangles[second].neighbors[(opposite_slot + 2) % 3] = second_neighbor2;
        self.triangles[second].constrained[(opposite_slot + 2) % 3] = second_locked2;

        self.replace_neighbor(second_neighbor1, second, first);
        self.replace_neighbor(first_neighbor1, first, second);
        self.record_vertices(first);
        self.record_vertices(second);
    }

    fn replace_neighbor(&mut self, triangle: usize, old: usize, replacement: usize) {
        if triangle == NONE {
            return;
        }
        for neighbor in &mut self.triangles[triangle].neighbors {
            if *neighbor == old {
                *neighbor = replacement;
                return;
            }
        }
    }

    pub(super) fn map_triangle_to_nodes(&mut self, triangle: usize) {
        for slot in 0..3 {
            if self.triangles[triangle].neighbors[slot] == NONE {
                let left_vertex = self.triangles[triangle].vertices[(slot + 2) % 3];
                let node = self.point_front[left_vertex];
                if node != NONE && self.front[node].alive {
                    self.front[node].triangle = triangle;
                }
            }
        }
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

    fn mark_constrained(&mut self, first: usize, second: usize) -> bool {
        let mut hit = None;
        self.visit_incident(first, |triangle_index| {
            let vertices = self.triangles[triangle_index].vertices;
            for slot in 0..3 {
                let start = vertices[(slot + 1) % 3];
                let end = vertices[(slot + 2) % 3];
                if (start == first && end == second) || (start == second && end == first) {
                    hit = Some((triangle_index, slot));
                    return true;
                }
            }
            false
        });
        let Some((triangle_index, slot)) = hit else {
            return false;
        };
        self.triangles[triangle_index].constrained[slot] = true;
        let neighbor = self.triangles[triangle_index].neighbors[slot];
        if neighbor != NONE {
            if let Some(opposite_slot) = self.triangles[neighbor]
                .neighbors
                .iter()
                .position(|&item| item == triangle_index)
            {
                self.triangles[neighbor].constrained[opposite_slot] = true;
            }
        }
        true
    }

    fn fill_edge_event(&mut self, lower: usize, upper: usize, node: usize) {
        if self.points[lower][0] < self.points[upper][0] {
            while self.step_budget > 0 {
                let previous = self.front[node].previous;
                if previous == NONE || self.front[previous].point == lower {
                    break;
                }
                if orient(
                    self.points[lower],
                    self.points[self.front[previous].point],
                    self.points[upper],
                ) > SWEEP_EPSILON
                {
                    self.step_budget -= 1;
                    self.fill(previous);
                } else {
                    break;
                }
            }
        } else {
            while self.step_budget > 0 {
                let next = self.front[node].next;
                if next == NONE || self.front[next].point == lower {
                    break;
                }
                if orient(
                    self.points[upper],
                    self.points[self.front[next].point],
                    self.points[lower],
                ) > SWEEP_EPSILON
                {
                    self.step_budget -= 1;
                    self.fill(next);
                } else {
                    break;
                }
            }
        }
    }

    pub(super) fn edge_event(&mut self, lower: usize, upper: usize, node: usize) -> Option<()> {
        if self.step_budget == 0 {
            return None;
        }
        if self.mark_constrained(lower, upper) {
            return Some(());
        }
        self.fill_edge_event(lower, upper, node);
        if self.mark_constrained(lower, upper) {
            return Some(());
        }
        let mut found = NONE;
        self.visit_incident(upper, |triangle_index| {
            let triangle = self.triangles[triangle_index];
            let Some(offset) = triangle.vertices.iter().position(|&vertex| vertex == upper) else {
                return false;
            };
            let first = triangle.vertices[(offset + 1) % 3];
            let second = triangle.vertices[(offset + 2) % 3];
            let turn1 = orient(self.points[upper], self.points[first], self.points[lower]);
            let turn2 = orient(self.points[upper], self.points[second], self.points[lower]);
            if turn1 >= 0.0 && turn2 <= 0.0 {
                found = triangle_index;
                return true;
            }
            false
        });
        if found == NONE {
            return None;
        }
        self.edge_event_triangle(lower, upper, found, upper)
    }

    fn edge_event_triangle(&mut self, lower: usize, upper: usize, triangle: usize, point: usize) -> Option<()> {
        if self.step_budget == 0 {
            return None;
        }
        self.step_budget -= 1;
        if self.mark_constrained(lower, upper) {
            return Some(());
        }
        let offset = self.triangles[triangle]
            .vertices
            .iter()
            .position(|&vertex| vertex == point)?;
        let first = self.triangles[triangle].vertices[(offset + 1) % 3];
        let second = self.triangles[triangle].vertices[(offset + 2) % 3];
        let turn1 = orient(self.points[upper], self.points[first], self.points[lower]);
        if turn1.abs() < SWEEP_EPSILON {
            self.mark_constrained(first, upper);
            return self.edge_event_triangle(lower, first, triangle, first);
        }
        let turn2 = orient(self.points[upper], self.points[second], self.points[lower]);
        if turn2.abs() < SWEEP_EPSILON {
            self.mark_constrained(second, upper);
            return self.edge_event_triangle(lower, second, triangle, second);
        }
        if turn1 * turn2 > 0.0 {
            let next_triangle = if turn1 > 0.0 {
                self.triangles[triangle].neighbors[(offset + 2) % 3]
            } else {
                self.triangles[triangle].neighbors[(offset + 1) % 3]
            };
            if next_triangle == NONE {
                return None;
            }
            return self.edge_event_triangle(lower, upper, next_triangle, point);
        }
        self.flip_edge_event(lower, upper, triangle, point)
    }

    fn flip_edge_event(&mut self, lower: usize, upper: usize, triangle: usize, point: usize) -> Option<()> {
        if self.step_budget == 0 {
            return None;
        }
        self.step_budget -= 1;
        let offset = self.triangles[triangle]
            .vertices
            .iter()
            .position(|&vertex| vertex == point)?;
        let opposite = self.triangles[triangle].neighbors[offset];
        if opposite == NONE || self.triangles[triangle].constrained[offset] {
            return None;
        }
        let opposite_offset = self.triangles[opposite]
            .neighbors
            .iter()
            .position(|&item| item == triangle)?;
        let other_point = self.triangles[opposite].vertices[opposite_offset];
        let first = self.triangles[triangle].vertices[(offset + 1) % 3];
        let second = self.triangles[triangle].vertices[(offset + 2) % 3];
        if self.in_scan_area(point, first, second, other_point) {
            self.rotate_triangle_pair(triangle, offset, opposite, opposite_offset);
            self.map_triangle_to_nodes(triangle);
            self.map_triangle_to_nodes(opposite);
            if point == upper && other_point == lower {
                self.mark_constrained(lower, upper);
                self.legalize(triangle);
                self.legalize(opposite);
            } else {
                self.legalize(triangle);
                self.legalize(opposite);
                if point == upper {
                    let node = self.point_front[upper];
                    let active_node = if node != NONE { node } else { self.search };
                    self.edge_event(lower, upper, active_node)?;
                }
            }
        } else {
            let next_point = self.next_flip_point(lower, upper, opposite, other_point)?;
            self.flip_scan_edge_event(lower, upper, triangle, opposite, next_point)?;
            self.edge_event_triangle(lower, upper, triangle, point)?;
        }
        Some(())
    }

    fn in_scan_area(&self, apex: usize, first: usize, second: usize, other: usize) -> bool {
        orient(self.points[apex], self.points[other], self.points[first]) < -SWEEP_EPSILON
            && orient(self.points[apex], self.points[other], self.points[second]) > SWEEP_EPSILON
    }

    fn next_flip_point(&self, lower: usize, upper: usize, opposite: usize, other: usize) -> Option<usize> {
        let offset = self.triangles[opposite]
            .vertices
            .iter()
            .position(|&vertex| vertex == other)?;
        let turn = orient(self.points[upper], self.points[other], self.points[lower]);
        if turn < 0.0 {
            Some(self.triangles[opposite].vertices[(offset + 2) % 3])
        } else if turn > 0.0 {
            Some(self.triangles[opposite].vertices[(offset + 1) % 3])
        } else {
            None
        }
    }

    fn flip_scan_edge_event(
        &mut self,
        lower: usize,
        upper: usize,
        flip_triangle: usize,
        triangle: usize,
        point: usize,
    ) -> Option<()> {
        if self.step_budget == 0 {
            return None;
        }
        self.step_budget -= 1;
        let offset = self.triangles[triangle]
            .vertices
            .iter()
            .position(|&vertex| vertex == point)?;
        let opposite = self.triangles[triangle].neighbors[offset];
        if opposite == NONE || self.triangles[triangle].constrained[offset] {
            return None;
        }
        let opposite_offset = self.triangles[opposite]
            .neighbors
            .iter()
            .position(|&item| item == triangle)?;
        let other = self.triangles[opposite].vertices[opposite_offset];
        let first = self.triangles[triangle].vertices[(offset + 1) % 3];
        let second = self.triangles[triangle].vertices[(offset + 2) % 3];
        let flip_point = self.triangles[flip_triangle]
            .vertices
            .into_iter()
            .find(|&vertex| vertex != first && vertex != second)
            .unwrap_or(upper);
        if self.in_scan_area(flip_point, first, second, other) {
            self.flip_edge_event(flip_point, other, opposite, other)?;
        } else {
            let next_point = self.next_flip_point(lower, upper, opposite, other)?;
            self.flip_scan_edge_event(lower, upper, flip_triangle, opposite, next_point)?;
        }
        Some(())
    }
}

fn sweep_in_circle(first: [f64; 2], second: [f64; 2], third: [f64; 2], test: [f64; 2]) -> bool {
    let first_x = first[0] - test[0];
    let first_y = first[1] - test[1];
    let second_x = second[0] - test[0];
    let second_y = second[1] - test[1];
    let first_second = first_x * second_y - second_x * first_y;
    if first_second <= 0.0 {
        return false;
    }
    let third_x = third[0] - test[0];
    let third_y = third[1] - test[1];
    let third_first = third_x * first_y - first_x * third_y;
    if third_first <= 0.0 {
        return false;
    }
    let second_third = second_x * third_y - third_x * second_y;
    let first_lift = first_x * first_x + first_y * first_y;
    let second_lift = second_x * second_x + second_y * second_y;
    let third_lift = third_x * third_x + third_y * third_y;
    first_lift * second_third + second_lift * third_first + third_lift * first_second > 0.0
}
