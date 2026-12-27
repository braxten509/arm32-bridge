//! The methods of lights and light probes.
//!
//! Used by `super` (`lights_cameras`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn light_type(this: Id, _: Sel) -> usize {
    LIGHTS.read(this, |state| state.light_type).unwrap_or(1)
}
pub(super) extern "C" fn light_set_type(this: Id, _: Sel, kind: usize) {
    LIGHTS.with(this, |state| state.light_type = kind);
}

pub(super) extern "C" fn light_irradiance(this: Id, _: Sel, point: float32x4_t) -> Id {
    light_irradiance_space(this, 0, point, 0)
}

pub(super) extern "C" fn light_irradiance_space(this: Id, _: Sel, point: float32x4_t, _color_space: Id) -> Id {
    let target = from_float3(point);
    let state = LIGHTS.read(this, Clone::clone).unwrap_or_default();
    let distance = (target[0] * target[0] + target[1] * target[1] + target[2] * target[2]).sqrt();
    let attenuation = if state.attenuation_end > state.attenuation_start {
        1.0 - ((distance - state.attenuation_start) / (state.attenuation_end - state.attenuation_start)).clamp(0.0, 1.0)
    } else {
        1.0 / (1.0 + distance * distance)
    };
    let intensity = (state.lumens / (4.0 * PI)).max(0.0) * attenuation;
    drawing::make_color([
        f64::from(state.color_rgb[0] * intensity),
        f64::from(state.color_rgb[1] * intensity),
        f64::from(state.color_rgb[2] * intensity),
        1.0,
    ])
}

pub(super) extern "C" fn physical_light_color(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "color").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let rgb = LIGHTS.read(this, |state| state.color_rgb).unwrap_or([1.0, 1.0, 1.0]);
    let color = drawing::make_color([f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]), 1.0]);
    property_set_object(this, "color", color);
    color
}

pub(super) extern "C" fn physical_light_set_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "color", color);
    let rgba = cg_color_to_rgba(color, [1.0, 1.0, 1.0, 1.0]);
    LIGHTS.with(this, |state| state.color_rgb = [rgba[0], rgba[1], rgba[2]]);
}

pub(super) extern "C" fn physical_light_set_temperature(this: Id, _: Sel, kelvin: f32) {
    let rgb = kelvin_to_rgb(kelvin);
    LIGHTS.with(this, |state| state.color_rgb = rgb);
    let color = drawing::make_color([f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]), 1.0]);
    property_set_object(this, "color", color);
}

pub(super) extern "C" fn physical_light_lumens(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.lumens).unwrap_or(1000.0)
}
pub(super) extern "C" fn physical_light_set_lumens(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.lumens = value);
}
pub(super) extern "C" fn physical_light_inner_cone(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.inner_cone_angle).unwrap_or(90.0)
}
pub(super) extern "C" fn physical_light_set_inner_cone(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.inner_cone_angle = value);
}
pub(super) extern "C" fn physical_light_outer_cone(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.outer_cone_angle).unwrap_or(90.0)
}
pub(super) extern "C" fn physical_light_set_outer_cone(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.outer_cone_angle = value);
}
pub(super) extern "C" fn physical_light_attenuation_start(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.attenuation_start).unwrap_or(1.0)
}
pub(super) extern "C" fn physical_light_set_attenuation_start(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.attenuation_start = value);
}
pub(super) extern "C" fn physical_light_attenuation_end(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.attenuation_end).unwrap_or(100.0)
}
pub(super) extern "C" fn physical_light_set_attenuation_end(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.attenuation_end = value);
}
pub(super) extern "C" fn area_radius(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.area_radius).unwrap_or(0.5)
}
pub(super) extern "C" fn area_set_radius(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.area_radius = value);
}
pub(super) extern "C" fn area_aspect(this: Id, _: Sel) -> f32 {
    LIGHTS.read(this, |state| state.aspect).unwrap_or(1.0)
}
pub(super) extern "C" fn area_set_aspect(this: Id, _: Sel, value: f32) {
    LIGHTS.with(this, |state| state.aspect = value);
}
pub(super) extern "C" fn area_super_elliptic(this: Id, _: Sel) -> float32x2_t {
    to_float2(
        LIGHTS
            .read(this, |state| state.super_elliptic_power)
            .unwrap_or([1.0, 1.0]),
    )
}
pub(super) extern "C" fn area_set_super_elliptic(this: Id, _: Sel, value: float32x2_t) {
    LIGHTS.with(this, |state| state.super_elliptic_power = from_float2(value));
}

pub(super) extern "C" fn photometric_init_profile(this: Id, _: Sel, url: Id) -> Id {
    if url != 0 {
        let path = string::get(runtime::send(url, "path", &[]));
        if let Ok(text) = std::fs::read_to_string(&path) {
            let mut intensities = Vec::new();
            let mut after_tilt = false;
            for line in text.lines() {
                if line.starts_with("TILT=") {
                    after_tilt = true;
                    continue;
                }
                if after_tilt {
                    for token in line.split_whitespace() {
                        if let Ok(parsed) = token.parse::<f32>() {
                            intensities.push(parsed);
                        }
                    }
                }
            }
            LIGHTS.with(this, |state| state.ies_intensities = intensities);
        }
    }
    this
}

pub(super) extern "C" fn photometric_generate_cubemap(this: Id, _: Sel, size: usize) {
    let texture = photometric_generate_texture(this, 0, size);
    property_set_object(this, "lightCubeMap", texture);
}

pub(super) extern "C" fn photometric_generate_texture(this: Id, _: Sel, size: usize) -> Id {
    let side = size.max(4);
    let intensities = LIGHTS
        .read(this, |state| state.ies_intensities.clone())
        .unwrap_or_default();
    let mut pixels = vec![0u8; side * side * 6 * 4];
    let peak = intensities.iter().copied().fold(1.0f32, f32::max);
    for (index, chunk) in pixels.chunks_exact_mut(4).enumerate() {
        let value = if intensities.is_empty() {
            255u8
        } else {
            ((intensities[index % intensities.len()] / peak).clamp(0.0, 1.0) * 255.0) as u8
        };
        chunk[0] = value;
        chunk[1] = value;
        chunk[2] = value;
        chunk[3] = 255;
    }
    let raw = data::make(&pixels);
    let texture = alloc_model("MDLTexture");
    let selector =
        runtime::sel("initWithData:topLeftOrigin:name:dimensions:rowStride:channelCount:channelEncoding:isCube:");
    if let Some(implementation) = runtime::imp_for(texture, selector) {
        let init_call: extern "C" fn(Id, Sel, Id, bool, Id, int32x2_t, isize, usize, isize, bool) -> Id =
            unsafe { std::mem::transmute(implementation) };
        init_call(
            texture,
            selector,
            raw,
            true,
            0,
            to_int2([side as i32, (side * 6) as i32]),
            (side * 4) as isize,
            4,
            ENCODING_FLOAT16,
            true,
        );
    }
    counted::release(raw);
    counted::autorelease(texture)
}

pub(super) extern "C" fn photometric_generate_harmonics(this: Id, _: Sel, level: usize) {
    let coefficients = compute_harmonics_coefficients(photometric_cube_map(this, 0), level);
    let raw = data::make(&coefficients);
    property_set(this, "shLevel", level as u64);
    property_set_object(this, "shCoefficients", raw);
    counted::release(raw);
}

pub(super) extern "C" fn photometric_cube_map(this: Id, _: Sel) -> Id {
    property_get(this, "lightCubeMap").unwrap_or(0) as Id
}
pub(super) extern "C" fn photometric_harmonics_level(this: Id, _: Sel) -> usize {
    property_get(this, "shLevel").unwrap_or(0) as usize
}
pub(super) extern "C" fn photometric_harmonics_coefficients(this: Id, _: Sel) -> Id {
    property_get(this, "shCoefficients").unwrap_or(0) as Id
}

pub(super) extern "C" fn probe_init(this: Id, _: Sel, reflective: Id, irradiance: Id) -> Id {
    property_set_object(this, "reflectiveTexture", reflective);
    property_set_object(this, "irradianceTexture", irradiance);
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn probe_factory(
    _class: Class,
    _: Sel,
    texture_size: usize,
    _transform: Id,
    _lights: Id,
    _objects: Id,
    reflective: Id,
    irradiance: Id,
) -> Id {
    let probe = alloc_model("MDLLightProbe");
    let chosen_reflective = if reflective != 0 {
        reflective
    } else {
        photometric_generate_texture(0, 0, texture_size.max(8))
    };
    let chosen_irradiance = if irradiance != 0 { irradiance } else { chosen_reflective };
    probe_init(probe, 0, chosen_reflective, chosen_irradiance);
    counted::autorelease(probe)
}

pub(super) extern "C" fn probe_reflective(this: Id, _: Sel) -> Id {
    property_get(this, "reflectiveTexture").unwrap_or(0) as Id
}
pub(super) extern "C" fn probe_irradiance(this: Id, _: Sel) -> Id {
    property_get(this, "irradianceTexture").unwrap_or(0) as Id
}
pub(super) extern "C" fn probe_harmonics_level(this: Id, _: Sel) -> usize {
    property_get(this, "shLevel").unwrap_or(0) as usize
}
pub(super) extern "C" fn probe_harmonics_coefficients(this: Id, _: Sel) -> Id {
    property_get(this, "shCoefficients").unwrap_or(0) as Id
}

pub(super) extern "C" fn probe_generate_harmonics(this: Id, _: Sel, level: usize) {
    let coefficients = compute_harmonics_coefficients(probe_irradiance(this, 0), level);
    let raw = data::make(&coefficients);
    property_set(this, "shLevel", level as u64);
    property_set_object(this, "shCoefficients", raw);
    counted::release(raw);
}

pub(super) fn compute_harmonics_coefficients(texture: Id, level: usize) -> Vec<u8> {
    let count = (level + 1) * (level + 1);
    let mut rgb = vec![[0.0f32; 3]; count];
    if let Some(state) = texture_snapshot(texture) {
        let rgba = texture_as_rgba8(&state);
        if !rgba.is_empty() {
            let mut average = [0.0f32; 3];
            let total = (rgba.len() / 4) as f32;
            for pixel in rgba.chunks_exact(4) {
                average[0] += f32::from(pixel[0]) / 255.0;
                average[1] += f32::from(pixel[1]) / 255.0;
                average[2] += f32::from(pixel[2]) / 255.0;
            }
            rgb[0] = [
                average[0] / total * (2.0 * PI.sqrt()),
                average[1] / total * (2.0 * PI.sqrt()),
                average[2] / total * (2.0 * PI.sqrt()),
            ];
        }
    }
    let mut bytes = Vec::with_capacity(count * 3 * 4);
    for triple in rgb {
        for component in triple {
            bytes.extend_from_slice(&component.to_le_bytes());
        }
    }
    bytes
}

pub(super) fn cross_triple(first: [f32; 3], second: [f32; 3]) -> [f32; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

pub(super) fn normalize_triple(vector: [f32; 3]) -> [f32; 3] {
    let length = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    if length > 1e-6 {
        [vector[0] / length, vector[1] / length, vector[2] / length]
    } else {
        [0.0, 0.0, 1.0]
    }
}
