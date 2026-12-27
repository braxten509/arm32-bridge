//! `AVAudioMix`, `AVMutableAudioMix`, and volume-ramp input parameters.
//!
//! Used by `super::register` and `super::tracks` (when logging initial mix levels on
//! `AVPlayerItem`). Uses `super::tracks::track_of`, `super::super::core_video`,
//! `crate::apple::shared::{object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple::core_data::collections`.
//!
//! Main parts, in order: timescale constant and ramp storage, `Ramp` struct, `register`,
//! `volume_at`, and private Objective-C mix and parameter handlers.

use super::super::core_video::{self, CmTime, CmTimeRange};
use super::tracks::track_of;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::Mutex;

const RAMP_TIMESCALE: i32 = 600;
const FULL_VOLUME: f32 = 1.0;

/// A linear volume ramp from `start` to `end` over `from..to` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::apple::media) struct VolumeRamp {
    pub(in crate::apple::media) from: f64,
    pub(in crate::apple::media) to: f64,
    pub(in crate::apple::media) start: f32,
    pub(in crate::apple::media) end: f32,
}

static RAMPS: Mutex<Option<HashMap<Id, Vec<VolumeRamp>>>> = Mutex::new(None);

/// Registers `AVAudioMix`, `AVMutableAudioMix`, and their input-parameter classes.
pub(super) fn register() {
    let mix = define_class("AVAudioMix", "NSObject", 8);
    let mutable_mix = define_class("AVMutableAudioMix", "AVAudioMix", 8);
    class_methods(mutable_mix, &[("audioMix", mix_new as usize)]);
    methods(
        mix,
        &[
            ("inputParameters", mix_input_parameters as usize),
            ("copyWithZone:", mix_copy as usize),
            ("mutableCopyWithZone:", mix_mutable_copy as usize),
        ],
    );
    methods(
        mutable_mix,
        &[("setInputParameters:", mix_set_input_parameters as usize)],
    );
    let parameters = define_class("AVAudioMixInputParameters", "NSObject", 8);
    let mutable_parameters = define_class("AVMutableAudioMixInputParameters", "AVAudioMixInputParameters", 8);
    class_methods(
        mutable_parameters,
        &[
            ("audioMixInputParameters", parameters_new as usize),
            ("audioMixInputParametersWithTrack:", parameters_with_track as usize),
        ],
    );
    methods(
        parameters,
        &[
            ("trackID", parameters_track_id as usize),
            ("audioTapProcessor", parameters_tap as usize),
            ("audioTimePitchAlgorithm", parameters_pitch_algorithm as usize),
            (
                "getVolumeRampForTime:startVolume:endVolume:timeRange:",
                parameters_get_ramp as usize,
            ),
            ("copyWithZone:", parameters_copy as usize),
            ("mutableCopyWithZone:", parameters_mutable_copy as usize),
        ],
    );
    methods(
        mutable_parameters,
        &[
            ("setTrackID:", parameters_set_track_id as usize),
            ("setAudioTapProcessor:", parameters_set_tap as usize),
            ("setAudioTimePitchAlgorithm:", parameters_set_pitch_algorithm as usize),
            ("setVolume:atTime:", parameters_set_volume as usize),
            (
                "setVolumeRampFromStartVolume:toEndVolume:timeRange:",
                parameters_set_ramp as usize,
            ),
        ],
    );
}

/// Evaluates a pre-snapshotted slice of volume ramps at `seconds` without locking.
pub(in crate::apple::media) fn eval_ramps(ramps: &[VolumeRamp], seconds: f64) -> f32 {
    let mut volume = FULL_VOLUME;
    for ramp in ramps {
        if seconds < ramp.from {
            break;
        }
        volume = if seconds < ramp.to && ramp.to > ramp.from {
            ramp.start + (ramp.end - ramp.start) * ((seconds - ramp.from) / (ramp.to - ramp.from)) as f32
        } else {
            ramp.end
        };
    }
    volume
}

/// Returns a snapshot of the volume ramps configured on `parameters`.
pub(in crate::apple::media) fn snapshot_ramps(parameters: Id) -> Vec<VolumeRamp> {
    if parameters == 0 {
        return Vec::new();
    }
    ramps_of(parameters)
}

/// Evaluates the effective track volume at `seconds`, defaulting to full volume before any ramp.
pub(in crate::apple::media) fn volume_at(parameters: Id, seconds: f64) -> f32 {
    eval_ramps(&ramps_of(parameters), seconds)
}

/// Finds the `(input_parameters, tap_processor)` entry in `mix` matching `track_id` exactly.
pub(in crate::apple::media) fn parameters_for_track(mix: Id, track_id: i32) -> Option<(Id, Id)> {
    if mix == 0 || track_id == 0 {
        return None;
    }
    let list = collections::array_items(property_get(mix, "inputParameters").unwrap_or(0) as Id);
    let chosen = list
        .into_iter()
        .find(|&parameters| parameters_track_id(parameters, 0) == track_id)?;
    let tap = parameters_tap(chosen, 0);
    Some((chosen, tap))
}

/// Finds the active `(input_parameters, tap_processor)` on an `AVPlayerItem`'s `audioMix` for any track.
pub(in crate::apple::media) fn parameters_for_item(item: Id) -> Option<(Id, Id)> {
    if item == 0 {
        return None;
    }
    let mix = property_get(item, "audioMix").unwrap_or(0) as Id;
    if mix == 0 {
        return None;
    }
    let list = collections::array_items(property_get(mix, "inputParameters").unwrap_or(0) as Id);
    let chosen = list
        .iter()
        .copied()
        .find(|&parameters| parameters_tap(parameters, 0) != 0)
        .or_else(|| list.first().copied())?;
    let tap = parameters_tap(chosen, 0);
    let has_ramps = !ramps_of(chosen).is_empty();
    (tap != 0 || has_ramps).then_some((chosen, tap))
}

fn add_ramp(parameters: Id, ramp: VolumeRamp) {
    let mut guard = RAMPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = guard.get_or_insert_with(HashMap::new).entry(parameters).or_default();
    list.retain(|existing| existing.from != ramp.from);
    list.push(ramp);
    list.sort_by(|first, second| first.from.total_cmp(&second.from));
}

fn ramps_of(parameters: Id) -> Vec<VolumeRamp> {
    RAMPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&parameters).cloned())
        .unwrap_or_default()
}

extern "C" fn mix_new(class: Class, _selector: Sel) -> Id {
    let mix = runtime::alloc_instance(class);
    property_set(mix, "inputParameters", collections::array_from(&[]) as u64);
    mix
}

extern "C" fn mix_input_parameters(this: Id, _selector: Sel) -> Id {
    property_get(this, "inputParameters").unwrap_or_else(|| collections::array_from(&[]) as u64) as Id
}

extern "C" fn mix_set_input_parameters(this: Id, _selector: Sel, list: Id) {
    let copy = collections::array_from(&collections::array_items(list));
    property_set(this, "inputParameters", copy as u64);
}

extern "C" fn parameters_new(class: Class, _selector: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn parameters_with_track(class: Class, _selector: Sel, track: Id) -> Id {
    let parameters = runtime::alloc_instance(class);
    property_set(
        parameters,
        "trackID",
        track_of(track).map(|(_, info)| info.id).unwrap_or(0) as u64,
    );
    parameters
}

extern "C" fn parameters_track_id(this: Id, _selector: Sel) -> i32 {
    property_get(this, "trackID").unwrap_or(0) as i32
}

extern "C" fn parameters_set_track_id(this: Id, _selector: Sel, id: i32) {
    property_set(this, "trackID", id as u32 as u64);
}

extern "C" fn parameters_tap(this: Id, _selector: Sel) -> Id {
    property_get(this, "audioTapProcessor").unwrap_or(0) as Id
}

extern "C" fn parameters_set_tap(this: Id, _selector: Sel, tap: Id) {
    property_set_object(this, "audioTapProcessor", tap);
}

extern "C" fn parameters_pitch_algorithm(this: Id, _selector: Sel) -> Id {
    property_get(this, "audioTimePitchAlgorithm").unwrap_or(0) as Id
}

extern "C" fn parameters_set_pitch_algorithm(this: Id, _selector: Sel, algorithm: Id) {
    let copied = if algorithm != 0 {
        runtime::send(algorithm, "copy", &[])
    } else {
        0
    };
    property_set_object(this, "audioTimePitchAlgorithm", copied);
    counted::release(copied);
}

fn clone_parameters(this: Id, class_name: &str) -> Id {
    let target = runtime::alloc_instance(runtime::class_named(class_name));
    property_set(target, "trackID", parameters_track_id(this, 0) as u32 as u64);
    let tap = parameters_tap(this, 0);
    if tap != 0 {
        property_set_object(target, "audioTapProcessor", tap);
    }
    let pitch = parameters_pitch_algorithm(this, 0);
    if pitch != 0 {
        let copied = string::make(&string::get(pitch));
        property_set_object(target, "audioTimePitchAlgorithm", copied);
        counted::release(copied);
    }
    let copied_ramps = ramps_of(this);
    if !copied_ramps.is_empty() {
        RAMPS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(target, copied_ramps);
    }
    target
}

extern "C" fn parameters_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_parameters(this, "AVAudioMixInputParameters")
}

extern "C" fn parameters_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_parameters(this, "AVMutableAudioMixInputParameters")
}

fn clone_mix(this: Id, class_name: &str) -> Id {
    let target = runtime::alloc_instance(runtime::class_named(class_name));
    let items: Vec<Id> = collections::array_items(mix_input_parameters(this, 0))
        .into_iter()
        .map(|entry| clone_parameters(entry, "AVAudioMixInputParameters"))
        .collect();
    let list = collections::array_from(&items);
    property_set_object(target, "inputParameters", list);
    counted::release(list);
    for item in items {
        counted::release(item);
    }
    target
}

extern "C" fn mix_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_mix(this, "AVAudioMix")
}

extern "C" fn mix_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_mix(this, "AVMutableAudioMix")
}

extern "C" fn parameters_set_volume(this: Id, _selector: Sel, volume: f32, time: CmTime) {
    let start_seconds = if time.is_numeric() { time.seconds() } else { 0.0 };
    add_ramp(
        this,
        VolumeRamp {
            from: start_seconds,
            to: start_seconds,
            start: volume,
            end: volume,
        },
    );
}

extern "C" fn parameters_set_ramp(this: Id, _selector: Sel, start: f32, end: f32, range: CmTimeRange) {
    let from = if range.start.is_numeric() {
        range.start.seconds()
    } else {
        0.0
    };
    let length = if range.duration.is_numeric() {
        range.duration.seconds().max(0.0)
    } else {
        0.0
    };
    add_ramp(
        this,
        VolumeRamp {
            from,
            to: from + length,
            start,
            end,
        },
    );
}

/// Writes the volume ramp in effect at `time`, returning `false` if none precedes it.
extern "C" fn parameters_get_ramp(
    this: Id,
    _selector: Sel,
    time: CmTime,
    start: *mut f32,
    end: *mut f32,
    range: *mut CmTimeRange,
) -> bool {
    let target = time.seconds();
    let Some(ramp) = ramps_of(this).into_iter().rev().find(|ramp| ramp.from <= target) else {
        return false;
    };
    unsafe {
        if !start.is_null() {
            *start = ramp.start;
        }
        if !end.is_null() {
            *end = ramp.end;
        }
        if !range.is_null() {
            *range = CmTimeRange {
                start: core_video::time_from_seconds(ramp.from, RAMP_TIMESCALE),
                duration: core_video::time_from_seconds(ramp.to - ramp.from, RAMP_TIMESCALE),
            };
        }
    }
    true
}
