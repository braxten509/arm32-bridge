//! Per-channel RMS and peak decibel power metering for `AVAudioPlayer`.
//!
//! Used by `super::music_player` to accumulate mixed output levels without blocking the audio
//! callback and snapshot decibel readings on `-updateMeters`.
//!
//! Uses `super::graph_render::Stream`, `super::music_player`, `crate::apple::shared`, and
//! `std::sync::Mutex`.
//!
//! Main parts, in order: silence floor constant, `Meters`, Objective-C method registration, and
//! decibel conversion.

use std::sync::atomic::Ordering;
use std::sync::Mutex;

use super::graph_render::Stream;
use super::music_player::player_of;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{Class, Id, Sel};

const SILENCE_DECIBELS: f32 = -160.0;

struct MeterData {
    sum_squares: [f64; 2],
    peak: [f32; 2],
    count: u64,
    shown_average: [f32; 2],
    shown_peak: [f32; 2],
}

impl Default for MeterData {
    fn default() -> Self {
        Self {
            sum_squares: [0.0; 2],
            peak: [0.0; 2],
            count: 0,
            shown_average: [SILENCE_DECIBELS; 2],
            shown_peak: [SILENCE_DECIBELS; 2],
        }
    }
}

/// Lock-tolerant per-channel stereo power meter owned by one `AVAudioPlayer`.
#[derive(Default)]
pub(super) struct Meters {
    data: Mutex<MeterData>,
}

impl Meters {
    /// Accumulates RMS and peak samples from `stream` without waiting if the lock is contended.
    pub(super) fn record(&self, stream: &Stream, frames: usize, step: f64, left: f32, right: f32) {
        let Ok(mut data) = self.data.try_lock() else {
            return;
        };
        let count = ((frames as f64 * step).ceil() as usize).min(stream.frames());
        for index in 0..count {
            let sample_left = stream.pending.get(index * 2).copied().unwrap_or(0.0) * left;
            let sample_right = stream.pending.get(index * 2 + 1).copied().unwrap_or(0.0) * right;
            data.sum_squares[0] += f64::from(sample_left) * f64::from(sample_left);
            data.sum_squares[1] += f64::from(sample_right) * f64::from(sample_right);
            data.peak[0] = data.peak[0].max(sample_left.abs());
            data.peak[1] = data.peak[1].max(sample_right.abs());
        }
        data.count += count as u64;
    }

    /// Snapshots accumulated levels into decibels and resets the accumulators for the next interval.
    pub(super) fn update(&self, playing: bool) {
        let mut data = self.data.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for channel in 0..2 {
            if playing && data.count > 0 {
                let rms = (data.sum_squares[channel] / data.count as f64).sqrt() as f32;
                data.shown_average[channel] = decibels(rms);
                data.shown_peak[channel] = decibels(data.peak[channel]);
            } else {
                data.shown_average[channel] = SILENCE_DECIBELS;
                data.shown_peak[channel] = SILENCE_DECIBELS;
            }
            data.sum_squares[channel] = 0.0;
            data.peak[channel] = 0.0;
        }
        data.count = 0;
    }

    pub(super) fn average(&self, channel: usize) -> f32 {
        if channel >= 2 {
            return SILENCE_DECIBELS;
        }
        self.data
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shown_average[channel]
    }

    pub(super) fn peak(&self, channel: usize) -> f32 {
        if channel >= 2 {
            return SILENCE_DECIBELS;
        }
        self.data
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shown_peak[channel]
    }
}

fn decibels(amplitude: f32) -> f32 {
    if amplitude <= 1e-8 {
        SILENCE_DECIBELS
    } else {
        (20.0 * amplitude.log10()).clamp(SILENCE_DECIBELS, 0.0)
    }
}

/// Registers metering Objective-C methods onto `AVAudioPlayer`.
pub(super) fn register_methods(player: Class) {
    methods(
        player,
        &[
            ("setMeteringEnabled:", player_set_metering as usize),
            ("isMeteringEnabled", player_metering as usize),
            ("updateMeters", player_update_meters as usize),
            ("averagePowerForChannel:", player_average_power as usize),
            ("peakPowerForChannel:", player_peak_power as usize),
        ],
    );
}

extern "C" fn player_set_metering(this: Id, _: Sel, enabled: bool) {
    property_set(this, "meteringEnabled", u64::from(enabled));
}

extern "C" fn player_metering(this: Id, _: Sel) -> bool {
    property_get(this, "meteringEnabled").unwrap_or(0) != 0
}

extern "C" fn player_update_meters(this: Id, _: Sel) {
    if let Some(player) = player_of(this) {
        player.meters.update(player.playing.load(Ordering::Relaxed));
    }
}

extern "C" fn player_average_power(this: Id, _: Sel, channel: usize) -> f32 {
    if !player_metering(this, 0) {
        return SILENCE_DECIBELS;
    }
    player_of(this).map_or(SILENCE_DECIBELS, |player| player.meters.average(channel))
}

extern "C" fn player_peak_power(this: Id, _: Sel, channel: usize) -> f32 {
    if !player_metering(this, 0) {
        return SILENCE_DECIBELS;
    }
    player_of(this).map_or(SILENCE_DECIBELS, |player| player.meters.peak(channel))
}
