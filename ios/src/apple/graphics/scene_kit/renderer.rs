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
//! `render_scene_to_bitmap`, and triangle/line/point rasterizers.

use std::sync::Arc;

use super::bending::mesh_now;
use super::camera_light::{
    resolve_light, ResolvedLight, LIGHT_SURROUNDINGS, LIGHT_TYPE_AMBIENT, LIGHT_TYPE_DIRECTIONAL,
};
use super::clipping::{clip_near_plane, edge_covers, edge_function, project_to_screen, ClipVertex, CLIP_NEAR_EPSILON};
use super::geometry;
use super::geometry_buffers::DecodedMesh;
use super::material::{
    resolve_material, ResolvedMaterial, BLEND_ALPHA, BLEND_REPLACE, CULL_BACK, CULL_FRONT,
    LIGHTING_MODEL_PHYSICALLY_BASED,
};
use super::math::{
    matrix4_invert, matrix4_mirrors, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point,
    matrix4_transform_vector4, matrix4_transpose, vector3_dot, vector3_normalize, vector3_sub, ScnMatrix4, ScnVector3,
    MATRIX4_IDENTITY,
};
use super::mirrors::mirror_of;
use super::node::{node_world_matrix, state_effective_matrix, with_node};
use super::node_hierarchy::walk_subtree;
use super::particle_squares::{Cloud, View};
use super::particles::clouds;
use super::scene_queries::resolve_camera_matrices;
use super::shading::{blend_pixel, fill_background, shade_fragment, FogSettings, FrameBuffer};
use super::skies::{sky_around, surrounding_light, Sky};
use super::surface_pictures::{bumped, sides_of, spot_of, SurfacePicture};
use super::texture::SampledTexture;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple_objects::runtime::Id;

const MAX_RENDER_DIMENSION: usize = 1024;
const AREA_EPSILON: f32 = 1e-6;

/// Inputs configuring one software 3D render pass.
pub struct RenderOptions {
    pub root_node: Id,
    pub point_of_view: Id,
    pub background_property: Id,
    /// The scene's `lightingEnvironment`.
    pub surroundings: Id,
    pub fallback_clear_color: [f32; 4],
    pub auto_default_lighting: bool,
    pub fog: FogSettings,
    pub width: usize,
    pub height: usize,
}

/// One node's geometry and how it stands in the world.
pub(super) struct DrawItem {
    pub(super) mesh: Arc<DecodedMesh>,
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
    /// Whether it lies behind everything and is neither lit nor in the fog.
    pub(super) is_sky: bool,
    pub(super) casts_shadow: bool,
}

/// What a scene shows from where it is seen, in the order it is drawn.
#[derive(Default)]
pub(super) struct SceneItems {
    pub(super) eye: ScnVector3,
    pub(super) view_projection: ScnMatrix4,
    pub(super) lights: Vec<ResolvedLight>,
    pub(super) draws: Vec<DrawItem>,
    /// The sky, and what turns the world into what is seen of it.
    pub(super) sky: Option<(DrawItem, ScnMatrix4)>,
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
    let no_fog = FogSettings::default();
    let sky = items.sky.iter().map(|(item, to_target)| (item, *to_target, &no_fog));
    let others = items
        .draws
        .iter()
        .map(|item| (item, items.view_projection, &options.fog));
    for (item, view_projection, fog) in sky.chain(others) {
        render_draw_item(&mut framebuffer, item, items.eye, view_projection, &items.lights, fog);
    }
    framebuffer.into_bitmap()
}

/// Gathers the scene for a picture of `width` by `height` pixels.
pub(super) fn scene_items(options: &RenderOptions, width: usize, height: usize) -> SceneItems {
    let camera = resolve_camera_matrices(options.root_node, options.point_of_view, width as f32, height as f32);
    let (mut lights, mut draws) = gather_scene_items(options.root_node, camera.eye);
    let view = View {
        eye: camera.eye,
        right: camera.right,
        up: camera.up,
    };
    draws.extend(
        clouds(options.root_node, view)
            .into_iter()
            .map(|cloud| item_of(cloud, camera.eye)),
    );
    if lights.is_empty() && options.auto_default_lighting {
        append_default_lights(&mut lights, camera.eye);
    }
    let takes_surroundings = |item: &DrawItem| {
        let mut materials = item.materials.iter();
        materials.any(|material| material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED)
    };
    if draws.iter().any(takes_surroundings) {
        // First, since the chip leaves out the last ones of very many.
        lights.splice(0..0, surrounding_light(options.surroundings).map(light_all_around));
        let around = mirror_of(options.surroundings, 0);
        let materials = draws.iter_mut().flat_map(|item| item.materials.iter_mut());
        for material in materials.filter(|material| material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED) {
            material.surface.mirror = around.clone();
        }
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
        sky: sky_around(options.background_property, camera.view_projection).map(sky_item),
    }
}

fn sky_item(sky: Sky) -> (DrawItem, ScnMatrix4) {
    let item = DrawItem {
        mesh: sky.mesh,
        materials: sky.materials,
        world_matrix: MATRIX4_IDENTITY,
        normal_matrix: MATRIX4_IDENTITY,
        mirrored: false,
        rendering_order: 0,
        opacity: 1.0,
        camera_distance_sq: 0.0,
        transparent: false,
        is_sky: true,
        casts_shadow: false,
    };
    (item, sky.view_projection)
}

fn light_all_around(color: [f32; 3]) -> ResolvedLight {
    ResolvedLight {
        kind: LIGHT_SURROUNDINGS.to_string(),
        color,
        intensity: 1.0,
        position: ScnVector3::default(),
        direction: ScnVector3::default(),
        attenuation_start: 0.0,
        attenuation_end: 0.0,
        attenuation_falloff: 2.0,
        spot_inner_cosine: 1.0,
        spot_outer_cosine: 0.5,
        shadow: None,
    }
}

fn item_of(cloud: Cloud, eye: ScnVector3) -> DrawItem {
    let away = vector3_sub(cloud.middle, eye);
    DrawItem {
        mesh: cloud.mesh,
        materials: vec![cloud.material],
        world_matrix: MATRIX4_IDENTITY,
        normal_matrix: MATRIX4_IDENTITY,
        mirrored: false,
        rendering_order: 0,
        opacity: cloud.opacity,
        camera_distance_sq: vector3_dot(away, away),
        transparent: true,
        is_sky: false,
        casts_shadow: false,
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
    walk_subtree(root_node, start, |node, state, (inherited_opacity, parent_matrix)| {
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
                        || resolved.surface.pictures.iter().any(SurfacePicture::shows_through)
                        || texture.is_some_and(SampledTexture::shows_through)
                });
            let (mesh, elsewhere) = mesh_now(node, state.geometry, world_matrix, eye);
            let world_matrix = elsewhere.unwrap_or(world_matrix);
            draws.push(DrawItem {
                mesh,
                materials,
                world_matrix,
                normal_matrix: matrix4_transpose(matrix4_invert(world_matrix)),
                mirrored: matrix4_mirrors(world_matrix),
                rendering_order: state.rendering_order,
                opacity: opacity as f32,
                camera_distance_sq: vector3_dot(delta, delta),
                transparent,
                is_sky: false,
                casts_shadow: state.casts_shadow,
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
        shadow: None,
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
        shadow: None,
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
    let mesh = &item.mesh;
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
            spots: mesh.spots(index),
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
                    material.plain_color(),
                    item.opacity,
                );
            }
        }
        if let Some(points) = mesh.element_points.get(element_index) {
            for &vertex_index in points {
                draw_point_vertex(
                    framebuffer,
                    transformed[vertex_index],
                    material.plain_color(),
                    item.opacity,
                );
            }
        }
    }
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
