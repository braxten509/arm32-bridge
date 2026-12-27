//! Core Media text constants that the simulator's table does not have.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::string`.
//!
//! Main parts, in order: the names and their text, `register`.

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

const TEXTS: &[(&str, &str)] = &[
    (
        "kCMFormatDescriptionExtension_CameraCalibrationDataLensCollection",
        "CameraCalibrationDataLensCollection",
    ),
    (
        "kCMFormatDescriptionExtension_ConformsToMPEG2VideoProfile",
        "ConformsToMPEG2VideoProfile",
    ),
    (
        "kCMFormatDescriptionExtension_ConvertedFromExternalSphericalTags",
        "ConvertedFromExternalSphericalTags",
    ),
    (
        "kCMFormatDescriptionLogTransferFunction_AppleLog2",
        "com.apple.rec2020.apple-log2",
    ),
    (
        "kCMFormatDescriptionProjectionKind_AppleImmersiveVideo",
        "AppleImmersiveVideo",
    ),
    (
        "kCMFormatDescriptionProjectionKind_ParametricImmersive",
        "ParametricImmersive",
    ),
    ("kCMMemoryPoolOption_AgeOutDuration", "FigMemoryPool_AgeOutDuration"),
];

/// Registers the constants that no other part has registered.
pub(super) fn register(registry: &mut Registry) {
    for (name, text) in TEXTS {
        if registry.get(name).is_none() {
            registry.data(name, leak(string::make(text)));
        }
    }
}
