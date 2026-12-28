//! Procedural 3D triangle mesh generators for flat and faceted `SceneKit` primitive geometries.
//!
//! Used by `super::shape_pieces` for `SCNBox`, `SCNPlane`, `SCNPyramid`, and `SCNFloor`, by
//! `super::geometry` and `super::line_hits` for box part grouping, and by `super::round_meshes`
//! for shared sheet/corner helpers.
//!
//! Uses `super::geometry::DecodedMesh` and `super::math`. Corners, normals, and texture
//! coordinates follow Apple's measured SceneKit primitives.
//!
//! Main parts, in order: constants and types, box part helpers, public builders (boxes, planes,
//! pyramids, floors), shared grid/corner helpers, and box chamfer band helper.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::geometry::DecodedMesh;
use super::math::{vector3_cross, vector3_normalize, vector3_sub, ScnVector3};

/// Upper safety cap on segment counts along one axis while allowing large counts like 300.
const MOST_SEGMENTS: usize = 1024;
const BOX_SIDES: usize = 6;
const FLOOR_HALF_EXTENT: f32 = 500.0;
const FLOOR_RENDER_LIMIT: f32 = 1.0e5;
const FLOOR_GRID_STEPS: usize = 10;

pub(super) const UP: ScnVector3 = vector(0.0, 1.0, 0.0);
pub(super) const DOWN: ScnVector3 = vector(0.0, -1.0, 0.0);
const FRONT: ScnVector3 = vector(0.0, 0.0, 1.0);
pub(super) const SHEET_FULL: SheetEnds = SheetEnds {
    skip_second_bottom: false,
    skip_first_top: false,
};

/// Segment counts along each axis and rounded edge of a box.
#[derive(Clone, Copy)]
pub struct BoxSegments {
    pub width: usize,
    pub height: usize,
    pub length: usize,
    pub chamfer: usize,
}

/// Which degenerate cap triangles `add_sheet` omits on the bottom or top row.
#[derive(Clone, Copy)]
pub(super) struct SheetEnds {
    pub skip_second_bottom: bool,
    pub skip_first_top: bool,
}

/// One corner of a mesh: its place, the way out of the shape, and its spot on a picture.
pub(super) type Corner = (ScnVector3, ScnVector3, [f32; 2]);
/// One sample along an axis of a box face: flat offset, outward slope, and texture share.
type AxisSample = (f32, f32, f32);

// ----- Box part grouping helpers -----

/// Returns how many element parts an `SCNBox` exposes for `material_count` materials.
pub fn box_part_count(material_count: usize) -> usize {
    if material_count == 0 {
        BOX_SIDES
    } else {
        material_count.min(BOX_SIDES)
    }
}

/// Merges a six-side box triangle list into `parts` groups in ascending side order (`side % parts`).
pub fn merge_box_parts(sides: &[Vec<[usize; 3]>], parts: usize) -> Vec<Vec<[usize; 3]>> {
    if sides.is_empty() || parts == 0 {
        return Vec::new();
    }
    let mut merged = vec![Vec::new(); parts];
    for (side, triangles) in sides.iter().enumerate() {
        merged[side % parts].extend_from_slice(triangles);
    }
    merged
}

/// Maps a hit `(side, face)` on a six-side box mesh into its merged `(part, face)` for `material_count`.
pub fn map_box_hit(sides: &[Vec<[usize; 3]>], material_count: usize, side: usize, face: usize) -> (usize, usize) {
    let parts = box_part_count(material_count);
    let part = side % parts;
    let earlier: usize = sides
        .iter()
        .enumerate()
        .take(side)
        .filter(|(index, _)| index % parts == part)
        .map(|(_, triangles)| triangles.len())
        .sum();
    (part, earlier + face)
}

// ----- Public shape builders -----

/// Builds a six-side box mesh (front, right, back, left, top, bottom) ready for drawing and part merging.
///
/// Negative or NaN dimensions yield an empty mesh. Non-finite huge dimensions return an empty
/// renderable mesh paired with the raw exposed mesh so drawing, physics, and hits stay finite.
pub fn build_box_mesh(
    width: f32,
    height: f32,
    length: f32,
    chamfer: f32,
    segments: BoxSegments,
) -> (DecodedMesh, Option<DecodedMesh>) {
    if [width, height, length, chamfer]
        .iter()
        .any(|value| value.is_nan() || *value < 0.0)
    {
        return (DecodedMesh::default(), None);
    }
    let [x, y, z] = [width * 0.5, height * 0.5, length * 0.5];
    let round = chamfer.clamp(0.0, x.min(y).min(z));
    let chamfer_steps = if round > 0.0 {
        (segments.chamfer / 2).clamp(1, MOST_SEGMENTS / 4)
    } else {
        0
    };
    let width_steps = pieces(segments.width, 0);
    let height_steps = pieces(segments.height, 0);
    let length_steps = pieces(segments.length, 0);
    let sides = [
        (
            (FRONT, z),
            (vector(1.0, 0.0, 0.0), x, width_steps),
            (UP, y, height_steps),
        ),
        (
            (vector(1.0, 0.0, 0.0), x),
            (vector(0.0, 0.0, -1.0), z, length_steps),
            (UP, y, height_steps),
        ),
        (
            (vector(0.0, 0.0, -1.0), z),
            (vector(-1.0, 0.0, 0.0), x, width_steps),
            (UP, y, height_steps),
        ),
        (
            (vector(-1.0, 0.0, 0.0), x),
            (FRONT, z, length_steps),
            (UP, y, height_steps),
        ),
        (
            (UP, y),
            (vector(1.0, 0.0, 0.0), x, width_steps),
            (vector(0.0, 0.0, -1.0), z, length_steps),
        ),
        (
            (DOWN, y),
            (vector(1.0, 0.0, 0.0), x, width_steps),
            (FRONT, z, length_steps),
        ),
    ];
    let mut mesh = DecodedMesh::default();
    let mut per_side = Vec::with_capacity(sides.len());
    for ((out, depth), (right, wide, across_steps), (up, high, vertical_steps)) in sides {
        let across_bands = box_axis_bands(wide, round, across_steps, chamfer_steps);
        let vertical_bands = box_axis_bands(high, round, vertical_steps, chamfer_steps);
        let stride: usize = vertical_bands.iter().map(Vec::len).sum();
        let mut vertical_spans = Vec::with_capacity(vertical_bands.len());
        let mut offset = 0;
        for band in &vertical_bands {
            vertical_spans.push((offset, band.len() - 1));
            offset += band.len();
        }
        let mut side_triangles = Vec::new();
        for across_band in &across_bands {
            let band_base = mesh.positions.len();
            for &(across, lean, right_share) in across_band {
                for vertical_band in &vertical_bands {
                    for &(above, tilt, up_share) in vertical_band {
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
                        add_corner(&mut mesh, (place, normal, [right_share, 1.0 - up_share]));
                    }
                }
            }
            for column in 0..across_band.len() - 1 {
                let column_base = band_base + column * stride;
                for &(band_offset, band_quads) in &vertical_spans {
                    for row in 0..band_quads {
                        let here = column_base + band_offset + row;
                        let beside = here + stride;
                        side_triangles.push([here, beside + 1, here + 1]);
                        side_triangles.push([here, beside, beside + 1]);
                    }
                }
            }
        }
        per_side.push(side_triangles);
    }
    mesh.element_triangles = per_side;
    if [width, height, length, chamfer].iter().all(|value| value.is_finite()) {
        (mesh, None)
    } else {
        (DecodedMesh::default(), Some(mesh))
    }
}

/// Builds an XY plane facing +Z, subdivided by `width_segments` and `height_segments`, with corners
/// rounded by `corner` in `corner_segments` steps each.
pub fn build_plane_mesh(
    width: f32,
    height: f32,
    corner: f32,
    width_segments: usize,
    height_segments: usize,
    corner_segments: usize,
) -> DecodedMesh {
    if [width, height, corner]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let (half_x, half_y) = (width * 0.5, height * 0.5);
    let round = corner.clamp(0.0, half_x.min(half_y));
    let columns = pieces(width_segments, 1);
    let rows = pieces(height_segments, 1);
    let inner_x = half_x - round;
    let inner_y = half_y - round;
    let mut mesh = DecodedMesh::default();
    let mut triangles = Vec::new();
    let spot_at = |x: f32, y: f32| {
        let right_share = if half_x > 0.0 { x / (half_x * 2.0) + 0.5 } else { 0.5 };
        let down_share = if half_y > 0.0 { 0.5 - y / (half_y * 2.0) } else { 0.5 };
        [right_share, down_share]
    };
    let push_point = |mesh: &mut DecodedMesh, x: f32, y: f32| -> usize {
        let index = mesh.positions.len();
        add_corner(mesh, (vector(x, y, 0.0), FRONT, spot_at(x, y)));
        index
    };
    add_row_major_grid(&mut mesh, &mut triangles, columns, rows, |column, row| {
        let across = column as f32 / columns as f32;
        let above = row as f32 / rows as f32;
        let x = -inner_x + inner_x * 2.0 * across;
        let y = -inner_y + inner_y * 2.0 * above;
        (vector(x, y, 0.0), FRONT, spot_at(x, y))
    });
    if round <= 0.0 {
        mesh.element_triangles.push(triangles);
        return mesh;
    }
    let steps = pieces(corner_segments, 1);
    let arc_points = |mesh: &mut DecodedMesh, center_x: f32, center_y: f32, start_angle: f32| {
        (1..=steps)
            .map(|step| {
                let angle = start_angle + FRAC_PI_2 * step as f32 / steps as f32;
                let (sine, cosine) = angle.sin_cos();
                push_point(mesh, center_x + cosine * round, center_y + sine * round)
            })
            .collect::<Vec<usize>>()
    };
    let edge_points = |mesh: &mut DecodedMesh, start: (f32, f32), end: (f32, f32), count: usize, first_index: usize| {
        let mut indices = Vec::with_capacity(count + 1);
        indices.push(first_index);
        for step in 1..=count {
            let share = step as f32 / count as f32;
            let x = start.0 + (end.0 - start.0) * share;
            let y = start.1 + (end.1 - start.1) * share;
            indices.push(push_point(mesh, x, y));
        }
        indices
    };
    let bottom_left_arc = arc_points(&mut mesh, -inner_x, -inner_y, PI);
    let bottom_edge = edge_points(
        &mut mesh,
        (-inner_x, -half_y),
        (inner_x, -half_y),
        columns,
        bottom_left_arc[steps - 1],
    );
    let bottom_right_arc = arc_points(&mut mesh, inner_x, -inner_y, PI + FRAC_PI_2);
    let right_edge = edge_points(
        &mut mesh,
        (half_x, -inner_y),
        (half_x, inner_y),
        rows,
        bottom_right_arc[steps - 1],
    );
    let top_right_arc = arc_points(&mut mesh, inner_x, inner_y, 0.0);
    let top_edge = edge_points(
        &mut mesh,
        (inner_x, half_y),
        (-inner_x, half_y),
        columns,
        top_right_arc[steps - 1],
    );
    let top_left_arc = arc_points(&mut mesh, -inner_x, inner_y, FRAC_PI_2);
    let left_edge = edge_points(
        &mut mesh,
        (-half_x, inner_y),
        (-half_x, -inner_y),
        rows,
        top_left_arc[steps - 1],
    );
    let stride = columns + 1;
    let inner_bottom_left = 0;
    let inner_bottom_right = columns;
    let inner_top_left = rows * stride;
    let inner_top_right = rows * stride + columns;
    let add_fan = |triangles: &mut Vec<[usize; 3]>, center: usize, mut previous: usize, arc: &[usize]| {
        for &next in arc {
            triangles.push([center, previous, next]);
            previous = next;
        }
    };
    let add_strip = |triangles: &mut Vec<[usize; 3]>, outer: &[usize], inner: &[usize]| {
        for pair in outer.windows(2).zip(inner.windows(2)) {
            let ([outer_first, outer_second], [inner_first, inner_second]) = (pair.0, pair.1) else {
                continue;
            };
            triangles.push([*inner_first, *outer_first, *outer_second]);
            triangles.push([*outer_second, *inner_second, *inner_first]);
        }
    };
    let inner_bottom: Vec<usize> = (0..=columns).collect();
    let inner_right: Vec<usize> = (0..=rows).map(|row| row * stride + columns).collect();
    let inner_top: Vec<usize> = (0..=columns).map(|column| rows * stride + columns - column).collect();
    let inner_left: Vec<usize> = (0..=rows).map(|row| (rows - row) * stride).collect();
    add_fan(&mut triangles, inner_bottom_left, left_edge[rows], &bottom_left_arc);
    add_strip(&mut triangles, &bottom_edge, &inner_bottom);
    add_fan(
        &mut triangles,
        inner_bottom_right,
        bottom_edge[columns],
        &bottom_right_arc,
    );
    add_strip(&mut triangles, &right_edge, &inner_right);
    add_fan(&mut triangles, inner_top_right, right_edge[rows], &top_right_arc);
    add_strip(&mut triangles, &top_edge, &inner_top);
    add_fan(&mut triangles, inner_top_left, top_edge[columns], &top_left_arc);
    add_strip(&mut triangles, &left_edge, &inner_left);
    mesh.element_triangles.push(triangles);
    mesh
}

/// Builds a pyramid with its base on `y = 0` and its tip at `(0, height, 0)`: front, right, back, left, bottom.
pub fn build_pyramid_mesh(
    width: f32,
    height: f32,
    length: f32,
    width_segments: usize,
    height_segments: usize,
    length_segments: usize,
) -> DecodedMesh {
    if [width, height, length]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return DecodedMesh::default();
    }
    let (half_x, half_z) = (width * 0.5, length * 0.5);
    let tip = vector(0.0, height, 0.0);
    let width_steps = pieces(width_segments, 0);
    let height_steps = pieces(height_segments, 0);
    let length_steps = pieces(length_segments, 0);
    let base = [
        vector(-half_x, 0.0, half_z),
        vector(half_x, 0.0, half_z),
        vector(half_x, 0.0, -half_z),
        vector(-half_x, 0.0, -half_z),
    ];
    let side_columns = [width_steps, length_steps, width_steps, length_steps];
    let mut mesh = DecodedMesh::default();
    let slope_ends = SheetEnds {
        skip_second_bottom: false,
        skip_first_top: true,
    };
    for side in 0..4 {
        let (left, right) = (base[side], base[(side + 1) % 4]);
        let normal = vector3_normalize(vector3_cross(vector3_sub(right, left), vector3_sub(tip, left)));
        let columns = side_columns[side];
        add_sheet(&mut mesh, columns, height_steps, slope_ends, |column, row| {
            let across = if columns > 0 {
                column as f32 / columns as f32
            } else {
                0.0
            };
            let above = if height_steps > 0 {
                row as f32 / height_steps as f32
            } else {
                0.0
            };
            let base_x = left.x + (right.x - left.x) * across;
            let base_y = left.y + (right.y - left.y) * across;
            let base_z = left.z + (right.z - left.z) * across;
            let place = vector(
                base_x + (tip.x - base_x) * above,
                base_y + (tip.y - base_y) * above,
                base_z + (tip.z - base_z) * above,
            );
            (place, normal, [across, 1.0 - above])
        });
    }
    let mut bottom_triangles = Vec::new();
    add_row_major_grid(
        &mut mesh,
        &mut bottom_triangles,
        width_steps,
        length_steps,
        |column, row| {
            let across = if width_steps > 0 {
                column as f32 / width_steps as f32
            } else {
                0.0
            };
            let depth = if length_steps > 0 {
                row as f32 / length_steps as f32
            } else {
                0.0
            };
            let place = vector((across * 2.0 - 1.0) * half_x, 0.0, (depth * 2.0 - 1.0) * half_z);
            (place, DOWN, [across, 1.0 - depth])
        },
    );
    mesh.element_triangles.push(bottom_triangles);
    mesh
}

/// Builds the rendered horizontal floor on `y = 0` and Apple's 10x10 XY proxy grid for buffer queries.
pub fn build_floor_meshes(width: f32, length: f32) -> (DecodedMesh, DecodedMesh) {
    let half_x = if width > 0.0 && width.is_finite() {
        width.min(FLOOR_RENDER_LIMIT)
    } else {
        FLOOR_HALF_EXTENT
    };
    let half_z = if length > 0.0 && length.is_finite() {
        length.min(FLOOR_RENDER_LIMIT)
    } else {
        FLOOR_HALF_EXTENT
    };
    let mut rendered = DecodedMesh::default();
    add_sheet(&mut rendered, 1, 1, SHEET_FULL, |column, row| {
        let (right_share, down_share) = (column as f32, row as f32);
        let place = vector(
            (right_share * 2.0 - 1.0) * half_x,
            0.0,
            (1.0 - down_share * 2.0) * half_z,
        );
        (place, UP, [right_share, 1.0 - down_share])
    });
    let mut exposed = DecodedMesh::default();
    let stride = FLOOR_GRID_STEPS + 1;
    for row in 0..=FLOOR_GRID_STEPS {
        let share_y = row as f32 / FLOOR_GRID_STEPS as f32;
        let y = 1.0 - share_y * 2.0;
        for column in 0..=FLOOR_GRID_STEPS {
            let share_x = column as f32 / FLOOR_GRID_STEPS as f32;
            let x = -1.0 + share_x * 2.0;
            add_corner(&mut exposed, (vector(x, y, 0.0), FRONT, [share_x, 1.0 - share_y]));
        }
    }
    let mut triangles = Vec::with_capacity(FLOOR_GRID_STEPS * FLOOR_GRID_STEPS * 2);
    for row in 0..FLOOR_GRID_STEPS {
        for column in 0..FLOOR_GRID_STEPS {
            let top_left = row * stride + column;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride;
            let bottom_right = bottom_left + 1;
            triangles.push([top_left, top_right, bottom_right]);
            triangles.push([top_left, bottom_right, bottom_left]);
        }
    }
    exposed.element_triangles.push(triangles);
    (rendered, exposed)
}

// ----- Shared crate-internal helpers -----

pub(super) const fn vector(x: f32, y: f32, z: f32) -> ScnVector3 {
    ScnVector3 { x, y, z }
}

pub(super) fn add_corner(mesh: &mut DecodedMesh, (place, normal, spot): Corner) {
    mesh.positions.push(place);
    mesh.normals.push(normal);
    mesh.texcoords.push(spot);
}

/// Adds a bent sheet as an element of its own: columns from left to right, rows from bottom up.
pub(super) fn add_sheet(
    mesh: &mut DecodedMesh,
    columns: usize,
    rows: usize,
    ends: SheetEnds,
    corner: impl Fn(usize, usize) -> Corner,
) {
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
            if ends.skip_second_bottom && row == 0 {
                triangles.push([here, beside + 1, here + 1]);
            } else if ends.skip_first_top && row == rows - 1 {
                triangles.push([here, beside, beside + 1]);
            } else {
                triangles.push([here, beside + 1, here + 1]);
                triangles.push([here, beside, beside + 1]);
            }
        }
    }
    mesh.element_triangles.push(triangles);
}

pub(super) fn pieces(count: usize, least: usize) -> usize {
    count.clamp(least, MOST_SEGMENTS)
}

// ----- Private helpers -----

/// Adds a row-major grid (rows outer, columns inner) and appends two CCW triangles per quad.
fn add_row_major_grid(
    mesh: &mut DecodedMesh,
    triangles: &mut Vec<[usize; 3]>,
    columns: usize,
    rows: usize,
    corner: impl Fn(usize, usize) -> Corner,
) {
    let base = mesh.positions.len();
    for row in 0..=rows {
        for column in 0..=columns {
            add_corner(mesh, corner(column, row));
        }
    }
    let stride = columns + 1;
    for row in 0..rows {
        for column in 0..columns {
            let bottom_left = base + row * stride + column;
            let bottom_right = bottom_left + 1;
            let top_left = bottom_left + stride;
            let top_right = top_left + 1;
            triangles.push([bottom_left, bottom_right, top_right]);
            triangles.push([bottom_left, top_right, top_left]);
        }
    }
}

/// Returns the center band, plus negative and positive chamfer bands when `chamfer_steps > 0`.
fn box_axis_bands(reach: f32, round: f32, center_steps: usize, chamfer_steps: usize) -> Vec<Vec<AxisSample>> {
    let flat = reach - round;
    let edge_share = if reach > 0.0 && reach.is_finite() {
        round / (reach * 2.0)
    } else {
        0.0
    };
    let center: Vec<AxisSample> = (0..=center_steps)
        .map(|step| {
            let share = if center_steps > 0 {
                step as f32 / center_steps as f32
            } else {
                0.0
            };
            let coord = -flat + flat * 2.0 * share;
            let texture = edge_share + (1.0 - edge_share * 2.0) * share;
            (coord, 0.0, texture)
        })
        .collect();
    if chamfer_steps == 0 {
        return vec![center];
    }
    let lower: Vec<AxisSample> = (0..=chamfer_steps)
        .map(|step| {
            let bent = 1.0 - step as f32 / chamfer_steps as f32;
            (-flat, -(bent * FRAC_PI_4).tan(), edge_share * (1.0 - bent))
        })
        .collect();
    let upper: Vec<AxisSample> = (0..=chamfer_steps)
        .map(|step| {
            let bent = step as f32 / chamfer_steps as f32;
            (flat, (bent * FRAC_PI_4).tan(), 1.0 - edge_share * (1.0 - bent))
        })
        .collect();
    vec![center, lower, upper]
}
