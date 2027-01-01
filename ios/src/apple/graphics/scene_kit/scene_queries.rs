//! SceneKit camera projection, unprojection, and what the camera can see.
//!
//! Used by `super::scene_view` and `super::renderer` for `projectPoint:`, `unprojectPoint:`,
//! and `isNodeInsideFrustum:withPointOfView:`, and by `super::line_hits`. Resolves the active camera
//! node and view-projection matrix identically to the 3D rasterizer.
//!
//! Uses `super::camera_light`, `super::math`, `super::node`, and `super::node_hierarchy`.
//!
//! Main parts, in order: epsilon constants, `CameraMatrices`, public `resolve_camera_matrices`,
//! `project_world_point`, `unproject_screen_point`, `node_in_frustum`, and `find_first_camera_node`.

use super::camera_light::camera_projection_matrix;
use super::math::{
    matrix4_invert, matrix4_make_translation, matrix4_multiply, matrix4_transform_direction, matrix4_transform_vector4,
    vector3_normalize, ScnMatrix4, ScnVector3,
};
use super::node::{box_corners, node_local_bounds, node_state_snapshot, node_world_matrix};
use super::node_hierarchy::collect_subtree_nodes;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

const CLIP_EPSILON: f32 = 1e-6;
const DEFAULT_CAMERA_Z: f32 = 5.0;

/// Active camera world position and combined view-projection matrix.
#[derive(Clone, Copy)]
pub struct CameraMatrices {
    pub eye: ScnVector3,
    pub view: ScnMatrix4,
    pub projection: ScnMatrix4,
    pub view_projection: ScnMatrix4,
    /// The camera's own directions in the world.
    pub right: ScnVector3,
    pub up: ScnVector3,
    /// The kinds of nodes it sees.
    pub categories: usize,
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
        view,
        projection,
        view_projection,
        right: direction(1.0, 0.0),
        up: direction(0.0, 1.0),
        categories: property_get(camera_object, "categoryBitMask").unwrap_or(u64::MAX) as usize,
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

pub(super) fn find_first_camera_node(root_node: Id) -> Id {
    for node in collect_subtree_nodes(root_node) {
        if node_state_snapshot(node).camera != 0 {
            return node;
        }
    }
    0
}
