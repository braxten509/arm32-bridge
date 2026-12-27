//! Apple CoreML framework (`MLModel`, `MLMultiArray`, `MLFeatureValue`, CPU inference engine).
//!
//! Used by `crate::apple::register`, Vision (`VNCoreMLRequest`), and SoundAnalysis.
//! Uses `core_data::{collections, data, json, string}`, `graphics::drawing`, `media::core_video`,
//! `services::extras`, `shared::{counted, described, object, properties, type_ids}`,
//! `apple_objects::runtime`, `apple_system::mach`, and `loader::symbols`.
//!
//! Loads compiled `.mlmodelc` directories (Espresso JSON/weights and `metadata.json`) and
//! CoreML protobuf `.mlmodel` / `coremldata.bin` specs for CPU execution of neural networks,
//! tree ensembles, and linear/GLM models.
//!
//! Main parts, in order: submodules (`values`, `engine`, `model`, `extras`), symbol table,
//! `MLAllComputeDevices` C function, and `register`.

mod descriptions;
mod engine;
mod extras;
mod inference;
mod model;
mod multi_array;
mod multi_array_ops;
mod protobuf;
mod providers;
mod values;

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

pub(crate) const ML_ERROR_DOMAIN: &str = "com.apple.CoreML";

const STRING_SYMBOLS: &[(&str, &str)] = &[
    ("MLModelErrorDomain", ML_ERROR_DOMAIN),
    ("MLModelDescriptionKey", "MLModelDescriptionKey"),
    ("MLModelVersionStringKey", "MLModelVersionStringKey"),
    ("MLModelAuthorKey", "MLModelAuthorKey"),
    ("MLModelLicenseKey", "MLModelLicenseKey"),
    ("MLModelCreatorDefinedKey", "MLModelCreatorDefinedKey"),
    ("MLFeatureValueImageOptionCropRect", "MLFeatureValueImageOptionCropRect"),
    (
        "MLFeatureValueImageOptionCropAndScale",
        "MLFeatureValueImageOptionCropAndScale",
    ),
];

/// Registers all CoreML classes, string constants, and the `MLAllComputeDevices` C function.
pub fn register(registry: &mut Registry) {
    for &(symbol, value) in STRING_SYMBOLS {
        registry.data(symbol, leak(string::make(value)));
    }
    registry.function("MLAllComputeDevices", all_compute_devices as usize);

    values::register();
    model::register();
    extras::register();
}

extern "C" fn all_compute_devices() -> Id {
    extras::available_compute_devices()
}
