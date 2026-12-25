//! Corners of triangles on their way to the picture: cut at the near plane, put on the screen, and tested against edges.
//!
//! Used by `super::renderer`, which draws a scene on the processor. Uses `super::math`.
//!
//! Main parts, in order: `ClipVertex`, `clip_near_plane`, `project_to_screen`, and the edge tests.

use super::math::ScnVector3;

pub(super) const CLIP_NEAR_EPSILON: f32 = 1e-5;

/// A corner before it is on the screen.
#[derive(Clone, Copy)]
pub(super) struct ClipVertex {
    pub(super) clip: [f32; 4],
    pub(super) world_position: ScnVector3,
    pub(super) world_normal: ScnVector3,
    /// Its spots in pictures: across and down of the first set, then of the second.
    pub(super) spots: [f32; 4],
    pub(super) vertex_color: [f32; 4],
}

fn lerp_vertex(first: ClipVertex, second: ClipVertex, fraction: f32) -> ClipVertex {
    let mix = |left: f32, right: f32| left + (right - left) * fraction;
    ClipVertex {
        clip: [
            mix(first.clip[0], second.clip[0]),
            mix(first.clip[1], second.clip[1]),
            mix(first.clip[2], second.clip[2]),
            mix(first.clip[3], second.clip[3]),
        ],
        world_position: ScnVector3 {
            x: mix(first.world_position.x, second.world_position.x),
            y: mix(first.world_position.y, second.world_position.y),
            z: mix(first.world_position.z, second.world_position.z),
        },
        world_normal: ScnVector3 {
            x: mix(first.world_normal.x, second.world_normal.x),
            y: mix(first.world_normal.y, second.world_normal.y),
            z: mix(first.world_normal.z, second.world_normal.z),
        },
        spots: [0, 1, 2, 3].map(|part| mix(first.spots[part], second.spots[part])),
        vertex_color: [
            mix(first.vertex_color[0], second.vertex_color[0]),
            mix(first.vertex_color[1], second.vertex_color[1]),
            mix(first.vertex_color[2], second.vertex_color[2]),
            mix(first.vertex_color[3], second.vertex_color[3]),
        ],
    }
}

/// The part of a triangle in front of the near plane: no, three or four corners.
pub(super) fn clip_near_plane(vertices: [ClipVertex; 3]) -> Vec<ClipVertex> {
    let mut output = Vec::with_capacity(4);
    for edge in 0..3 {
        let current = vertices[edge];
        let next = vertices[(edge + 1) % 3];
        let current_dist = current.clip[2] + current.clip[3];
        let next_dist = next.clip[2] + next.clip[3];
        let current_inside = current_dist >= 0.0 && current.clip[3] > CLIP_NEAR_EPSILON;
        let next_inside = next_dist >= 0.0 && next.clip[3] > CLIP_NEAR_EPSILON;
        if current_inside {
            output.push(current);
        }
        if current_inside != next_inside {
            let denom = current_dist - next_dist;
            if denom.abs() > CLIP_NEAR_EPSILON {
                output.push(lerp_vertex(current, next, (current_dist / denom).clamp(0.0, 1.0)));
            }
        }
    }
    output
}

/// Where a corner is in the picture, with its depth, and one over its distance.
pub(super) fn project_to_screen(vertex: ClipVertex, width: f32, height: f32) -> ([f32; 3], f32) {
    let inv_w = 1.0 / vertex.clip[3].max(CLIP_NEAR_EPSILON);
    (
        [
            (vertex.clip[0] * inv_w * 0.5 + 0.5) * width,
            (0.5 - vertex.clip[1] * inv_w * 0.5) * height,
            vertex.clip[2] * inv_w * 0.5 + 0.5,
        ],
        inv_w,
    )
}

/// How far a point is to one side of an edge.
pub(super) fn edge_function(first: [f32; 3], second: [f32; 3], point_x: f32, point_y: f32) -> f32 {
    (point_x - first[0]) * (second[1] - first[1]) - (point_y - first[1]) * (second[0] - first[0])
}

/// Whether a point is on the inner side of one edge.
///
/// A point exactly on an edge belongs to the triangle that has it as a top or left edge, so that
/// two triangles sharing the edge never both draw it. The edge is measured from the same end for
/// both of them, which keeps rounding from opening a gap.
pub(super) fn edge_covers(from: [f32; 3], to: [f32; 3], point_x: f32, point_y: f32, clockwise: bool) -> bool {
    let turned = (from[0], from[1]) > (to[0], to[1]);
    let side = if turned {
        -edge_function(to, from, point_x, point_y)
    } else {
        edge_function(from, to, point_x, point_y)
    };
    let (across, down) = (to[0] - from[0], to[1] - from[1]);
    let (side, across, down) = if clockwise {
        (side, across, down)
    } else {
        (-side, -across, -down)
    };
    side > 0.0 || (side == 0.0 && (down > 0.0 || (down == 0.0 && across < 0.0)))
}
