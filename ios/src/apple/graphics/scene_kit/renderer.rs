//! Software depth-buffered 3D forward triangle, line, and point rasterizer for `SceneKit`.
//!
//! Gathers what a scene shows for `super::chip`, too. Used by `super::scene_view` to render `SCNScene` graphs into Core Graphics `Bitmap`s for
//! `SCNView` presentation and `snapshot`. Delegates fragment lighting and pixel blending to
//! `super::shading`.
//!
//! Uses `super::camera_light`, `super::geometry`, `super::material`, `super::math`, `super::node`,
//! `super::node_hierarchy`, `super::scene_queries`, `super::shading`, and
//! `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: render constants, `RenderOptions`/`ClipVertex`/`DrawItem` types, public
//! `render_scene_to_bitmap`, near-plane clipping, and triangle/line/point rasterizers.

use super::camera_light::{resolve_light, ResolvedLight, LIGHT_TYPE_AMBIENT, LIGHT_TYPE_DIRECTIONAL};
use super::geometry;
use super::material::{resolve_material, ResolvedMaterial, BLEND_ALPHA, BLEND_REPLACE, CULL_BACK, CULL_FRONT};
use super::math::{
    matrix4_invert, matrix4_mirrors, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point,
    matrix4_transform_vector4, matrix4_transpose, vector3_dot, vector3_normalize, vector3_sub, ScnMatrix4, ScnVector3,
    MATRIX4_IDENTITY,
};
use super::node::{node_world_matrix, state_effective_matrix, with_node};
use super::node_hierarchy::walk_subtree;
use super::scene_queries::resolve_camera_matrices;
use super::shading::{blend_pixel, fill_background, shade_fragment, FogSettings, FrameBuffer};
use super::texture::SampledTexture;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple_objects::runtime::Id;

const MAX_RENDER_DIMENSION: usize = 1024;
const CLIP_NEAR_EPSILON: f32 = 1e-5;
const AREA_EPSILON: f32 = 1e-6;

/// Inputs configuring one software 3D render pass.
pub struct RenderOptions {
    pub root_node: Id,
    pub point_of_view: Id,
    pub background_property: Id,
    pub fallback_clear_color: [f32; 4],
    pub auto_default_lighting: bool,
    pub fog: FogSettings,
    pub width: usize,
    pub height: usize,
}

#[derive(Clone, Copy)]
struct ClipVertex {
    clip: [f32; 4],
    world_position: ScnVector3,
    world_normal: ScnVector3,
    texcoord: [f32; 2],
    vertex_color: [f32; 4],
}

/// One node's geometry and how it stands in the world.
pub(super) struct DrawItem {
    pub(super) geometry: Id,
    /// At least one; the parts of the mesh take turns with them.
    pub(super) materials: Vec<ResolvedMaterial>,
    pub(super) world_matrix: ScnMatrix4,
    pub(super) normal_matrix: ScnMatrix4,
    /// Whether the transform turns the mesh inside out, which reverses its winding.
    pub(super) mirrored: bool,
    rendering_order: isize,
    pub(super) opacity: f32,
    camera_distance_sq: f32,
    transparent: bool,
}

/// What a scene shows from where it is seen, in the order it is drawn.
#[derive(Default)]
pub(super) struct SceneItems {
    pub(super) eye: ScnVector3,
    pub(super) view_projection: ScnMatrix4,
    pub(super) lights: Vec<ResolvedLight>,
    pub(super) draws: Vec<DrawItem>,
}

/// Renders the 3D scene described by `options` into an RGBA8 premultiplied `Bitmap`.
pub fn render_scene_to_bitmap(options: &RenderOptions) -> Bitmap {
    let width = options.width.clamp(1, MAX_RENDER_DIMENSION);
    let height = options.height.clamp(1, MAX_RENDER_DIMENSION);
    let mut framebuffer = FrameBuffer::new(width, height, options.fallback_clear_color);
    fill_background(
        &mut framebuffer,
        options.background_property,
        options.fallback_clear_color,
    );

    if options.root_node == 0 {
        return framebuffer.into_bitmap();
    }
    let items = scene_items(options, width, height);
    for item in &items.draws {
        render_draw_item(
            &mut framebuffer,
            item,
            items.eye,
            items.view_projection,
            &items.lights,
            &options.fog,
        );
    }
    framebuffer.into_bitmap()
}

/// Gathers the scene for a picture of `width` by `height` pixels.
pub(super) fn scene_items(options: &RenderOptions, width: usize, height: usize) -> SceneItems {
    let camera = resolve_camera_matrices(options.root_node, options.point_of_view, width as f32, height as f32);
    let (mut lights, mut draws) = gather_scene_items(options.root_node, camera.eye);
    if lights.is_empty() && options.auto_default_lighting {
        append_default_lights(&mut lights, camera.eye);
    }
    draws.sort_by(|first, second| {
        first
            .rendering_order
            .cmp(&second.rendering_order)
            .then_with(|| first.transparent.cmp(&second.transparent))
            .then_with(|| {
                if first.transparent {
                    second.camera_distance_sq.total_cmp(&first.camera_distance_sq)
                } else {
                    first.camera_distance_sq.total_cmp(&second.camera_distance_sq)
                }
            })
    });

    SceneItems {
        eye: camera.eye,
        view_projection: camera.view_projection,
        lights,
        draws,
    }
}

fn gather_scene_items(root_node: Id, eye: ScnVector3) -> (Vec<ResolvedLight>, Vec<DrawItem>) {
    let mut lights = Vec::new();
    let mut draws = Vec::new();
    let start = (
        1.0f64,
        if root_node == 0 {
            MATRIX4_IDENTITY
        } else {
            node_world_matrix(with_node(root_node, |state| state.parent))
        },
    );
    // A hidden node hides its whole subtree, and opacity multiplies down the tree.
    walk_subtree(root_node, start, |_, state, (inherited_opacity, parent_matrix)| {
        let opacity = state.opacity * inherited_opacity;
        if state.hidden || opacity <= 0.001 {
            return None;
        }
        let world_matrix = matrix4_multiply(state_effective_matrix(state), *parent_matrix);
        if state.light != 0 {
            lights.push(resolve_light(state.light, world_matrix));
        }
        if state.geometry != 0 {
            let center = ScnVector3 {
                x: world_matrix.values[12],
                y: world_matrix.values[13],
                z: world_matrix.values[14],
            };
            let delta = vector3_sub(center, eye);
            let materials: Vec<ResolvedMaterial> = match geometry::geometry_material_list(state.geometry) {
                list if list.is_empty() => vec![resolve_material(0)],
                list => list.into_iter().map(resolve_material).collect(),
            };
            let transparent = opacity < 0.999
                || materials.iter().any(|resolved| {
                    let mixes = !matches!(resolved.blend_mode, BLEND_ALPHA | BLEND_REPLACE);
                    let texture = resolved.diffuse_texture.as_ref();
                    resolved.transparency < 0.999
                        || resolved.diffuse_color[3] < 0.999
                        || mixes
                        || texture.is_some_and(SampledTexture::shows_through)
                });
            draws.push(DrawItem {
                geometry: state.geometry,
                materials,
                world_matrix,
                normal_matrix: matrix4_transpose(matrix4_invert(world_matrix)),
                mirrored: matrix4_mirrors(world_matrix),
                rendering_order: state.rendering_order,
                opacity: opacity as f32,
                camera_distance_sq: vector3_dot(delta, delta),
                transparent,
            });
        }
        Some((opacity, world_matrix))
    });
    (lights, draws)
}

fn append_default_lights(lights: &mut Vec<ResolvedLight>, eye: ScnVector3) {
    lights.push(ResolvedLight {
        kind: LIGHT_TYPE_AMBIENT.to_string(),
        color: [0.35, 0.35, 0.38],
        intensity: 1.0,
        position: ScnVector3::default(),
        direction: ScnVector3::default(),
        attenuation_start: 0.0,
        attenuation_end: 0.0,
        attenuation_falloff: 2.0,
        spot_inner_cosine: 1.0,
        spot_outer_cosine: 0.5,
    });
    lights.push(ResolvedLight {
        kind: LIGHT_TYPE_DIRECTIONAL.to_string(),
        color: [0.95, 0.95, 0.92],
        intensity: 1.0,
        position: eye,
        direction: vector3_normalize(ScnVector3 {
            x: -0.4,
            y: -0.7,
            z: -0.6,
        }),
        attenuation_start: 0.0,
        attenuation_end: 0.0,
        attenuation_falloff: 2.0,
        spot_inner_cosine: 1.0,
        spot_outer_cosine: 0.5,
    });
}

fn render_draw_item(
    framebuffer: &mut FrameBuffer,
    item: &DrawItem,
    eye: ScnVector3,
    view_projection: ScnMatrix4,
    lights: &[ResolvedLight],
    fog: &FogSettings,
) {
    let geometry_id = item.geometry;
    let mesh = geometry::decoded_mesh(geometry_id);
    if mesh.positions.is_empty() {
        return;
    }
    let model_view_projection = matrix4_multiply(item.world_matrix, view_projection);
    let mut transformed = Vec::with_capacity(mesh.positions.len());
    for index in 0..mesh.positions.len() {
        let local_position = mesh.positions[index];
        let local_normal = mesh
            .normals
            .get(index)
            .copied()
            .unwrap_or(ScnVector3 { x: 0.0, y: 1.0, z: 0.0 });
        transformed.push(ClipVertex {
            clip: matrix4_transform_vector4(
                model_view_projection,
                [local_position.x, local_position.y, local_position.z, 1.0],
            ),
            world_position: matrix4_transform_point(item.world_matrix, local_position),
            world_normal: vector3_normalize(matrix4_transform_direction(item.normal_matrix, local_normal)),
            texcoord: mesh.texcoords.get(index).copied().unwrap_or([0.0, 0.0]),
            vertex_color: mesh.colors.get(index).copied().unwrap_or([1.0, 1.0, 1.0, 1.0]),
        });
    }
    let element_count = mesh
        .element_triangles
        .len()
        .max(mesh.element_lines.len())
        .max(mesh.element_points.len());
    for element_index in 0..element_count {
        let material = &item.materials[element_index % item.materials.len()];
        if let Some(triangles) = mesh.element_triangles.get(element_index) {
            for &[first_index, second_index, third_index] in triangles {
                rasterize_clipped_triangle(
                    framebuffer,
                    [
                        transformed[first_index],
                        transformed[second_index],
                        transformed[third_index],
                    ],
                    material,
                    item,
                    eye,
                    lights,
                    fog,
                );
            }
        }
        if let Some(lines) = mesh.element_lines.get(element_index) {
            for &[first_index, second_index] in lines {
                draw_line_segment(
                    framebuffer,
                    transformed[first_index],
                    transformed[second_index],
                    material.diffuse_color,
                    item.opacity,
                );
            }
        }
        if let Some(points) = mesh.element_points.get(element_index) {
            for &vertex_index in points {
                draw_point_vertex(
                    framebuffer,
                    transformed[vertex_index],
                    material.diffuse_color,
                    item.opacity,
                );
            }
        }
    }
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
        texcoord: [
            mix(first.texcoord[0], second.texcoord[0]),
            mix(first.texcoord[1], second.texcoord[1]),
        ],
        vertex_color: [
            mix(first.vertex_color[0], second.vertex_color[0]),
            mix(first.vertex_color[1], second.vertex_color[1]),
            mix(first.vertex_color[2], second.vertex_color[2]),
            mix(first.vertex_color[3], second.vertex_color[3]),
        ],
    }
}

fn clip_near_plane(vertices: [ClipVertex; 3]) -> Vec<ClipVertex> {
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

fn rasterize_clipped_triangle(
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
            draw_line_segment(framebuffer, sub[0], sub[1], material.diffuse_color, node_opacity);
            draw_line_segment(framebuffer, sub[1], sub[2], material.diffuse_color, node_opacity);
            draw_line_segment(framebuffer, sub[2], sub[0], material.diffuse_color, node_opacity);
        } else {
            rasterize_triangle(framebuffer, sub, material, item, eye, lights, fog);
        }
    }
}

fn project_to_screen(vertex: ClipVertex, width: f32, height: f32) -> ([f32; 3], f32) {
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

fn edge_function(first: [f32; 3], second: [f32; 3], point_x: f32, point_y: f32) -> f32 {
    (point_x - first[0]) * (second[1] - first[1]) - (point_y - first[1]) * (second[0] - first[0])
}

/// Whether a point is on the inner side of one edge.
///
/// A point exactly on an edge belongs to the triangle that has it as a top or left edge, so that
/// two triangles sharing the edge never both draw it. The edge is measured from the same end for
/// both of them, which keeps rounding from opening a gap.
fn edge_covers(from: [f32; 3], to: [f32; 3], point_x: f32, point_y: f32, clockwise: bool) -> bool {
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
    let inv_area = 1.0 / signed_area;
    let normal_flip = if front_facing { 1.0 } else { -1.0 };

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
            let texcoord = [
                vertices[0].texcoord[0] * weights[0]
                    + vertices[1].texcoord[0] * weights[1]
                    + vertices[2].texcoord[0] * weights[2],
                vertices[0].texcoord[1] * weights[0]
                    + vertices[1].texcoord[1] * weights[1]
                    + vertices[2].texcoord[1] * weights[2],
            ];
            let vertex_color = [0, 1, 2, 3].map(|channel| {
                vertices[0].vertex_color[channel] * weights[0]
                    + vertices[1].vertex_color[channel] * weights[1]
                    + vertices[2].vertex_color[channel] * weights[2]
            });
            let shaded = shade_fragment(
                world_position,
                normal,
                texcoord,
                vertex_color,
                material,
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
            blend_pixel(framebuffer, pixel_index, shaded, material.blend_mode);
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

fn draw_line_segment(framebuffer: &mut FrameBuffer, start: ClipVertex, end: ClipVertex, color: [f32; 4], opacity: f32) {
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

fn draw_point_vertex(framebuffer: &mut FrameBuffer, vertex: ClipVertex, color: [f32; 4], opacity: f32) {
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
