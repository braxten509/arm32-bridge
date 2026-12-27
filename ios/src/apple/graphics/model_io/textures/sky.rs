//! The sky cube texture and the texture filter's methods.
//!
//! Used by `super` (`textures`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn render_sky_cube(this: Id) {
    let parameters = SKY_PARAMETERS.read(this, Clone::clone).unwrap_or_default();
    let (width, height, encoding) = TEXTURES
        .read(this, |state| {
            (state.width.max(1), state.height.max(6), state.channel_encoding)
        })
        .unwrap_or((64, 384, ENCODING_FLOAT16));
    let side = width.max(1);
    let face_height = (height / 6).max(1);
    let sun_vector = [
        parameters.sun_elevation.cos() * parameters.sun_azimuth.sin(),
        parameters.sun_elevation.sin(),
        parameters.sun_elevation.cos() * parameters.sun_azimuth.cos(),
    ];
    let mut pixels = Vec::with_capacity(side * face_height * 6);
    for face in 0..6 {
        for y in 0..face_height {
            let coordinate_down = 1.0 - 2.0 * (y as f32 + 0.5) / face_height as f32;
            for x in 0..side {
                let coordinate_across = 2.0 * (x as f32 + 0.5) / side as f32 - 1.0;
                let ray = cube_face_direction(face, coordinate_across, coordinate_down);
                let mut color = if ray[1] < parameters.horizon_elevation {
                    let shade = (0.35 + 0.65 * parameters.ground_albedo).clamp(0.0, 2.0);
                    [
                        parameters.ground_color[0] * shade,
                        parameters.ground_color[1] * shade,
                        parameters.ground_color[2] * shade,
                    ]
                } else {
                    let elevation = ((ray[1] - parameters.horizon_elevation)
                        / (1.0 - parameters.horizon_elevation).max(0.01))
                    .clamp(0.0, 1.0);
                    let haze = parameters.turbidity.clamp(0.0, 1.0);
                    let scatter = parameters.upper_atmosphere_scattering.clamp(0.0, 1.0);
                    let zenith = [0.12 + 0.25 * haze, 0.34 + 0.25 * haze, 0.78 + 0.15 * scatter];
                    let horizon = [0.75 + 0.2 * haze, 0.80 + 0.12 * haze, 0.88 - 0.15 * haze];
                    let blend = elevation.powf(0.55);
                    let sun_dot = (ray[0] * sun_vector[0] + ray[1] * sun_vector[1] + ray[2] * sun_vector[2]).max(0.0);
                    let sun_glow = sun_dot.powf(16.0) * 0.45 + sun_dot.powf(256.0) * 2.5;
                    [
                        horizon[0] + (zenith[0] - horizon[0]) * blend + sun_glow,
                        horizon[1] + (zenith[1] - horizon[1]) * blend + sun_glow * 0.92,
                        horizon[2] + (zenith[2] - horizon[2]) * blend + sun_glow * 0.75,
                    ]
                };
                for lane in &mut color {
                    *lane = (*lane * parameters.exposure + parameters.brightness).max(0.0);
                    if parameters.gamma > 0.01 {
                        *lane = lane.powf(1.0 / parameters.gamma);
                    }
                }
                let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
                for lane in &mut color {
                    *lane = (luma + (*lane - luma) * parameters.saturation).max(0.0);
                }
                pixels.push([color[0], color[1], color[2], 1.0]);
            }
        }
    }
    let name = texture_name(this, 0);
    store_generated_texture(this, name, side, face_height * 6, 4, encoding, true, &pixels);
}

pub(super) fn cube_face_direction(face: usize, horizontal: f32, vertical: f32) -> [f32; 3] {
    let raw = match face {
        0 => [1.0, vertical, -horizontal],
        1 => [-1.0, vertical, horizontal],
        2 => [horizontal, 1.0, -vertical],
        3 => [horizontal, -1.0, vertical],
        4 => [horizontal, vertical, 1.0],
        _ => [-horizontal, vertical, -1.0],
    };
    let length = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt().max(1e-6);
    [raw[0] / length, raw[1] / length, raw[2] / length]
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn sky_init_short(
    this: Id,
    _: Sel,
    name: Id,
    encoding: isize,
    dimensions: int32x2_t,
    turbidity: f32,
    sun_elevation: f32,
    upper_scattering: f32,
    ground_albedo: f32,
) -> Id {
    sky_init_full(
        this,
        0,
        name,
        encoding,
        dimensions,
        turbidity,
        sun_elevation,
        0.0,
        upper_scattering,
        ground_albedo,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn sky_init_full(
    this: Id,
    _: Sel,
    name: Id,
    encoding: isize,
    dimensions: int32x2_t,
    turbidity: f32,
    sun_elevation: f32,
    sun_azimuth: f32,
    upper_scattering: f32,
    ground_albedo: f32,
) -> Id {
    texture_init(this, 0);
    texture_set_name(this, 0, name);
    let size = from_int2(dimensions);
    let width = size[0].max(8) as usize;
    let height = size[1].max((width * 6) as i32) as usize;
    TEXTURES.set(
        this,
        TextureState {
            width,
            height,
            channel_count: 4,
            channel_encoding: encoding,
            row_stride: (width * 4 * encoding_channel_bytes(encoding)) as isize,
            is_cube: true,
            has_alpha: true,
            pixels: Vec::new(),
        },
    );
    SKY_PARAMETERS.set(
        this,
        SkyParameters {
            turbidity,
            sun_elevation: sun_elevation.clamp(-PI * 0.5, PI * 0.5),
            sun_azimuth,
            upper_atmosphere_scattering: upper_scattering,
            ground_albedo,
            ..SkyParameters::default()
        },
    );
    render_sky_cube(this);
    this
}

pub(super) extern "C" fn sky_update(this: Id, _: Sel) {
    render_sky_cube(this);
}

pub(super) extern "C" fn sky_turbidity(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.turbidity).unwrap_or(0.25)
}
pub(super) extern "C" fn sky_set_turbidity(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.turbidity = value);
}
pub(super) extern "C" fn sky_sun_elevation(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.sun_elevation).unwrap_or(0.5)
}
pub(super) extern "C" fn sky_set_sun_elevation(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.sun_elevation = value);
}
pub(super) extern "C" fn sky_sun_azimuth(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.sun_azimuth).unwrap_or(0.0)
}
pub(super) extern "C" fn sky_set_sun_azimuth(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.sun_azimuth = value);
}
pub(super) extern "C" fn sky_scattering(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS
        .read(this, |state| state.upper_atmosphere_scattering)
        .unwrap_or(0.5)
}
pub(super) extern "C" fn sky_set_scattering(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.upper_atmosphere_scattering = value);
}
pub(super) extern "C" fn sky_albedo(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.ground_albedo).unwrap_or(0.3)
}
pub(super) extern "C" fn sky_set_albedo(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.ground_albedo = value);
}
pub(super) extern "C" fn sky_horizon(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS
        .read(this, |state| state.horizon_elevation)
        .unwrap_or(0.0)
}
pub(super) extern "C" fn sky_set_horizon(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.horizon_elevation = value);
}
pub(super) extern "C" fn sky_ground_color(this: Id, _: Sel) -> Id {
    property_get(this, "groundColor").unwrap_or(0) as Id
}
pub(super) extern "C" fn sky_set_ground_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "groundColor", color);
    let rgba = cg_color_to_rgba(color, [0.3, 0.28, 0.25, 1.0]);
    SKY_PARAMETERS.with(this, |state| state.ground_color = rgba);
}
pub(super) extern "C" fn sky_gamma(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.gamma).unwrap_or(1.0)
}
pub(super) extern "C" fn sky_set_gamma(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.gamma = value);
}
pub(super) extern "C" fn sky_exposure(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.exposure).unwrap_or(1.0)
}
pub(super) extern "C" fn sky_set_exposure(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.exposure = value);
}
pub(super) extern "C" fn sky_brightness(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.brightness).unwrap_or(0.0)
}
pub(super) extern "C" fn sky_set_brightness(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.brightness = value);
}
pub(super) extern "C" fn sky_contrast(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.contrast).unwrap_or(0.0)
}
pub(super) extern "C" fn sky_set_contrast(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.contrast = value);
}
pub(super) extern "C" fn sky_saturation(this: Id, _: Sel) -> f32 {
    SKY_PARAMETERS.read(this, |state| state.saturation).unwrap_or(1.0)
}
pub(super) extern "C" fn sky_set_saturation(this: Id, _: Sel, value: f32) {
    SKY_PARAMETERS.with(this, |state| state.saturation = value);
}
pub(super) extern "C" fn sky_hdr_compression(this: Id, _: Sel) -> float32x2_t {
    to_float2(
        SKY_PARAMETERS
            .read(this, |state| state.hdr_compression)
            .unwrap_or([0.0, 1.0]),
    )
}
pub(super) extern "C" fn sky_set_hdr_compression(this: Id, _: Sel, value: float32x2_t) {
    let pair = from_float2(value);
    SKY_PARAMETERS.with(this, |state| state.hdr_compression = pair);
}

// ----- Filter and Sampler -----

pub(super) extern "C" fn filter_horizontal_wrap(this: Id, _: Sel) -> usize {
    property_get(this, "sWrapMode").unwrap_or(0) as usize
}
pub(super) extern "C" fn filter_set_horizontal_wrap(this: Id, _: Sel, mode: usize) {
    property_set(this, "sWrapMode", mode as u64);
}
pub(super) extern "C" fn filter_vertical_wrap(this: Id, _: Sel) -> usize {
    property_get(this, "tWrapMode").unwrap_or(0) as usize
}
pub(super) extern "C" fn filter_set_vertical_wrap(this: Id, _: Sel, mode: usize) {
    property_set(this, "tWrapMode", mode as u64);
}
pub(super) extern "C" fn filter_depth_wrap(this: Id, _: Sel) -> usize {
    property_get(this, "rWrapMode").unwrap_or(0) as usize
}
pub(super) extern "C" fn filter_set_depth_wrap(this: Id, _: Sel, mode: usize) {
    property_set(this, "rWrapMode", mode as u64);
}
pub(super) extern "C" fn filter_min(this: Id, _: Sel) -> usize {
    property_get(this, "minFilter").unwrap_or(1) as usize
}
pub(super) extern "C" fn filter_set_min(this: Id, _: Sel, mode: usize) {
    property_set(this, "minFilter", mode as u64);
}
pub(super) extern "C" fn filter_mag(this: Id, _: Sel) -> usize {
    property_get(this, "magFilter").unwrap_or(1) as usize
}
pub(super) extern "C" fn filter_set_mag(this: Id, _: Sel, mode: usize) {
    property_set(this, "magFilter", mode as u64);
}
pub(super) extern "C" fn filter_mip(this: Id, _: Sel) -> usize {
    property_get(this, "mipFilter").unwrap_or(2) as usize
}
pub(super) extern "C" fn filter_set_mip(this: Id, _: Sel, mode: usize) {
    property_set(this, "mipFilter", mode as u64);
}
