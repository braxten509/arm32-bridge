//! Procedural 3D triangle mesh generators for built-in `SceneKit` primitive geometries.
//!
//! Used by `super::primitives` for `SCNBox`, `SCNSphere`, `SCNPlane`, `SCNCylinder`, `SCNCone`, `SCNTube`, `SCNCapsule`,
//! `SCNTorus`, `SCNPyramid` and `SCNFloor`. Uses `super::geometry::DecodedMesh` and `super::math`.
//!
//! Corners, the way out and the spots on pictures are those of Apple's shapes, read off them. Round shapes begin at the
//! back (-z) and go round by the left, as seen from above.
//!
//! Main parts, in order: numbers of pieces, `Corner` and `add_sheet`, boxes, planes, round shapes, and the rest.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use super::geometry::DecodedMesh;
use super::math::{vector3_cross, vector3_normalize, vector3_sub, ScnVector3};

pub const DEFAULT_SPHERE_SEGMENTS: isize = 24;
pub const DEFAULT_RADIAL_SEGMENTS: isize = 48;
pub const DEFAULT_CAP_SEGMENTS: isize = 24;
pub const DEFAULT_RING_SEGMENTS: isize = 48;
pub const DEFAULT_PIPE_SEGMENTS: isize = 24;
/// More pieces than this make no shape rounder on a screen.
const MOST_SEGMENTS: usize = 128;
/// The least size of a side.
const LEAST: f32 = 0.001;
const FLOOR_HALF_EXTENT: f32 = 500.0;

const UP: ScnVector3 = vector(0.0, 1.0, 0.0);
const DOWN: ScnVector3 = vector(0.0, -1.0, 0.0);

const fn vector(x: f32, y: f32, z: f32) -> ScnVector3 {
    ScnVector3 { x, y, z }
}

/// One corner of a mesh: its place, the way out of the shape, and its spot on a picture.
type Corner = (ScnVector3, ScnVector3, [f32; 2]);

fn add_corner(mesh: &mut DecodedMesh, (place, normal, spot): Corner) {
    mesh.positions.push(place);
    mesh.normals.push(normal);
    mesh.texcoords.push(spot);
}

/// Adds a bent sheet as an element of its own: columns from left to right, each with its rows from the bottom up.
fn add_sheet(mesh: &mut DecodedMesh, columns: usize, rows: usize, corner: impl Fn(usize, usize) -> Corner) {
    let base = mesh.positions.len();
    for column in 0..=columns {
        for row in 0..=rows {
            add_corner(mesh, corner(column, row));
        }
    }
    let mut triangles = Vec::with_capacity(columns * rows * 2);
    for column in 0..columns {
        for row in 0..rows {
            let here = base + column * (rows + 1) + row;
            let beside = here + rows + 1;
            triangles.push([here, beside + 1, here + 1]);
            triangles.push([here, beside, beside + 1]);
        }
    }
    // Where a sheet comes together in one point some triangles have no size.
    triangles.retain(|[one, two, three]| {
        let [one, two, three] = [one, two, three].map(|corner| mesh.positions[*corner]);
        one != two && two != three && one != three
    });
    mesh.element_triangles.push(triangles);
}

/// The way from the middle to this share of the round, and the share.
fn around(step: usize, steps: usize) -> (f32, f32, f32) {
    let share = step as f32 / steps as f32;
    let (sine, cosine) = (share * TAU).sin_cos();
    (-sine, -cosine, share)
}

fn pieces(count: usize, least: usize) -> usize {
    count.clamp(least, MOST_SEGMENTS)
}

// ----- Flat shapes -----

/// Builds a box with an element for each side: front, right, back, left, top, bottom. Its edges are rounded by `chamfer`,
/// in `segments` pieces.
pub fn build_box_mesh(width: f32, height: f32, length: f32, chamfer: f32, segments: usize) -> DecodedMesh {
    let half = [width, height, length].map(|side| side.max(LEAST) * 0.5);
    let [x, y, z] = half;
    let round = chamfer.clamp(0.0, x.min(y).min(z));
    let steps = if round > 0.0 {
        (segments / 2).clamp(1, MOST_SEGMENTS / 4)
    } else {
        0
    };
    let mut mesh = DecodedMesh::default();
    // The way out of each side, the way to the right on it, and the way up; each with how far it goes.
    let sides = [
        ((vector(0.0, 0.0, 1.0), z), (vector(1.0, 0.0, 0.0), x), (UP, y)),
        ((vector(1.0, 0.0, 0.0), x), (vector(0.0, 0.0, -1.0), z), (UP, y)),
        ((vector(0.0, 0.0, -1.0), z), (vector(-1.0, 0.0, 0.0), x), (UP, y)),
        ((vector(-1.0, 0.0, 0.0), x), (vector(0.0, 0.0, 1.0), z), (UP, y)),
        ((UP, y), (vector(1.0, 0.0, 0.0), x), (vector(0.0, 0.0, -1.0), z)),
        ((DOWN, y), (vector(1.0, 0.0, 0.0), x), (vector(0.0, 0.0, 1.0), z)),
    ];
    for ((out, depth), (right, wide), (up, high)) in sides {
        // For a step along a side: where the flat part ends, how far it leans, and its share of the side.
        let along = |step: usize, reach: f32| {
            let is_first = step <= steps;
            let bent = if steps == 0 {
                0.0
            } else if is_first {
                1.0 - step as f32 / steps as f32
            } else {
                (step - steps - 1) as f32 / steps as f32
            };
            let share = round * (1.0 - bent) / (reach * 2.0);
            let lean = (bent * FRAC_PI_4).tan();
            if is_first {
                (round - reach, -lean, share)
            } else {
                (reach - round, lean, 1.0 - share)
            }
        };
        add_sheet(&mut mesh, steps * 2 + 1, steps * 2 + 1, |column, row| {
            let ((across, lean, right_share), (above, tilt, up_share)) = (along(column, wide), along(row, high));
            let mix = |right_by: f32, up_by: f32, out_by: f32| {
                vector(
                    right.x * right_by + up.x * up_by + out.x * out_by,
                    right.y * right_by + up.y * up_by + out.y * out_by,
                    right.z * right_by + up.z * up_by + out.z * out_by,
                )
            };
            let normal = vector3_normalize(mix(lean, tilt, 1.0));
            let core = mix(across, above, depth - round);
            let place = vector(
                core.x + normal.x * round,
                core.y + normal.y * round,
                core.z + normal.z * round,
            );
            (place, normal, [right_share, 1.0 - up_share])
        });
    }
    mesh
}

/// Builds an XY plane facing +Z, its corners rounded by `corner` in `segments` pieces each.
pub fn build_plane_mesh(width: f32, height: f32, corner: f32, segments: usize) -> DecodedMesh {
    let (x, y) = (width.max(LEAST) * 0.5, height.max(LEAST) * 0.5);
    let round = corner.clamp(0.0, x.min(y));
    let out = vector(0.0, 0.0, 1.0);
    let mut mesh = DecodedMesh::default();
    if round <= 0.0 {
        add_sheet(&mut mesh, 1, 1, |column, row| {
            let (across, above) = (column as f32, row as f32);
            let place = vector((across * 2.0 - 1.0) * x, (above * 2.0 - 1.0) * y, 0.0);
            (place, out, [across, 1.0 - above])
        });
        return mesh;
    }
    let steps = pieces(segments, 1);
    // All around, beginning at the lower right corner's lower end.
    for (turn, (right, up)) in [(1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        for step in 0..=steps {
            let angle = (turn as f32 - 1.0 + step as f32 / steps as f32) * FRAC_PI_2;
            let place = vector(
                right * (x - round) + angle.cos() * round,
                up * (y - round) + angle.sin() * round,
                0.0,
            );
            let spot = [place.x / x * 0.5 + 0.5, 0.5 - place.y / y * 0.5];
            add_corner(&mut mesh, (place, out, spot));
        }
    }
    let count = mesh.positions.len();
    mesh.element_triangles
        .push((2..count).map(|corner| [0, corner - 1, corner]).collect());
    mesh
}

// ----- Round shapes -----

pub fn build_sphere_mesh(radius: f32, segments: usize) -> DecodedMesh {
    let radius = radius.max(LEAST);
    let steps = pieces(segments, 3);
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, steps, steps, |column, row| {
        let (x, z, right_share) = around(column, steps);
        let up_share = row as f32 / steps as f32;
        // Exactly one point at each end, whatever sine says.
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

/// The outside (or the inside) of a wall that is `lower` wide at the bottom and `upper` at the top.
fn add_wall(mesh: &mut DecodedMesh, (lower, upper): (f32, f32), half: f32, steps: usize, is_inside: bool) {
    add_sheet(mesh, steps, 1, |column, row| {
        let (x, z, right_share) = around(if is_inside { steps - column } else { column }, steps);
        let (reach, y, down_share) = if row == 0 {
            (lower, -half, 1.0)
        } else {
            (upper, half, 0.0)
        };
        let side = if is_inside { -1.0 } else { 1.0 };
        // Apple's cones look as steep to the light as a cylinder.
        (
            vector(x * reach, y, z * reach),
            vector(x * side, 0.0, z * side),
            [right_share, down_share],
        )
    });
}

/// A flat ring (or a whole disc) facing up or down.
fn add_ring(mesh: &mut DecodedMesh, (inner, outer): (f32, f32), y: f32, steps: usize) {
    let is_top = y > 0.0;
    add_sheet(mesh, steps, 1, |column, row| {
        let (x, z, _) = around(if is_top { column } else { steps - column }, steps);
        let reach = if row == 0 { outer } else { inner };
        let place = vector(x * reach, y, z * reach);
        let (right, down) = (-place.z / (outer * 2.0), place.x / (outer * 2.0));
        let down_share = if is_top { 0.5 - down } else { 0.5 + down };
        (place, if is_top { UP } else { DOWN }, [0.5 + right, down_share])
    });
}

/// Builds a cylinder or cone standing on its lower end, its middle at zero: the wall, the top and the bottom.
pub fn build_frustum_mesh(top_radius: f32, bottom_radius: f32, height: f32, segments: usize) -> DecodedMesh {
    let steps = pieces(segments, 3);
    let half = height.max(LEAST) * 0.5;
    let (top, bottom) = (top_radius.max(0.0), bottom_radius.max(0.0));
    let mut mesh = DecodedMesh::default();
    add_wall(&mut mesh, (bottom, top), half, steps, false);
    for (radius, y) in [(top, half), (bottom, -half)] {
        if radius > 0.0001 {
            add_ring(&mut mesh, (0.0, radius), y, steps);
        }
    }
    mesh
}

/// Builds a tube: the outer wall, the inner one, and the rings on top and at the bottom.
pub fn build_tube_mesh(inner_radius: f32, outer_radius: f32, height: f32, segments: usize) -> DecodedMesh {
    let steps = pieces(segments, 3);
    let half = height.max(LEAST) * 0.5;
    let outer = outer_radius.max(LEAST);
    let inner = inner_radius.clamp(0.0, outer);
    let mut mesh = DecodedMesh::default();
    add_wall(&mut mesh, (outer, outer), half, steps, false);
    add_wall(&mut mesh, (inner, inner), half, steps, true);
    add_ring(&mut mesh, (inner, outer), half, steps);
    add_ring(&mut mesh, (inner, outer), -half, steps);
    mesh
}

/// Builds a standing capsule with half balls of `cap_radius` at its ends.
pub fn build_capsule_mesh(cap_radius: f32, height: f32, radial_segments: usize, cap_segments: usize) -> DecodedMesh {
    let radius = cap_radius.max(LEAST);
    let half = (height * 0.5 - radius).max(0.0);
    let (steps, caps) = (pieces(radial_segments, 3), pieces(cap_segments, 2));
    let cap_share = radius / (half + radius) * 0.5;
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, steps, caps * 2 + 1, |column, row| {
        let (x, z, right_share) = around(column, steps);
        let is_lower = row <= caps;
        // How much of a half ball lies between here and the straight part.
        let bent = if is_lower { caps - row } else { row - caps - 1 } as f32 / caps as f32;
        let (sine, cosine) = (bent * FRAC_PI_2).sin_cos();
        let wide = if bent >= 1.0 { 0.0 } else { cosine };
        let side = if is_lower { -1.0 } else { 1.0 };
        let normal = vector(x * wide, sine * side, z * wide);
        let place = vector(x * wide * radius, side * (half + sine * radius), z * wide * radius);
        let share = cap_share * (1.0 - bent);
        (place, normal, [right_share, if is_lower { 1.0 - share } else { share }])
    });
    mesh
}

/// Builds a ring lying in the XZ plane.
pub fn build_torus_mesh(ring_radius: f32, pipe_radius: f32, ring_segments: usize, pipe_segments: usize) -> DecodedMesh {
    let (ring, pipe) = (ring_radius.max(LEAST), pipe_radius.max(LEAST));
    let (steps, rows) = (pieces(ring_segments, 3), pieces(pipe_segments, 3));
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, steps, rows, |column, row| {
        let (x, z, right_share) = around(column, steps);
        let down_share = row as f32 / rows as f32;
        // Beginning on the inside, and going down first.
        let (sine, cosine) = (down_share * TAU).sin_cos();
        let reach = ring - cosine * pipe;
        let place = vector(x * reach, -sine * pipe, z * reach);
        (
            place,
            vector(-x * cosine, -sine, -z * cosine),
            [right_share, 1.0 - down_share],
        )
    });
    mesh
}

// ----- The rest -----

/// Builds a pyramid with its base on `y = 0` and its tip at `(0, height, 0)`: front, right, back, left, bottom.
pub fn build_pyramid_mesh(width: f32, height: f32, length: f32) -> DecodedMesh {
    let (x, z) = (width.max(LEAST) * 0.5, length.max(LEAST) * 0.5);
    let tip = vector(0.0, height.max(LEAST), 0.0);
    let base = [
        vector(-x, 0.0, z),
        vector(x, 0.0, z),
        vector(x, 0.0, -z),
        vector(-x, 0.0, -z),
    ];
    let mut mesh = DecodedMesh::default();
    for side in 0..4 {
        let (left, right) = (base[side], base[(side + 1) % 4]);
        let normal = vector3_normalize(vector3_cross(vector3_sub(right, left), vector3_sub(tip, left)));
        let start = mesh.positions.len();
        add_corner(&mut mesh, (left, normal, [0.0, 1.0]));
        add_corner(&mut mesh, (right, normal, [1.0, 1.0]));
        add_corner(&mut mesh, (tip, normal, [1.0, 0.0]));
        mesh.element_triangles.push(vec![[start, start + 1, start + 2]]);
    }
    add_sheet(&mut mesh, 1, 1, |column, row| {
        let (right_share, down_share) = (column as f32, row as f32);
        (
            vector((right_share * 2.0 - 1.0) * x, 0.0, (down_share * 2.0 - 1.0) * z),
            DOWN,
            [right_share, 1.0 - down_share],
        )
    });
    mesh
}

/// Builds a large horizontal ground plane on `y = 0` facing `+Y`.
pub fn build_floor_mesh() -> DecodedMesh {
    let mut mesh = DecodedMesh::default();
    add_sheet(&mut mesh, 1, 1, |column, row| {
        let (right_share, down_share) = (column as f32, row as f32);
        let place = vector(
            (right_share * 2.0 - 1.0) * FLOOR_HALF_EXTENT,
            0.0,
            (1.0 - down_share * 2.0) * FLOOR_HALF_EXTENT,
        );
        (place, UP, [right_share, 1.0 - down_share])
    });
    mesh
}
