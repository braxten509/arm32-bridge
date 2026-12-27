//! Drawing triangles, lines, and points of 3D scenes on the processor, with a depth for each pixel.
//!
//! Used by `super::renderer`. Uses `super::{camera_light, clipping, geometry_buffers, material, math, shading,
//! surface_pictures, texture}`.
//!
//! Main parts, in order: triangles, first clipped and then filled, lines, and points.

use super::camera_light::ResolvedLight;
use super::clipping::{clip_near_plane, edge_covers, edge_function, project_to_screen, ClipVertex, CLIP_NEAR_EPSILON};
use super::material::{ResolvedMaterial, BLEND_ALPHA, BLEND_CHANNEL_ALPHA, CULL_BACK, CULL_FRONT};
use super::math::{vector3_normalize, ScnVector3};
use super::renderer::DrawItem;
use super::shading::{blend_pixel, blend_pixel_channels, shade_fragment, FogSettings, FrameBuffer};
use super::surface_pictures::{bumped, sides_of, spot_of};

const AREA_EPSILON: f32 = 1e-6;

pub(super) fn rasterize_clipped_triangle(
    framebuffer: &mut FrameBuffer,
    triangle: [ClipVertex; 3],
    material: &ResolvedMaterial,
    item: &DrawItem,
    eye: ScnVector3,
    lights: &[ResolvedLight],
    fog: &FogSettings,
) {
    let node_opacity = item.opacity;
    let clipped = clip_near_plane(triangle);
    if clipped.len() < 3 {
        return;
    }
    for fan in 1..(clipped.len() - 1) {
        let sub = [clipped[0], clipped[fan], clipped[fan + 1]];
        if material.wireframe {
            draw_line_segment(framebuffer, sub[0], sub[1], material.plain_color(), node_opacity);
            draw_line_segment(framebuffer, sub[1], sub[2], material.plain_color(), node_opacity);
            draw_line_segment(framebuffer, sub[2], sub[0], material.plain_color(), node_opacity);
        } else {
            rasterize_triangle(framebuffer, sub, material, item, eye, lights, fog);
        }
    }
}

fn rasterize_triangle(
    framebuffer: &mut FrameBuffer,
    vertices: [ClipVertex; 3],
    material: &ResolvedMaterial,
    item: &DrawItem,
    eye: ScnVector3,
    lights: &[ResolvedLight],
    fog: &FogSettings,
) {
    let node_opacity = item.opacity;
    let width_float = framebuffer.width as f32;
    let height_float = framebuffer.height as f32;
    let (screen_first, inv_w_first) = project_to_screen(vertices[0], width_float, height_float);
    let (screen_second, inv_w_second) = project_to_screen(vertices[1], width_float, height_float);
    let (screen_third, inv_w_third) = project_to_screen(vertices[2], width_float, height_float);

    let signed_area = edge_function(screen_first, screen_second, screen_third[0], screen_third[1]);
    if !signed_area.is_finite() || signed_area.abs() <= AREA_EPSILON {
        return;
    }
    // Counter-clockwise triangles face the camera; with rows counted downwards that is positive.
    let front_facing = (signed_area > 0.0) != item.mirrored;
    if !material.double_sided
        && ((material.cull_mode == CULL_BACK && !front_facing) || (material.cull_mode == CULL_FRONT && front_facing))
    {
        return;
    }
    let min_x = screen_first[0]
        .min(screen_second[0])
        .min(screen_third[0])
        .floor()
        .max(0.0) as usize;
    let max_x = screen_first[0]
        .max(screen_second[0])
        .max(screen_third[0])
        .ceil()
        .min(width_float - 1.0) as usize;
    let min_y = screen_first[1]
        .min(screen_second[1])
        .min(screen_third[1])
        .floor()
        .max(0.0) as usize;
    let max_y = screen_first[1]
        .max(screen_second[1])
        .max(screen_third[1])
        .ceil()
        .min(height_float - 1.0) as usize;
    if min_x > max_x || min_y > max_y {
        return;
    }
    let ways = sides_of(
        material,
        vertices.map(|vertex| vertex.world_position),
        vertices.map(|vertex| vertex.spots),
    );
    let inv_area = 1.0 / signed_area;
    // Seen from behind, only what has two sides faces the other way.
    let normal_flip = if front_facing || !material.double_sided {
        1.0
    } else {
        -1.0
    };

    for row in min_y..=max_y {
        let sample_y = row as f32 + 0.5;
        for column in min_x..=max_x {
            let sample_x = column as f32 + 0.5;
            let sides = [
                (screen_second, screen_third),
                (screen_third, screen_first),
                (screen_first, screen_second),
            ];
            let covered = sides
                .iter()
                .all(|(from, to)| edge_covers(*from, *to, sample_x, sample_y, signed_area > 0.0));
            if !covered {
                continue;
            }
            let weight_first = edge_function(screen_second, screen_third, sample_x, sample_y) * inv_area;
            let weight_second = edge_function(screen_third, screen_first, sample_x, sample_y) * inv_area;
            let weight_third = 1.0 - weight_first - weight_second;
            let depth =
                screen_first[2] * weight_first + screen_second[2] * weight_second + screen_third[2] * weight_third;
            if !(0.0..=1.0).contains(&depth) {
                continue;
            }
            let pixel_index = row * framebuffer.width + column;
            if material.reads_depth && depth > framebuffer.depth[pixel_index] {
                continue;
            }
            let persp_first = weight_first * inv_w_first;
            let persp_second = weight_second * inv_w_second;
            let persp_third = weight_third * inv_w_third;
            let persp_sum = persp_first + persp_second + persp_third;
            if persp_sum <= CLIP_NEAR_EPSILON {
                continue;
            }
            let inv_persp = 1.0 / persp_sum;
            let weights = [
                persp_first * inv_persp,
                persp_second * inv_persp,
                persp_third * inv_persp,
            ];
            let world_position = interpolate_vec3(
                [
                    vertices[0].world_position,
                    vertices[1].world_position,
                    vertices[2].world_position,
                ],
                weights,
            );
            let normal_raw = interpolate_vec3(
                [
                    vertices[0].world_normal,
                    vertices[1].world_normal,
                    vertices[2].world_normal,
                ],
                weights,
            );
            let normal = vector3_normalize(ScnVector3 {
                x: normal_raw.x * normal_flip,
                y: normal_raw.y * normal_flip,
                z: normal_raw.z * normal_flip,
            });
            let spots = [0, 1, 2, 3].map(|part| {
                vertices[0].spots[part] * weights[0]
                    + vertices[1].spots[part] * weights[1]
                    + vertices[2].spots[part] * weights[2]
            });
            let vertex_color = [0, 1, 2, 3].map(|channel| {
                vertices[0].vertex_color[channel] * weights[0]
                    + vertices[1].vertex_color[channel] * weights[1]
                    + vertices[2].vertex_color[channel] * weights[2]
            });
            let shaded = shade_fragment(
                world_position,
                bumped(material, normal, spots, ways),
                spots,
                vertex_color,
                material,
                &spot_of(material, spots),
                node_opacity,
                eye,
                lights,
                fog,
            );
            if shaded[3] <= 0.001 {
                continue;
            }
            if material.writes_depth {
                framebuffer.depth[pixel_index] = depth;
            }
            if material.blend_mode == BLEND_CHANNEL_ALPHA {
                if let Some(channels) = material.surface.solidity_rgb {
                    blend_pixel_channels(framebuffer, pixel_index, shaded, channels);
                } else {
                    blend_pixel(framebuffer, pixel_index, shaded, BLEND_ALPHA);
                }
            } else {
                blend_pixel(framebuffer, pixel_index, shaded, material.blend_mode);
            }
        }
    }
}

fn interpolate_vec3(points: [ScnVector3; 3], weights: [f32; 3]) -> ScnVector3 {
    ScnVector3 {
        x: points[0].x * weights[0] + points[1].x * weights[1] + points[2].x * weights[2],
        y: points[0].y * weights[0] + points[1].y * weights[1] + points[2].y * weights[2],
        z: points[0].z * weights[0] + points[1].z * weights[1] + points[2].z * weights[2],
    }
}

pub(super) fn draw_line_segment(
    framebuffer: &mut FrameBuffer,
    start: ClipVertex,
    end: ClipVertex,
    color: [f32; 4],
    opacity: f32,
) {
    if start.clip[3] <= CLIP_NEAR_EPSILON || end.clip[3] <= CLIP_NEAR_EPSILON {
        return;
    }
    let width = framebuffer.width as f32;
    let height = framebuffer.height as f32;
    let (point_start, _) = project_to_screen(start, width, height);
    let (point_end, _) = project_to_screen(end, width, height);
    let steps = (point_end[0] - point_start[0])
        .abs()
        .max((point_end[1] - point_start[1]).abs())
        .ceil() as usize;
    let count = steps.clamp(1, 2048);
    let shaded = [color[0], color[1], color[2], (color[3] * opacity).clamp(0.0, 1.0)];
    for step in 0..=count {
        let fraction = step as f32 / count as f32;
        let x = (point_start[0] + (point_end[0] - point_start[0]) * fraction).round() as isize;
        let y = (point_start[1] + (point_end[1] - point_start[1]) * fraction).round() as isize;
        let depth = point_start[2] + (point_end[2] - point_start[2]) * fraction;
        if x >= 0
            && y >= 0
            && (x as usize) < framebuffer.width
            && (y as usize) < framebuffer.height
            && (0.0..=1.0).contains(&depth)
        {
            let pixel_index = y as usize * framebuffer.width + x as usize;
            if depth <= framebuffer.depth[pixel_index] {
                framebuffer.depth[pixel_index] = depth;
                blend_pixel(framebuffer, pixel_index, shaded, 0);
            }
        }
    }
}

pub(super) fn draw_point_vertex(framebuffer: &mut FrameBuffer, vertex: ClipVertex, color: [f32; 4], opacity: f32) {
    if vertex.clip[3] <= CLIP_NEAR_EPSILON {
        return;
    }
    let (screen, _) = project_to_screen(vertex, framebuffer.width as f32, framebuffer.height as f32);
    let x = screen[0].round() as isize;
    let y = screen[1].round() as isize;
    if x >= 0
        && y >= 0
        && (x as usize) < framebuffer.width
        && (y as usize) < framebuffer.height
        && (0.0..=1.0).contains(&screen[2])
    {
        let pixel_index = y as usize * framebuffer.width + x as usize;
        if screen[2] <= framebuffer.depth[pixel_index] {
            framebuffer.depth[pixel_index] = screen[2];
            blend_pixel(
                framebuffer,
                pixel_index,
                [color[0], color[1], color[2], (color[3] * opacity).clamp(0.0, 1.0)],
                0,
            );
        }
    }
}
