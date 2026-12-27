//! `AVCaptureDeviceDiscoverySession`, `AVCaptureDeviceFormat`, `AVFrameRateRange`, and device queries.
//!
//! Used by `super::register` to expose modern AVFoundation capture device discovery and format
//! descriptors. Because this host has no camera or microphone hardware, discovery sessions report
//! no devices while format and frame-rate range classes remain fully usable.
//!
//! Uses `crate::apple::media::core_video::CmTime`, `crate::apple::core_data::{collections, string}`,
//! and `crate::apple::shared`.
//!
//! Main parts, in order: range/dimension value types, `register`, discovery session handlers,
//! format and frame-rate range handlers, and `AVCaptureDevice` discovery/property extensions.

use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Single, Strong, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs::{return_false, return_nil, return_nothing};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

use super::{ERROR_DOMAIN, ERROR_NOT_AUTHORIZED};

const DEFAULT_MAX_FPS: f64 = 30.0;
const DEFAULT_FIELD_OF_VIEW: f32 = 60.0;
const DEFAULT_MIN_ISO: f32 = 50.0;
const DEFAULT_MAX_ISO: f32 = 1600.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VideoDimensions {
    width: i32,
    height: i32,
}

const CLASSES: &[Described] = &[
    Described {
        name: "AVCaptureDeviceDiscoverySession",
        properties: &[("devices", Copied), ("supportedMultiCamDeviceSets", Copied)],
        ..BARE
    },
    Described {
        name: "AVCaptureDeviceFormat",
        properties: &[
            ("mediaType", Copied),
            ("videoSupportedFrameRateRanges", Copied),
            ("videoFieldOfView", Single(DEFAULT_FIELD_OF_VIEW)),
            ("videoBinned", Flag(false)),
            ("videoMaxZoomFactor", Real(1.0)),
            ("videoZoomFactorUpscaleThreshold", Real(1.0)),
            ("minISO", Single(DEFAULT_MIN_ISO)),
            ("maxISO", Single(DEFAULT_MAX_ISO)),
            ("videoHDRSupported", Flag(false)),
            ("supportedColorSpaces", Copied),
            ("supportedMaxPhotoDimensions", Copied),
            ("autoFocusSystem", Number(0)),
            ("highestPhotoQualitySupported", Flag(false)),
            ("centerStageSupported", Flag(false)),
            ("portraitEffectSupported", Flag(false)),
            ("studioLightSupported", Flag(false)),
            ("reactionEffectsSupported", Flag(false)),
            ("formatDescription", Strong),
        ],
        ..BARE
    },
    Described {
        name: "AVFrameRateRange",
        properties: &[
            ("minFrameRate", Real(DEFAULT_MAX_FPS)),
            ("maxFrameRate", Real(DEFAULT_MAX_FPS)),
        ],
        ..BARE
    },
];

/// Registers `AVCaptureDeviceDiscoverySession`, `AVCaptureDeviceFormat`, `AVFrameRateRange`, and
/// modern query selectors on `AVCaptureDevice`.
pub(super) fn register() {
    describe(CLASSES);
    let session = runtime::class_named("AVCaptureDeviceDiscoverySession");
    class_methods(
        session,
        &[(
            "discoverySessionWithDeviceTypes:mediaType:position:",
            discovery_session_make as usize,
        )],
    );

    let format = runtime::class_named("AVCaptureDeviceFormat");
    methods(
        format,
        &[
            ("isVideoStabilizationModeSupported:", return_false_for_int as usize),
            ("minExposureDuration", format_min_exposure as usize),
            ("maxExposureDuration", format_max_exposure as usize),
            (
                "highResolutionStillImageDimensions",
                format_high_resolution_dimensions as usize,
            ),
            ("videoMinZoomFactorForDepthDataDelivery", format_one_double as usize),
            ("videoMaxZoomFactorForDepthDataDelivery", format_one_double as usize),
            ("supportedDepthDataFormats", empty_array as usize),
        ],
    );

    let frame_rate = runtime::class_named("AVFrameRateRange");
    methods(
        frame_rate,
        &[
            ("minFrameDuration", range_min_duration as usize),
            ("maxFrameDuration", range_max_duration as usize),
        ],
    );

    let device = runtime::class_named("AVCaptureDevice");
    class_methods(
        device,
        &[
            (
                "defaultDeviceWithDeviceType:mediaType:position:",
                device_default_typed as usize,
            ),
            ("deviceWithUniqueID:", device_with_unique_id as usize),
            ("systemPreferredCamera", return_nil as usize),
            ("userPreferredCamera", return_nil as usize),
            ("setUserPreferredCamera:", ignore_id as usize),
        ],
    );
    methods(
        device,
        &[
            ("uniqueID", device_empty_string as usize),
            ("modelID", device_empty_string as usize),
            ("localizedName", device_empty_string as usize),
            ("manufacturer", device_empty_string as usize),
            ("deviceType", device_type as usize),
            ("position", zero_isize as usize),
            ("formats", empty_array as usize),
            ("activeFormat", return_nil as usize),
            ("setActiveFormat:", ignore_id as usize),
            ("activeVideoMinFrameDuration", device_frame_duration as usize),
            ("setActiveVideoMinFrameDuration:", device_set_min_duration as usize),
            ("activeVideoMaxFrameDuration", device_frame_duration as usize),
            ("setActiveVideoMaxFrameDuration:", device_set_max_duration as usize),
            ("isConnected", return_false as usize),
            ("isSuspended", return_false as usize),
            ("hasMediaType:", return_false_for_id as usize),
            ("supportsAVCaptureSessionPreset:", return_false_for_id as usize),
            ("lockForConfiguration:", device_lock_configuration as usize),
            ("unlockForConfiguration", return_nothing as usize),
            ("hasTorch", return_false as usize),
            ("isTorchAvailable", return_false as usize),
            ("isTorchActive", return_false as usize),
            ("torchMode", zero_isize as usize),
            ("setTorchMode:", ignore_isize as usize),
            ("hasFlash", return_false as usize),
            ("isFlashAvailable", return_false as usize),
            ("isFlashActive", return_false as usize),
            ("flashMode", zero_isize as usize),
            ("setFlashMode:", ignore_isize as usize),
            ("isFocusModeSupported:", return_false_for_int as usize),
            ("focusMode", zero_isize as usize),
            ("setFocusMode:", ignore_isize as usize),
            ("isExposureModeSupported:", return_false_for_int as usize),
            ("exposureMode", zero_isize as usize),
            ("setExposureMode:", ignore_isize as usize),
            ("isWhiteBalanceModeSupported:", return_false_for_int as usize),
            ("whiteBalanceMode", zero_isize as usize),
            ("setWhiteBalanceMode:", ignore_isize as usize),
            ("videoZoomFactor", format_one_double as usize),
            ("setVideoZoomFactor:", ignore_double as usize),
            ("minAvailableVideoZoomFactor", format_one_double as usize),
            ("maxAvailableVideoZoomFactor", format_one_double as usize),
        ],
    );
}

extern "C" fn discovery_session_make(class: Class, _: Sel, _device_types: Id, _media_type: Id, _position: isize) -> Id {
    let instance = runtime::alloc_instance(class);
    let empty_devices = collections::array_from(&[]);
    let empty_sets = runtime::send(runtime::class_named("NSSet"), "set", &[]);
    property_set_object(instance, "devices", empty_devices);
    property_set_object(instance, "supportedMultiCamDeviceSets", empty_sets);
    counted::release(empty_devices);
    counted::autorelease(instance)
}

extern "C" fn format_min_exposure(_this: Id, _: Sel) -> CmTime {
    CmTime::new(1, 10_000)
}

extern "C" fn format_max_exposure(_this: Id, _: Sel) -> CmTime {
    CmTime::new(1, 3)
}

extern "C" fn format_high_resolution_dimensions(_this: Id, _: Sel) -> VideoDimensions {
    VideoDimensions {
        width: 1920,
        height: 1080,
    }
}

extern "C" fn format_one_double(_this: Id, _: Sel) -> f64 {
    1.0
}

extern "C" fn range_min_duration(this: Id, _: Sel) -> CmTime {
    let max_rate = property_get(this, "maxFrameRate")
        .map(f64::from_bits)
        .filter(|rate| *rate > 0.0)
        .unwrap_or(DEFAULT_MAX_FPS);
    CmTime::new(1, max_rate.round().max(1.0) as i32)
}

extern "C" fn range_max_duration(this: Id, _: Sel) -> CmTime {
    let min_rate = property_get(this, "minFrameRate")
        .map(f64::from_bits)
        .filter(|rate| *rate > 0.0)
        .unwrap_or(DEFAULT_MAX_FPS);
    CmTime::new(1, min_rate.round().max(1.0) as i32)
}

extern "C" fn device_default_typed(_: Class, _: Sel, _device_type: Id, _media_type: Id, _position: isize) -> Id {
    0
}

extern "C" fn device_with_unique_id(_: Class, _: Sel, _unique_id: Id) -> Id {
    0
}

extern "C" fn device_empty_string(_this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(""))
}

extern "C" fn device_type(_this: Id, _: Sel) -> Id {
    counted::autorelease(string::make("AVCaptureDeviceTypeBuiltInWideAngleCamera"))
}

extern "C" fn device_frame_duration(this: Id, _: Sel) -> CmTime {
    property_get(this, "frameDuration")
        .map(|pointer| unsafe { *(pointer as *const CmTime) })
        .unwrap_or(CmTime::INVALID)
}

extern "C" fn device_set_min_duration(this: Id, _: Sel, duration: CmTime) {
    property_set(this, "frameDuration", leak(duration) as u64);
}

extern "C" fn device_set_max_duration(this: Id, _: Sel, duration: CmTime) {
    property_set(this, "maxFrameDuration", leak(duration) as u64);
}

extern "C" fn device_lock_configuration(_this: Id, _: Sel, error: *mut Id) -> bool {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, ERROR_NOT_AUTHORIZED, "No capture device is available");
        unsafe { *error = counted::autorelease(created) };
    }
    false
}

extern "C" fn empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn zero_isize(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn return_false_for_int(_this: Id, _: Sel, _value: isize) -> bool {
    false
}

extern "C" fn return_false_for_id(_this: Id, _: Sel, _value: Id) -> bool {
    false
}

extern "C" fn ignore_id(_this: Id, _: Sel, _value: Id) {}

extern "C" fn ignore_isize(_this: Id, _: Sel, _value: isize) {}

extern "C" fn ignore_double(_this: Id, _: Sel, _value: f64) {}
