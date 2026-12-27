//! AudioToolbox `MusicPlayer` transport, beat/host-time clock, and sequence binding.
//!
//! Used by `music_sequence::register` to expose all 14 `MusicPlayer*` C functions. Uses
//! `music_sequence` sequence lookup and tempo-map time conversion plus `loader::symbols`.
//!
//! Main parts, in order: player state table, `register()`, playback time/host-time helpers, and
//! private `MusicPlayer*` C ABI entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::{
    beats_for_seconds_in_sequence, find_sequence, seconds_for_beats_in_sequence, INVALID_PLAYER_STATE, NO_SEQUENCE,
    PARAMETER_ERROR,
};
use crate::loader::symbols::{leak, Registry};

const NANOSECONDS_PER_SECOND: f64 = 1_000_000_000.0;

static PLAYERS: Mutex<Option<HashMap<usize, Arc<Mutex<PlayerState>>>>> = Mutex::new(None);

struct PlayerState {
    sequence: usize,
    playing: bool,
    prerolled: bool,
    play_rate: f64,
    anchor_beats: f64,
    anchor_instant: Option<Instant>,
    anchor_host_ns: u64,
}

impl PlayerState {
    fn new() -> Self {
        PlayerState {
            sequence: 0,
            playing: false,
            prerolled: false,
            play_rate: 1.0,
            anchor_beats: 0.0,
            anchor_instant: None,
            anchor_host_ns: monotonic_nanoseconds(),
        }
    }

    fn current_beats(&self) -> f64 {
        if !self.playing {
            return self.anchor_beats;
        }
        let elapsed_seconds = self.anchor_instant.map_or(0.0, |start| start.elapsed().as_secs_f64()) * self.play_rate;
        let Some(sequence_ref) = find_sequence(self.sequence) else {
            return self.anchor_beats + elapsed_seconds * 2.0;
        };
        let sequence = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let base_seconds = seconds_for_beats_in_sequence(&sequence, self.anchor_beats);
        beats_for_seconds_in_sequence(&sequence, base_seconds + elapsed_seconds)
    }

    fn reanchor(&mut self, beats: f64) {
        self.anchor_beats = beats;
        self.anchor_instant = Some(Instant::now());
        self.anchor_host_ns = monotonic_nanoseconds();
    }
}

/// Registers all 14 `MusicPlayer*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NewMusicPlayer", new_player as usize);
    registry.function("DisposeMusicPlayer", dispose_player as usize);
    registry.function("MusicPlayerSetSequence", set_sequence as usize);
    registry.function("MusicPlayerGetSequence", get_sequence as usize);
    registry.function("MusicPlayerSetTime", set_time as usize);
    registry.function("MusicPlayerGetTime", get_time as usize);
    registry.function("MusicPlayerGetHostTimeForBeats", get_host_time_for_beats as usize);
    registry.function("MusicPlayerGetBeatsForHostTime", get_beats_for_host_time as usize);
    registry.function("MusicPlayerPreroll", preroll as usize);
    registry.function("MusicPlayerStart", start as usize);
    registry.function("MusicPlayerStop", stop as usize);
    registry.function("MusicPlayerIsPlaying", is_playing as usize);
    registry.function("MusicPlayerSetPlayRateScalar", set_play_rate_scalar as usize);
    registry.function("MusicPlayerGetPlayRateScalar", get_play_rate_scalar as usize);
}

/// Whether any living `MusicPlayer` currently holds `sequence`.
pub(super) fn sequence_in_use(sequence: usize) -> bool {
    let players: Vec<Arc<Mutex<PlayerState>>> = PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|table| table.values().cloned().collect())
        .unwrap_or_default();
    players
        .iter()
        .any(|player| player.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).sequence == sequence)
}

fn find_player(handle: usize) -> Option<Arc<Mutex<PlayerState>>> {
    PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

fn monotonic_nanoseconds() -> u64 {
    let mut spec = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut spec) };
    (spec.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(spec.tv_nsec as u64)
}

extern "C" fn new_player(out_player: *mut usize) -> i32 {
    if out_player.is_null() {
        return PARAMETER_ERROR;
    }
    let handle = leak([0usize; 2]);
    PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, Arc::new(Mutex::new(PlayerState::new())));
    unsafe { *out_player = handle };
    0
}

extern "C" fn dispose_player(handle: usize) -> i32 {
    let removed = PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&handle));
    if removed.is_some() {
        0
    } else {
        PARAMETER_ERROR
    }
}

extern "C" fn set_sequence(handle: usize, sequence: usize) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if sequence != 0 && find_sequence(sequence).is_none() {
        return PARAMETER_ERROR;
    }
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.sequence = sequence;
    state.playing = false;
    state.prerolled = false;
    state.reanchor(0.0);
    0
}

extern "C" fn get_sequence(handle: usize, out_sequence: *mut usize) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_sequence.is_null() {
        return PARAMETER_ERROR;
    }
    let sequence = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).sequence;
    if sequence == 0 {
        return NO_SEQUENCE;
    }
    unsafe { *out_sequence = sequence };
    0
}

extern "C" fn set_time(handle: usize, time: f64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.reanchor(time);
    0
}

extern "C" fn get_time(handle: usize, out_time: *mut f64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_time.is_null() {
        return PARAMETER_ERROR;
    }
    let beats = player
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .current_beats();
    unsafe { *out_time = beats };
    0
}

extern "C" fn get_host_time_for_beats(handle: usize, beats: f64, out_host_time: *mut u64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_host_time.is_null() {
        return PARAMETER_ERROR;
    }
    let state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.playing {
        return INVALID_PLAYER_STATE;
    }
    let Some(sequence_ref) = find_sequence(state.sequence) else {
        return NO_SEQUENCE;
    };
    let sequence = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let anchor_sec = seconds_for_beats_in_sequence(&sequence, state.anchor_beats);
    let target_sec = seconds_for_beats_in_sequence(&sequence, beats);
    let delta_real_sec = (target_sec - anchor_sec) / state.play_rate.max(1e-6);
    let host_time = ((state.anchor_host_ns as f64) + delta_real_sec * NANOSECONDS_PER_SECOND).max(0.0) as u64;
    unsafe { *out_host_time = host_time };
    0
}

extern "C" fn get_beats_for_host_time(handle: usize, host_time: u64, out_beats: *mut f64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_beats.is_null() {
        return PARAMETER_ERROR;
    }
    let state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.playing {
        return INVALID_PLAYER_STATE;
    }
    let Some(sequence_ref) = find_sequence(state.sequence) else {
        return NO_SEQUENCE;
    };
    let sequence = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let anchor_sec = seconds_for_beats_in_sequence(&sequence, state.anchor_beats);
    let delta_real_sec = (host_time as f64 - state.anchor_host_ns as f64) / NANOSECONDS_PER_SECOND;
    let target_sec = anchor_sec + delta_real_sec * state.play_rate;
    let beats = beats_for_seconds_in_sequence(&sequence, target_sec);
    unsafe { *out_beats = beats };
    0
}

extern "C" fn preroll(handle: usize) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.sequence == 0 {
        return NO_SEQUENCE;
    }
    state.prerolled = true;
    0
}

extern "C" fn start(handle: usize) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.sequence == 0 {
        return NO_SEQUENCE;
    }
    let beats = state.current_beats();
    state.playing = true;
    state.reanchor(beats);
    0
}

extern "C" fn stop(handle: usize) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let beats = state.current_beats();
    state.playing = false;
    state.anchor_beats = beats;
    state.anchor_instant = None;
    0
}

extern "C" fn is_playing(handle: usize, out_playing: *mut u8) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_playing.is_null() {
        return PARAMETER_ERROR;
    }
    let playing = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).playing;
    unsafe { *out_playing = u8::from(playing) };
    0
}

extern "C" fn set_play_rate_scalar(handle: usize, scale_rate: f64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if !(scale_rate > 0.0 && scale_rate.is_finite()) {
        return PARAMETER_ERROR;
    }
    let mut state = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let beats = state.current_beats();
    state.play_rate = scale_rate;
    state.reanchor(beats);
    0
}

extern "C" fn get_play_rate_scalar(handle: usize, out_rate: *mut f64) -> i32 {
    let Some(player) = find_player(handle) else {
        return PARAMETER_ERROR;
    };
    if out_rate.is_null() {
        return PARAMETER_ERROR;
    }
    let rate = player.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).play_rate;
    unsafe { *out_rate = rate };
    0
}
