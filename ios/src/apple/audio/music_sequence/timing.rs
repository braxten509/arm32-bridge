//! AudioToolbox `MusicSequence` tempo-map conversion, bar-beat math, and SMF file C entry points.
//!
//! Used by `music_sequence::register` and `music_sequence::player` to convert between beats,
//! seconds, and `CABarBeatTime` and to load/save Standard MIDI Files. Uses `music_sequence`,
//! `midi_format`, `core_data::{collections, data, string}`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! Main parts, in order: `register()`, shared tempo-map conversion helpers, and private
//! `MusicSequence` file/timing/info C ABI entry points.

use super::midi_format;
use super::{
    find_sequence, find_track, SequenceState, DEFAULT_TEMPO_BPM, EVENT_EXTENDED_TEMPO, EVENT_META, FILE_NOT_FOUND,
    PARAMETER_ERROR, SEQUENCE_TYPE_SECONDS,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers the `MusicSequence` file, timing, reverse, and info-dictionary C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("MusicSequenceFileLoad", sequence_file_load as usize);
    registry.function("MusicSequenceFileLoadData", sequence_file_load_data as usize);
    registry.function("MusicSequenceFileCreate", sequence_file_create as usize);
    registry.function("MusicSequenceFileCreateData", sequence_file_create_data as usize);
    registry.function("MusicSequenceReverse", sequence_reverse as usize);
    registry.function(
        "MusicSequenceGetSecondsForBeats",
        sequence_get_seconds_for_beats as usize,
    );
    registry.function(
        "MusicSequenceGetBeatsForSeconds",
        sequence_get_beats_for_seconds as usize,
    );
    registry.function(
        "MusicSequenceBeatsToBarBeatTime",
        sequence_beats_to_bar_beat_time as usize,
    );
    registry.function(
        "MusicSequenceBarBeatTimeToBeats",
        sequence_bar_beat_time_to_beats as usize,
    );
    registry.function("MusicSequenceGetInfoDictionary", sequence_get_info_dictionary as usize);
    registry.function("MusicSequenceLoadSMFData", sequence_load_smf_data as usize);
    registry.function(
        "MusicSequenceLoadSMFDataWithFlags",
        sequence_load_smf_data_with_flags as usize,
    );
    registry.function("MusicSequenceSaveSMFData", sequence_save_smf_data as usize);
}

/// Converts a beat timestamp into seconds using the sequence's tempo track.
pub(super) fn seconds_for_beats_in_sequence(sequence: &SequenceState, beats: f64) -> f64 {
    if sequence.sequence_type == SEQUENCE_TYPE_SECONDS {
        return beats;
    }
    if beats <= 0.0 {
        return beats * 60.0 / DEFAULT_TEMPO_BPM;
    }
    let points = tempo_points(sequence);
    let mut seconds = 0.0;
    for index in 0..points.len() {
        let (start_beat, bpm) = points[index];
        let next_beat = points.get(index + 1).map_or(f64::INFINITY, |entry| entry.0);
        if beats <= start_beat {
            break;
        }
        let span = beats.min(next_beat) - start_beat;
        seconds += span * 60.0 / bpm;
        if beats <= next_beat {
            break;
        }
    }
    seconds
}

/// Converts a seconds timestamp into beats using the sequence's tempo track.
pub(super) fn beats_for_seconds_in_sequence(sequence: &SequenceState, seconds: f64) -> f64 {
    if sequence.sequence_type == SEQUENCE_TYPE_SECONDS {
        return seconds;
    }
    if seconds <= 0.0 {
        return seconds * DEFAULT_TEMPO_BPM / 60.0;
    }
    let points = tempo_points(sequence);
    let mut elapsed = 0.0;
    for index in 0..points.len() {
        let (start_beat, bpm) = points[index];
        let next_beat = points.get(index + 1).map_or(f64::INFINITY, |entry| entry.0);
        let segment_seconds = if next_beat.is_finite() {
            (next_beat - start_beat) * 60.0 / bpm
        } else {
            f64::INFINITY
        };
        if seconds <= elapsed + segment_seconds {
            return start_beat + (seconds - elapsed) * bpm / 60.0;
        }
        elapsed += segment_seconds;
    }
    0.0
}

fn tempo_points(sequence: &SequenceState) -> Vec<(f64, f64)> {
    let Some(track_ref) = find_track(sequence.tempo_track) else {
        return vec![(0.0, DEFAULT_TEMPO_BPM)];
    };
    let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut points: Vec<(f64, f64)> = track
        .events
        .iter()
        .filter(|event| event.event_type == EVENT_EXTENDED_TEMPO && event.payload.len() >= 8)
        .map(|event| {
            let bpm = f64::from_ne_bytes(event.payload[..8].try_into().unwrap());
            (
                event.timestamp.max(0.0),
                if bpm > 0.0 { bpm } else { DEFAULT_TEMPO_BPM },
            )
        })
        .collect();
    points.sort_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(std::cmp::Ordering::Equal));
    if points.is_empty() || points[0].0 > 0.0 {
        points.insert(0, (0.0, DEFAULT_TEMPO_BPM));
    }
    points
}

fn time_signature_beats_per_bar(sequence: &SequenceState) -> f64 {
    let Some(track_ref) = find_track(sequence.tempo_track) else {
        return 4.0;
    };
    let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for event in &track.events {
        if event.event_type == EVENT_META && event.payload.len() >= 10 && event.payload[0] == 0x58 {
            let numerator = event.payload[8] as f64;
            let denominator_power = event.payload[9] as u32;
            let denominator = (1u32.checked_shl(denominator_power).unwrap_or(4)) as f64;
            if numerator > 0.0 && denominator > 0.0 {
                return numerator * (4.0 / denominator);
            }
        }
    }
    4.0
}

extern "C" fn sequence_file_load(handle: usize, url: Id, _file_type_hint: u32, flags: u32) -> i32 {
    if url == 0 {
        return PARAMETER_ERROR;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    let Ok(bytes) = std::fs::read(&path) else {
        return FILE_NOT_FOUND;
    };
    midi_format::load_smf_bytes(handle, &bytes, flags)
}

extern "C" fn sequence_file_load_data(handle: usize, data_ref: Id, _file_type_hint: u32, flags: u32) -> i32 {
    if data_ref == 0 {
        return PARAMETER_ERROR;
    }
    let bytes = data::bytes(data_ref);
    midi_format::load_smf_bytes(handle, &bytes, flags)
}

extern "C" fn sequence_load_smf_data(handle: usize, data_ref: Id) -> i32 {
    sequence_file_load_data(handle, data_ref, 0, 0)
}

extern "C" fn sequence_load_smf_data_with_flags(handle: usize, data_ref: Id, flags: u32) -> i32 {
    sequence_file_load_data(handle, data_ref, 0, flags)
}

extern "C" fn sequence_file_create(handle: usize, url: Id, _file_type: u32, flags: u32, resolution: i16) -> i32 {
    if url == 0 {
        return PARAMETER_ERROR;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if path.is_empty() {
        return FILE_NOT_FOUND;
    }
    if flags & 1 == 0 && std::path::Path::new(&path).exists() {
        return -48;
    }
    let Ok(bytes) = midi_format::encode_smf_bytes(handle, resolution) else {
        return PARAMETER_ERROR;
    };
    if std::fs::write(&path, bytes).is_ok() {
        0
    } else {
        FILE_NOT_FOUND
    }
}

extern "C" fn sequence_file_create_data(
    handle: usize,
    _file_type: u32,
    _flags: u32,
    resolution: i16,
    out_data: *mut Id,
) -> i32 {
    if out_data.is_null() {
        return PARAMETER_ERROR;
    }
    let Ok(bytes) = midi_format::encode_smf_bytes(handle, resolution) else {
        return PARAMETER_ERROR;
    };
    unsafe { *out_data = data::make(&bytes) };
    0
}

extern "C" fn sequence_save_smf_data(handle: usize, out_data: *mut Id, resolution: u16) -> i32 {
    sequence_file_create_data(handle, 0, 0, resolution as i16, out_data)
}

extern "C" fn sequence_reverse(handle: usize) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    let track_ids = {
        let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut ids = vec![state.tempo_track];
        ids.extend_from_slice(&state.tracks);
        ids
    };
    let mut max_end = 0.0f64;
    for &track_id in &track_ids {
        if let Some(track_ref) = find_track(track_id) {
            let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            max_end = max_end.max(track.computed_length());
        }
    }
    for &track_id in &track_ids {
        if let Some(track_ref) = find_track(track_id) {
            let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            for event in &mut track.events {
                event.timestamp = (max_end - event.timestamp).max(0.0);
            }
            track.sort_events();
        }
    }
    0
}

extern "C" fn sequence_get_seconds_for_beats(handle: usize, beats: f64, out_seconds: *mut f64) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_seconds.is_null() {
        return PARAMETER_ERROR;
    }
    let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe { *out_seconds = seconds_for_beats_in_sequence(&state, beats) };
    0
}

extern "C" fn sequence_get_beats_for_seconds(handle: usize, seconds: f64, out_beats: *mut f64) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_beats.is_null() {
        return PARAMETER_ERROR;
    }
    let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe { *out_beats = beats_for_seconds_in_sequence(&state, seconds) };
    0
}

extern "C" fn sequence_beats_to_bar_beat_time(
    handle: usize,
    beats: f64,
    subbeat_divisor: u32,
    out_bar_beat: *mut u8,
) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if out_bar_beat.is_null() {
        return PARAMETER_ERROR;
    }
    let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let beats_per_bar = time_signature_beats_per_bar(&state);
    let divisor = subbeat_divisor.clamp(1, u16::MAX as u32) as u16;
    let bar_index = (beats / beats_per_bar).floor();
    let beat_in_bar = beats - bar_index * beats_per_bar;
    let whole_beat = beat_in_bar.floor();
    let subbeat = ((beat_in_bar - whole_beat) * divisor as f64).round() as u16;
    let bar = bar_index as i32 + 1;
    let beat = whole_beat as u16 + 1;
    unsafe {
        (out_bar_beat as *mut i32).write_unaligned(bar);
        (out_bar_beat.add(4) as *mut u16).write_unaligned(beat);
        (out_bar_beat.add(6) as *mut u16).write_unaligned(subbeat);
        (out_bar_beat.add(8) as *mut u16).write_unaligned(divisor);
        (out_bar_beat.add(10) as *mut u16).write_unaligned(0);
    }
    0
}

extern "C" fn sequence_bar_beat_time_to_beats(handle: usize, bar_beat: *const u8, out_beats: *mut f64) -> i32 {
    let Some(sequence_ref) = find_sequence(handle) else {
        return PARAMETER_ERROR;
    };
    if bar_beat.is_null() || out_beats.is_null() {
        return PARAMETER_ERROR;
    }
    let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let beats_per_bar = time_signature_beats_per_bar(&state);
    let bar = unsafe { (bar_beat as *const i32).read_unaligned() };
    let beat = unsafe { (bar_beat.add(4) as *const u16).read_unaligned() };
    let subbeat = unsafe { (bar_beat.add(6) as *const u16).read_unaligned() };
    let divisor = unsafe { (bar_beat.add(8) as *const u16).read_unaligned() }.max(1);
    let total =
        (bar as f64 - 1.0) * beats_per_bar + (beat.saturating_sub(1) as f64) + (subbeat as f64 / divisor as f64);
    unsafe { *out_beats = total };
    0
}

extern "C" fn sequence_get_info_dictionary(handle: usize) -> Id {
    let Some(sequence_ref) = find_sequence(handle) else {
        return 0;
    };
    let state = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let pairs: Vec<(Id, Id)> = state
        .info
        .iter()
        .map(|(key, value)| (string::make(key), string::make(value)))
        .collect();
    collections::dictionary_from(&pairs)
}
