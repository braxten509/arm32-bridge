//! Apple MetalFX: the spatial scaler, temporal scaler, denoised scaler and frame interpolator.
//!
//! Used by `apple::register`. Uses its own `shaders`, `encoding` and `tables`, `apple::shared` and the
//! runtime. The effects are shaders of our own that run on the app's `MTLDevice`.
//!
//! `supportsDevice:` answers YES when the effect's shader builds on the graphics chip at hand.
//!
//! Main parts, in order: `register`, the scaler factories, asking for support and the camera matrices.

#![allow(improper_ctypes_definitions)]

mod encoding;
mod shaders;
mod tables;

use std::arch::aarch64::float32x4_t;

use encoding::{encode_denoised, encode_interpolator, encode_spatial, encode_temporal};
use shaders::{builds, EffectKind};
use tables::{DESCRIPTORS, SCALERS};

use crate::apple::graphics::model_io::{to_float4x4, Float4x4};
use crate::apple::shared::counted;
use crate::apple::shared::described::describe;
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

/// `worldToViewMatrix` and `viewToClipMatrix` of a scaler, as the app set them.
static MATRICES: PerObject<[Option<Float4x4>; 2]> = PerObject::new();

/// Registers MetalFX protocols, descriptor classes, and concrete shader-backed scaler classes.
pub fn register(_registry: &mut Registry) {
    for protocol in [
        "MTLFXSpatialScalerBase",
        "MTLFXSpatialScaler",
        "MTL4FXSpatialScaler",
        "MTLFXTemporalScalerBase",
        "MTLFXTemporalScaler",
        "MTL4FXTemporalScaler",
        "MTLFXTemporalDenoisedScalerBase",
        "MTLFXTemporalDenoisedScaler",
        "MTL4FXTemporalDenoisedScaler",
        "MTLFXFrameInterpolatorBase",
        "MTLFXFrameInterpolator",
        "MTL4FXFrameInterpolator",
    ] {
        register_empty_protocol(protocol);
    }

    describe(DESCRIPTORS);
    describe(SCALERS);

    for (class_name, protocols) in [
        (
            "MTLFXSpatialScaler",
            &["MTLFXSpatialScalerBase", "MTLFXSpatialScaler", "MTL4FXSpatialScaler"][..],
        ),
        (
            "MTLFXTemporalScaler",
            &["MTLFXTemporalScalerBase", "MTLFXTemporalScaler", "MTL4FXTemporalScaler"][..],
        ),
        (
            "MTLFXTemporalDenoisedScaler",
            &[
                "MTLFXTemporalDenoisedScalerBase",
                "MTLFXTemporalDenoisedScaler",
                "MTL4FXTemporalDenoisedScaler",
            ][..],
        ),
        (
            "MTLFXFrameInterpolator",
            &[
                "MTLFXFrameInterpolatorBase",
                "MTLFXFrameInterpolator",
                "MTL4FXFrameInterpolator",
            ][..],
        ),
    ] {
        let class = runtime::class_named(class_name);
        type_ids::bind_counted_class(class);
        let ids: Vec<usize> = protocols.iter().map(|&name| register_empty_protocol(name)).collect();
        runtime::add_protocols(class, &ids);
    }

    for (desc_name, supports) in [
        ("MTLFXSpatialScalerDescriptor", supports_spatial as usize),
        ("MTLFXTemporalScalerDescriptor", supports_temporal as usize),
        ("MTLFXTemporalDenoisedScalerDescriptor", supports_temporal as usize),
        ("MTLFXFrameInterpolatorDescriptor", supports_interpolation as usize),
    ] {
        let desc = runtime::class_named(desc_name);
        class_methods(
            desc,
            &[
                ("supportsDevice:", supports),
                ("supportsMetal4FX:", supports),
                ("supportedInputContentMinScaleForDevice:", min_scale as usize),
                ("supportedInputContentMaxScaleForDevice:", max_scale as usize),
            ],
        );
    }

    methods(
        runtime::class_named("MTLFXSpatialScalerDescriptor"),
        &[
            ("newSpatialScalerWithDevice:", new_spatial_scaler as usize),
            (
                "newSpatialScalerWithDevice:compiler:",
                new_spatial_scaler_compiler as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLFXTemporalScalerDescriptor"),
        &[
            ("newTemporalScalerWithDevice:", new_temporal_scaler as usize),
            (
                "newTemporalScalerWithDevice:compiler:",
                new_temporal_scaler_compiler as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLFXTemporalDenoisedScalerDescriptor"),
        &[
            ("newTemporalDenoisedScalerWithDevice:", new_denoised_scaler as usize),
            (
                "newTemporalDenoisedScalerWithDevice:compiler:",
                new_denoised_scaler_compiler as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLFXFrameInterpolatorDescriptor"),
        &[
            ("newFrameInterpolatorWithDevice:", new_interpolator as usize),
            (
                "newFrameInterpolatorWithDevice:compiler:",
                new_interpolator_compiler as usize,
            ),
        ],
    );

    methods(
        runtime::class_named("MTLFXSpatialScaler"),
        &[("encodeToCommandBuffer:", encode_spatial as usize)],
    );
    methods(
        runtime::class_named("MTLFXTemporalScaler"),
        &[("encodeToCommandBuffer:", encode_temporal as usize)],
    );
    methods(
        runtime::class_named("MTLFXTemporalDenoisedScaler"),
        &[
            ("encodeToCommandBuffer:", encode_denoised as usize),
            ("worldToViewMatrix", gives_vectors!(world_to_view)),
            ("setWorldToViewMatrix:", set_world_to_view as usize),
            ("viewToClipMatrix", gives_vectors!(view_to_clip)),
            ("setViewToClipMatrix:", set_view_to_clip as usize),
        ],
    );
    methods(
        runtime::class_named("MTLFXFrameInterpolator"),
        &[
            ("encodeToCommandBuffer:", encode_interpolator as usize),
            ("worldToViewMatrix", gives_vectors!(world_to_view)),
            ("setWorldToViewMatrix:", set_world_to_view as usize),
            ("viewToClipMatrix", gives_vectors!(view_to_clip)),
            ("setViewToClipMatrix:", set_view_to_clip as usize),
        ],
    );

    runtime::on_object_finished(|object| {
        encoding::forget(object);
        MATRICES.forget(object);
    });
}

fn alloc_scaler(class_name: &str, device: Id, descriptor: Id, copied_keys: &[&'static str]) -> Id {
    if device == 0 {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    property_set_object(object, "device", device);
    if descriptor != 0 {
        for &key in copied_keys {
            if let Some(value) = property_get(descriptor, key) {
                property_set(object, key, value);
            }
        }
    }
    object
}

extern "C" fn new_spatial_scaler(this: Id, _: Sel, device: Id) -> Id {
    alloc_scaler(
        "MTLFXSpatialScaler",
        device,
        this,
        &[
            "colorTextureFormat",
            "outputTextureFormat",
            "inputWidth",
            "inputHeight",
            "outputWidth",
            "outputHeight",
            "colorProcessingMode",
        ],
    )
}

extern "C" fn new_spatial_scaler_compiler(this: Id, _: Sel, device: Id, _compiler: Id) -> Id {
    new_spatial_scaler(this, 0, device)
}

extern "C" fn new_temporal_scaler(this: Id, _: Sel, device: Id) -> Id {
    alloc_scaler(
        "MTLFXTemporalScaler",
        device,
        this,
        &[
            "colorTextureFormat",
            "depthTextureFormat",
            "motionTextureFormat",
            "reactiveMaskTextureFormat",
            "outputTextureFormat",
            "inputWidth",
            "inputHeight",
            "outputWidth",
            "outputHeight",
            "inputContentMinScale",
            "inputContentMaxScale",
        ],
    )
}

extern "C" fn new_temporal_scaler_compiler(this: Id, _: Sel, device: Id, _compiler: Id) -> Id {
    new_temporal_scaler(this, 0, device)
}

extern "C" fn new_denoised_scaler(this: Id, _: Sel, device: Id) -> Id {
    alloc_scaler(
        "MTLFXTemporalDenoisedScaler",
        device,
        this,
        &[
            "colorTextureFormat",
            "depthTextureFormat",
            "motionTextureFormat",
            "diffuseAlbedoTextureFormat",
            "specularAlbedoTextureFormat",
            "normalTextureFormat",
            "roughnessTextureFormat",
            "outputTextureFormat",
            "inputWidth",
            "inputHeight",
            "outputWidth",
            "outputHeight",
        ],
    )
}

extern "C" fn new_denoised_scaler_compiler(this: Id, _: Sel, device: Id, _compiler: Id) -> Id {
    new_denoised_scaler(this, 0, device)
}

extern "C" fn new_interpolator(this: Id, _: Sel, device: Id) -> Id {
    alloc_scaler(
        "MTLFXFrameInterpolator",
        device,
        this,
        &[
            "colorTextureFormat",
            "depthTextureFormat",
            "motionTextureFormat",
            "uiTextureFormat",
            "outputTextureFormat",
            "inputWidth",
            "inputHeight",
            "outputWidth",
            "outputHeight",
        ],
    )
}

extern "C" fn new_interpolator_compiler(this: Id, _: Sel, device: Id, _compiler: Id) -> Id {
    new_interpolator(this, 0, device)
}

extern "C" fn min_scale(_: Class, _: Sel, _device: Id) -> f32 {
    1.0
}

extern "C" fn max_scale(_: Class, _: Sel, _device: Id) -> f32 {
    3.0
}

extern "C" fn supports_spatial(_: Class, _: Sel, device: Id) -> bool {
    builds(device, EffectKind::Spatial)
}

extern "C" fn supports_temporal(_: Class, _: Sel, device: Id) -> bool {
    builds(device, EffectKind::Temporal)
}

extern "C" fn supports_interpolation(_: Class, _: Sel, device: Id) -> bool {
    builds(device, EffectKind::Interpolate)
}

/// The matrix the app set, or the identity.
fn kept_matrix(scaler: Id, which: usize) -> Float4x4 {
    MATRICES
        .read(scaler, |matrices| matrices[which])
        .flatten()
        .unwrap_or_else(|| {
            to_float4x4([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
        })
}

extern "C" fn world_to_view(this: Id, _: Sel) -> Float4x4 {
    kept_matrix(this, 0)
}

extern "C" fn set_world_to_view(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    let matrix = Float4x4 {
        columns: [first, second, third, fourth],
    };
    MATRICES.with(this, |matrices| matrices[0] = Some(matrix));
}

extern "C" fn view_to_clip(this: Id, _: Sel) -> Float4x4 {
    kept_matrix(this, 1)
}

extern "C" fn set_view_to_clip(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    let matrix = Float4x4 {
        columns: [first, second, third, fourth],
    };
    MATRICES.with(this, |matrices| matrices[1] = Some(matrix));
}
