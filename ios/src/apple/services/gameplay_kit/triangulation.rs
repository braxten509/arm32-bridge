//! Constrained Delaunay triangulation of a 2D field around buffered polygon obstacles.
//!
//! Used by `super::mesh_graph`, `super::polygon_union`, `super::sweep_triangulation`, and
//! `super::delaunay_mesh` for walkable triangle generation and shared 2D predicates.
//!
//! Main parts, in order: output types and constants, `triangulate_field`, exact point
//! containment, winding classification, overflow-safe spatial snapping, and 2D predicates.

use super::delaunay_mesh::{DelaunayMesh, NONE};
use super::polygon_union::prepare_field_domains;
use super::sweep_triangulation::sweep_domain;
use rustc_hash::FxHashMap;

pub(super) const AREA_EPSILON: f64 = 1e-10;
pub(super) const POINT_EPSILON_SQ: f64 = 1e-12;
pub(super) const SNAP_EPSILON: f64 = 1e-7;
pub(super) const INTERSECTION_EPSILON: f64 = 1e-9;
const MIN_FIELD_SPAN: f64 = 1e-6;
const CIRCLE_SLACK_FACTOR: f64 = 1e-10;

/// Walkable triangles and their shared-edge adjacency inside the field.
pub(super) struct Triangulation {
    pub(super) vertices: Vec<[f32; 2]>,
    pub(super) triangles: Vec<[usize; 3]>,
    /// Adjacent walkable triangle across from each corner (`usize::MAX` at boundaries).
    pub(super) neighbors: Vec<[usize; 3]>,
}

/// One connected walkable outer polygon together with any strictly interior obstacle holes.
pub(super) struct WalkableDomain {
    pub(super) outer: Vec<[f64; 2]>,
    pub(super) holes: Vec<Vec<[f64; 2]>>,
}

/// Closed or open polygon contour with its winding contribution (`+1` or `0`).
pub(super) struct Contour {
    pub(super) points: Vec<[f64; 2]>,
    pub(super) winding: i32,
}

/// Axis-aligned bounding rectangle in double precision.
#[derive(Clone, Copy)]
pub(super) struct BoxBounds {
    pub(super) min_x: f64,
    pub(super) min_y: f64,
    pub(super) max_x: f64,
    pub(super) max_y: f64,
}

/// Spatial hash table that merges points closer than a tolerance without integer overflow.
pub(super) struct SpatialSnap {
    cell_size: f64,
    tolerance_sq: f64,
    pub(super) points: Vec<[f64; 2]>,
    buckets: FxHashMap<(i64, i64), Vec<usize>>,
}

impl SpatialSnap {
    pub(super) fn with_coordinate_scale(tolerance: f64, max_coordinate: f64) -> Self {
        let safe_cell = (max_coordinate.abs() / 1e14).max(tolerance.max(1e-12) * 4.0);
        Self {
            cell_size: safe_cell,
            tolerance_sq: tolerance * tolerance,
            points: Vec::new(),
            buckets: FxHashMap::default(),
        }
    }

    pub(super) fn insert(&mut self, point: [f64; 2]) -> usize {
        let cell_x = quantize_cell(point[0], self.cell_size);
        let cell_y = quantize_cell(point[1], self.cell_size);
        for delta_x in -1..=1 {
            let Some(bucket_x) = cell_x.checked_add(delta_x) else {
                continue;
            };
            for delta_y in -1..=1 {
                let Some(bucket_y) = cell_y.checked_add(delta_y) else {
                    continue;
                };
                if let Some(entries) = self.buckets.get(&(bucket_x, bucket_y)) {
                    for &index in entries {
                        if distance_sq(self.points[index], point) <= self.tolerance_sq {
                            return index;
                        }
                    }
                }
            }
        }
        let index = self.points.len();
        self.points.push(point);
        self.buckets.entry((cell_x, cell_y)).or_default().push(index);
        index
    }
}

fn quantize_cell(value: f64, cell_size: f64) -> i64 {
    let scaled = (value / cell_size).floor();
    if !scaled.is_finite() {
        return 0;
    }
    scaled.clamp((i64::MIN / 2) as f64, (i64::MAX / 2) as f64) as i64
}

/// Computes a snapping tolerance that respects the smaller field side and floating-point precision.
pub(super) fn snap_tolerance_for(bounds: BoxBounds) -> f64 {
    let width = (bounds.max_x - bounds.min_x).abs();
    let height = (bounds.max_y - bounds.min_y).abs();
    let smaller_side = width.min(height).max(1e-12);
    let max_abs = bounds
        .min_x
        .abs()
        .max(bounds.max_x.abs())
        .max(bounds.min_y.abs())
        .max(bounds.max_y.abs())
        .max(1.0);
    let float_floor = (max_abs * 1e-12).max(1e-12);
    (smaller_side * 1e-6)
        .min(SNAP_EPSILON)
        .max(float_floor)
        .min(smaller_side * 1e-4)
}

/// Finds the triangle containing `point` using an exact edge test; points on edges count as inside.
pub(super) fn containing_triangle(triangles: &[[[f32; 2]; 3]], point: [f32; 2]) -> Option<usize> {
    let target = [point[0] as f64, point[1] as f64];
    let mut best_index = None;
    let mut best_margin = f64::NEG_INFINITY;
    for (index, &[first, second, third]) in triangles.iter().enumerate() {
        let corner0 = [first[0] as f64, first[1] as f64];
        let corner1 = [second[0] as f64, second[1] as f64];
        let corner2 = [third[0] as f64, third[1] as f64];
        if orient(corner0, corner1, corner2) <= 0.0 {
            continue;
        }
        let cross1 = orient(corner0, corner1, target);
        let cross2 = orient(corner1, corner2, target);
        let cross3 = orient(corner2, corner0, target);
        if cross1 >= 0.0 && cross2 >= 0.0 && cross3 >= 0.0 {
            let margin = cross1.min(cross2).min(cross3);
            if margin > best_margin {
                best_margin = margin;
                best_index = Some(index);
            }
        }
    }
    best_index
}

/// Builds a constrained Delaunay triangulation of the walkable area inside `min_coordinate..max_coordinate`.
pub(super) fn triangulate_field(
    min_coordinate: [f32; 2],
    max_coordinate: [f32; 2],
    buffer_radius: f32,
    obstacles: &[Vec<[f32; 2]>],
) -> Triangulation {
    let empty = Triangulation {
        vertices: Vec::new(),
        triangles: Vec::new(),
        neighbors: Vec::new(),
    };
    if !min_coordinate[0].is_finite()
        || !min_coordinate[1].is_finite()
        || !max_coordinate[0].is_finite()
        || !max_coordinate[1].is_finite()
    {
        return empty;
    }
    let first_x = min_coordinate[0] as f64;
    let first_y = min_coordinate[1] as f64;
    let second_x = max_coordinate[0] as f64;
    let second_y = max_coordinate[1] as f64;
    let bounds = BoxBounds {
        min_x: first_x.min(second_x),
        min_y: first_y.min(second_y),
        max_x: first_x.max(second_x),
        max_y: first_y.max(second_y),
    };
    let width = bounds.max_x - bounds.min_x;
    let height = bounds.max_y - bounds.min_y;
    if width <= MIN_FIELD_SPAN || height <= MIN_FIELD_SPAN {
        return empty;
    }
    let radius = if buffer_radius.is_finite() && buffer_radius > 0.0 {
        buffer_radius as f64
    } else {
        0.0
    };
    let domains = prepare_field_domains(bounds, radius, obstacles);
    if domains.is_empty() {
        return empty;
    }
    let mut combined = empty;
    for domain in &domains {
        let part = sweep_domain(&domain.outer, &domain.holes).unwrap_or_else(|| fallback_triangulate_domain(domain));
        append_triangulation(&mut combined, part);
    }
    combined
}

fn append_triangulation(target: &mut Triangulation, part: Triangulation) {
    let vertex_base = target.vertices.len();
    let triangle_base = target.triangles.len();
    target.vertices.extend(part.vertices);
    for corners in part.triangles {
        target.triangles.push(corners.map(|vertex| vertex + vertex_base));
    }
    for adjacent in part.neighbors {
        target.neighbors.push(adjacent.map(|neighbor| {
            if neighbor == NONE {
                NONE
            } else {
                neighbor + triangle_base
            }
        }));
    }
}

fn fallback_triangulate_domain(domain: &WalkableDomain) -> Triangulation {
    let bounds = polygon_bounds(&domain.outer);
    let mut contours = Vec::with_capacity(1 + domain.holes.len());
    contours.push(Contour {
        points: domain.outer.clone(),
        winding: -1,
    });
    for hole in &domain.holes {
        contours.push(Contour {
            points: hole.clone(),
            winding: 1,
        });
    }
    let mesh = DelaunayMesh::build(bounds, &contours);
    extract_fallback_walkable(&mesh, domain)
}

fn extract_fallback_walkable(mesh: &DelaunayMesh, domain: &WalkableDomain) -> Triangulation {
    let count = mesh.triangles.len();
    let mut walkable = vec![false; count];
    for (index, triangle) in mesh.triangles.iter().enumerate() {
        let center = [
            (mesh.points[triangle.vertices[0]][0]
                + mesh.points[triangle.vertices[1]][0]
                + mesh.points[triangle.vertices[2]][0])
                / 3.0,
            (mesh.points[triangle.vertices[0]][1]
                + mesh.points[triangle.vertices[1]][1]
                + mesh.points[triangle.vertices[2]][1])
                / 3.0,
        ];
        if winding_number(center, &domain.outer) > 0
            && domain.holes.iter().all(|hole| winding_number(center, hole) <= 0)
        {
            walkable[index] = true;
        }
    }

    let mut ordered = Vec::new();
    let mut visited = vec![false; count];
    for seed in 0..count {
        if !walkable[seed] || visited[seed] {
            continue;
        }
        let mut stack = vec![seed];
        while let Some(current) = stack.pop() {
            if visited[current] {
                continue;
            }
            visited[current] = true;
            ordered.push(current);
            for slot in 0..3 {
                let child = mesh.triangles[current].neighbors[slot];
                if child != NONE && walkable[child] && !visited[child] {
                    stack.push(child);
                }
            }
        }
    }
    let mut old_to_new = vec![NONE; count];
    for (new_index, &old_index) in ordered.iter().enumerate() {
        old_to_new[old_index] = new_index;
    }
    let mut vertex_remap: FxHashMap<usize, usize> = FxHashMap::default();
    let mut vertices = Vec::new();
    let mut triangles = Vec::with_capacity(ordered.len());
    let mut neighbors = Vec::with_capacity(ordered.len());
    for old_index in ordered {
        let triangle = &mesh.triangles[old_index];
        let mapped_vertices = triangle.vertices.map(|old_vertex| {
            *vertex_remap.entry(old_vertex).or_insert_with(|| {
                let point = mesh.points[old_vertex];
                let index = vertices.len();
                vertices.push([point[0] as f32, point[1] as f32]);
                index
            })
        });
        let mapped_neighbors = triangle
            .neighbors
            .map(|neighbor| if neighbor == NONE { NONE } else { old_to_new[neighbor] });
        triangles.push(mapped_vertices);
        neighbors.push(mapped_neighbors);
    }
    Triangulation {
        vertices,
        triangles,
        neighbors,
    }
}

// ----- Shared 2D geometry predicates -----

pub(super) fn distance_sq(first: [f64; 2], second: [f64; 2]) -> f64 {
    let delta_x = first[0] - second[0];
    let delta_y = first[1] - second[1];
    delta_x * delta_x + delta_y * delta_y
}

pub(super) fn orient(first: [f64; 2], second: [f64; 2], third: [f64; 2]) -> f64 {
    (second[0] - first[0]) * (third[1] - first[1]) - (second[1] - first[1]) * (third[0] - first[0])
}

pub(super) fn lerp_point(start: [f64; 2], end: [f64; 2], fraction: f64) -> [f64; 2] {
    [
        start[0] + (end[0] - start[0]) * fraction,
        start[1] + (end[1] - start[1]) * fraction,
    ]
}

pub(super) fn point_between(start: [f64; 2], end: [f64; 2], candidate: [f64; 2]) -> bool {
    let delta_x = end[0] - start[0];
    let delta_y = end[1] - start[1];
    let length_sq = delta_x * delta_x + delta_y * delta_y;
    if length_sq <= POINT_EPSILON_SQ {
        return false;
    }
    let projection = ((candidate[0] - start[0]) * delta_x + (candidate[1] - start[1]) * delta_y) / length_sq;
    projection > INTERSECTION_EPSILON && projection < 1.0 - INTERSECTION_EPSILON
}

pub(super) fn segments_strictly_cross(
    first_start: [f64; 2],
    first_end: [f64; 2],
    second_start: [f64; 2],
    second_end: [f64; 2],
) -> bool {
    let turn1 = orient(first_start, first_end, second_start);
    let turn2 = orient(first_start, first_end, second_end);
    let turn3 = orient(second_start, second_end, first_start);
    let turn4 = orient(second_start, second_end, first_end);
    ((turn1 > 0.0 && turn2 < 0.0) || (turn1 < 0.0 && turn2 > 0.0))
        && ((turn3 > 0.0 && turn4 < 0.0) || (turn3 < 0.0 && turn4 > 0.0))
}

pub(super) fn in_circle_status(first: [f64; 2], second: [f64; 2], third: [f64; 2], test: [f64; 2]) -> i32 {
    let first_x = first[0] - test[0];
    let first_y = first[1] - test[1];
    let second_x = second[0] - test[0];
    let second_y = second[1] - test[1];
    let third_x = third[0] - test[0];
    let third_y = third[1] - test[1];
    let first_sq = first_x * first_x + first_y * first_y;
    let second_sq = second_x * second_x + second_y * second_y;
    let third_sq = third_x * third_x + third_y * third_y;
    let determinant = first_sq * (second_x * third_y - second_y * third_x)
        - second_sq * (first_x * third_y - first_y * third_x)
        + third_sq * (first_x * second_y - first_y * second_x);
    let threshold = (first_sq + second_sq + third_sq).powi(2) * CIRCLE_SLACK_FACTOR;
    if determinant > threshold {
        1
    } else if determinant < -threshold {
        -1
    } else {
        0
    }
}

pub(super) fn signed_twice_area(points: &[[f64; 2]]) -> f64 {
    let count = points.len();
    let mut sum = 0.0;
    for index in 0..count {
        let current = points[index];
        let next = points[(index + 1) % count];
        sum += current[0] * next[1] - next[0] * current[1];
    }
    sum
}

pub(super) fn outward_normal(start: [f64; 2], end: [f64; 2]) -> [f64; 2] {
    let delta_x = end[0] - start[0];
    let delta_y = end[1] - start[1];
    let length = (delta_x * delta_x + delta_y * delta_y).sqrt();
    if length <= 1e-12 {
        [0.0, 0.0]
    } else {
        [delta_y / length, -delta_x / length]
    }
}

pub(super) fn box_contains_with_slack(bounds: BoxBounds, point: [f64; 2], slack: f64) -> bool {
    point[0] >= bounds.min_x - slack
        && point[0] <= bounds.max_x + slack
        && point[1] >= bounds.min_y - slack
        && point[1] <= bounds.max_y + slack
}

pub(super) fn segment_bounds(start: [f64; 2], end: [f64; 2]) -> BoxBounds {
    BoxBounds {
        min_x: start[0].min(end[0]),
        min_y: start[1].min(end[1]),
        max_x: start[0].max(end[0]),
        max_y: start[1].max(end[1]),
    }
}

pub(super) fn polygon_bounds(points: &[[f64; 2]]) -> BoxBounds {
    let mut bounds = BoxBounds {
        min_x: f64::INFINITY,
        min_y: f64::INFINITY,
        max_x: f64::NEG_INFINITY,
        max_y: f64::NEG_INFINITY,
    };
    for &point in points {
        bounds.min_x = bounds.min_x.min(point[0]);
        bounds.min_y = bounds.min_y.min(point[1]);
        bounds.max_x = bounds.max_x.max(point[0]);
        bounds.max_y = bounds.max_y.max(point[1]);
    }
    bounds
}

pub(super) fn segment_splits(
    first_start: [f64; 2],
    first_end: [f64; 2],
    second_start: [f64; 2],
    second_end: [f64; 2],
) -> ([Option<f64>; 2], [Option<f64>; 2]) {
    let mut first_hits = [None, None];
    let mut second_hits = [None, None];
    let first_dx = first_end[0] - first_start[0];
    let first_dy = first_end[1] - first_start[1];
    let second_dx = second_end[0] - second_start[0];
    let second_dy = second_end[1] - second_start[1];
    let cross = first_dx * second_dy - first_dy * second_dx;
    let delta_x = second_start[0] - first_start[0];
    let delta_y = second_start[1] - first_start[1];
    let scale =
        (first_dx * first_dx + first_dy * first_dy).sqrt() * (second_dx * second_dx + second_dy * second_dy).sqrt();
    if scale <= 1e-12 {
        return (first_hits, second_hits);
    }
    if cross.abs() > 1e-10 * scale {
        let first_fraction = (delta_x * second_dy - delta_y * second_dx) / cross;
        let second_fraction = (delta_x * first_dy - delta_y * first_dx) / cross;
        if (-INTERSECTION_EPSILON..=1.0 + INTERSECTION_EPSILON).contains(&first_fraction)
            && (-INTERSECTION_EPSILON..=1.0 + INTERSECTION_EPSILON).contains(&second_fraction)
        {
            if (INTERSECTION_EPSILON..1.0 - INTERSECTION_EPSILON).contains(&first_fraction) {
                first_hits[0] = Some(first_fraction);
            }
            if (INTERSECTION_EPSILON..1.0 - INTERSECTION_EPSILON).contains(&second_fraction) {
                second_hits[0] = Some(second_fraction);
            }
        }
    } else if (delta_x * first_dy - delta_y * first_dx).abs() <= 1e-9 * scale {
        let first_length_sq = first_dx * first_dx + first_dy * first_dy;
        let second_length_sq = second_dx * second_dx + second_dy * second_dy;
        for (slot, candidate) in [second_start, second_end].into_iter().enumerate() {
            let fraction = ((candidate[0] - first_start[0]) * first_dx + (candidate[1] - first_start[1]) * first_dy)
                / first_length_sq;
            if (INTERSECTION_EPSILON..1.0 - INTERSECTION_EPSILON).contains(&fraction) {
                first_hits[slot] = Some(fraction);
            }
        }
        for (slot, candidate) in [first_start, first_end].into_iter().enumerate() {
            let fraction = ((candidate[0] - second_start[0]) * second_dx
                + (candidate[1] - second_start[1]) * second_dy)
                / second_length_sq;
            if (INTERSECTION_EPSILON..1.0 - INTERSECTION_EPSILON).contains(&fraction) {
                second_hits[slot] = Some(fraction);
            }
        }
    }
    (first_hits, second_hits)
}

pub(super) fn winding_number(point: [f64; 2], polygon: &[[f64; 2]]) -> i32 {
    let mut winding = 0i32;
    let count = polygon.len();
    for index in 0..count {
        let start = polygon[index];
        let end = polygon[(index + 1) % count];
        if start[1] <= point[1] {
            if end[1] > point[1] && orient(start, end, point) > 0.0 {
                winding += 1;
            }
        } else if end[1] <= point[1] && orient(start, end, point) < 0.0 {
            winding -= 1;
        }
    }
    winding
}

pub(super) fn ray_winding_along(origin: [f64; 2], heading: [f64; 2], polygon: &[[f64; 2]]) -> i32 {
    let mut winding = 0i32;
    let count = polygon.len();
    for index in 0..count {
        let first = polygon[index];
        let second = polygon[(index + 1) % count];
        let first_along = (first[0] - origin[0]) * heading[0] + (first[1] - origin[1]) * heading[1];
        let first_side = -(first[0] - origin[0]) * heading[1] + (first[1] - origin[1]) * heading[0];
        let second_along = (second[0] - origin[0]) * heading[0] + (second[1] - origin[1]) * heading[1];
        let second_side = -(second[0] - origin[0]) * heading[1] + (second[1] - origin[1]) * heading[0];
        if first_side <= 0.0 && second_side > 0.0 {
            let fraction = -first_side / (second_side - first_side);
            if first_along + (second_along - first_along) * fraction > SNAP_EPSILON {
                winding += 1;
            }
        } else if second_side <= 0.0 && first_side > 0.0 {
            let fraction = -second_side / (first_side - second_side);
            if second_along + (first_along - second_along) * fraction > SNAP_EPSILON {
                winding -= 1;
            }
        }
    }
    winding
}
