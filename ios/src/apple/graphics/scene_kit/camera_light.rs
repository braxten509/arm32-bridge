//! `SCNCamera` projection math and `SCNLight` type constants and shading parameters.
//!
//! Used by `super::register`, `super::node`, `super::renderer`, and `super::scene_view`. Computes
//! real perspective and orthographic 4x4 projection matrices from camera field-of-view, aspect
//! ratio, near/far planes, and custom overrides, and resolves scene lights for 3D shading.
//!
//! Uses `super::math`, `crate::apple::core_data::string`, `crate::apple::graphics::drawing`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: light-type and camera-default constants, `ResolvedLight`, public
//! `register`, `camera_projection_matrix`, and `resolve_light`, and Objective-C methods for
//! `SCNCamera` and `SCNLight`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::light_space::{color_in_light, warmth_of};
use super::math::{
    matrix4_orthographic, matrix4_perspective, matrix4_transform_direction, vector3_normalize, ScnMatrix4, ScnVector3,
};
use super::shadows::{shadow_of, Shadow};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{copy_settings, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_FIELD_OF_VIEW_DEGREES: f64 = 60.0;
const DEFAULT_Z_NEAR: f64 = 1.0;
const DEFAULT_Z_FAR: f64 = 100.0;
const DEFAULT_ORTHOGRAPHIC_SCALE: f64 = 1.0;
const DEFAULT_LIGHT_INTENSITY: f64 = 1000.0;
const DEFAULT_LIGHT_TEMPERATURE: f64 = 6500.0;
const DEFAULT_SPOT_INNER_ANGLE: f64 = 0.0;
const DEFAULT_SPOT_OUTER_ANGLE: f64 = 45.0;
const DEFAULT_ATTENUATION_FALLOFF: f64 = 2.0;

/// Millimetres of film behind the lens.
const DEFAULT_SENSOR_HEIGHT: f64 = 24.0;

/// Settings that are kept but change nothing in our pictures.
const CAMERA_SETTINGS: &[(&str, Setting)] = &[
    ("projectionDirection", Setting::Integer(0)),
    ("wantsHDR", Setting::Flag(false)),
    ("wantsDepthOfField", Setting::Flag(false)),
    ("wantsExposureAdaptation", Setting::Flag(true)),
    ("exposureOffset", Setting::Number(0.0)),
    ("averageGray", Setting::Number(0.18)),
    ("whitePoint", Setting::Number(1.0)),
    ("minimumExposure", Setting::Number(-15.0)),
    ("maximumExposure", Setting::Number(15.0)),
    ("bloomIntensity", Setting::Number(0.0)),
    ("bloomThreshold", Setting::Number(1.0)),
    ("bloomBlurRadius", Setting::Number(4.0)),
    ("motionBlurIntensity", Setting::Number(0.0)),
    ("vignettingPower", Setting::Number(0.0)),
    ("vignettingIntensity", Setting::Number(0.0)),
    ("colorFringeStrength", Setting::Number(0.0)),
    ("colorFringeIntensity", Setting::Number(1.0)),
    ("saturation", Setting::Number(1.0)),
    ("contrast", Setting::Number(0.0)),
    ("focusDistance", Setting::Number(2.5)),
    ("fStop", Setting::Number(5.6)),
    ("apertureBladeCount", Setting::Integer(6)),
    ("categoryBitMask", Setting::Integer(-1)),
    ("automaticallyAdjustsZRange", Setting::Flag(false)),
];
const LIGHT_SETTINGS: &[(&str, Setting)] = &[
    ("shadowRadius", Setting::Number(3.0)),
    ("shadowColor", Setting::Object),
    ("shadowSampleCount", Setting::Integer(0)),
    ("shadowMode", Setting::Integer(0)),
    ("shadowBias", Setting::Number(1.0)),
    ("shadowCascadeCount", Setting::Integer(1)),
    ("shadowCascadeSplittingFactor", Setting::Number(0.15)),
    ("maximumShadowDistance", Setting::Number(100.0)),
    ("automaticallyAdjustsShadowProjection", Setting::Flag(true)),
    ("forcesBackFaceCasters", Setting::Flag(false)),
    ("sampleDistributedShadowMaps", Setting::Flag(false)),
    ("orthographicScale", Setting::Number(1.0)),
    ("zNear", Setting::Number(1.0)),
    ("zFar", Setting::Number(100.0)),
    ("gobo", Setting::Object),
];

pub const LIGHT_TYPE_AMBIENT: &str = "ambient";
pub const LIGHT_TYPE_OMNI: &str = "omni";
pub const LIGHT_TYPE_DIRECTIONAL: &str = "directional";
pub const LIGHT_TYPE_SPOT: &str = "spot";
pub const LIGHT_TYPE_PROBE: &str = "probe";
pub const LIGHT_TYPE_AREA: &str = "area";
pub const LIGHT_TYPE_IES: &str = "ies";
/// Not one of Apple's: the light of a scene's `lightingEnvironment`, which only physically based materials take.
pub const LIGHT_SURROUNDINGS: &str = "surroundings";
/// The lamp at the camera of a scene that has none; surfaces lit by their surroundings get no light from it.
pub const LIGHT_AT_CAMERA: &str = "camera";

static CUSTOM_PROJECTIONS: Mutex<Option<HashMap<Id, ScnMatrix4>>> = Mutex::new(None);

/// Resolved world-space light descriptor passed into the 3D rasterizer.
#[derive(Clone, Default)]
pub struct ResolvedLight {
    pub kind: String,
    pub color: [f32; 3],
    pub intensity: f32,
    pub position: ScnVector3,
    pub direction: ScnVector3,
    pub attenuation_start: f32,
    pub attenuation_end: f32,
    pub attenuation_falloff: f32,
    pub spot_inner_cosine: f32,
    pub spot_outer_cosine: f32,
    pub shadow: Option<Shadow>,
    /// The kinds of nodes it lights.
    pub categories: usize,
    /// How the red, green and blue of light from the surroundings grow towards where a surface faces.
    pub slopes: [ScnVector3; 3],
}

impl ResolvedLight {
    /// Whether it comes from somewhere, unlike light that is all around.
    pub(super) fn is_lamp(&self) -> bool {
        self.kind != LIGHT_TYPE_AMBIENT && self.kind != LIGHT_SURROUNDINGS
    }

    /// Whether Apple's shaders know it only when a surface is lit by its surroundings.
    pub(super) fn is_left_out(&self) -> bool {
        self.kind == LIGHT_TYPE_PROBE || self.kind == LIGHT_TYPE_AREA
    }
}

/// Registers `SCNCamera`, `SCNLight`, and all `SCNLightType*` string constants.
pub(super) fn register(registry: &mut Registry) {
    let light_types = [
        ("SCNLightTypeAmbient", LIGHT_TYPE_AMBIENT),
        ("SCNLightTypeOmni", LIGHT_TYPE_OMNI),
        ("SCNLightTypeDirectional", LIGHT_TYPE_DIRECTIONAL),
        ("SCNLightTypeSpot", LIGHT_TYPE_SPOT),
        ("SCNLightTypeProbe", LIGHT_TYPE_PROBE),
        ("SCNLightTypeArea", LIGHT_TYPE_AREA),
        ("SCNLightTypeIES", LIGHT_TYPE_IES),
    ];
    for (symbol, value) in light_types {
        registry.data(symbol, leak(string::make(value)));
    }

    let camera_class = define_class("SCNCamera", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(camera_class, &[("camera", camera_create as usize)]);
    methods(
        camera_class,
        &[
            ("name", camera_name as usize),
            ("setName:", camera_set_name as usize),
            ("fieldOfView", camera_field_of_view as usize),
            ("setFieldOfView:", camera_set_field_of_view as usize),
            ("xFov", camera_horizontal_fov as usize),
            ("setXFov:", camera_set_horizontal_fov as usize),
            ("yFov", camera_vertical_fov as usize),
            ("setYFov:", camera_set_vertical_fov as usize),
            ("zNear", camera_z_near as usize),
            ("setZNear:", camera_set_z_near as usize),
            ("zFar", camera_z_far as usize),
            ("setZFar:", camera_set_z_far as usize),
            ("usesOrthographicProjection", camera_uses_orthographic as usize),
            ("setUsesOrthographicProjection:", camera_set_uses_orthographic as usize),
            ("orthographicScale", camera_orthographic_scale as usize),
            ("setOrthographicScale:", camera_set_orthographic_scale as usize),
            ("projectionTransform", camera_projection_transform as usize),
            ("setProjectionTransform:", camera_set_projection_transform as usize),
            (
                "projectionTransformWithViewportSize:",
                camera_projection_with_size as usize,
            ),
            ("copyWithZone:", camera_copy_with_zone as usize),
            ("focalLength", camera_focal_length as usize),
            ("setFocalLength:", camera_set_focal_length as usize),
            ("sensorHeight", camera_sensor_height as usize),
            ("setSensorHeight:", camera_set_sensor_height as usize),
        ],
    );
    stored_settings(camera_class, CAMERA_SETTINGS);

    let light_class = define_class("SCNLight", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(light_class, &[("light", light_create as usize)]);
    methods(
        light_class,
        &[
            ("name", light_name as usize),
            ("setName:", light_set_name as usize),
            ("type", light_type as usize),
            ("setType:", light_set_type as usize),
            ("color", light_color as usize),
            ("setColor:", light_set_color as usize),
            ("intensity", light_intensity as usize),
            ("setIntensity:", light_set_intensity as usize),
            ("temperature", light_temperature as usize),
            ("setTemperature:", light_set_temperature as usize),
            ("castsShadow", light_casts_shadow as usize),
            ("setCastsShadow:", light_set_casts_shadow as usize),
            ("attenuationStartDistance", light_attenuation_start as usize),
            ("setAttenuationStartDistance:", light_set_attenuation_start as usize),
            ("attenuationEndDistance", light_attenuation_end as usize),
            ("setAttenuationEndDistance:", light_set_attenuation_end as usize),
            ("attenuationFalloffExponent", light_attenuation_falloff as usize),
            ("setAttenuationFalloffExponent:", light_set_attenuation_falloff as usize),
            ("spotInnerAngle", light_spot_inner_angle as usize),
            ("setSpotInnerAngle:", light_set_spot_inner_angle as usize),
            ("spotOuterAngle", light_spot_outer_angle as usize),
            ("setSpotOuterAngle:", light_set_spot_outer_angle as usize),
            ("categoryBitMask", light_category_mask as usize),
            ("setCategoryBitMask:", light_set_category_mask as usize),
            ("copyWithZone:", light_copy_with_zone as usize),
        ],
    );
    stored_settings(light_class, LIGHT_SETTINGS);
}

/// Computes the 4x4 projection matrix for `camera` at viewport `aspect_ratio` (`width / height`).
pub fn camera_projection_matrix(camera: Id, aspect_ratio: f32) -> ScnMatrix4 {
    let safe_aspect = if aspect_ratio > 1e-4 { aspect_ratio } else { 1.0 };
    if camera == 0 {
        return matrix4_perspective(
            (DEFAULT_FIELD_OF_VIEW_DEGREES as f32).to_radians(),
            safe_aspect,
            DEFAULT_Z_NEAR as f32,
            DEFAULT_Z_FAR as f32,
        );
    }
    if let Some(custom) = CUSTOM_PROJECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&camera).copied())
    {
        return custom;
    }
    let near = camera_z_near(camera, 0) as f32;
    let far = camera_z_far(camera, 0) as f32;
    if camera_uses_orthographic(camera, 0) {
        let scale = camera_orthographic_scale(camera, 0) as f32;
        return matrix4_orthographic(scale, safe_aspect, near, far);
    }
    let vertical_fov = effective_vertical_fov_radians(camera, safe_aspect);
    matrix4_perspective(vertical_fov, safe_aspect, near, far)
}

/// Resolves an `SCNLight` attached to a node at `world_matrix` into world-space shading data.
pub fn resolve_light(light: Id, world_matrix: ScnMatrix4) -> ResolvedLight {
    let type_object = property_get(light, "scnLightType").unwrap_or(0) as Id;
    let kind = if type_object != 0 {
        string::get(type_object)
    } else {
        LIGHT_TYPE_OMNI.to_string()
    };
    let color_object = light_color(light, 0);
    let own = match color_object {
        0 => None,
        color => drawing::color_rgba(color),
    };
    let [red, green, blue, _] = color_in_light(own.unwrap_or([1.0; 4]).map(|part| part as f32));
    let [warm_red, warm_green, warm_blue] = warmth_of(light_temperature(light, 0) as f32);
    let [warm_red, warm_green, warm_blue, _] = color_in_light([warm_red, warm_green, warm_blue, 1.0]);
    let color = [red * warm_red, green * warm_green, blue * warm_blue];
    // SceneKit's default 1000 lumen intensity maps to 1.0 normalized radiance in Phong/Blinn shading.
    let intensity = (light_intensity(light, 0) / DEFAULT_LIGHT_INTENSITY).max(0.0) as f32;
    let position = ScnVector3 {
        x: world_matrix.values[12],
        y: world_matrix.values[13],
        z: world_matrix.values[14],
    };
    let direction = vector3_normalize(matrix4_transform_direction(
        world_matrix,
        ScnVector3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        },
    ));
    let inner_rad = (light_spot_inner_angle(light, 0) as f32 * 0.5).to_radians();
    let outer_rad = (light_spot_outer_angle(light, 0) as f32 * 0.5).to_radians();
    let is_far = kind == LIGHT_TYPE_DIRECTIONAL;
    let shadow = if is_far || kind == LIGHT_TYPE_SPOT {
        shadow_of(light, is_far, 2.0 * outer_rad, world_matrix)
    } else {
        None
    };
    ResolvedLight {
        categories: light_category_mask(light, 0),
        slopes: Default::default(),
        shadow,
        kind,
        color,
        intensity,
        position,
        direction,
        attenuation_start: light_attenuation_start(light, 0).max(0.0) as f32,
        attenuation_end: light_attenuation_end(light, 0).max(0.0) as f32,
        attenuation_falloff: light_attenuation_falloff(light, 0).max(0.0) as f32,
        spot_inner_cosine: inner_rad.cos(),
        spot_outer_cosine: outer_rad.cos(),
    }
}

fn effective_vertical_fov_radians(camera: Id, aspect: f32) -> f32 {
    let vertical_deg = camera_vertical_fov(camera, 0);
    if vertical_deg > 0.0 {
        return (vertical_deg as f32).to_radians();
    }
    let horizontal_deg = camera_horizontal_fov(camera, 0);
    if horizontal_deg > 0.0 {
        let half_rad = (horizontal_deg as f32 * 0.5).to_radians();
        return 2.0 * (half_rad.tan() / aspect).atan();
    }
    let fov_deg = camera_field_of_view(camera, 0);
    if fov_deg > 0.0 {
        (fov_deg as f32).to_radians()
    } else {
        (DEFAULT_FIELD_OF_VIEW_DEGREES as f32).to_radians()
    }
}

define_property!(camera_name, camera_set_name, "scnCamName", copy, 0);
define_property!(
    camera_field_of_view,
    camera_set_field_of_view,
    "scnCamFieldOfView",
    f64,
    DEFAULT_FIELD_OF_VIEW_DEGREES
);
define_property!(camera_horizontal_fov, camera_set_horizontal_fov, "scnCamXFov", f64, 0.0);
define_property!(camera_vertical_fov, camera_set_vertical_fov, "scnCamYFov", f64, 0.0);
define_property!(camera_z_near, camera_set_z_near, "scnCamZNear", f64, DEFAULT_Z_NEAR);
define_property!(camera_z_far, camera_set_z_far, "scnCamZFar", f64, DEFAULT_Z_FAR);
define_property!(
    camera_uses_orthographic,
    camera_set_uses_orthographic,
    "scnCamOrtho",
    bool,
    false
);
define_property!(
    camera_orthographic_scale,
    camera_set_orthographic_scale,
    "scnCamOrthoScale",
    f64,
    DEFAULT_ORTHOGRAPHIC_SCALE
);

define_property!(
    camera_sensor_height,
    keep_sensor_height,
    "scnCamSensorHeight",
    f64,
    DEFAULT_SENSOR_HEIGHT
);

/// How far the lens is from the film: another way to say how wide the camera sees.
extern "C" fn camera_focal_length(this: Id, selector: Sel) -> f64 {
    let half_view = (camera_field_of_view(this, selector) / 2.0).to_radians();
    camera_sensor_height(this, selector) / 2.0 / half_view.tan()
}

extern "C" fn camera_set_focal_length(this: Id, selector: Sel, length: f64) {
    if length >= 0.0 {
        let half_view = (camera_sensor_height(this, selector) / 2.0 / length).atan();
        camera_set_field_of_view(this, selector, (half_view * 2.0).to_degrees());
    }
}

extern "C" fn camera_set_sensor_height(this: Id, selector: Sel, height: f64) {
    let length = camera_focal_length(this, selector);
    keep_sensor_height(this, selector, height);
    camera_set_focal_length(this, selector, length);
}

extern "C" fn camera_create(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn camera_projection_transform(this: Id, _: Sel) -> ScnMatrix4 {
    camera_projection_matrix(this, 1.0)
}

extern "C" fn camera_projection_with_size(
    this: Id,
    _: Sel,
    viewport_size: crate::apple::graphics::geometry::Size,
) -> ScnMatrix4 {
    let aspect = if viewport_size.height > 0.0 {
        (viewport_size.width / viewport_size.height) as f32
    } else {
        1.0
    };
    camera_projection_matrix(this, aspect)
}

extern "C" fn camera_set_projection_transform(this: Id, _: Sel, matrix: ScnMatrix4) {
    CUSTOM_PROJECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, matrix);
}

extern "C" fn camera_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = runtime::alloc_instance(runtime::class_named("SCNCamera"));
    for key in [
        "scnCamFieldOfView",
        "scnCamXFov",
        "scnCamYFov",
        "scnCamZNear",
        "scnCamZFar",
        "scnCamOrtho",
        "scnCamOrthoScale",
        "scnCamSensorHeight",
    ] {
        if let Some(raw) = property_get(this, key) {
            property_set(cloned, key, raw);
        }
    }
    let custom = CUSTOM_PROJECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied());
    if let Some(matrix) = custom {
        camera_set_projection_transform(cloned, 0, matrix);
    }
    copy_settings(this, cloned, CAMERA_SETTINGS);
    let name = property_get(this, "scnCamName").unwrap_or(0) as Id;
    if name != 0 {
        property_set_object(cloned, "scnCamName", name);
    }
    cloned
}

define_property!(light_name, light_set_name, "scnLightName", copy, 0);
define_property!(
    light_intensity,
    light_set_intensity,
    "scnLightIntensity",
    f64,
    DEFAULT_LIGHT_INTENSITY
);
define_property!(
    light_temperature,
    light_set_temperature,
    "scnLightTemperature",
    f64,
    DEFAULT_LIGHT_TEMPERATURE
);
define_property!(
    light_casts_shadow,
    light_set_casts_shadow,
    "scnLightCastsShadow",
    bool,
    false
);
define_property!(
    light_attenuation_start,
    light_set_attenuation_start,
    "scnLightAttenStart",
    f64,
    0.0
);
define_property!(
    light_attenuation_end,
    light_set_attenuation_end,
    "scnLightAttenEnd",
    f64,
    0.0
);
define_property!(
    light_attenuation_falloff,
    light_set_attenuation_falloff,
    "scnLightAttenFalloff",
    f64,
    DEFAULT_ATTENUATION_FALLOFF
);
define_property!(
    light_spot_inner_angle,
    light_set_spot_inner_angle,
    "scnLightSpotInner",
    f64,
    DEFAULT_SPOT_INNER_ANGLE
);
define_property!(
    light_spot_outer_angle,
    light_set_spot_outer_angle,
    "scnLightSpotOuter",
    f64,
    DEFAULT_SPOT_OUTER_ANGLE
);
extern "C" fn light_category_mask(this: Id, _: Sel) -> usize {
    property_get(this, "scnLightCategoryMask").unwrap_or(usize::MAX as u64) as usize
}

extern "C" fn light_set_category_mask(this: Id, _: Sel, value: usize) {
    property_set(this, "scnLightCategoryMask", value as u64);
}

extern "C" fn light_create(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn light_type(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "scnLightType").unwrap_or(0) as Id;
    // One shared string: making one per question would pile up, frame after frame.
    static DEFAULT_TYPE: OnceLock<Id> = OnceLock::new();
    if stored != 0 {
        stored
    } else {
        *DEFAULT_TYPE.get_or_init(|| string::make(LIGHT_TYPE_OMNI))
    }
}

extern "C" fn light_set_type(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnLightType", value);
}

extern "C" fn light_color(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "scnLightColor").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        let white = drawing::make_color([1.0, 1.0, 1.0, 1.0]);
        property_set_object(this, "scnLightColor", white);
        white
    }
}

extern "C" fn light_set_color(this: Id, _: Sel, value: Id) {
    property_set_object(this, "scnLightColor", value);
}

extern "C" fn light_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = runtime::alloc_instance(runtime::class_named("SCNLight"));
    for key in ["scnLightName", "scnLightType", "scnLightColor"] {
        let value = property_get(this, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(cloned, key, value);
        }
    }
    // Apple's copy begins with the usual color temperature again.
    for key in [
        "scnLightIntensity",
        "scnLightCastsShadow",
        "scnLightAttenStart",
        "scnLightAttenEnd",
        "scnLightAttenFalloff",
        "scnLightSpotInner",
        "scnLightSpotOuter",
        "scnLightCategoryMask",
        "shadowMapWidth",
        "shadowMapHeight",
    ] {
        if let Some(raw) = property_get(this, key) {
            property_set(cloned, key, raw);
        }
    }
    copy_settings(this, cloned, LIGHT_SETTINGS);
    cloned
}
