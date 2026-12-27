//! The geometry of the primitive shapes and subdivision.
//!
//! Used by `super` (`mesh_makers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn generate_box(extent: [f32; 3], segments: [u32; 3], inward: bool) -> BuiltGeometry {
    let half = [extent[0] * 0.5, extent[1] * 0.5, extent[2] * 0.5];
    let seg_x = segments[0].max(1) as usize;
    let seg_y = segments[1].max(1) as usize;
    let seg_z = segments[2].max(1) as usize;
    let mut geometry = BuiltGeometry {
        positions: Vec::new(),
        normals: Vec::new(),
        texcoords: Vec::new(),
        indices: Vec::new(),
    };
    let faces = [
        (
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            half[2],
            half[0],
            half[1],
            seg_x,
            seg_y,
        ),
        (
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            half[2],
            half[0],
            half[1],
            seg_x,
            seg_y,
        ),
        (
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            half[0],
            half[2],
            half[1],
            seg_z,
            seg_y,
        ),
        (
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            half[0],
            half[2],
            half[1],
            seg_z,
            seg_y,
        ),
        (
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            half[1],
            half[0],
            half[2],
            seg_x,
            seg_z,
        ),
        (
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            half[1],
            half[0],
            half[2],
            seg_x,
            seg_z,
        ),
    ];
    for (normal, right, up, depth, width_half, height_half, cols, rows) in faces {
        let base = geometry.positions.len() as u32;
        for row in 0..=rows {
            let share_down = row as f32 / rows as f32;
            let position_down = (share_down - 0.5) * 2.0 * height_half;
            for col in 0..=cols {
                let share_across = col as f32 / cols as f32;
                let position_across = (share_across - 0.5) * 2.0 * width_half;
                geometry.positions.push([
                    normal[0] * depth + right[0] * position_across + up[0] * position_down,
                    normal[1] * depth + right[1] * position_across + up[1] * position_down,
                    normal[2] * depth + right[2] * position_across + up[2] * position_down,
                ]);
                geometry.normals.push(normal);
                geometry.texcoords.push([share_across, 1.0 - share_down]);
            }
        }
        let stride = (cols + 1) as u32;
        for row in 0..rows as u32 {
            for col in 0..cols as u32 {
                let first = base + row * stride + col;
                let second = first + 1;
                let third = first + stride;
                let fourth = third + 1;
                geometry
                    .indices
                    .extend_from_slice(&[first, second, fourth, first, fourth, third]);
            }
        }
    }
    geometry.flip_if_inward(inward);
    geometry
}

pub(super) fn generate_plane(width: f32, depth: f32, seg_x: u32, seg_z: u32) -> BuiltGeometry {
    let cols = seg_x.max(1) as usize;
    let rows = seg_z.max(1) as usize;
    let mut geometry = BuiltGeometry {
        positions: Vec::with_capacity((cols + 1) * (rows + 1)),
        normals: Vec::with_capacity((cols + 1) * (rows + 1)),
        texcoords: Vec::with_capacity((cols + 1) * (rows + 1)),
        indices: Vec::with_capacity(cols * rows * 6),
    };
    for row in 0..=rows {
        let share_down = row as f32 / rows as f32;
        let z = (share_down - 0.5) * depth;
        for col in 0..=cols {
            let share_across = col as f32 / cols as f32;
            let x = (share_across - 0.5) * width;
            geometry.positions.push([x, 0.0, z]);
            geometry.normals.push([0.0, 1.0, 0.0]);
            geometry.texcoords.push([share_across, share_down]);
        }
    }
    let stride = (cols + 1) as u32;
    for row in 0..rows as u32 {
        for col in 0..cols as u32 {
            let first = row * stride + col;
            let second = first + 1;
            let third = first + stride;
            let fourth = third + 1;
            geometry
                .indices
                .extend_from_slice(&[first, third, fourth, first, fourth, second]);
        }
    }
    geometry
}

pub(super) fn generate_ellipsoid(
    radii: [f32; 3],
    radial_segments: usize,
    vertical_segments: usize,
    hemisphere: bool,
    cap: bool,
    inward: bool,
) -> BuiltGeometry {
    let cols = radial_segments.max(3);
    let rows = vertical_segments.max(2);
    let max_theta = if hemisphere { PI * 0.5 } else { PI };
    let mut geometry = BuiltGeometry {
        positions: Vec::new(),
        normals: Vec::new(),
        texcoords: Vec::new(),
        indices: Vec::new(),
    };
    for row in 0..=rows {
        let share_down = row as f32 / rows as f32;
        let theta = share_down * max_theta;
        let (sin_theta, cos_theta) = theta.sin_cos();
        for col in 0..=cols {
            let share_across = col as f32 / cols as f32;
            let phi = share_across * 2.0 * PI;
            let (sin_phi, cos_phi) = phi.sin_cos();
            let unit_x = sin_theta * cos_phi;
            let unit_y = cos_theta;
            let unit_z = sin_theta * sin_phi;
            geometry
                .positions
                .push([unit_x * radii[0], unit_y * radii[1], unit_z * radii[2]]);
            let nx = unit_x / radii[0].max(1e-5);
            let ny = unit_y / radii[1].max(1e-5);
            let nz = unit_z / radii[2].max(1e-5);
            let length = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
            geometry.normals.push([nx / length, ny / length, nz / length]);
            geometry.texcoords.push([share_across, share_down]);
        }
    }
    let stride = (cols + 1) as u32;
    for row in 0..rows as u32 {
        for col in 0..cols as u32 {
            let first = row * stride + col;
            let second = first + 1;
            let third = first + stride;
            let fourth = third + 1;
            geometry
                .indices
                .extend_from_slice(&[first, second, fourth, first, fourth, third]);
        }
    }
    if hemisphere && cap {
        append_disk_cap(&mut geometry, [radii[0], radii[2]], 0.0, cols, false);
    }
    geometry.flip_if_inward(inward);
    geometry
}

pub(super) fn append_disk_cap(geometry: &mut BuiltGeometry, radii: [f32; 2], y: f32, cols: usize, top: bool) {
    let center_index = geometry.positions.len() as u32;
    let normal = if top { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] };
    geometry.positions.push([0.0, y, 0.0]);
    geometry.normals.push(normal);
    geometry.texcoords.push([0.5, 0.5]);
    for col in 0..=cols {
        let phi = (col as f32 / cols as f32) * 2.0 * PI;
        let (sin_phi, cos_phi) = phi.sin_cos();
        geometry.positions.push([cos_phi * radii[0], y, sin_phi * radii[1]]);
        geometry.normals.push(normal);
        geometry.texcoords.push([cos_phi * 0.5 + 0.5, sin_phi * 0.5 + 0.5]);
    }
    for col in 0..cols as u32 {
        let rim0 = center_index + 1 + col;
        let rim1 = rim0 + 1;
        if top {
            geometry.indices.extend_from_slice(&[center_index, rim1, rim0]);
        } else {
            geometry.indices.extend_from_slice(&[center_index, rim0, rim1]);
        }
    }
}

pub(super) fn generate_tapered_cylinder(
    height: f32,
    top_radii: [f32; 2],
    bottom_radii: [f32; 2],
    radial_segments: usize,
    vertical_segments: usize,
    top_cap: bool,
    bottom_cap: bool,
    inward: bool,
) -> BuiltGeometry {
    let cols = radial_segments.max(3);
    let rows = vertical_segments.max(1);
    let half_height = height * 0.5;
    let mut geometry = BuiltGeometry {
        positions: Vec::new(),
        normals: Vec::new(),
        texcoords: Vec::new(),
        indices: Vec::new(),
    };
    for row in 0..=rows {
        let share_down = row as f32 / rows as f32;
        let y = half_height - share_down * height;
        let radius_x = top_radii[0] + (bottom_radii[0] - top_radii[0]) * share_down;
        let radius_z = top_radii[1] + (bottom_radii[1] - top_radii[1]) * share_down;
        for col in 0..=cols {
            let share_across = col as f32 / cols as f32;
            let phi = share_across * 2.0 * PI;
            let (sin_phi, cos_phi) = phi.sin_cos();
            geometry.positions.push([cos_phi * radius_x, y, sin_phi * radius_z]);
            let slope_y = (bottom_radii[0] - top_radii[0]) / height.max(1e-5);
            let length = (1.0 + slope_y * slope_y).sqrt();
            geometry
                .normals
                .push([cos_phi / length, slope_y / length, sin_phi / length]);
            geometry.texcoords.push([share_across, share_down]);
        }
    }
    let stride = (cols + 1) as u32;
    for row in 0..rows as u32 {
        for col in 0..cols as u32 {
            let first = row * stride + col;
            let second = first + 1;
            let third = first + stride;
            let fourth = third + 1;
            geometry
                .indices
                .extend_from_slice(&[first, second, fourth, first, fourth, third]);
        }
    }
    if top_cap && (top_radii[0] > 0.0 || top_radii[1] > 0.0) {
        append_disk_cap(&mut geometry, top_radii, half_height, cols, true);
    }
    if bottom_cap && (bottom_radii[0] > 0.0 || bottom_radii[1] > 0.0) {
        append_disk_cap(&mut geometry, bottom_radii, -half_height, cols, false);
    }
    geometry.flip_if_inward(inward);
    geometry
}

pub(super) fn generate_capsule(
    height: f32,
    radii: [f32; 2],
    radial_segments: usize,
    vertical_segments: usize,
    hemisphere_segments: usize,
    inward: bool,
) -> BuiltGeometry {
    let cols = radial_segments.max(3);
    let hemi = hemisphere_segments.max(2);
    let body = vertical_segments.max(1);
    let cap_radius = radii[0].max(radii[1]).max(1e-4);
    let cylinder_height = (height - 2.0 * cap_radius).max(0.0);
    let half_cylinder = cylinder_height * 0.5;
    let total_rows = hemi + body + hemi;
    let mut geometry = BuiltGeometry {
        positions: Vec::new(),
        normals: Vec::new(),
        texcoords: Vec::new(),
        indices: Vec::new(),
    };
    for row in 0..=total_rows {
        let (y, ring_scale, normal_y, normal_radial) = if row <= hemi {
            let theta = (row as f32 / hemi as f32) * (PI * 0.5);
            let (sin_theta, cos_theta) = theta.sin_cos();
            (half_cylinder + cos_theta * cap_radius, sin_theta, cos_theta, sin_theta)
        } else if row <= hemi + body {
            let frac = (row - hemi) as f32 / body as f32;
            (half_cylinder - frac * cylinder_height, 1.0, 0.0, 1.0)
        } else {
            let theta = ((row - hemi - body) as f32 / hemi as f32) * (PI * 0.5);
            let (sin_theta, cos_theta) = theta.sin_cos();
            (
                -half_cylinder - sin_theta * cap_radius,
                cos_theta,
                -sin_theta,
                cos_theta,
            )
        };
        let share_down = row as f32 / total_rows as f32;
        for col in 0..=cols {
            let share_across = col as f32 / cols as f32;
            let phi = share_across * 2.0 * PI;
            let (sin_phi, cos_phi) = phi.sin_cos();
            geometry
                .positions
                .push([cos_phi * radii[0] * ring_scale, y, sin_phi * radii[1] * ring_scale]);
            geometry
                .normals
                .push([cos_phi * normal_radial, normal_y, sin_phi * normal_radial]);
            geometry.texcoords.push([share_across, share_down]);
        }
    }
    let stride = (cols + 1) as u32;
    for row in 0..total_rows as u32 {
        for col in 0..cols as u32 {
            let first = row * stride + col;
            let second = first + 1;
            let third = first + stride;
            let fourth = third + 1;
            geometry
                .indices
                .extend_from_slice(&[first, second, fourth, first, fourth, third]);
        }
    }
    geometry.flip_if_inward(inward);
    geometry
}

pub(super) fn generate_icosahedron(radii: [f32; 3], inward: bool) -> BuiltGeometry {
    let golden = (1.0 + 5.0f32.sqrt()) * 0.5;
    let raw_vertices = [
        [-1.0, golden, 0.0],
        [1.0, golden, 0.0],
        [-1.0, -golden, 0.0],
        [1.0, -golden, 0.0],
        [0.0, -1.0, golden],
        [0.0, 1.0, golden],
        [0.0, -1.0, -golden],
        [0.0, 1.0, -golden],
        [golden, 0.0, -1.0],
        [golden, 0.0, 1.0],
        [-golden, 0.0, -1.0],
        [-golden, 0.0, 1.0],
    ];
    let faces: [[u32; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut positions = Vec::with_capacity(12);
    let mut normals = Vec::with_capacity(12);
    let mut texcoords = Vec::with_capacity(12);
    for point in raw_vertices {
        let length = (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt();
        let unit = [point[0] / length, point[1] / length, point[2] / length];
        positions.push([unit[0] * radii[0], unit[1] * radii[1], unit[2] * radii[2]]);
        normals.push(unit);
        let coordinate_across = 0.5 + unit[2].atan2(unit[0]) / (2.0 * PI);
        let coordinate_down = 0.5 - unit[1].asin() / PI;
        texcoords.push([coordinate_across, coordinate_down]);
    }
    let indices: Vec<u32> = faces.into_iter().flatten().collect();
    let mut geometry = BuiltGeometry {
        positions,
        normals,
        texcoords,
        indices,
    };
    geometry.flip_if_inward(inward);
    geometry
}

pub(super) fn subdivide_mesh(source: Id, submesh_index: usize, levels: usize) -> BuiltGeometry {
    let mut positions = read_mesh_positions(source);
    let mut normals: Vec<[f32; 3]> = read_mesh_attribute_vec4(source, "normal")
        .into_iter()
        .map(|quad| [quad[0], quad[1], quad[2]])
        .collect();
    let mut texcoords: Vec<[f32; 2]> = read_mesh_attribute_vec4(source, "textureCoordinate")
        .into_iter()
        .map(|quad| [quad[0], quad[1]])
        .collect();
    if normals.len() < positions.len() {
        normals.resize(positions.len(), [0.0, 1.0, 0.0]);
    }
    if texcoords.len() < positions.len() {
        texcoords.resize(positions.len(), [0.0, 0.0]);
    }
    let submeshes = collections::array_items(runtime::send(source, "submeshes", &[]));
    let mut triangles = submeshes
        .get(submesh_index)
        .map(|&submesh| read_submesh_triangles(submesh))
        .unwrap_or_default();
    for _ in 0..levels.min(5) {
        let mut midpoints: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next_triangles = Vec::with_capacity(triangles.len() * 4);
        let mut midpoint = |first: u32, second: u32| -> u32 {
            let key = if first < second {
                (first, second)
            } else {
                (second, first)
            };
            if let Some(&existing) = midpoints.get(&key) {
                return existing;
            }
            let corner0 = positions[first as usize];
            let corner1 = positions[second as usize];
            let norm0 = normals[first as usize];
            let norm1 = normals[second as usize];
            let uv0 = texcoords[first as usize];
            let uv1 = texcoords[second as usize];
            let created = positions.len() as u32;
            positions.push([
                (corner0[0] + corner1[0]) * 0.5,
                (corner0[1] + corner1[1]) * 0.5,
                (corner0[2] + corner1[2]) * 0.5,
            ]);
            let mid_normal = [norm0[0] + norm1[0], norm0[1] + norm1[1], norm0[2] + norm1[2]];
            let length =
                (mid_normal[0] * mid_normal[0] + mid_normal[1] * mid_normal[1] + mid_normal[2] * mid_normal[2])
                    .sqrt()
                    .max(1e-6);
            normals.push([mid_normal[0] / length, mid_normal[1] / length, mid_normal[2] / length]);
            texcoords.push([(uv0[0] + uv1[0]) * 0.5, (uv0[1] + uv1[1]) * 0.5]);
            midpoints.insert(key, created);
            created
        };
        for [first, second, third] in triangles {
            let mid01 = midpoint(first, second);
            let mid12 = midpoint(second, third);
            let mid20 = midpoint(third, first);
            next_triangles.push([first, mid01, mid20]);
            next_triangles.push([mid01, second, mid12]);
            next_triangles.push([mid20, mid12, third]);
            next_triangles.push([mid01, mid12, mid20]);
        }
        triangles = next_triangles;
    }
    BuiltGeometry {
        positions,
        normals,
        texcoords,
        indices: triangles.into_iter().flatten().collect(),
    }
}

// ----- Objective-C factory and initializer handlers -----
