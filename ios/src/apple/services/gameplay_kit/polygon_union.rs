//! Obstacle polygon buffering, deduplication, and boolean union into walkable field domains.
//!
//! Used by `super::triangulation` to convert raw obstacles into non-overlapping walkable outer
//! loops and holes inside the field. Uses `super::{polygon_clip, triangulation}` and `rustc_hash`.
//!
//! Main parts, in order: field domain construction, obstacle buffering and deduplication, and
//! connected-component boolean union.

use super::polygon_clip::{
    collect_polygon_edges, deduplicate_segments, find_all_segment_splits, segments_touch_or_cross,
    subtract_obstacles_from_field, trace_boundary_loops, unique_parameters,
};
use super::triangulation::{
    box_contains_with_slack, distance_sq, lerp_point, outward_normal, polygon_bounds, ray_winding_along,
    signed_twice_area, snap_tolerance_for, winding_number, BoxBounds, Contour, SpatialSnap, WalkableDomain,
    AREA_EPSILON, POINT_EPSILON_SQ,
};
use rustc_hash::{FxHashMap, FxHashSet};

const MITER_MIN_DENOMINATOR: f64 = 0.02;

// ----- Field domain construction -----

/// Buffers, deduplicates, unions, and clips obstacles against `bounds` into walkable domains.
pub(super) fn prepare_field_domains(
    bounds: BoxBounds,
    radius: f64,
    obstacles: &[Vec<[f32; 2]>],
) -> Vec<WalkableDomain> {
    let tolerance = snap_tolerance_for(bounds);
    let field_polygon = vec![
        [bounds.min_x, bounds.min_y],
        [bounds.max_x, bounds.min_y],
        [bounds.max_x, bounds.max_y],
        [bounds.min_x, bounds.max_y],
    ];
    let grown: Vec<Vec<[f64; 2]>> = obstacles
        .iter()
        .filter_map(|polygon| prepare_obstacle(polygon, radius))
        .collect();
    let unique = deduplicate_polygons(&grown, tolerance);
    if unique.is_empty() {
        return vec![WalkableDomain {
            outer: field_polygon,
            holes: Vec::new(),
        }];
    }
    let merged = union_polygons(&unique, tolerance);
    let crosses_boundary = merged.iter().any(|contour| {
        let box_bounds = polygon_bounds(&contour.points);
        box_bounds.min_x <= bounds.min_x + tolerance
            || box_bounds.max_x >= bounds.max_x - tolerance
            || box_bounds.min_y <= bounds.min_y + tolerance
            || box_bounds.max_y >= bounds.max_y - tolerance
    });
    if !crosses_boundary {
        return build_domains_from_walkable_loops(field_polygon, &merged);
    }
    let clipped = subtract_obstacles_from_field(&field_polygon, bounds, &merged, tolerance);
    assemble_clipped_domains(clipped)
}

fn build_domains_from_walkable_loops(field_polygon: Vec<[f64; 2]>, obstacles: &[Contour]) -> Vec<WalkableDomain> {
    let field_area = signed_twice_area(&field_polygon);
    let mut outers: Vec<(Vec<[f64; 2]>, f64)> = vec![(field_polygon, field_area)];
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
    for contour in obstacles {
        let area = signed_twice_area(&contour.points);
        if area < -AREA_EPSILON {
            let mut courtyard = contour.points.clone();
            courtyard.reverse();
            outers.push((courtyard, area.abs()));
        } else if area > AREA_EPSILON {
            holes.push(contour.points.clone());
        }
    }
    attach_holes_to_outers(outers, holes)
}

fn assemble_clipped_domains(walkable_loops: Vec<Vec<[f64; 2]>>) -> Vec<WalkableDomain> {
    let mut outers: Vec<(Vec<[f64; 2]>, f64)> = Vec::new();
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
    for loop_points in walkable_loops {
        let area = signed_twice_area(&loop_points);
        if area > AREA_EPSILON {
            outers.push((loop_points, area));
        } else if area < -AREA_EPSILON {
            let mut reversed = loop_points;
            reversed.reverse();
            holes.push(reversed);
        }
    }
    attach_holes_to_outers(outers, holes)
}

fn attach_holes_to_outers(outers: Vec<(Vec<[f64; 2]>, f64)>, holes: Vec<Vec<[f64; 2]>>) -> Vec<WalkableDomain> {
    let mut domains: Vec<WalkableDomain> = outers
        .iter()
        .map(|(outer, _)| WalkableDomain {
            outer: outer.clone(),
            holes: Vec::new(),
        })
        .collect();
    for hole in holes {
        let sample = hole[0];
        let mut best_domain = None;
        let mut best_area = f64::INFINITY;
        for (index, (outer, area)) in outers.iter().enumerate() {
            if *area < best_area && winding_number(sample, outer) > 0 {
                best_area = *area;
                best_domain = Some(index);
            }
        }
        if let Some(domain_index) = best_domain {
            domains[domain_index].holes.push(hole);
        }
    }
    domains
}

// ----- Obstacle buffering and deduplication -----

fn prepare_obstacle(raw: &[[f32; 2]], radius: f64) -> Option<Vec<[f64; 2]>> {
    let points: Vec<[f64; 2]> = raw
        .iter()
        .filter(|point| point[0].is_finite() && point[1].is_finite())
        .map(|point| [point[0] as f64, point[1] as f64])
        .collect();
    let mut points = simplify_loop(&points);
    if points.len() < 3 {
        return None;
    }
    let twice_area = signed_twice_area(&points);
    if twice_area.abs() <= AREA_EPSILON {
        return None;
    }
    if twice_area < 0.0 {
        points.reverse();
    }
    if radius <= 0.0 {
        return Some(points);
    }
    let count = points.len();
    let mut expanded = Vec::with_capacity(count);
    for index in 0..count {
        let before = points[(index + count - 1) % count];
        let current = points[index];
        let after = points[(index + 1) % count];
        let first_normal = outward_normal(before, current);
        let second_normal = outward_normal(current, after);
        let denominator = 1.0 + first_normal[0] * second_normal[0] + first_normal[1] * second_normal[1];
        if denominator >= MITER_MIN_DENOMINATOR {
            let factor = radius / denominator;
            expanded.push([
                current[0] + (first_normal[0] + second_normal[0]) * factor,
                current[1] + (first_normal[1] + second_normal[1]) * factor,
            ]);
        } else {
            expanded.push([
                current[0] + first_normal[0] * radius,
                current[1] + first_normal[1] * radius,
            ]);
            expanded.push([
                current[0] + second_normal[0] * radius,
                current[1] + second_normal[1] * radius,
            ]);
        }
    }
    let cleaned = deduplicate_loop(&expanded);
    (cleaned.len() >= 3).then_some(cleaned)
}

fn deduplicate_polygons(polygons: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<Vec<[f64; 2]>> {
    let mut max_coord = 1.0f64;
    for polygon in polygons {
        for &point in polygon {
            max_coord = max_coord.max(point[0].abs()).max(point[1].abs());
        }
    }
    let quantum = tolerance.max(max_coord * 1e-12).max(1e-9);
    let mut seen: FxHashSet<Vec<(i64, i64)>> = FxHashSet::default();
    let mut kept = Vec::with_capacity(polygons.len());
    for polygon in polygons {
        let mut quantized: Vec<(i64, i64)> = polygon
            .iter()
            .map(|&point| {
                let key_x = (point[0] / quantum)
                    .round()
                    .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64) as i64;
                let key_y = (point[1] / quantum)
                    .round()
                    .clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64) as i64;
                (key_x, key_y)
            })
            .collect();
        if let Some((min_index, _)) = quantized.iter().enumerate().min_by_key(|&(_, item)| item) {
            quantized.rotate_left(min_index);
        }
        if seen.insert(quantized) {
            kept.push(polygon.clone());
        }
    }
    kept
}

fn deduplicate_loop(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut kept: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &point in points {
        if kept
            .last()
            .is_none_or(|&previous| distance_sq(previous, point) > POINT_EPSILON_SQ)
        {
            kept.push(point);
        }
    }
    while kept.len() > 1 && distance_sq(kept[0], *kept.last().unwrap()) <= POINT_EPSILON_SQ {
        kept.pop();
    }
    kept
}

/// Removes duplicate and collinear interior vertices from a closed polygon loop.
pub(super) fn simplify_loop(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut current = deduplicate_loop(points);
    loop {
        if current.len() < 3 {
            return current;
        }
        let count = current.len();
        let mut next_points = Vec::with_capacity(count);
        for index in 0..count {
            let before = current[(index + count - 1) % count];
            let here = current[index];
            let after = current[(index + 1) % count];
            let first_dx = here[0] - before[0];
            let first_dy = here[1] - before[1];
            let second_dx = after[0] - here[0];
            let second_dy = after[1] - here[1];
            let cross = (first_dx * second_dy - first_dy * second_dx).abs();
            let dot = first_dx * second_dx + first_dy * second_dy;
            let lengths = (first_dx * first_dx + first_dy * first_dy).sqrt()
                * (second_dx * second_dx + second_dy * second_dy).sqrt();
            if lengths <= 1e-12 || (cross <= 1e-10 * lengths && dot >= 0.0) {
                continue;
            }
            next_points.push(here);
        }
        if next_points.len() == current.len() {
            return next_points;
        }
        current = next_points;
    }
}

// ----- Boolean union of overlapping and self-intersecting polygons -----

fn union_polygons(polygons: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<Contour> {
    if polygons.is_empty() {
        return Vec::new();
    }
    let boxes: Vec<BoxBounds> = polygons.iter().map(|polygon| polygon_bounds(polygon)).collect();
    let count = polygons.len();
    let mut parent: Vec<usize> = (0..count).collect();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&left, &right| boxes[left].min_x.total_cmp(&boxes[right].min_x));
    for first_rank in 0..count {
        let first = order[first_rank];
        for &second in &order[(first_rank + 1)..] {
            if boxes[second].min_x > boxes[first].max_x + tolerance {
                break;
            }
            if boxes[first].min_y <= boxes[second].max_y + tolerance
                && boxes[second].min_y <= boxes[first].max_y + tolerance
            {
                let root_first = find_root(&mut parent, first);
                let root_second = find_root(&mut parent, second);
                if root_first != root_second {
                    parent[root_second] = root_first;
                }
            }
        }
    }
    let mut groups: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
    for index in 0..count {
        groups.entry(find_root(&mut parent, index)).or_default().push(index);
    }
    let mut roots: Vec<usize> = groups.keys().copied().collect();
    roots.sort_unstable();
    let mut result = Vec::new();
    for root in roots {
        let members = &groups[&root];
        if members.len() == 1 && is_simple_polygon(&polygons[members[0]]) {
            result.push(Contour {
                points: polygons[members[0]].clone(),
                winding: 1,
            });
        } else {
            let group: Vec<&[[f64; 2]]> = members.iter().map(|&index| polygons[index].as_slice()).collect();
            result.extend(union_component(&group, tolerance));
        }
    }
    result
}

fn find_root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn is_simple_polygon(polygon: &[[f64; 2]]) -> bool {
    let count = polygon.len();
    if count < 3 {
        return false;
    }
    for first in 0..count {
        let first_end = (first + 1) % count;
        for second in (first + 2)..count {
            if first == 0 && second + 1 == count {
                continue;
            }
            let second_end = (second + 1) % count;
            if segments_touch_or_cross(polygon[first], polygon[first_end], polygon[second], polygon[second_end]) {
                return false;
            }
        }
    }
    true
}

fn union_component(polygons: &[&[[f64; 2]]], tolerance: f64) -> Vec<Contour> {
    let mut max_coord = 1.0f64;
    let mut raw_edges = Vec::new();
    for (owner, polygon) in polygons.iter().enumerate() {
        for &point in *polygon {
            max_coord = max_coord.max(point[0].abs()).max(point[1].abs());
        }
        collect_polygon_edges(owner, polygon, &mut raw_edges);
    }
    let mut snap = SpatialSnap::with_coordinate_scale(tolerance, max_coord);
    let deduplicated = deduplicate_segments(&raw_edges, &mut snap);
    let split_parameters = find_all_segment_splits(&deduplicated);
    let mut edge_owners: FxHashMap<(usize, usize), Vec<(usize, i32)>> = FxHashMap::default();
    for (edge_index, segment) in deduplicated.iter().enumerate() {
        for pair in unique_parameters(&split_parameters[edge_index]).windows(2) {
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

    let simple_flags: Vec<bool> = polygons.iter().map(|polygon| is_simple_polygon(polygon)).collect();
    let polygon_boxes: Vec<BoxBounds> = polygons.iter().map(|polygon| polygon_bounds(polygon)).collect();
    let mut directed_edges = Vec::new();
    for (&(low, high), owners) in &edge_owners {
        let start = snap.points[low];
        let end = snap.points[high];
        let midpoint = [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5];
        let normal = outward_normal(start, end);
        let mut left_depth = 0i32;
        let mut right_depth = 0i32;
        for (polygon_index, polygon) in polygons.iter().enumerate() {
            if !box_contains_with_slack(polygon_boxes[polygon_index], midpoint, tolerance) {
                continue;
            }
            let net: i32 = owners
                .iter()
                .filter(|&&(owner, _)| owner == polygon_index)
                .map(|&(_, sign)| sign)
                .sum();
            let covered = owners.iter().any(|&(owner, _)| owner == polygon_index);
            if !covered {
                if winding_number(midpoint, polygon) > 0 {
                    left_depth += 1;
                    right_depth += 1;
                }
            } else if simple_flags[polygon_index] {
                if net > 0 {
                    left_depth += 1;
                } else if net < 0 {
                    right_depth += 1;
                }
            } else {
                let right_winding = ray_winding_along(midpoint, normal, polygon);
                if right_winding + net > 0 {
                    left_depth += 1;
                }
                if right_winding > 0 {
                    right_depth += 1;
                }
            }
        }
        if left_depth > 0 && right_depth == 0 {
            directed_edges.push((low, high));
        } else if right_depth > 0 && left_depth == 0 {
            directed_edges.push((high, low));
        }
    }
    trace_boundary_loops(&snap.points, &directed_edges)
}
