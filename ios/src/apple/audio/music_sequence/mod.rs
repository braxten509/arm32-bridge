//! AudioToolbox `MusicSequence` lifecycle, track management, and shared MIDI sequence state.
//!
//! Used by `apple::register` to expose `MusicSequence*`, `MusicPlayer*`, `MusicTrack*`, and
//! `MusicEventIterator*`. Uses `iterator`, `midi_format`, `player`, `timing`, `track`, and
//! `loader::symbols`.
//!
//! Main parts, in order: submodules, event/track/sequence state tables, `register()`, shared
//! lookup helpers, and core `MusicSequence*` C ABI entry points.

mod iterator;
mod midi_format;
mod player;
mod timing;
mod track;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::loader::symbols::{leak, Registry};

use timing::{beats_for_seconds_in_sequence, seconds_for_beats_in_sequence};

pub(super) const PARAMETER_ERROR: i32 = -50;
pub(super) const INVALID_SEQUENCE_TYPE: i32 = -10846;
pub(super) const TRACK_INDEX_ERROR: i32 = -10859;
pub(super) const TRACK_NOT_FOUND: i32 = -10858;
pub(super) const END_OF_TRACK: i32 = -10857;
pub(super) const START_OF_TRACK: i32 = -10856;
pub(super) const ILLEGAL_TRACK_DESTINATION: i32 = -10855;
pub(super) const NO_SEQUENCE: i32 = -10854;
pub(super) const INVALID_EVENT_TYPE: i32 = -10853;
pub(super) const INVALID_PLAYER_STATE: i32 = -10852;
pub(super) const CANNOT_DO_IN_CURRENT_CONTEXT: i32 = -10863;
pub(super) const FILE_NOT_FOUND: i32 = -43;

pub(super) const SEQUENCE_TYPE_BEATS: u32 = u32::from_be_bytes(*b"beat");
pub(super) const SEQUENCE_TYPE_SECONDS: u32 = u32::from_be_bytes(*b"secs");
pub(super) const SEQUENCE_TYPE_SAMPLES: u32 = u32::from_be_bytes(*b"samp");

pub(super) const EVENT_EXTENDED_NOTE: u32 = 1;
pub(super) const EVENT_EXTENDED_TEMPO: u32 = 3;
pub(super) const EVENT_USER: u32 = 4;
pub(super) const EVENT_META: u32 = 5;
pub(super) const EVENT_MIDI_NOTE: u32 = 6;
pub(super) const EVENT_MIDI_CHANNEL: u32 = 7;
pub(super) const EVENT_MIDI_RAW_DATA: u32 = 8;
pub(super) const EVENT_PARAMETER: u32 = 9;
pub(super) const EVENT_AU_PRESET: u32 = 10;

pub(super) const DEFAULT_TEMPO_BPM: f64 = 120.0;
pub(super) const DEFAULT_TIME_RESOLUTION: i16 = 480;

pub(super) static SEQUENCES: Mutex<Option<HashMap<usize, Arc<Mutex<SequenceState>>>>> = Mutex::new(None);
pub(super) static TRACKS: Mutex<Option<HashMap<usize, Arc<Mutex<TrackState>>>>> = Mutex::new(None);

#[derive(Clone, Debug)]
pub(super) struct StoredEvent {
    pub(super) timestamp: f64,
    pub(super) event_type: u32,
    pub(super) payload: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(super) struct TrackState {
    pub(super) sequence: usize,
    pub(super) is_tempo_track: bool,
    pub(super) dest_node: i32,
    pub(super) dest_endpoint: u32,
    pub(super) loop_duration: f64,
    pub(super) loop_count: i32,
    pub(super) offset_time: f64,
    pub(super) muted: bool,
    pub(super) soloed: bool,
    pub(super) automated_parameters: u32,
    pub(super) custom_length: Option<f64>,
    pub(super) time_resolution: i16,
    pub(super) events: Vec<StoredEvent>,
}

impl TrackState {
    pub(super) fn new(sequence: usize, is_tempo_track: bool) -> Self {
        TrackState {
            sequence,
            is_tempo_track,
            dest_node: 0,
            dest_endpoint: 0,
            loop_duration: 0.0,
            loop_count: 1,
            offset_time: 0.0,
            muted: false,
            soloed: false,
            automated_parameters: 0,
            custom_length: None,
            time_resolution: DEFAULT_TIME_RESOLUTION,
            events: Vec::new(),
        }
    }

    pub(super) fn sort_events(&mut self) {
        self.events
            .sort_by(|left, right| left.timestamp.total_cmp(&right.timestamp));
    }

    pub(super) fn computed_length(&self) -> f64 {
        if let Some(length) = self.custom_length {
            return length;
        }
        self.events
            .iter()
            .map(|event| {
                let extra = if event.event_type == EVENT_MIDI_NOTE && event.payload.len() >= 8 {
                    f32::from_ne_bytes(event.payload[4..8].try_into().unwrap()) as f64
                } else {
                    0.0
                };
                event.timestamp + extra
            })
            .fold(0.0f64, f64::max)
    }
}

pub(super) struct SequenceState {
    pub(super) tempo_track: usize,
    pub(super) tracks: Vec<usize>,
    pub(super) graph: usize,
    pub(super) midi_endpoint: u32,
    pub(super) sequence_type: u32,
    pub(super) user_callback: usize,
    pub(super) user_client_data: usize,
    pub(super) info: HashMap<String, String>,
}

/// Registers all `MusicPlayer*`, `MusicSequence*`, `MusicTrack*`, and `MusicEventIterator*` C symbols.
pub fn register(registry: &mut Registry) {
    registry.function("NewMusicSequence", new_sequence as usize);
    registry.function("DisposeMusicSequence", dispose_sequence as usize);
    registry.function("MusicSequenceNewTrack", sequence_new_track as usize);
    registry.function("MusicSequenceDisposeTrack", sequence_dispose_track as usize);
    registry.function("MusicSequenceGetTrackCount", sequence_get_track_count as usize);
    registry.function("MusicSequenceGetIndTrack", sequence_get_ind_track as usize);
    registry.function("MusicSequenceGetTrackIndex", sequence_get_track_index as usize);
    registry.function("MusicSequenceGetTempoTrack", sequence_get_tempo_track as usize);
    registry.function("MusicSequenceSetAUGraph", sequence_set_au_graph as usize);
    registry.function("MusicSequenceGetAUGraph", sequence_get_au_graph as usize);
    registry.function("MusicSequenceSetMIDIEndpoint", sequence_set_midi_endpoint as usize);
    registry.function("MusicSequenceSetSequenceType", sequence_set_sequence_type as usize);
    registry.function("MusicSequenceGetSequenceType", sequence_get_sequence_type as usize);
    registry.function("MusicSequenceSetUserCallback", sequence_set_user_callback as usize);
    timing::register(registry);
    player::register(registry);
    track::register(registry);
    iterator::register(registry);
}

pub(super) fn find_sequence(handle: usize) -> Option<Arc<Mutex<SequenceState>>> {
    SEQUENCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

pub(super) fn find_track(handle: usize) -> Option<Arc<Mutex<TrackState>>> {
    TRACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

pub(super) fn create_track_handle(state: TrackState) -> usize {
    let handle = leak([0usize; 2]);
    TRACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, Arc::new(Mutex::new(state)));
    handle
}

extern "C" fn new_sequence(out_sequence: *mut usize) -> i32 {
    if out_sequence.is_null() {
        return PARAMETER_ERROR;
    }
    let handle = leak([0usize; 2]);
    let tempo_track = create_track_handle(TrackState::new(handle, true));
    let state = SequenceState {
        tempo_track,
        tracks: Vec::new(),
        graph: 0,
        midi_endpoint: 0,
        sequence_type: SEQUENCE_TYPE_BEATS,
        user_callback: 0,
        user_client_data: 0,
        info: HashMap::new(),
    };
    SEQUENCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, Arc::new(Mutex::new(state)));
    unsafe { *out_sequence = handle };
    0
}

extern "C" fn dispose_sequence(handle: usize) -> i32 {
    if player::sequence_in_use(handle) {
        return CANNOT_DO_IN_CURRENT_CONTEXT;
    }
    let removed = SEQUENCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&handle));
    let Some(sequence_ref) = removed else {
        return PARAMETER_ERROR;
    };
    let (tempo_track, tracks) = {
        let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.tempo_track, state.tracks.clone())
    };
    let mut track_guard = TRACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(table) = track_guard.as_mut() {
        table.remove(&tempo_track);
        for track_id in tracks {
            table.remove(&track_id);
        }
    }
    0
}

extern "C" fn sequence_new_track(handle: usize, out_track: *mut usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_track.is_null() {
        return PARAMETER_ERROR;
    }
    let track_handle = create_track_handle(TrackState::new(handle, false));
    sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .push(track_handle);
    unsafe { *out_track = track_handle };
    0
}

extern "C" fn sequence_dispose_track(handle: usize, track_handle: usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(position) = state.tracks.iter().position(|&id| id == track_handle) else {
        return TRACK_NOT_FOUND;
    };
    state.tracks.remove(position);
    drop(state);
    if let Some(table) = TRACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&track_handle);
    }
    0
}

extern "C" fn sequence_get_track_count(handle: usize, out_count: *mut u32) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_count.is_null() {
        return PARAMETER_ERROR;
    }
    let count = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .len() as u32;
    unsafe { *out_count = count };
    0
}

extern "C" fn sequence_get_ind_track(handle: usize, index: u32, out_track: *mut usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_track.is_null() {
        return PARAMETER_ERROR;
    }
    let found = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .get(index as usize)
        .copied();
    let Some(track_handle) = found else {
        return TRACK_INDEX_ERROR;
    };
    unsafe { *out_track = track_handle };
    0
}

extern "C" fn sequence_get_track_index(handle: usize, track_handle: usize, out_index: *mut u32) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_index.is_null() {
        return PARAMETER_ERROR;
    }
    let found = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .iter()
        .position(|&id| id == track_handle);
    let Some(index) = found else {
        return TRACK_NOT_FOUND;
    };
    unsafe { *out_index = index as u32 };
    0
}

extern "C" fn sequence_get_tempo_track(handle: usize, out_track: *mut usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_track.is_null() {
        return PARAMETER_ERROR;
    }
    let tempo = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tempo_track;
    unsafe { *out_track = tempo };
    0
}

extern "C" fn sequence_set_au_graph(handle: usize, graph: usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .graph = graph;
    0
}

extern "C" fn sequence_get_au_graph(handle: usize, out_graph: *mut usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_graph.is_null() {
        return PARAMETER_ERROR;
    }
    let graph = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .graph;
    unsafe { *out_graph = graph };
    0
}

extern "C" fn sequence_set_midi_endpoint(handle: usize, endpoint: u32) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .midi_endpoint = endpoint;
    0
}

extern "C" fn sequence_set_sequence_type(handle: usize, sequence_type: u32) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if !matches!(
        sequence_type,
        SEQUENCE_TYPE_BEATS | SEQUENCE_TYPE_SECONDS | SEQUENCE_TYPE_SAMPLES
    ) {
        return INVALID_SEQUENCE_TYPE;
    }
    sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sequence_type = sequence_type;
    0
}

extern "C" fn sequence_get_sequence_type(handle: usize, out_type: *mut u32) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_type.is_null() {
        return PARAMETER_ERROR;
    }
    let sequence_type = sequence_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sequence_type;
    unsafe { *out_type = sequence_type };
    0
}

extern "C" fn sequence_set_user_callback(handle: usize, callback: usize, client_data: usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    let mut state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.user_callback = callback;
    state.user_client_data = client_data;
    0
}
