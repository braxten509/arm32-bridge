//! ModelIO cameras, stereoscopic cameras, physically plausible/area/photometric lights, and light probes.
//!
//! Used by `super::{asset, formats, register}` for camera projection matrices, picking rays, bokeh kernels,
//! light falloff, IES profiles and light probes. Uses `super`, `apple::graphics::drawing`, `apple::shared`
//! and the runtime.
//!
//! Main parts, in order: camera and light state types, `register`, camera projection/ray/framing
//! math, stereoscopic camera methods, and light / IES / spherical harmonics probe handlers.

use std::arch::aarch64::{float32x2_t, float32x4_t, int32x2_t};
use std::f32::consts::PI;

use super::textures::{cg_color_to_rgba, kelvin_to_rgb, texture_as_rgba8, texture_snapshot, ENCODING_FLOAT16};
use super::{
    alloc_model, define_model_class, double4x4_to_float, float4x4_to_double, from_float2, from_float3, from_float4x4,
    from_int2, invert_double4x4, multiply_double4x4, to_float2, to_float3, to_float4x4, to_int2, BoundingBox, Float4x4,
    PerObject,
};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod cameras;
use cameras::*;
mod lights;
use lights::*;

const PROJECTION_PERSPECTIVE: usize = 0;
const PROJECTION_ORTHOGRAPHIC: usize = 1;

#[derive(Clone)]
struct CameraState {
    projection: usize,
    near_visibility: f32,
    far_visibility: f32,
    world_to_meters: f32,
    focal_length: f32,
    sensor_vertical_aperture: f32,
    sensor_aspect: f32,
    sensor_enlargement: [f32; 2],
    sensor_shift: [f32; 2],
    focus_distance: f32,
    aperture_stop: f32,
    aperture_blades: usize,
    max_circle_of_confusion: f32,
    shutter_open: f64,
    barrel_distortion: f32,
    fisheye_distortion: f32,
    optical_vignetting: f32,
    chromatic_aberration: f32,
    flash: [f32; 3],
    exposure: [f32; 3],
    exposure_compression: [f32; 2],
    inter_pupillary_distance: f32,
    left_vergence: f32,
    right_vergence: f32,
    overlap: f32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            projection: PROJECTION_PERSPECTIVE,
            near_visibility: 0.1,
            far_visibility: 1000.0,
            world_to_meters: 1.0,
            focal_length: 50.0,
            sensor_vertical_aperture: 24.0,
            sensor_aspect: 1.5,
            sensor_enlargement: [1.0, 1.0],
            sensor_shift: [0.0, 0.0],
            focus_distance: 2.5,
            aperture_stop: 5.6,
            aperture_blades: 0,
            max_circle_of_confusion: 0.05,
            shutter_open: 0.016,
            barrel_distortion: 0.0,
            fisheye_distortion: 0.0,
            optical_vignetting: 0.0,
            chromatic_aberration: 0.0,
            flash: [0.0, 0.0, 0.0],
            exposure: [1.0, 1.0, 1.0],
            exposure_compression: [1.0, 0.0],
            inter_pupillary_distance: 63.0,
            left_vergence: 0.0,
            right_vergence: 0.0,
            overlap: 0.0,
        }
    }
}

/// What baking a light map needs of a light.
pub(super) struct BakedLight {
    pub kind: usize,
    pub color: [f32; 3],
    pub lumens: f32,
    pub inner_cone_angle: f32,
    pub outer_cone_angle: f32,
    pub attenuation_start: f32,
    pub attenuation_end: f32,
}

pub(super) fn light_for_baking(light: Id) -> BakedLight {
    let state = LIGHTS.read(light, Clone::clone).unwrap_or_default();
    BakedLight {
        kind: state.light_type,
        color: state.color_rgb,
        lumens: state.lumens,
        inner_cone_angle: state.inner_cone_angle,
        outer_cone_angle: state.outer_cone_angle,
        attenuation_start: state.attenuation_start,
        attenuation_end: state.attenuation_end,
    }
}

#[derive(Clone)]
struct LightState {
    light_type: usize,
    color_rgb: [f32; 3],
    lumens: f32,
    inner_cone_angle: f32,
    outer_cone_angle: f32,
    attenuation_start: f32,
    attenuation_end: f32,
    area_radius: f32,
    aspect: f32,
    super_elliptic_power: [f32; 2],
    ies_intensities: Vec<f32>,
}

impl Default for LightState {
    fn default() -> Self {
        Self {
            light_type: 1,
            color_rgb: [1.0, 1.0, 1.0],
            lumens: 1000.0,
            inner_cone_angle: 90.0,
            outer_cone_angle: 90.0,
            attenuation_start: 1.0,
            attenuation_end: 100.0,
            area_radius: 0.5,
            aspect: 1.0,
            super_elliptic_power: [1.0, 1.0],
            ies_intensities: Vec::new(),
        }
    }
}

static CAMERAS: PerObject<CameraState> = PerObject::new();
static LIGHTS: PerObject<LightState> = PerObject::new();

/// Registers `MDLCamera`, `MDLStereoscopicCamera`, `MDLLight`, its subclasses, and `MDLLightProbe`.
pub(super) fn register() {
    let camera = define_model_class("MDLCamera", "MDLObject", &[]);
    methods(
        camera,
        &[
            ("init", camera_init as usize),
            ("projectionMatrix", camera_projection_matrix as usize),
            ("projection", camera_projection as usize),
            ("setProjection:", camera_set_projection as usize),
            ("nearVisibilityDistance", camera_near as usize),
            ("setNearVisibilityDistance:", camera_set_near as usize),
            ("farVisibilityDistance", camera_far as usize),
            ("setFarVisibilityDistance:", camera_set_far as usize),
            ("worldToMetersConversionScale", camera_world_scale as usize),
            ("setWorldToMetersConversionScale:", camera_set_world_scale as usize),
            ("focalLength", camera_focal_length as usize),
            ("setFocalLength:", camera_set_focal_length as usize),
            ("fieldOfView", camera_field_of_view as usize),
            ("setFieldOfView:", camera_set_field_of_view as usize),
            ("sensorVerticalAperture", camera_sensor_vertical as usize),
            ("setSensorVerticalAperture:", camera_set_sensor_vertical as usize),
            ("sensorAspect", camera_sensor_aspect as usize),
            ("setSensorAspect:", camera_set_sensor_aspect as usize),
            ("sensorEnlargement", camera_sensor_enlargement as usize),
            ("setSensorEnlargement:", camera_set_sensor_enlargement as usize),
            ("sensorShift", camera_sensor_shift as usize),
            ("setSensorShift:", camera_set_sensor_shift as usize),
            ("focusDistance", camera_focus_distance as usize),
            ("setFocusDistance:", camera_set_focus_distance as usize),
            ("fStop", camera_aperture_stop as usize),
            ("setFStop:", camera_set_aperture_stop as usize),
            ("apertureBladeCount", camera_blades as usize),
            ("setApertureBladeCount:", camera_set_blades as usize),
            ("maximumCircleOfConfusion", camera_max_confusion as usize),
            ("setMaximumCircleOfConfusion:", camera_set_max_confusion as usize),
            ("shutterOpenInterval", camera_shutter as usize),
            ("setShutterOpenInterval:", camera_set_shutter as usize),
            ("barrelDistortion", camera_barrel as usize),
            ("setBarrelDistortion:", camera_set_barrel as usize),
            ("fisheyeDistortion", camera_fisheye as usize),
            ("setFisheyeDistortion:", camera_set_fisheye as usize),
            ("opticalVignetting", camera_vignetting as usize),
            ("setOpticalVignetting:", camera_set_vignetting as usize),
            ("chromaticAberration", camera_chromatic as usize),
            ("setChromaticAberration:", camera_set_chromatic as usize),
            ("flash", camera_flash as usize),
            ("setFlash:", camera_set_flash as usize),
            ("exposure", camera_exposure as usize),
            ("setExposure:", camera_set_exposure as usize),
            ("exposureCompression", camera_exposure_compression as usize),
            ("setExposureCompression:", camera_set_exposure_compression as usize),
            ("lookAt:", camera_look_at as usize),
            ("lookAt:from:", camera_look_at_from as usize),
            ("frameBoundingBox:setNearAndFar:", camera_frame_bounds as usize),
            ("rayTo:forViewPort:", camera_ray_to as usize),
            ("bokehKernelWithSize:", camera_bokeh_kernel as usize),
        ],
    );

    let stereo = define_model_class("MDLStereoscopicCamera", "MDLCamera", &[]);
    methods(
        stereo,
        &[
            ("interPupillaryDistance", stereo_pupil_distance as usize),
            ("setInterPupillaryDistance:", stereo_set_pupil_distance as usize),
            ("leftVergence", stereo_left_vergence as usize),
            ("setLeftVergence:", stereo_set_left_vergence as usize),
            ("rightVergence", stereo_right_vergence as usize),
            ("setRightVergence:", stereo_set_right_vergence as usize),
            ("overlap", stereo_overlap as usize),
            ("setOverlap:", stereo_set_overlap as usize),
            ("leftViewMatrix", stereo_left_view as usize),
            ("rightViewMatrix", stereo_right_view as usize),
            ("leftProjectionMatrix", stereo_left_projection as usize),
            ("rightProjectionMatrix", stereo_right_projection as usize),
        ],
    );

    let light = define_model_class("MDLLight", "MDLObject", &[]);
    methods(
        light,
        &[
            ("lightType", light_type as usize),
            ("setLightType:", light_set_type as usize),
            ("colorSpace", light_color_space as usize),
            ("setColorSpace:", light_set_color_space as usize),
            ("irradianceAtPoint:", light_irradiance as usize),
            ("irradianceAtPoint:colorSpace:", light_irradiance_space as usize),
        ],
    );

    let physical_light = define_model_class("MDLPhysicallyPlausibleLight", "MDLLight", &[]);
    methods(
        physical_light,
        &[
            ("color", physical_light_color as usize),
            ("setColor:", physical_light_set_color as usize),
            ("setColorByTemperature:", physical_light_set_temperature as usize),
            ("lumens", physical_light_lumens as usize),
            ("setLumens:", physical_light_set_lumens as usize),
            ("innerConeAngle", physical_light_inner_cone as usize),
            ("setInnerConeAngle:", physical_light_set_inner_cone as usize),
            ("outerConeAngle", physical_light_outer_cone as usize),
            ("setOuterConeAngle:", physical_light_set_outer_cone as usize),
            ("attenuationStartDistance", physical_light_attenuation_start as usize),
            (
                "setAttenuationStartDistance:",
                physical_light_set_attenuation_start as usize,
            ),
            ("attenuationEndDistance", physical_light_attenuation_end as usize),
            (
                "setAttenuationEndDistance:",
                physical_light_set_attenuation_end as usize,
            ),
        ],
    );

    let area_light = define_model_class("MDLAreaLight", "MDLPhysicallyPlausibleLight", &[]);
    methods(
        area_light,
        &[
            ("areaRadius", area_radius as usize),
            ("setAreaRadius:", area_set_radius as usize),
            ("aspect", area_aspect as usize),
            ("setAspect:", area_set_aspect as usize),
            ("superEllipticPower", area_super_elliptic as usize),
            ("setSuperEllipticPower:", area_set_super_elliptic as usize),
        ],
    );

    let photometric = define_model_class("MDLPhotometricLight", "MDLPhysicallyPlausibleLight", &[]);
    methods(
        photometric,
        &[
            ("initWithIESProfile:", photometric_init_profile as usize),
            ("generateCubemapFromLight:", photometric_generate_cubemap as usize),
            (
                "generateSphericalHarmonicsFromLight:",
                photometric_generate_harmonics as usize,
            ),
            ("generateTexture:", photometric_generate_texture as usize),
            ("lightCubeMap", photometric_cube_map as usize),
            ("sphericalHarmonicsLevel", photometric_harmonics_level as usize),
            (
                "sphericalHarmonicsCoefficients",
                photometric_harmonics_coefficients as usize,
            ),
        ],
    );

    let probe = define_model_class("MDLLightProbe", "MDLObject", &[]);
    class_methods(
        probe,
        &[(
            "lightProbeWithTextureSize:forLocation:lightsToConsider:objectsToConsider:reflectiveCubemap:irradianceCubemap:",
            probe_factory as usize,
        )],
    );
    methods(
        probe,
        &[
            ("initWithReflectiveTexture:irradianceTexture:", probe_init as usize),
            ("reflectiveTexture", probe_reflective as usize),
            ("irradianceTexture", probe_irradiance as usize),
            ("sphericalHarmonicsLevel", probe_harmonics_level as usize),
            ("sphericalHarmonicsCoefficients", probe_harmonics_coefficients as usize),
            (
                "generateSphericalHarmonicsFromIrradiance:",
                probe_generate_harmonics as usize,
            ),
        ],
    );

    runtime::on_object_finished(|dead| {
        CAMERAS.forget(dead);
        LIGHTS.forget(dead);
    });
}

fn projection_matrix_for(state: &CameraState, horizontal_shift: f32) -> [[f32; 4]; 4] {
    let near = state.near_visibility.max(1e-4);
    let far = state.far_visibility.max(near + 1e-3);
    let aspect = state.sensor_aspect.max(1e-4);
    if state.projection == PROJECTION_ORTHOGRAPHIC {
        let half_height = (state.sensor_vertical_aperture * 0.5 / state.sensor_enlargement[1].max(1e-4)).max(1e-4);
        let half_width = half_height * aspect / state.sensor_enlargement[0].max(1e-4);
        let depth = far - near;
        return [
            [1.0 / half_width, 0.0, 0.0, 0.0],
            [0.0, 1.0 / half_height, 0.0, 0.0],
            [0.0, 0.0, -2.0 / depth, 0.0],
            [horizontal_shift, 0.0, -(far + near) / depth, 1.0],
        ];
    }
    let scale_y = (2.0 * state.focal_length / state.sensor_vertical_aperture.max(1e-4)) * state.sensor_enlargement[1];
    let scale_x = (scale_y / aspect) * state.sensor_enlargement[0];
    let depth = far - near;
    [
        [scale_x, 0.0, 0.0, 0.0],
        [0.0, scale_y, 0.0, 0.0],
        [
            state.sensor_shift[0] + horizontal_shift,
            state.sensor_shift[1],
            -(far + near) / depth,
            -1.0,
        ],
        [0.0, 0.0, -(2.0 * far * near) / depth, 0.0],
    ]
}

// ----- MDLCamera handlers -----

define_property!(light_color_space, light_set_color_space, "colorSpace", copy, 0);
