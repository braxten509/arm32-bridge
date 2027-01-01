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

use std::borrow::Cow;
use std::sync::Arc;

use super::bending::mesh_now;
use super::camera_light::{resolve_light, ResolvedLight, LIGHT_AT_CAMERA, LIGHT_SURROUNDINGS};
use super::clipping::ClipVertex;
use super::geometry;
use super::geometry_buffers::DecodedMesh;
use super::light_space::{color_in_light, is_linear};
use super::material::{
    resolve_material, ResolvedMaterial, BLEND_ALPHA, BLEND_CLEAR_COLOR, BLEND_REPLACE, LIGHTING_MODEL_PHYSICALLY_BASED,
};
use super::math::{
    matrix4_invert, matrix4_mirrors, matrix4_multiply, matrix4_transform_direction, matrix4_transform_point,
    matrix4_transform_vector4, matrix4_transpose, vector3_add, vector3_cross, vector3_dot, vector3_normalize,
    vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY,
};
use super::mirrors::{default_room_mirror, light_around, mirror_of, LightAround};
use super::node::{node_world_matrix, state_effective_matrix, with_node};
use super::node_animations;
use super::node_hierarchy::walk_subtree;
use super::particle_squares::{Cloud, View};
use super::particles::clouds;
use super::rasterizer::{draw_line_segment, draw_point_vertex, rasterize_clipped_triangle};
use super::scene_queries::{resolve_camera_matrices, CameraMatrices};
use super::shading::{fill_background, FogSettings, FrameBuffer};
use super::skies::{sky_around, Sky};
use super::surface_pictures::SurfacePicture;
use super::texture::SampledTexture;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple_objects::runtime::Id;

const MAX_RENDER_DIMENSION: usize = 1024;

/// Inputs configuring one software 3D render pass.
pub struct RenderOptions {
    pub renderer: Id,
    pub root_node: Id,
    pub point_of_view: Id,
    pub background_property: Id,
    /// The scene's `lightingEnvironment`.
    pub surroundings: Id,
    pub fallback_clear_color: [f32; 4],
    pub auto_default_lighting: bool,
    pub fog: FogSettings,
    pub time: f64,
    pub technique: Id,
    pub width: usize,
    pub height: usize,
}

/// One node's geometry and how it stands in the world.
pub(super) struct DrawItem {
    pub(super) node_id: Id,
    pub(super) geometry_id: Id,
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
    /// The kinds of things it is, for lamps that light only some.
    pub(super) categories: usize,
}

impl DrawItem {
    /// Whether `light` leaves it out. It still counts as a lamp of the scene.
    pub(super) fn is_skipped_by(&self, light: &ResolvedLight) -> bool {
        light.categories & self.categories == 0
    }
}

/// What a scene shows from where it is seen, in the order it is drawn.
#[derive(Default)]
pub(super) struct SceneItems {
    pub(super) eye: ScnVector3,
    pub(super) view: ScnMatrix4,
    pub(super) projection: ScnMatrix4,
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
        let lights = lights_on(item, &items.lights);
        render_draw_item(&mut framebuffer, item, items.eye, view_projection, &lights, fog);
    }
    framebuffer.into_bitmap()
}

/// The lights as `item` gets them: those that leave it out have no strength.
fn lights_on<'a>(item: &DrawItem, lights: &'a [ResolvedLight]) -> Cow<'a, [ResolvedLight]> {
    if !lights.iter().any(|light| item.is_skipped_by(light)) {
        return Cow::Borrowed(lights);
    }
    let mut lights = lights.to_vec();
    for light in lights.iter_mut().filter(|light| item.is_skipped_by(light)) {
        light.intensity = 0.0;
    }
    Cow::Owned(lights)
}

/// Gathers the scene for a picture of `width` by `height` pixels.
pub(super) fn scene_items(options: &RenderOptions, width: usize, height: usize) -> SceneItems {
    let camera = resolve_camera_matrices(options.root_node, options.point_of_view, width as f32, height as f32);
    let (mut lights, mut draws) = gather_scene_items(options.root_node, &camera);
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
    let has_own_lamp = options.auto_default_lighting && !lights.iter().any(ResolvedLight::is_lamp);
    if has_own_lamp {
        lights.push(lamp_at(camera.eye));
    }
    let is_metallic = |material: &ResolvedMaterial| material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED;
    let materials = || draws.iter().flat_map(|item| item.materials.iter());
    if materials().any(is_metallic) {
        let around = mirror_of(options.surroundings, 0);
        let light = match &around {
            Some(mirror) => Some(light_around(mirror)),
            None => has_own_lamp.then(|| light_of_room(&camera)),
        };
        // First, since the chip leaves out the last ones of very many.
        lights.splice(0..0, light.map(light_all_around));
        let mirror = around.clone().or_else(|| has_own_lamp.then(default_room_mirror));
        let materials = draws.iter_mut().flat_map(|item| item.materials.iter_mut());
        for material in materials.filter(|material| is_metallic(material)) {
            material.surface.mirror = mirror.clone();
        }
    }
    let materials = draws.iter_mut().flat_map(|item| item.materials.iter_mut());
    for mirror in materials.filter_map(|material| material.surface.mirror.as_mut()) {
        mirror.eye = mirror.eye.map(|_| [camera.right, camera.up]);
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
        view: camera.view,
        projection: camera.projection,
        view_projection: camera.view_projection,
        lights,
        draws,
        sky: sky_around(options.background_property, camera.view_projection).map(sky_item),
    }
}

fn sky_item(sky: Sky) -> (DrawItem, ScnMatrix4) {
    let item = DrawItem {
        node_id: 0,
        geometry_id: 0,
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
        categories: usize::MAX,
    };
    (item, sky.view_projection)
}

fn light_all_around(light: LightAround) -> ResolvedLight {
    ResolvedLight {
        kind: LIGHT_SURROUNDINGS.to_string(),
        color: light.middle,
        slopes: light.slopes,
        intensity: 1.0,
        categories: usize::MAX,
        ..ResolvedLight::default()
    }
}

/// The light Apple gives surfaces that need surroundings when a scene has neither these nor lamps: mostly from where
/// the camera is and a little from above, about as strong as measured.
fn light_of_room(camera: &CameraMatrices) -> LightAround {
    const MIDDLE: f32 = 0.18;
    const MORE_IN_FRONT: f32 = 0.65;
    const MORE_ABOVE: f32 = 0.17;
    let towards_eye = vector3_cross(camera.right, camera.up);
    let slope = vector3_add(
        vector3_scale(towards_eye, MORE_IN_FRONT),
        vector3_scale(camera.up, MORE_ABOVE),
    );
    LightAround {
        middle: [MIDDLE; 3],
        slopes: [slope; 3],
    }
}

/// The lamp of a scene without any, which goes with the camera.
fn lamp_at(eye: ScnVector3) -> ResolvedLight {
    ResolvedLight {
        kind: LIGHT_AT_CAMERA.to_string(),
        color: [1.0; 3],
        intensity: 1.0,
        position: eye,
        categories: usize::MAX,
        ..ResolvedLight::default()
    }
}

fn item_of(cloud: Cloud, eye: ScnVector3) -> DrawItem {
    let away = vector3_sub(cloud.middle, eye);
    DrawItem {
        node_id: 0,
        geometry_id: 0,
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
        categories: usize::MAX,
    }
}

fn gather_scene_items(root_node: Id, camera: &CameraMatrices) -> (Vec<ResolvedLight>, Vec<DrawItem>) {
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
            let light = resolve_light(state.light, world_matrix);
            if !light.is_left_out() {
                lights.push(light);
            }
        }
        if state.geometry != 0 && state.category_bit_mask & camera.categories != 0 {
            let center = ScnVector3 {
                x: world_matrix.values[12],
                y: world_matrix.values[13],
                z: world_matrix.values[14],
            };
            let delta = vector3_sub(center, camera.eye);
            let materials: Vec<ResolvedMaterial> = match geometry::geometry_material_list(state.geometry) {
                list if list.is_empty() => vec![resolve_material(0)],
                list => list.into_iter().map(resolve_presented_material).collect(),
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
            let (mesh, elsewhere) = mesh_now(node, state.geometry, world_matrix, camera.eye);
            let world_matrix = elsewhere.unwrap_or(world_matrix);
            draws.push(DrawItem {
                node_id: node,
                geometry_id: state.geometry,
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
                categories: state.category_bit_mask,
            });
        }
        Some((opacity, world_matrix))
    });
    (lights, draws)
}

/// Resolves a material and applies any running animations on it without mutating the model.
fn resolve_presented_material(material: Id) -> ResolvedMaterial {
    let mut resolved = resolve_material(material);
    let animated = node_animations::material_values(material);
    if animated.is_empty() {
        return resolved;
    }
    let to_rgb = |rgba: [f64; 4]| {
        let color = rgba.map(|part| part as f32);
        if is_linear() {
            color_in_light(color)
        } else {
            color
        }
    };
    for (path, value) in animated {
        match (path.as_str(), value) {
            ("transparency", Value::Number(number)) => {
                resolved.transparency = (number as f32).clamp(0.0, 1.0);
            }
            ("shininess", Value::Number(number)) => {
                resolved.shininess = (number as f32).max(0.01);
            }
            ("diffuse.contents", Value::Color(rgba)) => {
                let color = to_rgb(rgba);
                resolved.diffuse_color = [color[0], color[1], color[2], color[3] * resolved.surface.solidity];
                if !resolved.own_ambient {
                    resolved.ambient_color = [color[0], color[1], color[2]];
                }
                if resolved.blend_mode == BLEND_ALPHA && resolved.diffuse_texture.is_none() && color[3] < 1.0 {
                    resolved.blend_mode = BLEND_CLEAR_COLOR;
                }
            }
            ("ambient.contents", Value::Color(rgba)) => {
                let color = to_rgb(rgba);
                resolved.ambient_color = [color[0], color[1], color[2]];
            }
            ("specular.contents", Value::Color(rgba)) => {
                let color = to_rgb(rgba);
                resolved.surface.specular = [color[0], color[1], color[2]];
            }
            ("emission.contents", Value::Color(rgba)) => {
                let color = to_rgb(rgba);
                resolved.surface.emission = [color[0], color[1], color[2]];
            }
            ("multiply.contents", Value::Color(rgba)) => {
                let color = to_rgb(rgba);
                resolved.surface.multiply = [color[0], color[1], color[2]];
            }
            ("metalness.contents", Value::Number(number)) => {
                resolved.surface.metalness = (number as f32).clamp(0.0, 1.0);
            }
            ("roughness.contents", Value::Number(number)) => {
                resolved.surface.roughness = (number as f32).clamp(0.0, 1.0);
            }
            ("ambientOcclusion.contents", Value::Number(number)) => {
                resolved.surface.occlusion = (number as f32).clamp(0.0, 1.0);
            }
            ("diffuse.intensity", Value::Number(number)) => {
                let scale = (number as f32).clamp(0.0, 10.0);
                resolved.diffuse_color[0] *= scale;
                resolved.diffuse_color[1] *= scale;
                resolved.diffuse_color[2] *= scale;
            }
            ("emission.intensity", Value::Number(number)) => {
                let scale = (number as f32).clamp(0.0, 10.0);
                resolved.surface.emission = resolved.surface.emission.map(|part| part * scale);
            }
            ("specular.intensity", Value::Number(number)) => {
                let scale = (number as f32).clamp(0.0, 10.0);
                resolved.surface.specular = resolved.surface.specular.map(|part| part * scale);
            }
            ("transparent.contents", Value::Number(number)) => {
                let solidity = (number as f32).clamp(0.0, 1.0);
                let previous = resolved.surface.solidity.max(f32::MIN_POSITIVE);
                resolved.diffuse_color[3] = (resolved.diffuse_color[3] / previous) * solidity;
                resolved.surface.solidity = solidity;
            }
            _ => {}
        }
    }
    resolved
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
