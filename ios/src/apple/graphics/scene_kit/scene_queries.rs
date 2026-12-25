//! SceneKit camera projection, unprojection, frustum culling, and 3D ray-triangle hit testing.
//!
//! Used by `super::scene_view` and `super::renderer` for `projectPoint:`, `unprojectPoint:`,
//! `isNodeInsideFrustum:withPointOfView:`, and `hitTest:options:`. Resolves the active camera
//! node and view-projection matrix identically to the 3D rasterizer.
//!
//! Uses `super::camera_light`, `super::geometry`, `super::math`, `super::node`,
//! `super::node_hierarchy`, and `super::physics`.
//!
//! Main parts, in order: epsilon constants, `CameraMatrices`, public `resolve_camera_matrices`,
//! `project_world_point`, `unproject_screen_point`, `node_in_frustum`, and `ray_hit_test_scene`,
//! followed by private Möller-Trumbore triangle intersection helpers.

use super::camera_light::camera_projection_matrix;
use super::geometry;
use super::math::{
    matrix4_invert, matrix4_make_translation, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point,
    matrix4_transform_vector4, matrix4_try_invert, vector3_add, vector3_cross, vector3_dot, vector3_length,
    vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3,
};
use super::node::{box_corners, node_local_bounds, node_state_snapshot, node_world_matrix};
use super::node_hierarchy::{collect_subtree_nodes, walk_subtree};
use super::physics::{make_hit_test_result, HitTestState};
use crate::apple_objects::runtime::Id;

const CLIP_EPSILON: f32 = 1e-6;
const RAY_EPSILON: f32 = 1e-6;
const DEFAULT_CAMERA_Z: f32 = 5.0;

/// Active camera world position and combined view-projection matrix.
#[derive(Clone, Copy)]
pub struct CameraMatrices {
    pub eye: ScnVector3,
    pub view_projection: ScnMatrix4,
    /// The camera's own directions in the world.
    pub right: ScnVector3,
    pub up: ScnVector3,
}

/// Resolves the camera node for `(root_node, explicit_point_of_view)` and builds its matrices.
pub fn resolve_camera_matrices(root_node: Id, point_of_view: Id, width: f32, height: f32) -> CameraMatrices {
    let aspect = if height > 0.0 { width / height } else { 1.0 };
    let camera_node = if point_of_view != 0 {
        point_of_view
    } else {
        find_first_camera_node(root_node)
    };
    let (camera_world, camera_object) = if camera_node != 0 {
        (node_world_matrix(camera_node), node_state_snapshot(camera_node).camera)
    } else {
        (matrix4_make_translation(0.0, 0.0, DEFAULT_CAMERA_Z), 0)
    };
    let eye = ScnVector3 {
        x: camera_world.values[12],
        y: camera_world.values[13],
        z: camera_world.values[14],
    };
    let view = matrix4_invert(camera_world);
    let projection = camera_projection_matrix(camera_object, aspect);
    let view_projection = matrix4_multiply(view, projection);
    let direction =
        |x: f32, y: f32| vector3_normalize(matrix4_transform_direction(camera_world, ScnVector3 { x, y, z: 0.0 }));
    CameraMatrices {
        eye,
        view_projection,
        right: direction(1.0, 0.0),
        up: direction(0.0, 1.0),
    }
}

/// Projects a world-space 3D point into viewport coordinates (`x`, `y` top-down, `z` in `0..=1`).
pub fn project_world_point(camera: &CameraMatrices, point: ScnVector3, width: f32, height: f32) -> ScnVector3 {
    let clip = matrix4_transform_vector4(camera.view_projection, [point.x, point.y, point.z, 1.0]);
    if clip[3].abs() <= CLIP_EPSILON {
        return ScnVector3::default();
    }
    let ndc_x = clip[0] / clip[3];
    let ndc_y = clip[1] / clip[3];
    let ndc_z = clip[2] / clip[3];
    ScnVector3 {
        x: (ndc_x * 0.5 + 0.5) * width,
        y: (0.5 - ndc_y * 0.5) * height,
        z: ndc_z * 0.5 + 0.5,
    }
}

/// Unprojects a viewport point (`x`, `y` top-down, `z` in `0..=1`) back into world coordinates.
pub fn unproject_screen_point(camera: &CameraMatrices, screen: ScnVector3, width: f32, height: f32) -> ScnVector3 {
    if width <= CLIP_EPSILON || height <= CLIP_EPSILON {
        return ScnVector3::default();
    }
    let ndc_x = (screen.x / width) * 2.0 - 1.0;
    let ndc_y = 1.0 - (screen.y / height) * 2.0;
    let ndc_z = screen.z * 2.0 - 1.0;
    let inverse = matrix4_invert(camera.view_projection);
    let world = matrix4_transform_vector4(inverse, [ndc_x, ndc_y, ndc_z, 1.0]);
    if world[3].abs() <= CLIP_EPSILON {
        return ScnVector3::default();
    }
    ScnVector3 {
        x: world[0] / world[3],
        y: world[1] / world[3],
        z: world[2] / world[3],
    }
}

/// Reports whether any corner of `node`'s bounding box lies inside the camera's view frustum.
pub fn node_in_frustum(node: Id, camera: &CameraMatrices) -> bool {
    if node == 0 {
        return false;
    }
    let world = node_world_matrix(node);
    let model_view_projection = matrix4_multiply(world, camera.view_projection);
    let points: Vec<ScnVector3> = match node_local_bounds(node) {
        Some(bounds) => box_corners(bounds).to_vec(),
        None => vec![ScnVector3::default()],
    };
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    let mut any_in_front = false;
    for corner in points {
        let clip = matrix4_transform_vector4(model_view_projection, [corner.x, corner.y, corner.z, 1.0]);
        if clip[3] > CLIP_EPSILON {
            any_in_front = true;
            let inv_w = 1.0 / clip[3];
            min_x = min_x.min(clip[0] * inv_w);
            max_x = max_x.max(clip[0] * inv_w);
            min_y = min_y.min(clip[1] * inv_w);
            max_y = max_y.max(clip[1] * inv_w);
            min_z = min_z.min(clip[2] * inv_w);
            max_z = max_z.max(clip[2] * inv_w);
        }
    }
    any_in_front && max_x >= -1.0 && min_x <= 1.0 && max_y >= -1.0 && min_y <= 1.0 && max_z >= -1.0 && min_z <= 1.0
}

/// Performs a 3D ray cast from viewport point `(screen_x, screen_y)` against all visible meshes.
pub fn ray_hit_test_scene(
    root_node: Id,
    camera: &CameraMatrices,
    screen_x: f32,
    screen_y: f32,
    width: f32,
    height: f32,
) -> Vec<Id> {
    if root_node == 0 || width <= CLIP_EPSILON || height <= CLIP_EPSILON {
        return Vec::new();
    }
    let near_world = unproject_screen_point(
        camera,
        ScnVector3 {
            x: screen_x,
            y: screen_y,
            z: 0.0,
        },
        width,
        height,
    );
    let far_world = unproject_screen_point(
        camera,
        ScnVector3 {
            x: screen_x,
            y: screen_y,
            z: 1.0,
        },
        width,
        height,
    );
    segment_hits(root_node, near_world, far_world)
}

/// What the straight line between two points of the scene goes through, nearest first.
pub fn segment_hits(root_node: Id, near_world: ScnVector3, far_world: ScnVector3) -> Vec<Id> {
    let length = vector3_length(vector3_sub(far_world, near_world));
    if length <= RAY_EPSILON {
        return Vec::new();
    }
    let mut hits: Vec<(f32, HitTestState)> = Vec::new();
    let mut visible = Vec::new();
    // A hidden node cannot be hit, and neither can anything below it.
    walk_subtree(root_node, (), |node, state, _| {
        (!state.hidden).then(|| visible.push((node, state.geometry)))
    });
    for (node, geometry_object) in visible {
        if geometry_object == 0 {
            continue;
        }
        let world_matrix = node_world_matrix(node);
        // A node scaled to nothing has no inverse and shows nothing to hit.
        let Some(inverse_world) = matrix4_try_invert(world_matrix) else {
            continue;
        };
        let local_origin = matrix4_transform_point(inverse_world, near_world);
        let local_far = matrix4_transform_point(inverse_world, far_world);
        let local_direction = vector3_normalize(vector3_sub(local_far, local_origin));
        if let Some(bounds) = geometry::geometry_bounds(geometry_object) {
            if !ray_intersects_aabb(local_origin, local_direction, bounds.minimum, bounds.maximum) {
                continue;
            }
        }
        let mesh = geometry::decoded_mesh(geometry_object);
        let mut best_for_node: Option<(f32, HitTestState)> = None;
        for (geometry_index, triangles) in mesh.element_triangles.iter().enumerate() {
            for (face_index, &[first_index, second_index, third_index]) in triangles.iter().enumerate() {
                let first = mesh.positions[first_index];
                let second = mesh.positions[second_index];
                let third = mesh.positions[third_index];
                if let Some((local_distance, bary_second, bary_third)) =
                    ray_triangle_intersect(local_origin, local_direction, first, second, third)
                {
                    let local_point = vector3_add(local_origin, vector3_scale(local_direction, local_distance));
                    let world_point = matrix4_transform_point(world_matrix, local_point);
                    let world_distance = vector3_length(vector3_sub(world_point, near_world));
                    if best_for_node
                        .as_ref()
                        .is_some_and(|(existing, _)| world_distance >= *existing)
                        || world_distance > length
                    {
                        continue;
                    }
                    let local_normal =
                        vector3_normalize(vector3_cross(vector3_sub(second, first), vector3_sub(third, first)));
                    let world_normal = vector3_normalize(matrix4_transform_direction(world_matrix, local_normal));
                    let bary_first = 1.0 - bary_second - bary_third;
                    let uv_first = mesh.texcoords.get(first_index).copied().unwrap_or([0.0, 0.0]);
                    let uv_second = mesh.texcoords.get(second_index).copied().unwrap_or([0.0, 0.0]);
                    let uv_third = mesh.texcoords.get(third_index).copied().unwrap_or([0.0, 0.0]);
                    let texture_coordinates = [
                        uv_first[0] * bary_first + uv_second[0] * bary_second + uv_third[0] * bary_third,
                        uv_first[1] * bary_first + uv_second[1] * bary_second + uv_third[1] * bary_third,
                    ];
                    best_for_node = Some((
                        world_distance,
                        HitTestState {
                            node,
                            geometry_index: geometry_index as isize,
                            face_index: face_index as isize,
                            local_coordinates: local_point,
                            world_coordinates: world_point,
                            local_normal,
                            world_normal,
                            model_transform: world_matrix,
                            texture_coordinates,
                        },
                    ));
                }
            }
        }
        if let Some(hit) = best_for_node {
            hits.push(hit);
        }
    }
    hits.sort_by(|first, second| first.0.total_cmp(&second.0));
    // Each result carries one reference, for the array that will hold it.
    hits.into_iter().map(|(_, state)| make_hit_test_result(state)).collect()
}

pub(super) fn find_first_camera_node(root_node: Id) -> Id {
    for node in collect_subtree_nodes(root_node) {
        if node_state_snapshot(node).camera != 0 {
            return node;
        }
    }
    0
}

fn ray_intersects_aabb(origin: ScnVector3, direction: ScnVector3, minimum: ScnVector3, maximum: ScnVector3) -> bool {
    let mut nearest = 0.0f32;
    let mut farthest = f32::INFINITY;
    let axes = [
        (origin.x, direction.x, minimum.x, maximum.x),
        (origin.y, direction.y, minimum.y, maximum.y),
        (origin.z, direction.z, minimum.z, maximum.z),
    ];
    for (start, slope, low, high) in axes {
        if slope.abs() <= RAY_EPSILON {
            if start < low || start > high {
                return false;
            }
            continue;
        }
        let inv = 1.0 / slope;
        let mut enter = (low - start) * inv;
        let mut exit = (high - start) * inv;
        if enter > exit {
            std::mem::swap(&mut enter, &mut exit);
        }
        nearest = nearest.max(enter);
        farthest = farthest.min(exit);
        if nearest > farthest {
            return false;
        }
    }
    farthest >= 0.0
}

fn ray_triangle_intersect(
    origin: ScnVector3,
    direction: ScnVector3,
    first: ScnVector3,
    second: ScnVector3,
    third: ScnVector3,
) -> Option<(f32, f32, f32)> {
    let edge_one = vector3_sub(second, first);
    let edge_two = vector3_sub(third, first);
    let cross_direction_edge = vector3_cross(direction, edge_two);
    let determinant = vector3_dot(edge_one, cross_direction_edge);
    if determinant.abs() <= RAY_EPSILON {
        return None;
    }
    let inv_determinant = 1.0 / determinant;
    let offset = vector3_sub(origin, first);
    let bary_second = vector3_dot(offset, cross_direction_edge) * inv_determinant;
    if !(0.0..=1.0).contains(&bary_second) {
        return None;
    }
    let cross_offset_edge = vector3_cross(offset, edge_one);
    let bary_third = vector3_dot(direction, cross_offset_edge) * inv_determinant;
    if bary_third < 0.0 || bary_second + bary_third > 1.0 {
        return None;
    }
    let distance = vector3_dot(edge_two, cross_offset_edge) * inv_determinant;
    if distance > RAY_EPSILON {
        Some((distance, bary_second, bary_third))
    } else {
        None
    }
}
