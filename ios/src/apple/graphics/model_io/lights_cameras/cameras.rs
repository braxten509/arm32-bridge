//! The methods of cameras and stereoscopic cameras.
//!
//! Used by `super` (`lights_cameras`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;
use crate::apple::shared::vector_groups::ask_vectors;

pub(super) extern "C" fn camera_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    CAMERAS.set(this, CameraState::default());
    ensure_camera_transform(this);
    this
}

pub(super) extern "C" fn camera_projection_matrix(this: Id, _: Sel) -> Float4x4 {
    let state = CAMERAS.read(this, Clone::clone).unwrap_or_default();
    to_float4x4(projection_matrix_for(&state, 0.0))
}

pub(super) extern "C" fn camera_projection(this: Id, _: Sel) -> usize {
    CAMERAS
        .read(this, |state| state.projection)
        .unwrap_or(PROJECTION_PERSPECTIVE)
}
pub(super) extern "C" fn camera_set_projection(this: Id, _: Sel, value: usize) {
    CAMERAS.with(this, |state| state.projection = value);
}
pub(super) extern "C" fn camera_near(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.near_visibility).unwrap_or(0.1)
}
pub(super) extern "C" fn camera_set_near(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.near_visibility = value);
}
pub(super) extern "C" fn camera_far(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.far_visibility).unwrap_or(1000.0)
}
pub(super) extern "C" fn camera_set_far(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.far_visibility = value);
}
pub(super) extern "C" fn camera_world_scale(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.world_to_meters).unwrap_or(1.0)
}
pub(super) extern "C" fn camera_set_world_scale(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.world_to_meters = value);
}
pub(super) extern "C" fn camera_focal_length(this: Id, _: Sel) -> f32 {
    CAMERAS
        .read(this, |state| state.focal_length)
        .unwrap_or(DEFAULT_FOCAL_LENGTH)
}
pub(super) extern "C" fn camera_set_focal_length(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.focal_length = value.max(1e-3));
}
pub(super) extern "C" fn camera_field_of_view(this: Id, _: Sel) -> f32 {
    CAMERAS
        .read(this, |state| {
            2.0 * (state.sensor_vertical_aperture / (2.0 * state.focal_length.max(1e-4)))
                .atan()
                .to_degrees()
        })
        .unwrap_or(54.0)
}
pub(super) extern "C" fn camera_set_field_of_view(this: Id, _: Sel, degrees: f32) {
    CAMERAS.with(this, |state| {
        let radians = degrees.clamp(1.0, 179.0).to_radians();
        state.focal_length = (state.sensor_vertical_aperture / (2.0 * (radians * 0.5).tan())).max(1e-3);
    });
}
pub(super) extern "C" fn camera_sensor_vertical(this: Id, _: Sel) -> f32 {
    CAMERAS
        .read(this, |state| state.sensor_vertical_aperture)
        .unwrap_or(24.0)
}
pub(super) extern "C" fn camera_set_sensor_vertical(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.sensor_vertical_aperture = value.max(1e-4));
}
pub(super) extern "C" fn camera_sensor_aspect(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.sensor_aspect).unwrap_or(1.5)
}
pub(super) extern "C" fn camera_set_sensor_aspect(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.sensor_aspect = value.max(1e-4));
}
pub(super) extern "C" fn camera_sensor_enlargement(this: Id, _: Sel) -> float32x2_t {
    to_float2(
        CAMERAS
            .read(this, |state| state.sensor_enlargement)
            .unwrap_or([1.0, 1.0]),
    )
}
pub(super) extern "C" fn camera_set_sensor_enlargement(this: Id, _: Sel, value: float32x2_t) {
    CAMERAS.with(this, |state| state.sensor_enlargement = from_float2(value));
}
pub(super) extern "C" fn camera_sensor_shift(this: Id, _: Sel) -> float32x2_t {
    to_float2(CAMERAS.read(this, |state| state.sensor_shift).unwrap_or([0.0, 0.0]))
}
pub(super) extern "C" fn camera_set_sensor_shift(this: Id, _: Sel, value: float32x2_t) {
    CAMERAS.with(this, |state| state.sensor_shift = from_float2(value));
}
pub(super) extern "C" fn camera_focus_distance(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.focus_distance).unwrap_or(2.5)
}
pub(super) extern "C" fn camera_set_focus_distance(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.focus_distance = value);
}
pub(super) extern "C" fn camera_aperture_stop(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.aperture_stop).unwrap_or(5.6)
}
pub(super) extern "C" fn camera_set_aperture_stop(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.aperture_stop = value);
}
pub(super) extern "C" fn camera_blades(this: Id, _: Sel) -> usize {
    CAMERAS.read(this, |state| state.aperture_blades).unwrap_or(0)
}
pub(super) extern "C" fn camera_set_blades(this: Id, _: Sel, value: usize) {
    CAMERAS.with(this, |state| state.aperture_blades = value);
}
pub(super) extern "C" fn camera_max_confusion(this: Id, _: Sel) -> f32 {
    CAMERAS
        .read(this, |state| state.max_circle_of_confusion)
        .unwrap_or(0.05)
}
pub(super) extern "C" fn camera_set_max_confusion(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.max_circle_of_confusion = value);
}
pub(super) extern "C" fn camera_shutter(this: Id, _: Sel) -> f64 {
    CAMERAS.read(this, |state| state.shutter_open).unwrap_or(0.016)
}
pub(super) extern "C" fn camera_set_shutter(this: Id, _: Sel, value: f64) {
    CAMERAS.with(this, |state| state.shutter_open = value);
}
pub(super) extern "C" fn camera_barrel(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.barrel_distortion).unwrap_or(0.0)
}
pub(super) extern "C" fn camera_set_barrel(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.barrel_distortion = value);
}
pub(super) extern "C" fn camera_fisheye(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.fisheye_distortion).unwrap_or(0.0)
}
pub(super) extern "C" fn camera_set_fisheye(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.fisheye_distortion = value);
}
pub(super) extern "C" fn camera_vignetting(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.optical_vignetting).unwrap_or(0.0)
}
pub(super) extern "C" fn camera_set_vignetting(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.optical_vignetting = value);
}
pub(super) extern "C" fn camera_chromatic(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.chromatic_aberration).unwrap_or(0.0)
}
pub(super) extern "C" fn camera_set_chromatic(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.chromatic_aberration = value);
}
pub(super) extern "C" fn camera_flash(this: Id, _: Sel) -> float32x4_t {
    to_float3(CAMERAS.read(this, |state| state.flash).unwrap_or([0.0; 3]))
}
pub(super) extern "C" fn camera_set_flash(this: Id, _: Sel, value: float32x4_t) {
    CAMERAS.with(this, |state| state.flash = from_float3(value));
}
pub(super) extern "C" fn camera_exposure(this: Id, _: Sel) -> float32x4_t {
    to_float3(CAMERAS.read(this, |state| state.exposure).unwrap_or([1.0; 3]))
}
pub(super) extern "C" fn camera_set_exposure(this: Id, _: Sel, value: float32x4_t) {
    CAMERAS.with(this, |state| state.exposure = from_float3(value));
}
pub(super) extern "C" fn camera_exposure_compression(this: Id, _: Sel) -> float32x2_t {
    to_float2(
        CAMERAS
            .read(this, |state| state.exposure_compression)
            .unwrap_or([1.0, 0.0]),
    )
}
pub(super) extern "C" fn camera_set_exposure_compression(this: Id, _: Sel, value: float32x2_t) {
    CAMERAS.with(this, |state| state.exposure_compression = from_float2(value));
}

pub(super) fn ensure_camera_transform(camera: Id) -> Id {
    let existing = runtime::send(camera, "transform", &[]);
    if existing != 0 {
        return existing;
    }
    let created = alloc_model("MDLTransform");
    runtime::send(camera, "setTransform:", &[created]);
    counted::release(created);
    runtime::send(camera, "transform", &[])
}

/// How much farther than needed the camera stands to frame a box, and how near it then sees.
const FRAME_MARGIN: f32 = 1.05;
const FRAME_NEAR: f32 = 0.070_710_68;

pub(super) extern "C" fn camera_look_at(this: Id, _: Sel, focus: float32x4_t) {
    let origin = camera_place(this);
    camera_look_at_from(this, 0, focus, origin);
}

/// Where the camera is.
fn camera_place(this: Id) -> float32x4_t {
    let transform = ensure_camera_transform(this);
    let selector = runtime::sel("translation");
    if let Some(implementation) = runtime::imp_for(transform, selector) {
        let call: extern "C" fn(Id, Sel) -> float32x4_t = unsafe { std::mem::transmute(implementation) };
        call(transform, selector)
    } else {
        to_float3([0.0, 0.0, 0.0])
    }
}

pub(super) extern "C" fn camera_look_at_from(this: Id, _: Sel, focus: float32x4_t, eye: float32x4_t) {
    let target = from_float3(focus);
    let origin = from_float3(eye);
    let forward = normalize_triple([origin[0] - target[0], origin[1] - target[1], origin[2] - target[2]]);
    let up_hint = if forward[1].abs() > 0.99 {
        [0.0, 0.0, -1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let right = normalize_triple(cross_triple(up_hint, forward));
    let up = cross_triple(forward, right);
    let matrix = [
        [right[0], right[1], right[2], 0.0],
        [up[0], up[1], up[2], 0.0],
        [forward[0], forward[1], forward[2], 0.0],
        [origin[0], origin[1], origin[2], 1.0],
    ];
    let transform = ensure_camera_transform(this);
    let selector = runtime::sel("setMatrix:");
    if let Some(implementation) = runtime::imp_for(transform, selector) {
        // SAFETY: `setMatrix:` takes a `matrix_float4x4`, a column in each of four registers.
        let call: extern "C" fn(Id, Sel, float32x4_t, float32x4_t, float32x4_t, float32x4_t) =
            unsafe { std::mem::transmute(implementation) };
        let [first, second, third, fourth] = to_float4x4(matrix).columns;
        call(transform, selector, first, second, third, fourth);
    }
}

pub(super) extern "C" fn camera_frame_bounds(
    this: Id,
    _: Sel,
    max_bounds: float32x4_t,
    min_bounds: float32x4_t,
    set_near_far: bool,
) {
    let minimum = from_float3(min_bounds);
    let maximum = from_float3(max_bounds);
    let center = [
        (minimum[0] + maximum[0]) * 0.5,
        (minimum[1] + maximum[1]) * 0.5,
        (minimum[2] + maximum[2]) * 0.5,
    ];
    let extent = [
        (maximum[0] - minimum[0]) * 0.5,
        (maximum[1] - minimum[1]) * 0.5,
        (maximum[2] - minimum[2]) * 0.5,
    ];
    let radius = (extent[0] * extent[0] + extent[1] * extent[1] + extent[2] * extent[2])
        .sqrt()
        .max(0.01);
    let fov_radians = camera_field_of_view(this, 0).clamp(5.0, 170.0).to_radians();
    let distance = FRAME_MARGIN * radius / (fov_radians * 0.5).sin().max(0.05);
    // Apple keeps the side the camera looks from, but measures the distance from the origin.
    let eye = from_float3(camera_place(this));
    let from_center = [eye[0] - center[0], eye[1] - center[1], eye[2] - center[2]];
    let direction = if from_center == [0.0; 3] {
        [0.0, 0.0, 1.0]
    } else {
        normalize_triple(from_center)
    };
    let place = direction.map(|side| side * distance);
    camera_look_at_from(this, 0, to_float3(center), to_float3(place));
    if set_near_far {
        let [x, y, z] = [place[0] - center[0], place[1] - center[1], place[2] - center[2]];
        camera_set_near(this, 0, FRAME_NEAR);
        camera_set_far(this, 0, (x * x + y * y + z * z).sqrt() + radius * 2.5);
    }
}

pub(super) extern "C" fn camera_ray_to(this: Id, _: Sel, pixel: int32x2_t, viewport: int32x2_t) -> float32x4_t {
    let point = from_int2(pixel);
    let size = from_int2(viewport);
    let clip_x = f64::from((2.0 * (point[0] as f32 + 0.5) / size[0].max(1) as f32) - 1.0);
    let clip_y = f64::from(1.0 - (2.0 * (point[1] as f32 + 0.5) / size[1].max(1) as f32));
    let projection = float4x4_to_double(from_float4x4(camera_projection_matrix(this, 0)));
    let inverse = invert_double4x4(projection);
    let view_x = inverse[0][0] * clip_x + inverse[1][0] * clip_y - inverse[2][0] + inverse[3][0];
    let view_y = inverse[0][1] * clip_x + inverse[1][1] * clip_y - inverse[2][1] + inverse[3][1];
    let view_z = inverse[0][2] * clip_x + inverse[1][2] * clip_y - inverse[2][2] + inverse[3][2];
    to_float3(normalize_triple([view_x as f32, view_y as f32, view_z as f32]))
}

pub(super) extern "C" fn camera_bokeh_kernel(this: Id, _: Sel, size: int32x2_t) -> Id {
    let dims = from_int2(size);
    let width = dims[0].max(1) as usize;
    let height = dims[1].max(1) as usize;
    let blades = camera_blades(this, 0);
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        let norm_y = (2.0 * (y as f32 + 0.5) / height as f32) - 1.0;
        for x in 0..width {
            let norm_x = (2.0 * (x as f32 + 0.5) / width as f32) - 1.0;
            let radius = (norm_x * norm_x + norm_y * norm_y).sqrt();
            let inside = if blades >= 3 {
                let sector = 2.0 * PI / blades as f32;
                let angle = norm_y.atan2(norm_x).rem_euclid(sector) - sector * 0.5;
                radius * angle.cos() <= (sector * 0.5).cos()
            } else {
                radius <= 1.0
            };
            let shade = if inside { 255u8 } else { 0u8 };
            let start = (y * width + x) * 4;
            pixels[start] = shade;
            pixels[start + 1] = shade;
            pixels[start + 2] = shade;
            pixels[start + 3] = 255;
        }
    }
    let raw = data::make(&pixels);
    let texture = alloc_model("MDLTexture");
    let selector =
        runtime::sel("initWithData:topLeftOrigin:name:dimensions:rowStride:channelCount:channelEncoding:isCube:");
    if let Some(implementation) = runtime::imp_for(texture, selector) {
        let init_call: extern "C" fn(Id, Sel, Id, bool, Id, int32x2_t, isize, usize, isize, bool) -> Id =
            unsafe { std::mem::transmute(implementation) };
        init_call(texture, selector, raw, true, 0, size, (width * 4) as isize, 4, 1, false);
    }
    counted::release(raw);
    counted::autorelease(texture)
}

// ----- MDLStereoscopicCamera -----

pub(super) extern "C" fn stereo_pupil_distance(this: Id, _: Sel) -> f32 {
    CAMERAS
        .read(this, |state| state.inter_pupillary_distance)
        .unwrap_or(63.0)
}
pub(super) extern "C" fn stereo_set_pupil_distance(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.inter_pupillary_distance = value);
}
pub(super) extern "C" fn stereo_left_vergence(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.left_vergence).unwrap_or(0.0)
}
pub(super) extern "C" fn stereo_set_left_vergence(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.left_vergence = value);
}
pub(super) extern "C" fn stereo_right_vergence(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.right_vergence).unwrap_or(0.0)
}
pub(super) extern "C" fn stereo_set_right_vergence(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.right_vergence = value);
}
pub(super) extern "C" fn stereo_overlap(this: Id, _: Sel) -> f32 {
    CAMERAS.read(this, |state| state.overlap).unwrap_or(0.0)
}
pub(super) extern "C" fn stereo_set_overlap(this: Id, _: Sel, value: f32) {
    CAMERAS.with(this, |state| state.overlap = value);
}

pub(super) fn stereo_eye_view(this: Id, sign: f64) -> Float4x4 {
    let state = CAMERAS.read(this, Clone::clone).unwrap_or_default();
    let half_eye = f64::from(state.inter_pupillary_distance) * 0.0005 * sign;
    let angle = f64::from(if sign < 0.0 {
        state.left_vergence
    } else {
        state.right_vergence
    })
    .to_radians();
    let (sin_angle, cos_angle) = angle.sin_cos();
    let eye_offset = [
        [cos_angle, 0.0, -sin_angle, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sin_angle, 0.0, cos_angle, 0.0],
        [half_eye, 0.0, 0.0, 1.0],
    ];
    let transform = runtime::send(this, "transform", &[]);
    let world = if transform != 0 {
        let selector = runtime::sel("matrix");
        if let Some(implementation) = runtime::imp_for(transform, selector) {
            // SAFETY: `matrix` takes nothing and answers a `matrix_float4x4`.
            let columns = unsafe { ask_vectors(implementation, transform, selector, 0.0) };
            float4x4_to_double(from_float4x4(Float4x4 { columns }))
        } else {
            super::super::IDENTITY_DOUBLE4X4
        }
    } else {
        super::super::IDENTITY_DOUBLE4X4
    };
    let combined = multiply_double4x4(world, eye_offset);
    to_float4x4(double4x4_to_float(invert_double4x4(combined)))
}

pub(super) extern "C" fn stereo_left_view(this: Id, _: Sel) -> Float4x4 {
    stereo_eye_view(this, -1.0)
}
pub(super) extern "C" fn stereo_right_view(this: Id, _: Sel) -> Float4x4 {
    stereo_eye_view(this, 1.0)
}
pub(super) extern "C" fn stereo_left_projection(this: Id, _: Sel) -> Float4x4 {
    let state = CAMERAS.read(this, Clone::clone).unwrap_or_default();
    to_float4x4(projection_matrix_for(&state, -state.overlap * 0.5))
}
pub(super) extern "C" fn stereo_right_projection(this: Id, _: Sel) -> Float4x4 {
    let state = CAMERAS.read(this, Clone::clone).unwrap_or_default();
    to_float4x4(projection_matrix_for(&state, state.overlap * 0.5))
}

// ----- Lights and Probes -----
