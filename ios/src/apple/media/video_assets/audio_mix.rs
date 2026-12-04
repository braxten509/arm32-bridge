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
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::collections::HashMap;
use std::sync::Mutex;

const RAMP_TIMESCALE: i32 = 600;
const FULL_VOLUME: f32 = 1.0;

static RAMPS: Mutex<Option<HashMap<Id, Vec<Ramp>>>> = Mutex::new(None);

/// A linear volume ramp from `start` to `end` over `from..to` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    from: f64,
    to: f64,
    start: f32,
    end: f32,
}

/// Registers `AVAudioMix`, `AVMutableAudioMix`, and their input-parameter classes.
pub(super) fn register() {
    let mix = define_class("AVAudioMix", "NSObject", 8);
    let mutable_mix = define_class("AVMutableAudioMix", "AVAudioMix", 8);
    class_methods(mutable_mix, &[("audioMix", mix_new as usize)]);
    methods(mix, &[("inputParameters", mix_input_parameters as usize)]);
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
            (
                "getVolumeRampForTime:startVolume:endVolume:timeRange:",
                parameters_get_ramp as usize,
            ),
        ],
    );
    methods(
        mutable_parameters,
        &[
            ("setTrackID:", parameters_set_track_id as usize),
            ("setVolume:atTime:", parameters_set_volume as usize),
            (
                "setVolumeRampFromStartVolume:toEndVolume:timeRange:",
                parameters_set_ramp as usize,
            ),
        ],
    );
}

/// Evaluates the effective track volume at `seconds`, defaulting to full volume before any ramp.
pub(super) fn volume_at(parameters: Id, seconds: f64) -> f32 {
    let mut volume = FULL_VOLUME;
    for ramp in ramps_of(parameters) {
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

fn add_ramp(parameters: Id, ramp: Ramp) {
    let mut guard = RAMPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = guard.get_or_insert_with(HashMap::new).entry(parameters).or_default();
    list.retain(|existing| existing.from != ramp.from);
    list.push(ramp);
    list.sort_by(|first, second| first.from.total_cmp(&second.from));
}

fn ramps_of(parameters: Id) -> Vec<Ramp> {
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

extern "C" fn parameters_set_volume(this: Id, _selector: Sel, volume: f32, time: CmTime) {
    let start_seconds = if time.is_numeric() { time.seconds() } else { 0.0 };
    add_ramp(
        this,
        Ramp {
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
        Ramp {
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
