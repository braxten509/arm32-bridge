//! The sound of remote videos on its way to the speaker: one short ring of stereo samples each.
//!
//! Used by `super::presenter` (which unpacks and fills), `super` (volume, pause) and
//! `crate::apple::audio::sound::mix`. Uses only `std`.
//!
//! The rings are reserved when a track is made, so neither filling nor mixing grows them. The mixer
//! never waits for the lock: a turn that finds it taken stays silent.
//!
//! Main parts, in order: `Track`, filling and control, then `mix_streaming_audio`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};

/// Stereo frames each ring holds: three seconds at 48 kHz.
const RING_FRAMES: usize = 144_000;
/// A gap in time stamps larger than this starts the ring afresh.
const GAP_SECONDS: f64 = 0.25;

struct Track {
    /// Left and right in turn.
    samples: VecDeque<f32>,
    rate: f64,
    /// Video time of the next frame the mixer takes.
    head: f64,
    /// Fraction of a frame already played.
    phase: f64,
    speed: f32,
    gain: f32,
    running: bool,
}

static TRACKS: Mutex<Option<HashMap<u64, Track>>> = Mutex::new(None);

/// Queues unpacked sound that begins at `time`.
pub(super) fn push(number: u64, rate: f64, time: f64, stereo: &[f32]) {
    if rate <= 0.0 {
        return;
    }
    let mut guard = tracks();
    let track = guard
        .get_or_insert_with(HashMap::new)
        .entry(number)
        .or_insert_with(Track::new);
    let expected = track.head + (track.samples.len() / 2) as f64 / rate;
    if track.samples.is_empty() || track.rate != rate || (time - expected).abs() > GAP_SECONDS {
        track.samples.clear();
        track.head = time;
        track.phase = 0.0;
        track.rate = rate;
    }
    let room = (RING_FRAMES * 2).saturating_sub(track.samples.len());
    track.samples.extend(stereo.iter().take(room & !1));
}

/// Seconds of sound waiting in the ring.
pub(super) fn waiting_seconds(number: u64) -> f64 {
    tracks()
        .as_ref()
        .and_then(|table| table.get(&number))
        .map_or(0.0, |track| (track.samples.len() / 2) as f64 / track.rate.max(1.0))
}

/// The video time of the next sound to be heard; `None` with nothing queued.
pub(super) fn head_seconds(number: u64) -> Option<f64> {
    tracks()
        .as_ref()
        .and_then(|table| table.get(&number))
        .filter(|track| !track.samples.is_empty())
        .map(|track| track.head)
}

/// Starts or stops the sound and sets its speed and loudness.
pub(super) fn control(number: u64, running: bool, speed: f32, gain: f32) {
    let mut guard = tracks();
    let track = guard
        .get_or_insert_with(HashMap::new)
        .entry(number)
        .or_insert_with(Track::new);
    track.running = running && speed > 0.0;
    track.speed = speed.max(0.0);
    track.gain = gain.clamp(0.0, 1.0);
}

/// Drops the queued sound, as after a jump.
pub(super) fn flush(number: u64) {
    if let Some(track) = tracks().as_mut().and_then(|table| table.get_mut(&number)) {
        track.samples.clear();
        track.phase = 0.0;
    }
}

pub(super) fn remove(number: u64) {
    let gone = tracks().as_mut().and_then(|table| table.remove(&number));
    drop(gone);
}

/// Adds every running track to `out` (stereo, in turn) at `out_rate`.
pub fn mix_streaming_audio(out: &mut [f32], frames: usize, out_rate: f64) {
    let Ok(mut guard) = TRACKS.try_lock() else {
        return;
    };
    let Some(table) = guard.as_mut() else {
        return;
    };
    for track in table.values_mut().filter(|track| track.running) {
        let step = track.rate / out_rate.max(1.0) * f64::from(track.speed);
        for frame in out.chunks_exact_mut(2).take(frames) {
            if track.samples.len() < 4 {
                break;
            }
            let part = track.phase as f32;
            for (channel, sample) in frame.iter_mut().enumerate() {
                let (now, next) = (track.samples[channel], track.samples[channel + 2]);
                *sample += (now + (next - now) * part) * track.gain;
            }
            track.phase += step;
            while track.phase >= 1.0 && track.samples.len() >= 4 {
                track.samples.pop_front();
                track.samples.pop_front();
                track.phase -= 1.0;
                track.head += 1.0 / track.rate.max(1.0);
            }
        }
    }
}

impl Track {
    fn new() -> Track {
        Track {
            samples: VecDeque::with_capacity(RING_FRAMES * 2),
            rate: 44_100.0,
            head: 0.0,
            phase: 0.0,
            speed: 1.0,
            gain: 1.0,
            running: false,
        }
    }
}

fn tracks() -> MutexGuard<'static, Option<HashMap<u64, Track>>> {
    TRACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
