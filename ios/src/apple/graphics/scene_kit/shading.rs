//! Software framebuffer, background fill, Blinn-Phong/PBR fragment shading, and pixel blending.
//!
//! Used by `super::renderer` during 3D rasterization to hold RGBA8 + depth buffers, evaluate
//! ambient/directional/omni/spot lights with fog and texture sampling, and blend pixels.
//!
//! Uses `super::camera_light`, `super::material`, `super::math`, `super::mirrors`, `super::surface_pictures`, and
//! `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: epsilon constant, `FogSettings` and `FrameBuffer`, public shading and
//! blending helpers (`fill_background`, `shade_fragment`, `blend_pixel`), and light attenuation.

use super::camera_light::{
    ResolvedLight, LIGHT_SURROUNDINGS, LIGHT_TYPE_AMBIENT, LIGHT_TYPE_DIRECTIONAL, LIGHT_TYPE_OMNI, LIGHT_TYPE_SPOT,
};
use super::material::{
    resolve_property_contents, ResolvedMaterial, BLEND_ADD, BLEND_MULTIPLY, BLEND_REPLACE, BLEND_SCREEN,
    BLEND_SUBTRACT, LIGHTING_MODEL_CONSTANT, LIGHTING_MODEL_LAMBERT, LIGHTING_MODEL_PHYSICALLY_BASED,
};
use super::math::{vector3_dot, vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnVector3};
use super::mirrors::{seen_in, Polish};
use super::surface_pictures::Spot;
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple_objects::runtime::Id;

const LIGHT_DISTANCE_EPSILON: f32 = 1e-5;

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
            float_to_byte(clear[0] * alpha),
            float_to_byte(clear[1] * alpha),
            float_to_byte(clear[2] * alpha),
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
    let (color, texture) = resolve_property_contents(background_property, fallback);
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
                framebuffer.color[offset] = float_to_byte(sampled[0] * alpha);
                framebuffer.color[offset + 1] = float_to_byte(sampled[1] * alpha);
                framebuffer.color[offset + 2] = float_to_byte(sampled[2] * alpha);
                framebuffer.color[offset + 3] = float_to_byte(alpha);
            }
        }
    } else if color != fallback {
        let alpha = color[3].clamp(0.0, 1.0);
        let fill = [
            float_to_byte(color[0] * alpha),
            float_to_byte(color[1] * alpha),
            float_to_byte(color[2] * alpha),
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
        let glow = glow_of(material, spot, albedo);
        [albedo[0] + glow[0], albedo[1] + glow[1], albedo[2] + glow[2]]
    } else {
        evaluate_lit_rgb(world_position, normal, albedo, sampled, (material, spot), eye, lights)
    };
    for (channel_value, share) in rgb.iter_mut().zip(spot.multiply) {
        *channel_value *= share;
    }
    if fog.end_distance > fog.start_distance {
        let distance = vector3_length(vector3_sub(eye, world_position));
        let linear = ((distance - fog.start_distance) / (fog.end_distance - fog.start_distance)).clamp(0.0, 1.0);
        let fog_factor = linear.powf(fog.density_exponent.max(0.01));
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

/// Blends straight RGBA `color` into `framebuffer` at `pixel_index` using `blend_mode`.
pub fn blend_pixel(framebuffer: &mut FrameBuffer, pixel_index: usize, color: [f32; 4], blend_mode: isize) {
    let offset = pixel_index * 4;
    let source_alpha = color[3];
    let existing = [
        framebuffer.color[offset] as f32 / 255.0,
        framebuffer.color[offset + 1] as f32 / 255.0,
        framebuffer.color[offset + 2] as f32 / 255.0,
        framebuffer.color[offset + 3] as f32 / 255.0,
    ];
    let premul_source = [
        color[0] * source_alpha,
        color[1] * source_alpha,
        color[2] * source_alpha,
        source_alpha,
    ];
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
            existing[0] * color[0],
            existing[1] * color[1],
            existing[2] * color[2],
            existing[3],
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
                source_alpha + existing[3] * keep,
            ]
        }
    };
    framebuffer.color[offset] = float_to_byte(blended[0]);
    framebuffer.color[offset + 1] = float_to_byte(blended[1]);
    framebuffer.color[offset + 2] = float_to_byte(blended[2]);
    framebuffer.color[offset + 3] = float_to_byte(blended[3]);
}

fn glow_of(material: &ResolvedMaterial, spot: &Spot, albedo: [f32; 3]) -> [f32; 3] {
    let [red, green, blue] = spot.emission;
    if material.surface.glow_is_tinted {
        [red * albedo[0], green * albedo[1], blue * albedo[2]]
    } else {
        spot.emission
    }
}

fn evaluate_lit_rgb(
    world_position: ScnVector3,
    normal: ScnVector3,
    albedo: [f32; 3],
    sampled: [f32; 4],
    (material, spot): (&ResolvedMaterial, &Spot),
    eye: ScnVector3,
    lights: &[ResolvedLight],
) -> [f32; 3] {
    let view_vector = vector3_normalize(vector3_sub(eye, world_position));
    let mut accum = glow_of(material, spot, albedo);
    let is_pbr = material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED;
    let mirror = material.surface.mirror.as_ref();
    if let Some(mirror) = mirror {
        let polish = Polish {
            is_metallic: is_pbr,
            metalness: spot.metalness,
            roughness: spot.roughness,
            color: albedo,
        };
        let seen = seen_in(mirror, normal, view_vector, &polish);
        let reaches = if is_pbr { spot.occlusion } else { 1.0 };
        accum = [0, 1, 2].map(|channel| accum[channel] + seen[channel] * reaches);
    }
    // Metal scatters no light of its own color. Without a picture of what is around it keeps that color all the
    // same, or it would be all black.
    let scattered = if is_pbr && mirror.is_some() {
        1.0 - spot.metalness
    } else {
        1.0
    };
    let use_specular = material.lighting_model != LIGHTING_MODEL_LAMBERT;
    let spec_exponent = if is_pbr {
        ((1.0 - spot.roughness).clamp(0.05, 1.0).powi(2) * 128.0).max(4.0)
    } else {
        (material.shininess * 32.0).max(2.0)
    };
    let specular_tint = if is_pbr {
        [
            0.04 * (1.0 - spot.metalness) + albedo[0] * spot.metalness,
            0.04 * (1.0 - spot.metalness) + albedo[1] * spot.metalness,
            0.04 * (1.0 - spot.metalness) + albedo[2] * spot.metalness,
        ]
    } else {
        spot.specular
    };
    for light in lights {
        if light.kind == LIGHT_TYPE_AMBIENT {
            for channel in 0..3 {
                accum[channel] += material.ambient_color[channel]
                    * sampled[channel]
                    * light.color[channel]
                    * light.intensity
                    * spot.occlusion
                    * scattered;
            }
            continue;
        }
        if light.kind == LIGHT_SURROUNDINGS {
            for channel in 0..3 {
                accum[channel] += if is_pbr {
                    albedo[channel] * light.color[channel] * spot.occlusion * scattered
                } else {
                    0.0
                };
            }
            continue;
        }
        let (light_direction, attenuation) = evaluate_light_vector(light, world_position);
        if attenuation <= 0.0001 {
            continue;
        }
        let diffuse_dot = vector3_dot(normal, light_direction).max(0.0);
        if diffuse_dot <= 0.0 {
            continue;
        }
        let spec_term = if use_specular {
            let half_vector = vector3_normalize(ScnVector3 {
                x: light_direction.x + view_vector.x,
                y: light_direction.y + view_vector.y,
                z: light_direction.z + view_vector.z,
            });
            vector3_dot(normal, half_vector).max(0.0).powf(spec_exponent)
        } else {
            0.0
        };
        let factor = light.intensity * attenuation;
        for channel in 0..3 {
            let diffuse_part = albedo[channel] * diffuse_dot * scattered;
            let specular_part = specular_tint[channel] * spec_term;
            accum[channel] += (diffuse_part + specular_part) * light.color[channel] * factor;
        }
    }
    accum
}

fn evaluate_light_vector(light: &ResolvedLight, world_position: ScnVector3) -> (ScnVector3, f32) {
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
    let mut attenuation = if light.attenuation_end > light.attenuation_start && light.attenuation_end > 0.0 {
        let normalized =
            ((distance - light.attenuation_start) / (light.attenuation_end - light.attenuation_start)).clamp(0.0, 1.0);
        (1.0 - normalized).powf(light.attenuation_falloff.max(0.01))
    } else if light.kind == LIGHT_TYPE_OMNI || light.kind == LIGHT_TYPE_SPOT {
        1.0 / (1.0 + 0.02 * distance * distance)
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
