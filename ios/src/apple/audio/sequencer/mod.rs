//! Full `AVAudioSequencer` and `AVMIDIPlayer`: Standard MIDI File reading/writing, tracks, events, and playback.
//!
//! Used by `crate::apple::register` to register `AVAudioSequencer`, `AVMusicTrack`, all
//! `AVMusicEvent` subclasses, and `AVAudioUnitSampler`.
//!
//! Uses `midi_file`, `midi_player`, `music_events`, `music_track`, `playback`, `sampler` (with `bank`,
//! `synth`, `soundfont`, `dls` and `riff` behind it).
//!
//! Also uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, handler_blocks, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: submodules, sequencer state table, `register`, tempo helpers, and
//! Objective-C `AVAudioSequencer` methods.

mod bank;
mod dls;
mod extended_events;
pub(super) mod midi_file;
#[cfg(feature = "own_tests")]
mod midi_file_tests;
mod midi_player;
mod music_events;
mod music_track;
mod playback;
mod riff;
pub mod sampler;
mod soundfont;
pub mod synth;

pub use playback::advance_and_mix;

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::now_nanos;
use crate::loader::symbols::{leak, Registry};
use extended_events::DEFAULT_EXTENDED_INSTRUMENT;
use midi_file::{encode_midi_bytes, parse_midi_bytes};
use music_events::EventPayload;
use music_track::{
    beats_for_seconds, create_track, seconds_for_beats, tempo_points, tracks_lock, BeatRange, DEFAULT_TIME_RESOLUTION,
};

const OBJECT_INSTANCE_SIZE: usize = 8;
const NANOSECONDS_PER_SECOND: f64 = 1_000_000_000.0;

pub(super) struct SequencerState {
    pub(super) engine: Id,
    pub(super) tempo_track: Id,
    pub(super) tracks: Vec<Id>,
    info: HashMap<String, String>,
    pub(super) playing: bool,
    pub(super) rate: f32,
    /// Where it stands while stopped.
    pub(super) position_beats: f64,
    /// The clock frame and the time in the sequence that playing is counted from.
    pub(super) anchor_frame: u64,
    pub(super) anchor_seconds: f64,
    pub(super) anchor_host_ns: u64,
    /// The beat up to which events have been scheduled.
    pub(super) scheduled_beats: f64,
    /// Callbacks and messages waiting for their frame.
    pub(super) due: Vec<(u64, playback::Due)>,
    /// The units it has scheduled notes on.
    pub(super) sounded: Vec<Id>,
}

impl SequencerState {
    fn new(sequencer: Id, engine: Id) -> Self {
        let tempo_track = create_track(sequencer, DEFAULT_TIME_RESOLUTION);
        if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&tempo_track)) {
            track.is_tempo_track = true;
        }
        Self {
            engine,
            tempo_track,
            tracks: Vec::new(),
            info: HashMap::new(),
            playing: false,
            rate: 1.0,
            position_beats: 0.0,
            anchor_frame: 0,
            anchor_seconds: 0.0,
            anchor_host_ns: now_nanos(),
            scheduled_beats: 0.0,
            due: Vec::new(),
            sounded: Vec::new(),
        }
    }
}

static SEQUENCERS: Mutex<Option<HashMap<Id, SequencerState>>> = Mutex::new(None);

pub(super) fn sequencers() -> MutexGuard<'static, Option<HashMap<Id, SequencerState>>> {
    SEQUENCERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers `AVAudioSequencer`, `AVMusicTrack`, all `AVMusicEvent` subclasses, and `AVAudioUnitSampler`.
pub fn register(registry: &mut Registry) {
    music_events::register();
    extended_events::register();
    music_track::register();
    sampler::register();
    midi_player::register();

    let sequencer = define_class("AVAudioSequencer", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        sequencer,
        &[
            ("init", sequencer_init as usize),
            ("initWithAudioEngine:", sequencer_init_with_engine as usize),
            ("loadFromURL:options:error:", sequencer_load_url as usize),
            ("loadFromData:options:error:", sequencer_load_data as usize),
            (
                "writeToURL:SMPTEResolution:replaceExisting:error:",
                sequencer_write_url as usize,
            ),
            ("dataWithSMPTEResolution:error:", sequencer_data as usize),
            ("tracks", sequencer_tracks as usize),
            ("tempoTrack", sequencer_tempo_track as usize),
            ("userInfo", sequencer_user_info as usize),
            ("createAndAppendTrack", sequencer_create_track as usize),
            ("removeTrack:", sequencer_remove_track as usize),
            ("reverseEvents", sequencer_reverse_events as usize),
            ("setUserCallback:", sequencer_set_user_callback as usize),
            ("secondsForBeats:", sequencer_seconds_for_beats_method as usize),
            ("beatsForSeconds:", sequencer_beats_for_seconds_method as usize),
            ("currentPositionInSeconds", sequencer_position_seconds as usize),
            ("setCurrentPositionInSeconds:", sequencer_set_position_seconds as usize),
            ("currentPositionInBeats", sequencer_position_beats as usize),
            ("setCurrentPositionInBeats:", sequencer_set_position_beats as usize),
            ("isPlaying", sequencer_is_playing as usize),
            ("rate", sequencer_rate as usize),
            ("setRate:", sequencer_set_rate as usize),
            ("hostTimeForBeats:error:", sequencer_host_time_for_beats as usize),
            ("beatsForHostTime:error:", sequencer_beats_for_host_time as usize),
            ("prepareToPlay", sequencer_prepare as usize),
            ("startAndReturnError:", sequencer_start as usize),
            ("stop", sequencer_stop as usize),
        ],
    );

    if registry.get("AVExtendedNoteOnEventDefaultInstrument").is_none() {
        registry.data(
            "AVExtendedNoteOnEventDefaultInstrument",
            leak(DEFAULT_EXTENDED_INSTRUMENT),
        );
    }
}

pub(super) fn sequencer_seconds_for_beats(sequencer: Id, beats: f64) -> f64 {
    let tempo_track = sequencers()
        .as_ref()
        .and_then(|table| table.get(&sequencer))
        .map(|state| state.tempo_track)
        .unwrap_or(0);
    let points = tempo_points(tempo_track);
    seconds_for_beats(&points, beats)
}

pub(super) fn sequencer_beats_for_seconds(sequencer: Id, seconds: f64) -> f64 {
    let tempo_track = sequencers()
        .as_ref()
        .and_then(|table| table.get(&sequencer))
        .map(|state| state.tempo_track)
        .unwrap_or(0);
    let points = tempo_points(tempo_track);
    beats_for_seconds(&points, seconds)
}

fn ensure_sequencer(this: Id, engine: Id) {
    let mut guard = sequencers();
    let table = guard.get_or_insert_with(HashMap::new);
    table.entry(this).or_insert_with(|| SequencerState::new(this, engine));
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            handler_blocks::set(gone, "userCallback", 0);
            let removed = sequencers().as_mut().and_then(|map| map.remove(&gone));
            if let Some(mut state) = removed {
                for due in playback::flush(gone, &mut state) {
                    playback::deliver(gone, due);
                }
                counted::release(state.tempo_track);
                for track in state.tracks {
                    counted::release(track);
                }
            }
        });
    }
}

fn set_error(error_out: *mut Id, code: isize, message: &str) {
    if !error_out.is_null() {
        let failure = extras::error("com.apple.coreaudio.avfaudio", code, message);
        unsafe { *error_out = counted::autorelease(failure) };
    }
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn sequencer_init(this: Id, _: Sel) -> Id {
    ensure_sequencer(this, 0);
    this
}

extern "C" fn sequencer_init_with_engine(this: Id, _: Sel, engine: Id) -> Id {
    property_set_object(this, "engine", engine);
    ensure_sequencer(this, engine);
    this
}

extern "C" fn sequencer_load_url(this: Id, _: Sel, url: Id, options: usize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    if url == 0 {
        set_error(error_out, -50, "MIDI file URL is nil.");
        return false;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    match std::fs::read(&path) {
        Ok(bytes) => load_bytes_into_sequencer(this, &bytes, options, error_out),
        Err(_) => {
            set_error(error_out, -43, "MIDI file could not be read.");
            false
        }
    }
}

extern "C" fn sequencer_load_data(this: Id, _: Sel, raw_data: Id, options: usize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    let bytes = data::bytes(raw_data);
    load_bytes_into_sequencer(this, &bytes, options, error_out)
}

fn load_bytes_into_sequencer(this: Id, bytes: &[u8], options: usize, error_out: *mut Id) -> bool {
    ensure_sequencer(this, 0);
    // Unlike a `MusicSequence`, a sequencer takes nothing of a song that ends early.
    let read = parse_midi_bytes(bytes, options).and_then(|parsed| parsed.error.map_or(Ok(parsed), Err));
    let parsed = match read {
        Ok(parsed) => parsed,
        Err(code) => {
            set_error(error_out, code as isize, "Invalid Standard MIDI File data.");
            return false;
        }
    };

    let mut new_tracks = Vec::with_capacity(parsed.tracks.len());
    for events in parsed.tracks {
        let track = create_track(this, parsed.resolution);
        if let Some(track_data) = tracks_lock().as_mut().and_then(|table| table.get_mut(&track)) {
            for (beat, payload) in events {
                track_data.push_payload(beat, payload);
            }
            track_data.sort_events();
            track_data.loop_range = BeatRange {
                start: 0.0,
                length: track_data.computed_length_in_beats(),
            };
        }
        new_tracks.push(track);
    }

    let (old_tracks, tempo_track) = {
        let mut guard = sequencers();
        let state = guard.as_mut().unwrap().get_mut(&this).unwrap();
        let old = std::mem::replace(&mut state.tracks, new_tracks);
        state.info = parsed.info;
        state.position_beats = 0.0;
        if state.playing {
            playback::anchor(state, 0.0);
        }
        (old, state.tempo_track)
    };

    for old_track in old_tracks {
        counted::release(old_track);
    }
    if let Some(tempo_data) = tracks_lock().as_mut().and_then(|table| table.get_mut(&tempo_track)) {
        let old_events = std::mem::take(&mut tempo_data.events);
        for entry in old_events {
            counted::release(entry.object);
        }
        tempo_data.time_resolution = parsed.resolution;
        for (beat, payload) in parsed.tempo_events {
            tempo_data.push_payload(beat, payload);
        }
        tempo_data.sort_events();
    }
    true
}

fn collect_sequencer_events(this: Id) -> (Vec<(f64, EventPayload)>, Vec<Vec<(f64, EventPayload)>>) {
    let (tempo_track, track_ids) = {
        let guard = sequencers();
        guard
            .as_ref()
            .and_then(|table| table.get(&this))
            .map(|state| (state.tempo_track, state.tracks.clone()))
            .unwrap_or((0, Vec::new()))
    };
    let guard = tracks_lock();
    let collect = |track_id: Id| -> Vec<(f64, EventPayload)> {
        guard
            .as_ref()
            .and_then(|table| table.get(&track_id))
            .map(|track| {
                track
                    .events
                    .iter()
                    .map(|entry| (entry.beat, entry.payload.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let tempo_events = collect(tempo_track);
    let tracks = track_ids.into_iter().map(collect).collect();
    (tempo_events, tracks)
}

extern "C" fn sequencer_data(this: Id, _: Sel, smpte_resolution: isize, error_out: *mut Id) -> Id {
    clear_error(error_out);
    ensure_sequencer(this, 0);
    let (tempo_events, tracks) = collect_sequencer_events(this);
    let encoded = encode_midi_bytes(&tempo_events, &tracks, smpte_resolution);
    counted::autorelease(data::make(&encoded))
}

extern "C" fn sequencer_write_url(
    this: Id,
    _: Sel,
    url: Id,
    smpte_resolution: isize,
    replace_existing: bool,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    if url == 0 {
        set_error(error_out, -50, "Destination URL is nil.");
        return false;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if !replace_existing && std::path::Path::new(&path).exists() {
        set_error(error_out, -48, "Destination file already exists.");
        return false;
    }
    ensure_sequencer(this, 0);
    let (tempo_events, tracks) = collect_sequencer_events(this);
    let encoded = encode_midi_bytes(&tempo_events, &tracks, smpte_resolution);
    match std::fs::write(&path, &encoded) {
        Ok(()) => true,
        Err(_) => {
            set_error(error_out, -36, "Could not write MIDI file.");
            false
        }
    }
}

extern "C" fn sequencer_tracks(this: Id, _: Sel) -> Id {
    ensure_sequencer(this, 0);
    let ids = sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.tracks.clone())
        .unwrap_or_default();
    collections::array_autoreleased(&ids)
}

extern "C" fn sequencer_tempo_track(this: Id, _: Sel) -> Id {
    ensure_sequencer(this, 0);
    sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.tempo_track)
        .unwrap_or(0)
}

extern "C" fn sequencer_user_info(this: Id, _: Sel) -> Id {
    ensure_sequencer(this, 0);
    let entries: Vec<(String, String)> = sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| {
            state
                .info
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    let pairs: Vec<(Id, Id)> = entries
        .iter()
        .map(|(key, value)| (string::make(key), string::make(value)))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn sequencer_create_track(this: Id, _: Sel) -> Id {
    ensure_sequencer(this, 0);
    let track = create_track(this, DEFAULT_TIME_RESOLUTION);
    if let Some(state) = sequencers().as_mut().and_then(|table| table.get_mut(&this)) {
        state.tracks.push(track);
    }
    track
}

extern "C" fn sequencer_remove_track(this: Id, _: Sel, track: Id) -> bool {
    let removed = {
        let mut guard = sequencers();
        if let Some(state) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
            if let Some(position) = state.tracks.iter().position(|&item| item == track) {
                state.tracks.remove(position);
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if removed {
        counted::release(track);
    }
    removed
}

extern "C" fn sequencer_reverse_events(this: Id, _: Sel) {
    ensure_sequencer(this, 0);
    let track_ids = sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.tracks.clone())
        .unwrap_or_default();
    let mut guard = tracks_lock();
    let Some(table) = guard.as_mut() else {
        return;
    };
    let max_beats = track_ids
        .iter()
        .filter_map(|track_id| table.get(track_id))
        .map(|track| track.computed_length_in_beats())
        .fold(0.0f64, f64::max);
    for track_id in track_ids {
        if let Some(track) = table.get_mut(&track_id) {
            for entry in &mut track.events {
                entry.beat = (max_beats - entry.beat).max(0.0);
            }
            track.sort_events();
        }
    }
}

extern "C" fn sequencer_set_user_callback(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "userCallback", block);
}

extern "C" fn sequencer_seconds_for_beats_method(this: Id, _: Sel, beats: f64) -> f64 {
    sequencer_seconds_for_beats(this, beats)
}

extern "C" fn sequencer_beats_for_seconds_method(this: Id, _: Sel, seconds: f64) -> f64 {
    sequencer_beats_for_seconds(this, seconds)
}

extern "C" fn sequencer_position_seconds(this: Id, _: Sel) -> f64 {
    let beats = sequencer_position_beats(this, 0);
    sequencer_seconds_for_beats(this, beats)
}

extern "C" fn sequencer_set_position_seconds(this: Id, _: Sel, seconds: f64) {
    let beats = sequencer_beats_for_seconds(this, seconds);
    sequencer_set_position_beats(this, 0, beats);
}

extern "C" fn sequencer_position_beats(this: Id, _: Sel) -> f64 {
    sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(playback::position)
        .unwrap_or(0.0)
}

/// Changes a sequencer's state, taking back what was scheduled ahead when it was playing.
fn rescheduled(sequencer: Id, change: impl FnOnce(&mut SequencerState, f64)) {
    ensure_sequencer(sequencer, 0);
    let owed = sequencers()
        .as_mut()
        .and_then(|table| table.get_mut(&sequencer))
        .map(|state| {
            let now = playback::position(state);
            let owed = playback::flush(sequencer, state);
            change(state, now);
            owed
        });
    for due in owed.unwrap_or_default() {
        playback::deliver(sequencer, due);
    }
}

extern "C" fn sequencer_set_position_beats(this: Id, _: Sel, beats: f64) {
    rescheduled(this, |state, _| {
        state.position_beats = beats.max(0.0);
        if state.playing {
            playback::anchor(state, beats.max(0.0));
        }
    });
}

extern "C" fn sequencer_is_playing(this: Id, _: Sel) -> bool {
    sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.playing)
        .unwrap_or(false)
}

extern "C" fn sequencer_rate(this: Id, _: Sel) -> f32 {
    sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.rate)
        .unwrap_or(1.0)
}

extern "C" fn sequencer_set_rate(this: Id, _: Sel, rate: f32) {
    rescheduled(this, |state, now| {
        state.rate = rate;
        if state.playing {
            playback::anchor(state, now);
        }
    });
}

extern "C" fn sequencer_host_time_for_beats(this: Id, _: Sel, beats: f64, error_out: *mut Id) -> u64 {
    clear_error(error_out);
    let (playing, current_beats, anchor_ns, rate, tempo_track) = {
        let guard = sequencers();
        let Some(state) = guard.as_ref().and_then(|table| table.get(&this)) else {
            set_error(error_out, -10852, "Sequencer is not playing.");
            return 0;
        };
        (
            state.playing,
            state.position_beats,
            state.anchor_host_ns,
            state.rate,
            state.tempo_track,
        )
    };
    if !playing {
        set_error(error_out, -10852, "Sequencer is not playing.");
        return 0;
    }
    let points = tempo_points(tempo_track);
    let delta_seconds =
        (seconds_for_beats(&points, beats) - seconds_for_beats(&points, current_beats)) / f64::from(rate.max(0.001));
    let delta_ns = (delta_seconds * NANOSECONDS_PER_SECOND).round() as i64;
    anchor_ns.saturating_add_signed(delta_ns)
}

extern "C" fn sequencer_beats_for_host_time(this: Id, _: Sel, host_time: u64, error_out: *mut Id) -> f64 {
    clear_error(error_out);
    let (playing, current_beats, anchor_ns, rate, tempo_track) = {
        let guard = sequencers();
        let Some(state) = guard.as_ref().and_then(|table| table.get(&this)) else {
            set_error(error_out, -10852, "Sequencer is not playing.");
            return 0.0;
        };
        (
            state.playing,
            state.position_beats,
            state.anchor_host_ns,
            state.rate,
            state.tempo_track,
        )
    };
    if !playing {
        set_error(error_out, -10852, "Sequencer is not playing.");
        return 0.0;
    }
    let points = tempo_points(tempo_track);
    let delta_ns = host_time as i128 - anchor_ns as i128;
    let delta_seconds = (delta_ns as f64 / NANOSECONDS_PER_SECOND) * f64::from(rate.max(0.001));
    let base_seconds = seconds_for_beats(&points, current_beats);
    beats_for_seconds(&points, (base_seconds + delta_seconds).max(0.0))
}

extern "C" fn sequencer_prepare(this: Id, _: Sel) {
    ensure_sequencer(this, 0);
}

extern "C" fn sequencer_start(this: Id, _: Sel, error_out: *mut Id) -> bool {
    clear_error(error_out);
    ensure_sequencer(this, 0);
    let engine = sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |state| state.engine);
    if engine != 0 && runtime::responds(engine, "isRunning") && runtime::send(engine, "isRunning", &[]) == 0 {
        let mut inner_error: Id = 0;
        runtime::send(engine, "startAndReturnError:", &[&mut inner_error as *mut Id as usize]);
    }
    crate::apple::audio::sound::start();
    rescheduled(this, |state, now| {
        state.playing = true;
        playback::anchor(state, now);
    });
    playback::wake();
    true
}

extern "C" fn sequencer_stop(this: Id, _: Sel) {
    let playing = sequencers()
        .as_ref()
        .and_then(|table| table.get(&this))
        .is_some_and(|state| state.playing);
    if playing {
        rescheduled(this, |state, now| {
            state.playing = false;
            state.position_beats = now;
        });
    }
}
