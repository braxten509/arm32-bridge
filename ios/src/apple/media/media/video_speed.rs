//! How fast a video plays: the player's usual speed, pitch at other speeds, and stepping by frames.
//!
//! Used by `super` (`video_player`). Uses `super::super::streaming` for streamed films and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register_speed_methods`, the usual speed, pitch, and stepping.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers playback-speed, time-pitch, and frame-stepping methods on `AVPlayerItem`.
pub(super) fn register_speed_methods(item: Class) {
    methods(
        item,
        &[
            ("audioTimePitchAlgorithm", item_pitch_algorithm as usize),
            ("setAudioTimePitchAlgorithm:", item_set_pitch_algorithm as usize),
            ("canPlayFastForward", item_yes as usize),
            ("canPlaySlowForward", item_yes as usize),
            ("canPlayReverse", item_reverses as usize),
            ("canPlaySlowReverse", item_reverses as usize),
            ("canPlayFastReverse", item_reverses as usize),
            ("canStepForward", item_yes as usize),
            ("canStepBackward", item_yes as usize),
            ("stepByCount:", item_step_by_count as usize),
        ],
    );
}

pub(super) extern "C" fn player_default_rate(this: Id, _selector: Sel) -> f32 {
    property_get(this, "defaultRate")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or(1.0)
}

pub(super) extern "C" fn player_set_default_rate(this: Id, _selector: Sel, rate: f32) {
    if rate.is_finite() {
        property_set(this, "defaultRate", u64::from(rate.to_bits()));
    }
}

extern "C" fn item_pitch_algorithm(this: Id, _selector: Sel) -> Id {
    match property_get(this, "audioTimePitchAlgorithm") {
        Some(value) if value != 0 => value as Id,
        _ => counted::autorelease(string::make("Spectral")),
    }
}

extern "C" fn item_set_pitch_algorithm(this: Id, _selector: Sel, algorithm: Id) {
    let copied = if algorithm != 0 {
        runtime::send(algorithm, "copy", &[])
    } else {
        0
    };
    property_set_held(this, "audioTimePitchAlgorithm", copied);
    if copied != 0 {
        counted::release_new_copy(algorithm, copied);
    }
}

extern "C" fn item_yes(_this: Id, _selector: Sel) -> bool {
    true
}

/// A remote stream only plays forwards.
extern "C" fn item_reverses(this: Id, _selector: Sel) -> bool {
    !super::super::streaming::is_streaming(this)
}

extern "C" fn item_step_by_count(this: Id, _selector: Sel, count: isize) {
    let current = property_get(this, "positionMicros").unwrap_or(0) as i64;
    let delta = (count as i64).saturating_mul(33_333);
    let stepped = current.saturating_add(delta).max(0);
    property_set(this, "positionMicros", stepped as u64);
    super::super::streaming::seek(this, stepped as f64 * 1e-6);
}
