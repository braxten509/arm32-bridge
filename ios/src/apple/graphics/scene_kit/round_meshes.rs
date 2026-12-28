//! Procedural 3D triangle mesh generators for round `SceneKit` primitive geometries.
//!
//! Used by `super::shape_pieces` for `SCNSphere` (latitude-longitude and geodesic), `SCNCylinder`,
//! `SCNCone`, `SCNTube`, `SCNCapsule`, and `SCNTorus`.
//!
//! Uses `super::geometry::DecodedMesh`, `super::math`, and shared grid helpers from
//! `super::primitive_meshes`. Round shapes begin at `-z` and sweep around `-x` when viewed from `+y`.
//!
//! Main parts, in order: default segment constants, public round-shape builders, and private
//! angular, geodesic-subdivision, wall, and ring helpers.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use super::geometry::DecodedMesh;
use super::math::{vector3_normalize, ScnVector3};
use super::primitive_meshes::{add_corner, add_sheet, pieces, vector, SheetEnds, DOWN, SHEET_FULL, UP};

pub const DEFAULT_SPHERE_SEGMENTS: isize = 24;
pub const DEFAULT_RADIAL_SEGMENTS: isize = 48;
pub const DEFAULT_CAP_SEGMENTS: isize = 24;
pub const DEFAULT_RING_SEGMENTS: isize = 48;
pub const DEFAULT_PIPE_SEGMENTS: isize = 24;

const GEODESIC_RING_STEPS: usize = 5;
const GEODESIC_BASE_LIMIT: usize = 6;
const GEODESIC_STEP_FACTOR: usize = 3;
const MAX_GEODESIC_LEVEL: usize = 7;
const MIN_CAP_RADIUS: f32 = 0.0001;

/// Exact 20 base triangles of Apple's geodesic icosahedron before subdivision.
const GEODESIC_BASE_TRIANGLES: [[usize; 3]; 20] = [
    [0, 6, 5],
    [1, 7, 6],
    [2, 8, 7],
    [3, 9, 8],
    [4, 10, 9],
    [5, 6, 11],
    [11, 6, 12],
    [6, 7, 12],
    [12, 7, 13],
    [13, 7, 8],
    [13, 8, 14],
    [8, 9, 14],
    [14, 9, 15],
    [9, 10, 15],
    [15, 5, 11],
    [15, 11, 16],
    [11, 12, 17],
    [12, 13, 18],
    [13, 14, 19],
    [14, 15, 20],
];

// ----- Public round-shape builders -----

/// Builds a latitude-longitude sphere or a subdivided geodesic icosahedron of `radius`.
pub fn build_sphere_mesh(radius: f32, segments: usize, geodesic: bool) -> DecodedMesh {
    if !radius.is_finite() || radius < 0.0 {
        return DecodedMesh::default();
    }
    if geodesic {
        return build_geodesic_sphere(radius, segments);
    }
    let steps = pieces(segments, 0);
    let ends = SheetEnds {
        skip_second_bottom: true,
        skip_first_top: true,
    };
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, steps, steps, ends, |column, row| {
        let (x, z, right_share) = around(column, steps);
        let up_share = if steps > 0 { row as f32 / steps as f32 } else { 0.0 };
        let (wide, high) = match row {
            0 => (0.0, -1.0),
            _ if row == steps => (0.0, 1.0),
            _ => ((up_share * PI).sin(), -(up_share * PI).cos()),
        };
        let normal = vector(x * wide, high, z * wide);
        let place = vector(normal.x * radius, normal.y * radius, normal.z * radius);
        (place, normal, [right_share, 1.0 - up_share])
    });
    mesh
}

/// Builds a cylinder or cone standing on its lower end, its middle at zero: wall, top, bottom.
pub fn build_frustum_mesh(
    top_radius: f32,
    bottom_radius: f32,
    height: f32,
    radial_segments: usize,
    height_segments: usize,
) -> DecodedMesh {
    if [top_radius, bottom_radius, height]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let steps = pieces(radial_segments, 0);
    let rows = pieces(height_segments, 0);
    let half = height * 0.5;
    let wall_ends = SheetEnds {
        skip_second_bottom: bottom_radius == 0.0,
        skip_first_top: top_radius == 0.0,
    };
    let mut mesh = DecodedMesh::default();
    add_wall(
        &mut mesh,
        (bottom_radius, top_radius),
        half,
        steps,
        rows,
        false,
        wall_ends,
    );
    for (radius, y) in [(top_radius, half), (bottom_radius, -half)] {
        if radius > MIN_CAP_RADIUS {
            add_ring(&mut mesh, (0.0, radius), y, steps);
        }
    }
    mesh
}

/// Builds a tube: the outer wall, the inner wall, and the rings on top and at the bottom.
pub fn build_tube_mesh(
    inner_radius: f32,
    outer_radius: f32,
    height: f32,
    radial_segments: usize,
    height_segments: usize,
) -> DecodedMesh {
    if [inner_radius, outer_radius, height]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let steps = pieces(radial_segments, 0);
    let rows = pieces(height_segments, 0);
    let half = height * 0.5;
    let outer = outer_radius;
    let inner = inner_radius.min(outer);
    let mut mesh = DecodedMesh::default();
    add_wall(&mut mesh, (outer, outer), half, steps, rows, false, SHEET_FULL);
    add_wall(&mut mesh, (inner, inner), half, steps, rows, true, SHEET_FULL);
    add_ring(&mut mesh, (inner, outer), half, steps);
    add_ring(&mut mesh, (inner, outer), -half, steps);
    mesh
}

/// Builds a standing capsule with half balls of effective `cap_radius` at its ends and seam rings.
pub fn build_capsule_mesh(
    cap_radius: f32,
    height: f32,
    radial_segments: usize,
    cap_segments: usize,
    height_segments: usize,
) -> DecodedMesh {
    if [cap_radius, height]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let radius = cap_radius.min(height * 0.5);
    let half = (height * 0.5 - radius).max(0.0);
    let steps = pieces(radial_segments, 0);
    let caps = pieces(cap_segments, 0);
    let body_rows = pieces(height_segments, 0);
    let cap_share = if half + radius > 0.0 {
        radius / (half + radius) * 0.5
    } else {
        0.5
    };
    let rows_per_column = (caps + 1) + (body_rows + 1) + (caps + 1);
    let mut mesh = DecodedMesh::default();
    for column in 0..=steps {
        let (x, z, right_share) = around(column, steps);
        for row in 0..=caps {
            if caps == 0 {
                add_corner(
                    &mut mesh,
                    (
                        vector(x * radius, -half, z * radius),
                        vector(x, 0.0, z),
                        [right_share, 1.0 - cap_share],
                    ),
                );
            } else {
                let bent = (caps - row) as f32 / caps as f32;
                let (sine, cosine) = (bent * FRAC_PI_2).sin_cos();
                let wide = if row == 0 { 0.0 } else { cosine };
                let normal = vector(x * wide, -sine, z * wide);
                let place = vector(x * wide * radius, -(half + sine * radius), z * wide * radius);
                let down_share = 1.0 - cap_share * (1.0 - bent);
                add_corner(&mut mesh, (place, normal, [right_share, down_share]));
            }
        }
        for row in 0..=body_rows {
            let progress = if body_rows > 0 {
                row as f32 / body_rows as f32
            } else {
                0.0
            };
            let y = -half + half * 2.0 * progress;
            let down_share = (1.0 - cap_share) * (1.0 - progress) + cap_share * progress;
            add_corner(
                &mut mesh,
                (
                    vector(x * radius, y, z * radius),
                    vector(x, 0.0, z),
                    [right_share, down_share],
                ),
            );
        }
        for row in 0..=caps {
            if caps == 0 {
                add_corner(
                    &mut mesh,
                    (
                        vector(x * radius, half, z * radius),
                        vector(x, 0.0, z),
                        [right_share, cap_share],
                    ),
                );
            } else {
                let bent = row as f32 / caps as f32;
                let (sine, cosine) = (bent * FRAC_PI_2).sin_cos();
                let wide = if row == caps { 0.0 } else { cosine };
                let normal = vector(x * wide, sine, z * wide);
                let place = vector(x * wide * radius, half + sine * radius, z * wide * radius);
                let down_share = cap_share * (1.0 - bent);
                add_corner(&mut mesh, (place, normal, [right_share, down_share]));
            }
        }
    }
    let body_start = caps + 1;
    let top_start = body_start + body_rows + 1;
    let mut triangles = Vec::with_capacity(steps * (caps * 2 + body_rows) * 2);
    for column in 0..steps {
        let base = column * rows_per_column;
        for row in 0..caps {
            let here = base + row;
            let beside = here + rows_per_column;
            triangles.push([here, beside + 1, here + 1]);
            if row > 0 {
                triangles.push([here, beside, beside + 1]);
            }
        }
        for row in 0..body_rows {
            let here = base + body_start + row;
            let beside = here + rows_per_column;
            triangles.push([here, beside + 1, here + 1]);
            triangles.push([here, beside, beside + 1]);
        }
        for row in 0..caps {
            let here = base + top_start + row;
            let beside = here + rows_per_column;
            if row + 1 < caps {
                triangles.push([here, beside + 1, here + 1]);
            }
            triangles.push([here, beside, beside + 1]);
        }
    }
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a ring lying in the XZ plane.
pub fn build_torus_mesh(ring_radius: f32, pipe_radius: f32, ring_segments: usize, pipe_segments: usize) -> DecodedMesh {
    if [ring_radius, pipe_radius]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let (steps, rows) = (pieces(ring_segments, 0), pieces(pipe_segments, 0));
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, steps, rows, SHEET_FULL, |column, row| {
        let (x, z, right_share) = around(column, steps);
        let down_share = if rows > 0 { row as f32 / rows as f32 } else { 0.0 };
        let (sine, cosine) = (down_share * TAU).sin_cos();
        let reach = ring_radius - cosine * pipe_radius;
        let place = vector(x * reach, -sine * pipe_radius, z * reach);
        (
            place,
            vector(-x * cosine, -sine, -z * cosine),
            [right_share, 1.0 - down_share],
        )
    });
    mesh
}

// ----- Private helpers -----

/// The way from the middle to this share of the round, and the share.
fn around(step: usize, steps: usize) -> (f32, f32, f32) {
    let share = if steps > 0 { step as f32 / steps as f32 } else { 0.0 };
    let (sine, cosine) = (share * TAU).sin_cos();
    (-sine, -cosine, share)
}

fn geodesic_level(segments: usize) -> usize {
    if segments <= GEODESIC_BASE_LIMIT {
        return 0;
    }
    let excess = segments - GEODESIC_BASE_LIMIT;
    let mut level = 1;
    let mut span = GEODESIC_STEP_FACTOR;
    while level < MAX_GEODESIC_LEVEL && excess >= span {
        level += 1;
        span = span.saturating_mul(GEODESIC_STEP_FACTOR);
    }
    level
}

fn build_geodesic_sphere(radius: f32, segments: usize) -> DecodedMesh {
    let sin_lat = 1.0 / 5.0_f32.sqrt();
    let cos_lat = 2.0 / 5.0_f32.sqrt();
    let mut mesh = DecodedMesh::default();
    let mut push = |normal: ScnVector3, spot: [f32; 2]| {
        let place = vector(normal.x * radius, normal.y * radius, normal.z * radius);
        add_corner(&mut mesh, (place, normal, spot));
    };
    for step in 0..GEODESIC_RING_STEPS {
        push(DOWN, [step as f32 / GEODESIC_RING_STEPS as f32, 1.0]);
    }
    for step in 0..=GEODESIC_RING_STEPS {
        let angle = step as f32 * TAU / GEODESIC_RING_STEPS as f32;
        let (sine, cosine) = angle.sin_cos();
        push(
            vector(cos_lat * sine, -sin_lat, cos_lat * cosine),
            [step as f32 / GEODESIC_RING_STEPS as f32, 2.0 / 3.0],
        );
    }
    for step in 0..GEODESIC_RING_STEPS {
        let share = (step as f32 + 0.5) / GEODESIC_RING_STEPS as f32;
        let (sine, cosine) = (share * TAU).sin_cos();
        push(vector(cos_lat * sine, sin_lat, cos_lat * cosine), [share, 1.0 / 3.0]);
    }
    for step in 0..GEODESIC_RING_STEPS {
        push(UP, [step as f32 / GEODESIC_RING_STEPS as f32, 0.0]);
    }
    let level = geodesic_level(segments);
    let mut triangles = GEODESIC_BASE_TRIANGLES.to_vec();
    for _ in 0..level {
        triangles = subdivide_geodesic(&mut mesh, &triangles, radius);
    }
    if level >= 1 {
        for (normal, spot) in mesh.normals.iter().zip(mesh.texcoords.iter_mut()) {
            *spot = [
                0.5 + normal.x.clamp(-1.0, 1.0).asin() / PI,
                0.5 - normal.y.clamp(-1.0, 1.0).asin() / PI,
            ];
        }
    }
    mesh.element_triangles.push(triangles);
    mesh
}

fn subdivide_geodesic(mesh: &mut DecodedMesh, triangles: &[[usize; 3]], radius: f32) -> Vec<[usize; 3]> {
    let mut edges = Vec::with_capacity(triangles.len() * 3);
    for &[first, second, third] in triangles {
        for (left, right) in [(first, second), (second, third), (third, first)] {
            edges.push(if left < right { (left, right) } else { (right, left) });
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut midpoints = HashMap::with_capacity(edges.len());
    for (left, right) in edges {
        let first = mesh.normals[left];
        let second = mesh.normals[right];
        let normal = vector3_normalize(vector(first.x + second.x, first.y + second.y, first.z + second.z));
        let place = vector(normal.x * radius, normal.y * radius, normal.z * radius);
        let index = mesh.positions.len();
        add_corner(mesh, (place, normal, [0.0, 0.0]));
        midpoints.insert((left, right), index);
    }
    let edge_midpoint = |left: usize, right: usize| {
        let key = if left < right { (left, right) } else { (right, left) };
        midpoints[&key]
    };
    let mut head = Vec::with_capacity(triangles.len());
    let mut tail = Vec::with_capacity(triangles.len() * 3);
    for &[first, second, third] in triangles {
        let first_second = edge_midpoint(first, second);
        let second_third = edge_midpoint(second, third);
        let third_first = edge_midpoint(third, first);
        head.push([first, first_second, third_first]);
        tail.push([third_first, second_third, third]);
        tail.push([third_first, first_second, second_third]);
        tail.push([first_second, second, second_third]);
    }
    head.extend(tail);
    head
}

/// The outside (or the inside) of a wall that is `lower` wide at the bottom and `upper` at the top.
fn add_wall(
    mesh: &mut DecodedMesh,
    (lower, upper): (f32, f32),
    half: f32,
    steps: usize,
    rows: usize,
    is_inside: bool,
    ends: SheetEnds,
) {
    add_sheet(mesh, steps, rows, ends, |column, row| {
        let (x, z, share) = around(column, steps);
        let progress = if rows > 0 { row as f32 / rows as f32 } else { 0.0 };
        if is_inside {
            let y = half - half * 2.0 * progress;
            let reach = upper + (lower - upper) * progress;
            (
                vector(x * reach, y, z * reach),
                vector(-x, 0.0, -z),
                [1.0 - share, progress],
            )
        } else {
            let y = -half + half * 2.0 * progress;
            let reach = lower + (upper - lower) * progress;
            // Apple's cones look as steep to the light as a cylinder.
            (
                vector(x * reach, y, z * reach),
                vector(x, 0.0, z),
                [share, 1.0 - progress],
            )
        }
    });
}

/// A flat ring (or a whole disc) facing up or down.
fn add_ring(mesh: &mut DecodedMesh, (inner, outer): (f32, f32), y: f32, steps: usize) {
    let is_top = y > 0.0;
    let ends = SheetEnds {
        skip_second_bottom: false,
        skip_first_top: inner == 0.0,
    };
    add_sheet(mesh, steps, 1, ends, |column, row| {
        let (x, z, _) = around(if is_top { column } else { steps - column }, steps);
        let reach = if row == 0 { outer } else { inner };
        let place = vector(x * reach, y, z * reach);
        let (right, down) = if outer > 0.0 {
            (-place.z / (outer * 2.0), place.x / (outer * 2.0))
        } else {
            (0.0, 0.0)
        };
        let down_share = if is_top { 0.5 - down } else { 0.5 + down };
        (place, if is_top { UP } else { DOWN }, [0.5 + right, down_share])
    });
}
