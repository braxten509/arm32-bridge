//! Apple `CoreHaptics` framework: haptic patterns, AHAP parsing, engine lifecycle, and players.
//!
//! Used by `crate::apple::register`, `game_controller` (`GCDeviceHaptics`), feedback generators
//! and vibrate sounds (`output`), and the phone app's vibrator through `set_haptic_sink`.
//!
//! Uses `crate::apple::core_data::{collections, data, run_loop, string}`,
//! `crate::apple::services::{extras, paths}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, CoreHaptics constants and error codes,
//! `register`, and shared error and clock helpers.

mod engine;
pub(crate) mod output;
mod pattern;
mod pattern_format;
mod players;
mod timeline;

use std::sync::OnceLock;
use std::time::Instant;

use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

pub(crate) use engine::play_on_device;
pub(super) use output::phone_vibrates;

pub(super) const INSTANCE_SIZE: usize = 8;
pub(super) const HAPTIC_TIME_IMMEDIATE: f64 = 0.0;

pub(super) const ERROR_ENGINE_NOT_RUNNING: isize = -4805;
pub(super) const ERROR_INVALID_PATTERN_PLAYER: isize = -4812;
pub(super) const ERROR_INVALID_PATTERN_DATA: isize = -4813;
pub(super) const ERROR_INVALID_PATTERN_DICTIONARY: isize = -4814;
pub(super) const ERROR_INVALID_PARAMETER: isize = -4820;
pub(super) const ERROR_INVALID_TIME: isize = -4840;
pub(super) const ERROR_INVALID_AUDIO_RESOURCE: isize = -4824;
pub(super) const ERROR_FILE_NOT_FOUND: isize = -4851;

pub(super) const EVENT_HAPTIC_TRANSIENT: &str = "HapticTransient";
pub(super) const EVENT_HAPTIC_CONTINUOUS: &str = "HapticContinuous";
pub(super) const EVENT_AUDIO_CONTINUOUS: &str = "AudioContinuous";
pub(super) const EVENT_AUDIO_CUSTOM: &str = "AudioCustom";

pub(super) const PARAMETER_HAPTIC_INTENSITY: &str = "HapticIntensity";
pub(super) const PARAMETER_HAPTIC_SHARPNESS: &str = "HapticSharpness";
pub(super) const DYNAMIC_INTENSITY_CONTROL: &str = "HapticIntensityControl";
pub(super) const DYNAMIC_SHARPNESS_CONTROL: &str = "HapticSharpnessControl";

const MAPPED_CONSTANTS: &[(&str, &str)] = &[
    ("CHHapticEventTypeHapticTransient", EVENT_HAPTIC_TRANSIENT),
    ("CHHapticEventTypeHapticContinuous", EVENT_HAPTIC_CONTINUOUS),
    ("CHHapticEventTypeAudioContinuous", EVENT_AUDIO_CONTINUOUS),
    ("CHHapticEventTypeAudioCustom", EVENT_AUDIO_CUSTOM),
    ("CHHapticEventParameterIDHapticIntensity", PARAMETER_HAPTIC_INTENSITY),
    ("CHHapticEventParameterIDHapticSharpness", PARAMETER_HAPTIC_SHARPNESS),
    ("CHHapticEventParameterIDAttackTime", "AttackTime"),
    ("CHHapticEventParameterIDDecayTime", "DecayTime"),
    ("CHHapticEventParameterIDReleaseTime", "ReleaseTime"),
    ("CHHapticEventParameterIDSustained", "Sustained"),
    ("CHHapticEventParameterIDAudioVolume", "AudioVolume"),
    ("CHHapticEventParameterIDAudioPitch", "AudioPitch"),
    ("CHHapticEventParameterIDAudioPan", "AudioPan"),
    ("CHHapticEventParameterIDAudioBrightness", "AudioBrightness"),
    (
        "CHHapticDynamicParameterIDHapticIntensityControl",
        DYNAMIC_INTENSITY_CONTROL,
    ),
    (
        "CHHapticDynamicParameterIDHapticSharpnessControl",
        DYNAMIC_SHARPNESS_CONTROL,
    ),
    (
        "CHHapticDynamicParameterIDHapticAttackTimeControl",
        "HapticAttackTimeControl",
    ),
    (
        "CHHapticDynamicParameterIDHapticDecayTimeControl",
        "HapticDecayTimeControl",
    ),
    (
        "CHHapticDynamicParameterIDHapticReleaseTimeControl",
        "HapticReleaseTimeControl",
    ),
    ("CHHapticDynamicParameterIDAudioVolumeControl", "AudioVolumeControl"),
    ("CHHapticDynamicParameterIDAudioPitchControl", "AudioPitchControl"),
    ("CHHapticDynamicParameterIDAudioPanControl", "AudioPanControl"),
    (
        "CHHapticDynamicParameterIDAudioBrightnessControl",
        "AudioBrightnessControl",
    ),
    ("CHHapticPatternKeyVersion", "Version"),
    ("CHHapticPatternKeyPattern", "Pattern"),
    ("CHHapticPatternKeyEvent", "Event"),
    ("CHHapticPatternKeyEventType", "EventType"),
    ("CHHapticPatternKeyTime", "Time"),
    ("CHHapticPatternKeyEventDuration", "EventDuration"),
    ("CHHapticPatternKeyEventWaveformPath", "EventWaveformPath"),
    ("CHHapticPatternKeyEventParameters", "EventParameters"),
    ("CHHapticPatternKeyParameter", "Parameter"),
    ("CHHapticPatternKeyParameterID", "ParameterID"),
    ("CHHapticPatternKeyParameterValue", "ParameterValue"),
    ("CHHapticPatternKeyParameterCurve", "ParameterCurve"),
    (
        "CHHapticPatternKeyParameterCurveControlPoints",
        "ParameterCurveControlPoints",
    ),
    // Audio waveforms are not played, so only the identity of these keys matters.
    (
        "CHHapticPatternKeyEventWaveformUseVolumeEnvelope",
        "EventWaveformUseVolumeEnvelope",
    ),
    ("CHHapticPatternKeyEventWaveformLoopEnabled", "EventWaveformLoopEnabled"),
    ("CHHapticAudioResourceKeyUseVolumeEnvelope", "UseVolumeEnvelope"),
    ("CHHapticAudioResourceKeyLoopEnabled", "LoopEnabled"),
];

/// Registers all `CoreHaptics` constants, protocols, and Objective-C classes.
pub fn register(registry: &mut Registry) {
    registry.data("CHHapticErrorDomain", leak(error_domain()));
    registry.data("CHHapticTimeImmediate", leak(HAPTIC_TIME_IMMEDIATE));
    for &(symbol_name, value) in MAPPED_CONSTANTS {
        registry.data(symbol_name, leak(string::make(value)));
    }
    pattern::register();
    players::register();
    engine::register();
}

/// Returns the exported `CHHapticErrorDomain` (`"com.apple.CoreHaptics"`) string singleton.
pub(super) fn error_domain() -> Id {
    static DOMAIN: OnceLock<Id> = OnceLock::new();
    *DOMAIN.get_or_init(|| string::make("com.apple.CoreHaptics"))
}

/// Writes a `CHHapticErrorDomain` `NSError` into `out_error` when non-null.
pub(super) fn write_error(out_error: *mut Id, code: isize, message: &str) {
    if !out_error.is_null() {
        unsafe {
            *out_error = extras::error_in(error_domain(), code, message);
        }
    }
}

/// Sets the caller's `NSError *` to nil after a success, when it asked for one.
pub(super) fn clear_error(out_error: *mut Id) {
    if !out_error.is_null() {
        unsafe { *out_error = 0 };
    }
}

/// Returns monotonic elapsed seconds since the first CoreHaptics clock read.
pub(super) fn monotonic_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
