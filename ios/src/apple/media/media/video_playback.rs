//! Whether a video is ready, where it is, and seeking in it.
//!
//! Used by `super::video_player`, `super::video_output` and the Android app (`video_clock`,
//! `video_prepared`, `video_seek_finished`). Uses `video_assets` to look at the file.
//!
//! Main parts, in order: the clock and open seeks, `probe_item` and the status, times, and `seek`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::{showing, watching, CmTime, VIDEO_SCREEN};
use crate::apple::core_data::{run_loop, string};
use crate::apple::media::{core_video, video_assets};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::{
    counted,
    properties::{property_get, property_set, property_set_held},
};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

pub(super) const READY: isize = 1;
const FAILED: isize = 2;
const MEDIA_TIMESCALE: i32 = 1_000_000;
static NEXT_SEEK: AtomicU64 = AtomicU64::new(1);
static SEEKS: Mutex<Option<HashMap<Id, Seek>>> = Mutex::new(None);
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Clock {
    token: u64,
    micros: i64,
    host: u64,
    rate: f64,
}

struct Seek {
    number: u64,
    time: CmTime,
    block: usize,
}

fn seeks() -> MutexGuard<'static, Option<HashMap<Id, Seek>>> {
    SEEKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn probe_item(item: Id, asset: Id) {
    counted::retain(item);
    counted::retain(asset);
    let work = move || {
        let result = video_assets::asset_path(asset).and_then(|path| match video_assets::file_tracks(&path) {
            Ok(tracks) if !tracks.is_empty() => Some(None),
            Err(error) if VIDEO_SCREEN.get().is_none() || std::fs::File::open(&path).is_err() => Some(Some(error)),
            _ => None,
        });
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if item_status(item, 0) == 0 {
                if let Some(result) = result {
                    set_status(item, result.as_deref());
                }
            }
            counted::release(item);
            counted::release(asset);
        })));
    };
    if !video_assets::is_ready(asset) {
        video_assets::gather_then(asset, work);
    } else if std::thread::Builder::new()
        .name("ios-media-probe".into())
        .spawn(work)
        .is_err()
    {
        counted::release(item);
        counted::release(asset);
    }
}

pub(super) fn set_status(item: Id, failure: Option<&str>) {
    if item == 0 {
        return;
    }
    let old = item_status(item, 0);
    let status = if failure.is_some() { FAILED } else { READY };
    if old == status {
        return;
    }
    if let Some(error) = failure {
        let created = extras::error("AVFoundationErrorDomain", -11800, error);
        property_set_held(item, "loadError", created);
        super::super::metrics_events::publish_error(item, created);
    } else {
        property_set_held(item, "loadError", 0);
        super::super::metrics_events::publish_ready(item);
    }
    property_set(item, "loadStatus", status as u64);
    watching::tell_status(item, old);
}

pub(super) extern "C" fn item_status(item: Id, _: Sel) -> isize {
    property_get(item, "loadStatus").unwrap_or(0) as isize
}

pub(super) extern "C" fn item_error(item: Id, _: Sel) -> Id {
    property_get(item, "loadError").unwrap_or(0) as Id
}

fn remember_time(item: Id, time: CmTime) {
    property_set(item, "positionMicros", (super::cm_time_get_seconds(time) * 1e6) as u64);
    property_set(item, "clockHostNanos", mach::now_nanos());
}

/// Records the current playback speed on `item` and updates its position anchor.
pub(super) fn note_rate(item: Id, rate: f64) {
    if item == 0 {
        return;
    }
    let now = mach::now_nanos();
    let current = time_at(item, now);
    property_set(item, "positionMicros", current.value.max(0) as u64);
    property_set(item, "clockHostNanos", now);
    property_set(item, "clockRate", rate.to_bits());
}

pub(super) fn time_at(item: Id, host: u64) -> CmTime {
    let token = showing()
        .filter(|current| current.item == item)
        .map(|current| current.token);
    let clock = *CLOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let micros = match clock {
        Some(clock) if token == Some(clock.token) => {
            let elapsed = (host as i128 - clock.host as i128) as f64 * 0.001;
            (clock.micros as f64 + elapsed * clock.rate).max(0.0) as i64
        }
        _ => {
            let base = property_get(item, "positionMicros").unwrap_or(0) as i64;
            let rate = property_get(item, "clockRate").map(f64::from_bits).unwrap_or(0.0);
            let anchor = property_get(item, "clockHostNanos").unwrap_or(host);
            if rate != 0.0 {
                let elapsed = (host as i128 - anchor as i128) as f64 * 0.001;
                (base as f64 + elapsed * rate).max(0.0) as i64
            } else {
                base
            }
        }
    };
    CmTime::valid(micros, MEDIA_TIMESCALE)
}

pub(in crate::apple::media::media) fn item_time_at_host(item: Id, host: u64) -> core_video::CmTime {
    let time = time_at(item, host);
    core_video::CmTime::new(time.value, time.timescale)
}

pub fn video_clock(token: u64, micros: i64, host: u64, rate: f64) {
    let active = showing();
    if active.is_some_and(|current| current.token == token) {
        *CLOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Clock {
            token,
            micros,
            host,
            rate,
        });
        if let Some(current) = *active {
            property_set(current.item, "positionMicros", micros.max(0) as u64);
        }
    }
}

pub fn video_prepared(token: u64) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let current = *showing();
        if let Some(current) = current.filter(|current| current.token == token) {
            set_status(current.item, None);
        }
    })));
}

fn complete(seek: Seek, finished: bool) {
    if seek.block == 0 {
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let block = seek.block as *mut BlockHeader;
        let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*block).invoke) };
        invoke(seek.block, u8::from(finished));
        mach::block_release(block);
    })));
}

pub(super) extern "C" fn cancel_seek(item: Id, _: Sel) {
    let old = seeks().as_mut().and_then(|table| table.remove(&item));
    if let Some(old) = old {
        complete(old, false);
    }
}

pub(super) fn seek(item: Id, time: CmTime, completion: usize) {
    if item != 0 {
        let duration = super::cm_time_get_seconds(time);
        if duration.is_finite() && duration >= 0.0 && item_status(item, 0) != FAILED {
            super::super::metrics_events::publish_seek(
                item,
                false,
                core_video::CmTime::new(time.value, time.timescale),
            );
            let seek = Seek {
                number: NEXT_SEEK.fetch_add(1, Ordering::Relaxed),
                time,
                block: mach::block_copy(completion as *mut BlockHeader) as usize,
            };
            let number = seek.number;
            let active = *showing();
            let old = seeks().get_or_insert_with(HashMap::new).insert(item, seek);
            if let Some(old) = old {
                complete(old, false);
            }
            if let (Some(current), Some(screen)) = (active.filter(|current| current.item == item), VIDEO_SCREEN.get()) {
                if !(screen.seek)(current.token, number, (duration * 1000.0).round() as i64) {
                    finish(item, number, false);
                }
            } else {
                remember_time(item, time);
                run_loop::post(run_loop::Work::Native(Box::new(move || finish(item, number, true))));
            }
            return;
        }
    }
    complete(
        Seek {
            number: 0,
            time,
            block: mach::block_copy(completion as *mut BlockHeader) as usize,
        },
        false,
    );
}

pub fn video_seek_finished(token: u64, number: u64, finished: bool) {
    let current = *showing();
    if let Some(current) = current.filter(|current| current.token == token) {
        finish(current.item, number, finished);
    }
}

fn finish(item: Id, number: u64, finished: bool) {
    let seek = {
        let mut guard = seeks();
        guard.as_mut().and_then(|table| {
            if table.get(&item).is_some_and(|seek| seek.number == number) {
                table.remove(&item)
            } else {
                None
            }
        })
    };
    if let Some(seek) = seek {
        if finished && VIDEO_SCREEN.get().is_none() {
            remember_time(item, seek.time);
        }
        super::super::metrics_events::publish_seek(
            item,
            true,
            core_video::CmTime::new(seek.time.value, seek.time.timescale),
        );
        complete(seek, finished);
    }
}

/// Registers playback-speed, time-pitch, and frame-stepping methods on `AVPlayerItem`.
pub(super) fn register_speed_methods(item: Class) {
    methods(
        item,
        &[
            ("audioTimePitchAlgorithm", item_pitch_algorithm as usize),
            ("setAudioTimePitchAlgorithm:", item_set_pitch_algorithm as usize),
            ("canPlayFastForward", item_yes as usize),
            ("canPlaySlowForward", item_yes as usize),
            ("canPlayReverse", item_yes as usize),
            ("canPlaySlowReverse", item_yes as usize),
            ("canPlayFastReverse", item_yes as usize),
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
}

extern "C" fn item_yes(_this: Id, _selector: Sel) -> bool {
    true
}

extern "C" fn item_step_by_count(this: Id, _selector: Sel, count: isize) {
    let current = property_get(this, "positionMicros").unwrap_or(0) as i64;
    let delta = (count as i64).saturating_mul(33_333);
    property_set(this, "positionMicros", current.saturating_add(delta).max(0) as u64);
}
