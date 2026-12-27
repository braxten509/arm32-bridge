//! Additional AVFAudio classes: component catalog, session contexts, speech providers, and symbols.
//!
//! Used by `crate::apple::register` after `services::newer::register` so every AVFAudio class,
//! method, and constant symbol is available alongside `engine` and `sequencer`.
//!
//! Uses `components`, `session_and_speech`, `crate::apple::core_data::string`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: public submodules (`components`, `session_and_speech`), missing constant
//! names, and `register`.

pub mod components;
mod engine_selectors;
mod session_contexts;
mod speech_provider;

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

const EXTRA_STRING_CONSTANTS: &[&str] = &[
    "AVAudioSessionAvailableInputsChangeNotification",
    "AVAudioSessionDeactivationContextKey",
    "AVAudioSessionDidBecomeActiveNotification",
    "AVAudioSessionDidBecomeInactiveNotification",
    "AVAudioSessionModeDualRoute",
    "AVAudioSessionModeShortFormVideo",
    "AVAudioSessionMuteStateKey",
    "AVAudioSessionOutputMuteStateChangeNotification",
    "AVAudioSessionPortMediaDeviceExtension",
    "AVAudioSessionResumptionContextKey",
    "AVAudioSessionResumptionRecommendationNotification",
    "AVAudioSessionUserIntentToUnmuteOutputNotification",
    "AVEncoderASPFrequencyKey",
    "AVEncoderContentSourceKey",
    "AVEncoderDynamicRangeControlConfigurationKey",
];

/// Registers AVFAudio component catalog, session descriptions/contexts, speech provider, and constants.
pub fn register(registry: &mut Registry) {
    components::register();
    engine_selectors::register();
    session_contexts::register();
    speech_provider::register();

    for &name in EXTRA_STRING_CONSTANTS {
        if registry.get(name).is_none() {
            registry.data(name, leak(string::make(name)));
        }
    }
}
