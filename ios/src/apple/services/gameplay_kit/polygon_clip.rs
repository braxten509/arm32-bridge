//! Field subtraction, segment planarization, and boundary loop tracing for obstacle unions.
//!
//! Used by `super::polygon_union` and `super::delaunay_mesh` to clip crossing obstacles against
//! the field box, split intersecting segments safely, and trace outer and hole loops.
//! Uses `super::{polygon_union, triangulation}` and `rustc_hash`.
//!
//! Main parts, in order: field subtraction, constraint planarization, segment deduplication and
//! intersection splitting, and boundary loop tracing.

use super::polygon_union::simplify_loop;
use super::triangulation::{
    box_contains_with_slack, distance_sq, lerp_point, polygon_bounds, segment_bounds, segment_splits,
    signed_twice_area, winding_number, BoxBounds, Contour, SpatialSnap, AREA_EPSILON, INTERSECTION_EPSILON,
    POINT_EPSILON_SQ, SNAP_EPSILON,
};
use rustc_hash::{FxHashMap, FxHashSet};

const MAX_PAIR_CHECKS: usize = 2_000_000;
const FIELD_OWNER: usize = usize::MAX;

/// Deduplicated segment carrying its owning polygon indices and directions.
pub(super) struct SweptSegment {
    pub(super) owners: Vec<(usize, i32)>,
    pub(super) start: [f64; 2],
    pub(super) end: [f64; 2],
    pub(super) bounds: BoxBounds,
}

/// Subtracts merged obstacle loops (including clockwise courtyard holes) from `field_polygon`.
pub(super) fn subtract_obstacles_from_field(
    field_polygon: &[[f64; 2]],
    bounds: BoxBounds,
    obstacles: &[Contour],
    tolerance: f64,
) -> Vec<Vec<[f64; 2]>> {
    let relevant: Vec<(&[[f64; 2]], bool)> = obstacles
        .iter()
        .map(|contour| {
            let points = contour.points.as_slice();
            (points, signed_twice_area(points) < 0.0)
        })
        .filter(|(polygon, _)| {
            let box_bounds = polygon_bounds(polygon);
            box_bounds.max_x >= bounds.min_x - tolerance
                && box_bounds.min_x <= bounds.max_x + tolerance
                && box_bounds.max_y >= bounds.min_y - tolerance
                && box_bounds.min_y <= bounds.max_y + tolerance
        })
        .collect();
    let max_coord = bounds
        .min_x
        .abs()
        .max(bounds.max_x.abs())
        .max(bounds.min_y.abs())
        .max(bounds.max_y.abs());
    let mut snap = SpatialSnap::with_coordinate_scale(tolerance, max_coord);
    let mut raw_edges = Vec::new();
    collect_polygon_edges(FIELD_OWNER, field_polygon, &mut raw_edges);
    for (owner, (polygon, _)) in relevant.iter().enumerate() {
        collect_polygon_edges(owner, polygon, &mut raw_edges);
    }
    let deduplicated = deduplicate_segments(&raw_edges, &mut snap);
    let split_parameters = find_all_segment_splits(&deduplicated);
    let mut edge_owners: FxHashMap<(usize, usize), Vec<(usize, i32)>> = FxHashMap::default();
    for (index, segment) in deduplicated.iter().enumerate() {
        for pair in unique_parameters(&split_parameters[index]).windows(2) {
            let start_id = snap.insert(lerp_point(segment.start, segment.end, pair[0]));
            let end_id = snap.insert(lerp_point(segment.start, segment.end, pair[1]));
            if start_id == end_id {
                continue;
            }
            let (low, high, flip) = if start_id < end_id {
                (start_id, end_id, 1)
            } else {
                (end_id, start_id, -1)
            };
            let entry = edge_owners.entry((low, high)).or_default();
            for &(owner, sign) in &segment.owners {
                entry.push((owner, sign * flip));
            }
        }
    }

    let obstacle_boxes: Vec<BoxBounds> = relevant.iter().map(|(polygon, _)| polygon_bounds(polygon)).collect();
    let mut directed_edges = Vec::new();
    for (&(low, high), owners) in &edge_owners {
        let start = snap.points[low];
        let end = snap.points[high];
        let midpoint = [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5];
        let field_net: i32 = owners
            .iter()
            .filter(|&&(owner, _)| owner == FIELD_OWNER)
            .map(|&(_, sign)| sign)
            .sum();
        let (field_left, field_right) = if field_net > 0 {
            (true, false)
        } else if field_net < 0 {
            (false, true)
        } else {
            let inside = midpoint[0] > bounds.min_x + tolerance
                && midpoint[0] < bounds.max_x - tolerance
                && midpoint[1] > bounds.min_y + tolerance
                && midpoint[1] < bounds.max_y - tolerance;
            (inside, inside)
        };
        if !field_left && !field_right {
            continue;
        }
        let mut obstacle_left = 0i32;
        let mut obstacle_right = 0i32;
        for (owner, &(polygon, is_clockwise_hole)) in relevant.iter().enumerate() {
            if !box_contains_with_slack(obstacle_boxes[owner], midpoint, tolerance) {
                continue;
            }
            let net: i32 = owners
                .iter()
                .filter(|&&(item_owner, _)| item_owner == owner)
                .map(|&(_, sign)| sign)
                .sum();
            let covered = owners.iter().any(|&(item_owner, _)| item_owner == owner);
            if !covered {
                let winding = winding_number(midpoint, polygon);
                obstacle_left += winding;
                obstacle_right += winding;
            } else if is_clockwise_hole {
                if net > 0 {
                    obstacle_right -= 1;
                } else if net < 0 {
                    obstacle_left -= 1;
                }
            } else if net > 0 {
                obstacle_left += 1;
            } else if net < 0 {
                obstacle_right += 1;
            }
        }
        let walkable_left = field_left && obstacle_left <= 0;
        let walkable_right = field_right && obstacle_right <= 0;
        if walkable_left && !walkable_right {
            directed_edges.push((low, high));
        } else if walkable_right && !walkable_left {
            directed_edges.push((high, low));
        }
    }
    trace_boundary_loops(&snap.points, &directed_edges)
        .into_iter()
        .map(|contour| contour.points)
        .collect()
}

/// Splits any intersecting contour segments and snaps all constraint endpoints into `snap`.
pub(super) fn planarize_constraints(snap: &mut SpatialSnap, contours: &[Contour]) -> Vec<(usize, usize, i32)> {
    let mut raw_edges = Vec::new();
    for contour in contours {
        if contour.points.len() == 1 {
            snap.insert(contour.points[0]);
            continue;
        }
        let edge_count = if contour.winding != 0 {
            contour.points.len()
        } else {
            contour.points.len().saturating_sub(1)
        };
        for index in 0..edge_count {
            let start = contour.points[index];
            let end = contour.points[(index + 1) % contour.points.len()];
            if distance_sq(start, end) > POINT_EPSILON_SQ {
                raw_edges.push((contour.winding as usize, start, end));
            }
        }
    }
    let deduplicated = deduplicate_segments(&raw_edges, snap);
    let split_parameters = find_all_segment_splits(&deduplicated);
    let mut combined: FxHashMap<(usize, usize), i32> = FxHashMap::default();
    let mut order_list = Vec::new();
    for (index, segment) in deduplicated.iter().enumerate() {
        for pair in unique_parameters(&split_parameters[index]).windows(2) {
            let start_id = snap.insert(lerp_point(segment.start, segment.end, pair[0]));
            let end_id = snap.insert(lerp_point(segment.start, segment.end, pair[1]));
            if start_id == end_id {
                continue;
            }
            let (low, high, flip) = if start_id < end_id {
                (start_id, end_id, 1)
            } else {
                (end_id, start_id, -1)
            };
            let total_winding: i32 = segment
                .owners
                .iter()
                .map(|&(raw_winding, sign)| (raw_winding as i32) * sign * flip)
                .sum();
            if let Some(entry) = combined.get_mut(&(low, high)) {
                *entry += total_winding;
            } else {
                combined.insert((low, high), total_winding);
                order_list.push((low, high));
            }
        }
    }
    order_list
        .into_iter()
        .map(|(low, high)| (low, high, combined[&(low, high)]))
        .collect()
}

pub(super) fn collect_polygon_edges(owner: usize, polygon: &[[f64; 2]], out: &mut Vec<(usize, [f64; 2], [f64; 2])>) {
    let count = polygon.len();
    for index in 0..count {
        let start = polygon[index];
        let end = polygon[(index + 1) % count];
        if distance_sq(start, end) > POINT_EPSILON_SQ {
            out.push((owner, start, end));
        }
    }
}

pub(super) fn deduplicate_segments(raw: &[(usize, [f64; 2], [f64; 2])], snap: &mut SpatialSnap) -> Vec<SweptSegment> {
    let mut map: FxHashMap<(usize, usize), usize> = FxHashMap::default();
    let mut unique: Vec<SweptSegment> = Vec::new();
    for &(owner, start, end) in raw {
        let start_id = snap.insert(start);
        let end_id = snap.insert(end);
        if start_id == end_id {
            continue;
        }
        let (low, high, sign) = if start_id < end_id {
            (start_id, end_id, 1)
        } else {
            (end_id, start_id, -1)
        };
        if let Some(&existing) = map.get(&(low, high)) {
            unique[existing].owners.push((owner, sign));
        } else {
            let slot = unique.len();
            map.insert((low, high), slot);
            let low_point = snap.points[low];
            let high_point = snap.points[high];
            unique.push(SweptSegment {
                owners: vec![(owner, sign)],
                start: low_point,
                end: high_point,
                bounds: segment_bounds(low_point, high_point),
            });
        }
    }
    unique
}

pub(super) fn trace_boundary_loops(points: &[[f64; 2]], directed_edges: &[(usize, usize)]) -> Vec<Contour> {
    let mut outgoing: FxHashMap<usize, Vec<(usize, f64)>> = FxHashMap::default();
    for &(from, to) in directed_edges {
        let angle = (points[to][1] - points[from][1]).atan2(points[to][0] - points[from][0]);
        outgoing.entry(from).or_default().push((to, angle));
    }
    for list in outgoing.values_mut() {
        list.sort_by(|left, right| left.1.total_cmp(&right.1));
    }
    let mut used: FxHashSet<(usize, usize)> = FxHashSet::default();
    let mut sorted_edges = directed_edges.to_vec();
    sorted_edges.sort_unstable();
    let mut contours = Vec::new();
    for (start_from, start_to) in sorted_edges {
        if !used.insert((start_from, start_to)) {
            continue;
        }
        let mut loop_points = vec![points[start_from]];
        let mut previous = start_from;
        let mut current = start_to;
        for _ in 0..(directed_edges.len() + 2) {
            loop_points.push(points[current]);
            if current == start_from {
                break;
            }
            let Some(candidates) = outgoing.get(&current) else {
                break;
            };
            let incoming = (points[previous][1] - points[current][1]).atan2(points[previous][0] - points[current][0]);
            let mut best_next = None;
            let mut best_turn = f64::INFINITY;
            for &(next_vertex, out_angle) in candidates {
                if used.contains(&(current, next_vertex)) {
                    continue;
                }
                let mut turn = incoming - out_angle;
                if turn <= 0.0 {
                    turn += std::f64::consts::TAU;
                }
                if turn < best_turn {
                    best_turn = turn;
                    best_next = Some(next_vertex);
                }
            }
            let Some(next_vertex) = best_next else {
                break;
            };
            used.insert((current, next_vertex));
            previous = current;
            current = next_vertex;
        }
        let simplified = simplify_loop(&loop_points);
        if simplified.len() >= 3 && signed_twice_area(&simplified).abs() > AREA_EPSILON {
            contours.push(Contour {
                points: simplified,
                winding: 1,
            });
        }
    }
    contours
}

pub(super) fn find_all_segment_splits(segments: &[SweptSegment]) -> Vec<Vec<f64>> {
    let count = segments.len();
    let mut splits: Vec<Vec<f64>> = vec![Vec::new(); count];
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&left, &right| segments[left].bounds.min_x.total_cmp(&segments[right].bounds.min_x));
    let mut pair_budget = MAX_PAIR_CHECKS;
    for first_rank in 0..count {
        if pair_budget == 0 {
            break;
        }
        let first = order[first_rank];
        let first_segment = &segments[first];
        for &second in &order[(first_rank + 1)..] {
            let second_segment = &segments[second];
            if second_segment.bounds.min_x > first_segment.bounds.max_x + SNAP_EPSILON {
                break;
            }
            if first_segment.bounds.min_y > second_segment.bounds.max_y + SNAP_EPSILON
                || second_segment.bounds.min_y > first_segment.bounds.max_y + SNAP_EPSILON
            {
                continue;
            }
            pair_budget -= 1;
            if pair_budget == 0 {
                break;
            }
            let (first_hits, second_hits) = segment_splits(
                first_segment.start,
                first_segment.end,
                second_segment.start,
                second_segment.end,
            );
            splits[first].extend(first_hits.into_iter().flatten());
            splits[second].extend(second_hits.into_iter().flatten());
        }
    }
    splits
}

pub(super) fn unique_parameters(raw: &[f64]) -> Vec<f64> {
    let mut sorted = Vec::with_capacity(raw.len() + 2);
    sorted.push(0.0);
    sorted.extend_from_slice(raw);
    sorted.push(1.0);
    sorted.sort_by(f64::total_cmp);
    let mut unique: Vec<f64> = Vec::with_capacity(sorted.len());
    for parameter in sorted {
        if unique
            .last()
            .is_none_or(|&previous| (parameter - previous).abs() > INTERSECTION_EPSILON)
        {
            unique.push(parameter);
        }
    }
    unique
}

pub(super) fn segments_touch_or_cross(
    first_start: [f64; 2],
    first_end: [f64; 2],
    second_start: [f64; 2],
    second_end: [f64; 2],
) -> bool {
    let (first_hits, second_hits) = segment_splits(first_start, first_end, second_start, second_end);
    first_hits.iter().any(Option::is_some)
        || second_hits.iter().any(Option::is_some)
        || distance_sq(first_start, second_start) <= POINT_EPSILON_SQ
        || distance_sq(first_start, second_end) <= POINT_EPSILON_SQ
        || distance_sq(first_end, second_start) <= POINT_EPSILON_SQ
        || distance_sq(first_end, second_end) <= POINT_EPSILON_SQ
}
