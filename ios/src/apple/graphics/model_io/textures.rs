//! ModelIO textures, procedural generators (checkerboard, swatch, noise, normal map, sky cube), and samplers.
//!
//! Used by `super::{materials, lights_cameras, register}` and MetalKit `MTKTextureLoader`
//! (`newTextureWithMDLTexture:options:error:`). Uses `super::{alloc_model, buffers, define_model_class,
//! from_int2, to_int2, PerObject}`, `crate::apple::graphics::drawing`, `crate::apple::core_data`,
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: channel encoding constants, `TextureState` and pixel conversion helpers,
//! `register`, `MDLTexture` methods, procedural generators, and `MDLTextureFilter`/`MDLTextureSampler`.

use std::arch::aarch64::{float32x2_t, int32x2_t};
use std::f32::consts::PI;

use super::buffers::{f32_to_half, half_to_f32};
use super::{alloc_model, define_model_class, from_float2, from_int2, to_float2, to_int2, PerObject};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, ALPHA_LAST};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod pixels;
use pixels::*;
pub(crate) use pixels::{cg_color_to_rgba, encoding_channel_bytes, kelvin_to_rgb, texture_as_rgba8, texture_snapshot};
mod methods;
use methods::*;
mod generators;
use generators::*;
mod sky;
use sky::*;

pub(crate) const ENCODING_UINT8: isize = 1;
pub(crate) const ENCODING_UINT16: isize = 2;
pub(crate) const ENCODING_UINT24: isize = 3;
pub(crate) const ENCODING_UINT32: isize = 4;
pub(crate) const ENCODING_FLOAT16: isize = 0x102;
pub(crate) const ENCODING_FLOAT32: isize = 0x104;

/// Internal pixel buffer held by every `MDLTexture` subclass (top-left origin).
#[derive(Clone)]
pub(crate) struct TextureState {
    pub width: usize,
    pub height: usize,
    pub channel_count: usize,
    pub channel_encoding: isize,
    pub row_stride: isize,
    pub is_cube: bool,
    pub has_alpha: bool,
    pub pixels: Vec<u8>,
}

impl Default for TextureState {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            channel_count: 4,
            channel_encoding: ENCODING_UINT8,
            row_stride: 0,
            is_cube: false,
            has_alpha: true,
            pixels: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct SkyParameters {
    turbidity: f32,
    sun_elevation: f32,
    sun_azimuth: f32,
    upper_atmosphere_scattering: f32,
    ground_albedo: f32,
    horizon_elevation: f32,
    ground_color: [f32; 4],
    gamma: f32,
    exposure: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    hdr_compression: [f32; 2],
}

impl Default for SkyParameters {
    fn default() -> Self {
        Self {
            turbidity: 0.25,
            sun_elevation: 0.5,
            sun_azimuth: 0.0,
            upper_atmosphere_scattering: 0.5,
            ground_albedo: 0.3,
            horizon_elevation: 0.0,
            ground_color: [0.3, 0.28, 0.25, 1.0],
            gamma: 1.0,
            exposure: 1.0,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.0,
            hdr_compression: [0.0, 1.0],
        }
    }
}

static TEXTURES: PerObject<TextureState> = PerObject::new();
static SKY_PARAMETERS: PerObject<SkyParameters> = PerObject::new();

/// Registers all 9 ModelIO texture, filter, and sampler classes.
pub(super) fn register() {
    let texture = define_model_class("MDLTexture", "NSObject", &["MDLNamed"]);
    class_methods(
        texture,
        &[
            ("textureNamed:", texture_named as usize),
            ("textureNamed:bundle:", texture_named_bundle as usize),
            ("textureNamed:assetResolver:", texture_named_resolver as usize),
            ("textureCubeWithImagesNamed:", texture_cube_named as usize),
            ("textureCubeWithImagesNamed:bundle:", texture_cube_named_bundle as usize),
            (
                "irradianceTextureCubeWithTexture:name:dimensions:",
                irradiance_cube as usize,
            ),
            (
                "irradianceTextureCubeWithTexture:name:dimensions:roughness:",
                irradiance_cube_roughness as usize,
            ),
        ],
    );
    methods(
        texture,
        &[
            ("init", texture_init as usize),
            (
                "initWithData:topLeftOrigin:name:dimensions:rowStride:channelCount:channelEncoding:isCube:",
                texture_init_full as usize,
            ),
            ("name", texture_name as usize),
            ("setName:", texture_set_name as usize),
            ("dimensions", texture_dimensions as usize),
            ("rowStride", texture_row_stride as usize),
            ("channelCount", texture_channel_count as usize),
            ("mipLevelCount", texture_mip_count as usize),
            ("channelEncoding", texture_channel_encoding as usize),
            ("isCube", texture_is_cube as usize),
            ("setIsCube:", texture_set_cube as usize),
            ("hasAlphaValues", texture_has_alpha as usize),
            ("setHasAlphaValues:", texture_set_has_alpha as usize),
            ("texelDataWithTopLeftOrigin", texture_data_top_left as usize),
            (
                "texelDataWithTopLeftOriginAtMipLevel:create:",
                texture_data_top_left_mip as usize,
            ),
            ("texelDataWithBottomLeftOrigin", texture_data_bottom_left as usize),
            (
                "texelDataWithBottomLeftOriginAtMipLevel:create:",
                texture_data_bottom_left_mip as usize,
            ),
            ("imageFromTexture", texture_cg_image as usize),
            ("imageFromTextureAtLevel:", texture_cg_image_level as usize),
            ("writeToURL:", texture_write_url as usize),
            ("writeToURL:level:", texture_write_url_level as usize),
            ("writeToURL:type:", texture_write_url_type as usize),
            ("writeToURL:type:level:", texture_write_url_type_level as usize),
        ],
    );

    let url_texture = define_model_class("MDLURLTexture", "MDLTexture", &[]);
    methods(
        url_texture,
        &[
            ("initWithURL:name:", url_texture_init as usize),
            ("URL", url_texture_url as usize),
            ("setURL:", url_texture_set_url as usize),
        ],
    );

    let checker = define_model_class("MDLCheckerboardTexture", "MDLTexture", &[]);
    methods(
        checker,
        &[
            (
                "initWithDivisions:name:dimensions:channelCount:channelEncoding:color1:color2:",
                checker_init as usize,
            ),
            ("divisions", checker_divisions as usize),
            ("setDivisions:", checker_set_divisions as usize),
            ("color1", checker_color1 as usize),
            ("setColor1:", checker_set_color1 as usize),
            ("color2", checker_color2 as usize),
            ("setColor2:", checker_set_color2 as usize),
        ],
    );

    let swatch = define_model_class("MDLColorSwatchTexture", "MDLTexture", &[]);
    methods(
        swatch,
        &[
            (
                "initWithColorGradientFrom:toColor:name:textureDimensions:",
                swatch_init_gradient as usize,
            ),
            (
                "initWithColorTemperatureGradientFrom:toColorTemperature:name:textureDimensions:",
                swatch_init_temperature as usize,
            ),
        ],
    );

    let noise = define_model_class("MDLNoiseTexture", "MDLTexture", &[]);
    methods(
        noise,
        &[
            (
                "initVectorNoiseWithSmoothness:name:textureDimensions:channelEncoding:",
                noise_init_vector as usize,
            ),
            (
                "initScalarNoiseWithSmoothness:name:textureDimensions:channelCount:channelEncoding:grayscale:",
                noise_init_scalar as usize,
            ),
            (
                "initCellularNoiseWithFrequency:name:textureDimensions:channelEncoding:",
                noise_init_cellular as usize,
            ),
        ],
    );

    let normal_map = define_model_class("MDLNormalMapTexture", "MDLTexture", &[]);
    methods(
        normal_map,
        &[(
            "initByGeneratingNormalMapWithTexture:name:smoothness:contrast:",
            normal_map_init as usize,
        )],
    );

    let sky = define_model_class("MDLSkyCubeTexture", "MDLTexture", &[]);
    methods(
        sky,
        &[
            (
                "initWithName:channelEncoding:textureDimensions:turbidity:sunElevation:upperAtmosphereScattering:groundAlbedo:",
                sky_init_short as usize,
            ),
            (
                "initWithName:channelEncoding:textureDimensions:turbidity:sunElevation:sunAzimuth:upperAtmosphereScattering:groundAlbedo:",
                sky_init_full as usize,
            ),
            ("updateTexture", sky_update as usize),
            ("turbidity", sky_turbidity as usize),
            ("setTurbidity:", sky_set_turbidity as usize),
            ("sunElevation", sky_sun_elevation as usize),
            ("setSunElevation:", sky_set_sun_elevation as usize),
            ("sunAzimuth", sky_sun_azimuth as usize),
            ("setSunAzimuth:", sky_set_sun_azimuth as usize),
            ("upperAtmosphereScattering", sky_scattering as usize),
            ("setUpperAtmosphereScattering:", sky_set_scattering as usize),
            ("groundAlbedo", sky_albedo as usize),
            ("setGroundAlbedo:", sky_set_albedo as usize),
            ("horizonElevation", sky_horizon as usize),
            ("setHorizonElevation:", sky_set_horizon as usize),
            ("groundColor", sky_ground_color as usize),
            ("setGroundColor:", sky_set_ground_color as usize),
            ("gamma", sky_gamma as usize),
            ("setGamma:", sky_set_gamma as usize),
            ("exposure", sky_exposure as usize),
            ("setExposure:", sky_set_exposure as usize),
            ("brightness", sky_brightness as usize),
            ("setBrightness:", sky_set_brightness as usize),
            ("contrast", sky_contrast as usize),
            ("setContrast:", sky_set_contrast as usize),
            ("saturation", sky_saturation as usize),
            ("setSaturation:", sky_set_saturation as usize),
            ("highDynamicRangeCompression", sky_hdr_compression as usize),
            ("setHighDynamicRangeCompression:", sky_set_hdr_compression as usize),
        ],
    );

    let filter = define_model_class("MDLTextureFilter", "NSObject", &[]);
    methods(
        filter,
        &[
            ("sWrapMode", filter_horizontal_wrap as usize),
            ("setSWrapMode:", filter_set_horizontal_wrap as usize),
            ("tWrapMode", filter_vertical_wrap as usize),
            ("setTWrapMode:", filter_set_vertical_wrap as usize),
            ("rWrapMode", filter_depth_wrap as usize),
            ("setRWrapMode:", filter_set_depth_wrap as usize),
            ("minFilter", filter_min as usize),
            ("setMinFilter:", filter_set_min as usize),
            ("magFilter", filter_mag as usize),
            ("setMagFilter:", filter_set_mag as usize),
            ("mipFilter", filter_mip as usize),
            ("setMipFilter:", filter_set_mip as usize),
        ],
    );

    let sampler = define_model_class("MDLTextureSampler", "NSObject", &[]);
    methods(
        sampler,
        &[
            ("texture", sampler_texture as usize),
            ("setTexture:", sampler_set_texture as usize),
            ("hardwareFilter", sampler_filter as usize),
            ("setHardwareFilter:", sampler_set_filter as usize),
            ("transform", sampler_transform as usize),
            ("setTransform:", sampler_set_transform as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        TEXTURES.forget(dead);
        SKY_PARAMETERS.forget(dead);
    });
}

define_property!(texture_name, texture_set_name, "name", copy, 0);

define_property!(url_texture_url, url_texture_set_url, "URL", copy, 0);

define_property!(checker_color1, checker_set_color1, "color1", id, 0);
define_property!(checker_color2, checker_set_color2, "color2", id, 0);

define_property!(sampler_texture, sampler_set_texture, "texture", id, 0);
define_property!(sampler_filter, sampler_set_filter, "hardwareFilter", id, 0);
define_property!(sampler_transform, sampler_set_transform, "transform", id, 0);
