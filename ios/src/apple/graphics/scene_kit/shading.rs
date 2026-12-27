//! Software framebuffer, background fill, Blinn-Phong/PBR fragment shading, and pixel blending.
//!
//! Used by `super::renderer` during 3D rasterization to hold RGBA8 + depth buffers, evaluate
//! ambient/directional/omni/spot lights with fog and texture sampling, and blend pixels.
//!
//! Uses `super::camera_light`, `super::light_space`, `super::material`, `super::math`, `super::mirrors`, `super::surface_pictures`, and
//! `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: epsilon constant, `FogSettings` and `FrameBuffer`, public shading and
//! blending helpers (`fill_background`, `shade_fragment`, `blend_pixel`), how lamps glint (`Shine`), and light
//! attenuation.

use super::camera_light::{
    ResolvedLight, LIGHT_AT_CAMERA, LIGHT_SURROUNDINGS, LIGHT_TYPE_AMBIENT, LIGHT_TYPE_DIRECTIONAL, LIGHT_TYPE_SPOT,
};
use super::light_space::is_linear;
use super::material::{
    resolve_background, ResolvedMaterial, BLEND_ADD, BLEND_CLEAR_COLOR, BLEND_MULTIPLY, BLEND_REPLACE, BLEND_SCREEN,
    BLEND_SUBTRACT, LIGHTING_MODEL_CONSTANT, LIGHTING_MODEL_LAMBERT, LIGHTING_MODEL_PHONG,
    LIGHTING_MODEL_PHYSICALLY_BASED,
};
use super::math::{
    vector3_add, vector3_dot, vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnVector3,
};
use super::mirrors::{light_towards, seen_in, Polish};
use super::surface_pictures::Spot;
use super::texture::light_of_byte;
use crate::apple::graphics::core_image::to_encoded;
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple_objects::runtime::Id;

const LIGHT_DISTANCE_EPSILON: f32 = 1e-5;
/// How hard a glint is for each part of a material's `shininess`, measured on Apple's.
pub(super) const SHINE_HARDNESS: f32 = 128.0;

/// Scene-level fog parameters read from `SCNScene`.
#[derive(Clone, Copy)]
pub struct FogSettings {
    pub start_distance: f32,
    pub end_distance: f32,
    pub density_exponent: f32,
    pub color: [f32; 3],
}

impl Default for FogSettings {
    fn default() -> Self {
        Self {
            start_distance: 0.0,
            end_distance: 0.0,
            density_exponent: 1.0,
            color: [1.0, 1.0, 1.0],
        }
    }
}

/// Premultiplied RGBA8 color buffer paired with a normalized `[0, 1]` depth buffer.
pub struct FrameBuffer {
    pub width: usize,
    pub height: usize,
    pub color: Vec<u8>,
    pub depth: Vec<f32>,
}

impl FrameBuffer {
    /// Allocates a new framebuffer cleared to straight RGBA `clear` and depth `1.0`.
    pub fn new(width: usize, height: usize, clear: [f32; 4]) -> Self {
        let pixel_count = width * height;
        let alpha = clear[3].clamp(0.0, 1.0);
        let clear_bytes = [
            light_to_byte(clear[0] * alpha),
            light_to_byte(clear[1] * alpha),
            light_to_byte(clear[2] * alpha),
            float_to_byte(alpha),
        ];
        let mut color = vec![0u8; pixel_count * 4];
        for pixel in color.chunks_exact_mut(4) {
            pixel.copy_from_slice(&clear_bytes);
        }
        Self {
            width,
            height,
            color,
            depth: vec![1.0f32; pixel_count],
        }
    }

    /// Consumes the framebuffer and returns a Core Graphics `Bitmap`.
    pub fn into_bitmap(self) -> Bitmap {
        Bitmap {
            width: self.width,
            height: self.height,
            bits_per_pixel: 32,
            bytes_per_row: self.width * 4,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data: self.color,
        }
    }
}

/// Fills `framebuffer` with an `SCNScene.background` color or image if configured.
pub fn fill_background(framebuffer: &mut FrameBuffer, background_property: Id, fallback: [f32; 4]) {
    if background_property == 0 {
        return;
    }
    let (color, texture) = resolve_background(background_property, fallback);
    if let Some(background_image) = texture {
        let width = framebuffer.width;
        let height = framebuffer.height;
        for row in 0..height {
            let vertical = (row as f32 + 0.5) / height as f32;
            for column in 0..width {
                let horizontal = (column as f32 + 0.5) / width as f32;
                let sampled = background_image.sample(horizontal, vertical);
                let alpha = sampled[3].clamp(0.0, 1.0);
                let offset = (row * width + column) * 4;
                framebuffer.color[offset] = light_to_byte(sampled[0] * color[0] * alpha);
                framebuffer.color[offset + 1] = light_to_byte(sampled[1] * color[1] * alpha);
                framebuffer.color[offset + 2] = light_to_byte(sampled[2] * color[2] * alpha);
                framebuffer.color[offset + 3] = float_to_byte(alpha);
            }
        }
    } else if color != fallback {
        let alpha = color[3].clamp(0.0, 1.0);
        let fill = [
            light_to_byte(color[0] * alpha),
            light_to_byte(color[1] * alpha),
            light_to_byte(color[2] * alpha),
            float_to_byte(alpha),
        ];
        for pixel in framebuffer.color.chunks_exact_mut(4) {
            pixel.copy_from_slice(&fill);
        }
    }
}

/// Evaluates surface lighting, texture sampling, and distance fog for one rasterized fragment.
#[allow(clippy::too_many_arguments)]
pub fn shade_fragment(
    world_position: ScnVector3,
    normal: ScnVector3,
    spots: [f32; 4],
    vertex_color: [f32; 4],
    material: &ResolvedMaterial,
    spot: &Spot,
    node_opacity: f32,
    eye: ScnVector3,
    lights: &[ResolvedLight],
    fog: &FogSettings,
) -> [f32; 4] {
    let sampled = match &material.diffuse_texture {
        Some(texture) => texture.sample_on(spots),
        None => [1.0, 1.0, 1.0, 1.0],
    };
    let albedo = [
        material.diffuse_color[0] * sampled[0] * vertex_color[0],
        material.diffuse_color[1] * sampled[1] * vertex_color[1],
        material.diffuse_color[2] * sampled[2] * vertex_color[2],
    ];
    // How solid a part without a picture makes it is in the color already.
    let solidity = spot.solidity / material.surface.solidity.max(f32::MIN_POSITIVE);
    let alpha =
        (material.diffuse_color[3] * sampled[3] * vertex_color[3] * material.transparency * node_opacity * solidity)
            .clamp(0.0, 1.0);
    let mut rgb = if material.lighting_model == LIGHTING_MODEL_CONSTANT {
        [0, 1, 2].map(|channel| albedo[channel] + spot.emission[channel])
    } else {
        evaluate_lit_rgb(world_position, normal, albedo, (material, spot), eye, lights)
    };
    for (channel_value, share) in rgb.iter_mut().zip(spot.multiply) {
        *channel_value *= share;
    }
    if fog.end_distance > fog.start_distance {
        let distance = vector3_length(vector3_sub(eye, world_position));
        let linear = ((distance - fog.start_distance) / (fog.end_distance - fog.start_distance)).clamp(0.0, 1.0);
        let fog_factor = linear.powf(fog.density_exponent);
        for (channel_value, fog_value) in rgb.iter_mut().zip(fog.color.iter()) {
            *channel_value = *channel_value * (1.0 - fog_factor) + *fog_value * fog_factor;
        }
    }
    [
        rgb[0].clamp(0.0, 1.0),
        rgb[1].clamp(0.0, 1.0),
        rgb[2].clamp(0.0, 1.0),
        alpha,
    ]
}

/// Blends straight RGBA `color` into `framebuffer` at `pixel_index` using per-channel RGB opacity.
pub fn blend_pixel_channels(framebuffer: &mut FrameBuffer, pixel_index: usize, color: [f32; 4], channels: [f32; 3]) {
    let offset = pixel_index * 4;
    let source_alpha = color[3];
    let existing = [
        light_in(framebuffer.color[offset]),
        light_in(framebuffer.color[offset + 1]),
        light_in(framebuffer.color[offset + 2]),
        framebuffer.color[offset + 3] as f32 / 255.0,
    ];
    let mut blended = [0.0f32; 4];
    for channel in 0..3 {
        let share = (channels[channel] * source_alpha).clamp(0.0, 1.0);
        blended[channel] = color[channel] * share + existing[channel] * (1.0 - share);
    }
    blended[3] = source_alpha + existing[3] * (1.0 - source_alpha);
    framebuffer.color[offset] = light_to_byte(blended[0]);
    framebuffer.color[offset + 1] = light_to_byte(blended[1]);
    framebuffer.color[offset + 2] = light_to_byte(blended[2]);
    framebuffer.color[offset + 3] = float_to_byte(blended[3]);
}

/// Blends straight RGBA `color` into `framebuffer` at `pixel_index` using `blend_mode`.
pub fn blend_pixel(framebuffer: &mut FrameBuffer, pixel_index: usize, color: [f32; 4], blend_mode: isize) {
    let offset = pixel_index * 4;
    let source_alpha = color[3];
    let existing = [
        light_in(framebuffer.color[offset]),
        light_in(framebuffer.color[offset + 1]),
        light_in(framebuffer.color[offset + 2]),
        framebuffer.color[offset + 3] as f32 / 255.0,
    ];
    let mut premul_source = [
        color[0] * source_alpha,
        color[1] * source_alpha,
        color[2] * source_alpha,
        source_alpha,
    ];
    if blend_mode == BLEND_CLEAR_COLOR {
        premul_source = premul_source.map(|part| part * source_alpha);
    }
    let blended = match blend_mode {
        BLEND_REPLACE => premul_source,
        BLEND_ADD => [
            (existing[0] + premul_source[0]).min(1.0),
            (existing[1] + premul_source[1]).min(1.0),
            (existing[2] + premul_source[2]).min(1.0),
            (existing[3] + premul_source[3]).min(1.0),
        ],
        BLEND_SUBTRACT => [
            (existing[0] - premul_source[0]).max(0.0),
            (existing[1] - premul_source[1]).max(0.0),
            (existing[2] - premul_source[2]).max(0.0),
            existing[3],
        ],
        BLEND_MULTIPLY => [
            existing[0] * premul_source[0],
            existing[1] * premul_source[1],
            existing[2] * premul_source[2],
            existing[3] * source_alpha,
        ],
        BLEND_SCREEN => [
            1.0 - (1.0 - existing[0]) * (1.0 - premul_source[0]),
            1.0 - (1.0 - existing[1]) * (1.0 - premul_source[1]),
            1.0 - (1.0 - existing[2]) * (1.0 - premul_source[2]),
            existing[3].max(source_alpha),
        ],
        _ => {
            let keep = 1.0 - source_alpha;
            [
                premul_source[0] + existing[0] * keep,
                premul_source[1] + existing[1] * keep,
                premul_source[2] + existing[2] * keep,
                premul_source[3] + existing[3] * keep,
            ]
        }
    };
    framebuffer.color[offset] = light_to_byte(blended[0]);
    framebuffer.color[offset + 1] = light_to_byte(blended[1]);
    framebuffer.color[offset + 2] = light_to_byte(blended[2]);
    framebuffer.color[offset + 3] = float_to_byte(blended[3]);
}

/// Measured on Apple's: without any lamp a surface shows its own color, unless it is lit by its surroundings.
fn evaluate_lit_rgb(
    world_position: ScnVector3,
    normal: ScnVector3,
    albedo: [f32; 3],
    (material, spot): (&ResolvedMaterial, &Spot),
    eye: ScnVector3,
    lights: &[ResolvedLight],
) -> [f32; 3] {
    let view_vector = vector3_normalize(vector3_sub(eye, world_position));
    let mut accum = spot.emission;
    let is_metallic = material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED;
    if let Some(mirror) = material.surface.mirror.as_ref() {
        let polish = Polish {
            is_metallic,
            metalness: spot.metalness,
            roughness: spot.roughness,
            color: albedo,
        };
        let seen = seen_in(mirror, normal, view_vector, &polish);
        let reaches = if is_metallic { spot.occlusion } else { 1.0 };
        accum = [0, 1, 2].map(|channel| accum[channel] + seen[channel] * reaches);
    }
    let is_unlit = !is_metallic && !lights.iter().any(ResolvedLight::is_lamp);
    let own_light = if is_unlit { [1.0; 3] } else { spot.own_light };
    // Metal scatters no light of its own color; only light from everywhere shows it.
    let scattered = if is_metallic { 1.0 - spot.metalness } else { 1.0 };
    let shine = Shine::of(material, spot, albedo);
    for channel in 0..3 {
        accum[channel] += albedo[channel] * own_light[channel];
    }
    for light in lights {
        if light.kind == LIGHT_TYPE_AMBIENT {
            let color = if material.own_ambient {
                material.ambient_color
            } else {
                albedo
            };
            for channel in 0..3 {
                accum[channel] += color[channel] * light.color[channel] * light.intensity * spot.occlusion;
            }
            continue;
        }
        if light.kind == LIGHT_SURROUNDINGS {
            let found = light_towards(light.color, &light.slopes, normal);
            for channel in (0..3).filter(|_| is_metallic) {
                accum[channel] += albedo[channel] * found[channel] * spot.occlusion * scattered;
            }
            continue;
        }
        if is_metallic && light.kind == LIGHT_AT_CAMERA {
            continue;
        }
        let (light_direction, attenuation) = evaluate_light_vector(light, world_position, is_metallic);
        let facing = vector3_dot(normal, light_direction).max(0.0);
        if attenuation <= 0.0001 || facing <= 0.0 {
            continue;
        }
        let glint = shine.glint(normal, light_direction, view_vector);
        let factor = light.intensity * attenuation * facing;
        for channel in 0..3 {
            let diffuse_part = albedo[channel] * scattered * spot.occlusion;
            accum[channel] += (diffuse_part + glint[channel]) * light.color[channel] * factor;
        }
    }
    accum
}

/// How the light of a lamp glints on a surface.
enum Shine {
    Dull,
    /// Around the middle between the ways to the lamp and to the eye.
    Blinn([f32; 3], f32),
    /// Around the way the light goes off a mirror.
    Phong([f32; 3], f32),
    /// The color straight on, and how rough it is.
    Metallic([f32; 3], f32),
}

impl Shine {
    fn of(material: &ResolvedMaterial, spot: &Spot, albedo: [f32; 3]) -> Self {
        let hardness = material.shininess * SHINE_HARDNESS;
        match material.lighting_model.as_str() {
            LIGHTING_MODEL_LAMBERT => Shine::Dull,
            LIGHTING_MODEL_PHONG => Shine::Phong(spot.specular, hardness),
            LIGHTING_MODEL_PHYSICALLY_BASED => {
                let straight_on = albedo.map(|part| 0.04 + (part - 0.04) * spot.metalness);
                Shine::Metallic(straight_on, spot.roughness)
            }
            _ => Shine::Blinn(spot.specular, hardness),
        }
    }

    fn glint(&self, normal: ScnVector3, to_light: ScnVector3, to_eye: ScnVector3) -> [f32; 3] {
        let middle = vector3_normalize(vector3_add(to_light, to_eye));
        let near = vector3_dot(normal, middle).max(0.0);
        match self {
            Shine::Dull => [0.0; 3],
            Shine::Blinn(color, hardness) => color.map(|part| part * near.powf(*hardness)),
            Shine::Phong(color, hardness) => {
                let off = vector3_sub(vector3_scale(normal, 2.0 * vector3_dot(normal, to_light)), to_light);
                let glint = vector3_dot(off, to_eye).max(0.0).powf(*hardness);
                color.map(|part| part * glint)
            }
            // A perfect mirror shows no lamp, as on Apple.
            Shine::Metallic(_, 0.0) => [0.0; 3],
            Shine::Metallic(straight_on, roughness) => {
                let spread = roughness.powi(4);
                let (light, eye) = (
                    vector3_dot(normal, to_light).max(0.0),
                    vector3_dot(normal, to_eye).abs().max(0.0001),
                );
                let peak = near * near * (spread - 1.0) + 1.0;
                let hidden = light * (eye * eye * (1.0 - spread) + spread).sqrt()
                    + eye * (light * light * (1.0 - spread) + spread).sqrt();
                let glint = spread / (peak * peak).max(1.0e-9) * 0.5 / hidden.max(0.000_001);
                // A face seen from behind doesn't shine more at its rim.
                let rise = if vector3_dot(normal, to_eye) > 0.0 {
                    (1.0 - vector3_dot(to_eye, middle).clamp(0.0, 1.0)).powi(5)
                } else {
                    0.0
                };
                straight_on.map(|part| (part + (1.0 - part) * rise) * glint)
            }
        }
    }
}

/// How a lamp in one place lights a physically based surface one unit away, measured against the sun: 1000 / pi.
const LAMP_AT_ONE: f32 = 318.31;

/// The way to a light, and how strong it is there. Measured on Apple's: `is_metallic` surfaces get the light of a lamp by
/// the square of its distance, going out softly where its fading ends, and other ones by the lamp's own settings.
fn evaluate_light_vector(light: &ResolvedLight, world_position: ScnVector3, is_metallic: bool) -> (ScnVector3, f32) {
    if light.kind == LIGHT_TYPE_DIRECTIONAL {
        return (vector3_scale(light.direction, -1.0), 1.0);
    }
    let to_light = vector3_sub(light.position, world_position);
    let distance = vector3_length(to_light);
    let direction = if distance > LIGHT_DISTANCE_EPSILON {
        vector3_scale(to_light, 1.0 / distance)
    } else {
        ScnVector3 { x: 0.0, y: 1.0, z: 0.0 }
    };
    let mut attenuation = if is_metallic {
        let ends = light.attenuation_end;
        let near_end = if ends > 0.0 {
            (1.0 - (distance / ends).powi(4)).max(0.0)
        } else {
            1.0
        };
        LAMP_AT_ONE / (distance * distance).max(LIGHT_DISTANCE_EPSILON) * near_end * near_end
    } else if light.attenuation_end > light.attenuation_start && light.attenuation_end > 0.0 {
        let normalized =
            ((distance - light.attenuation_start) / (light.attenuation_end - light.attenuation_start)).clamp(0.0, 1.0);
        (1.0 - normalized).powf(light.attenuation_falloff)
    } else {
        1.0
    };
    if light.kind == LIGHT_TYPE_SPOT {
        let cosine = vector3_dot(vector3_scale(direction, -1.0), light.direction);
        if cosine <= light.spot_outer_cosine {
            attenuation = 0.0;
        } else if cosine < light.spot_inner_cosine {
            let span = (light.spot_inner_cosine - light.spot_outer_cosine).max(1e-4);
            attenuation *= ((cosine - light.spot_outer_cosine) / span).clamp(0.0, 1.0);
        }
    }
    (direction, attenuation)
}

fn float_to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// What the frame holds for an amount of light.
fn light_to_byte(value: f32) -> u8 {
    let value = value.clamp(0.0, 1.0);
    float_to_byte(if is_linear() { to_encoded(value) } else { value })
}

fn light_in(value: u8) -> f32 {
    if is_linear() {
        light_of_byte(value)
    } else {
        value as f32 / 255.0
    }
}
