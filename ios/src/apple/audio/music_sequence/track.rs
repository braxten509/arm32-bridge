//! AudioToolbox `MusicTrack` editing, property queries, and event-insertion APIs.
//!
//! Used by `music_sequence::register` to expose all 22 `MusicTrack*` functions plus
//! `NewMusicTrackFrom`, and by `music_sequence::iterator` for `copy_event_payload()`. Uses
//! `music_sequence` track and sequence tables and `loader::symbols`.
//!
//! Main parts, in order: track property constants, `register()` and `copy_event_payload()`,
//! track destination/property/range-edit entry points, and event-creation C entry points.

use super::{
    create_track_handle, find_sequence, find_track, StoredEvent, TrackState, EVENT_AU_PRESET, EVENT_EXTENDED_NOTE,
    EVENT_EXTENDED_TEMPO, EVENT_META, EVENT_MIDI_CHANNEL, EVENT_MIDI_NOTE, EVENT_MIDI_RAW_DATA, EVENT_PARAMETER,
    EVENT_USER, ILLEGAL_TRACK_DESTINATION, PARAMETER_ERROR,
};
use crate::loader::symbols::Registry;

const PROPERTY_LOOP_INFO: u32 = 0;
const PROPERTY_OFFSET_TIME: u32 = 1;
const PROPERTY_MUTE_STATUS: u32 = 2;
const PROPERTY_SOLO_STATUS: u32 = 3;
const PROPERTY_AUTOMATED_PARAMETERS: u32 = 4;
const PROPERTY_TRACK_LENGTH: u32 = 5;
const PROPERTY_TIME_RESOLUTION: u32 = 6;

/// Registers all `MusicTrack*` C functions and `NewMusicTrackFrom`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("MusicTrackGetSequence", track_get_sequence as usize);
    registry.function("MusicTrackSetDestNode", track_set_dest_node as usize);
    registry.function("MusicTrackSetDestMIDIEndpoint", track_set_dest_midi_endpoint as usize);
    registry.function("MusicTrackGetDestNode", track_get_dest_node as usize);
    registry.function("MusicTrackGetDestMIDIEndpoint", track_get_dest_midi_endpoint as usize);
    registry.function("MusicTrackSetProperty", track_set_property as usize);
    registry.function("MusicTrackGetProperty", track_get_property as usize);
    registry.function("MusicTrackMoveEvents", track_move_events as usize);
    registry.function("MusicTrackClear", track_clear as usize);
    registry.function("MusicTrackCut", track_cut as usize);
    registry.function("MusicTrackCopyInsert", track_copy_insert as usize);
    registry.function("MusicTrackMerge", track_merge as usize);
    registry.function("MusicTrackNewMIDINoteEvent", track_new_midi_note as usize);
    registry.function("MusicTrackNewMIDIChannelEvent", track_new_midi_channel as usize);
    registry.function("MusicTrackNewMIDIRawDataEvent", track_new_midi_raw_data as usize);
    registry.function("MusicTrackNewExtendedNoteEvent", track_new_extended_note as usize);
    registry.function("MusicTrackNewParameterEvent", track_new_parameter as usize);
    registry.function("MusicTrackNewExtendedTempoEvent", track_new_extended_tempo as usize);
    registry.function("MusicTrackNewMetaEvent", track_new_meta as usize);
    registry.function("MusicTrackNewUserEvent", track_new_user as usize);
    registry.function("MusicTrackNewAUPresetEvent", track_new_au_preset as usize);
    registry.function("NewMusicTrackFrom", new_music_track_from as usize);
}

/// Copies a caller-supplied C event struct into owned bytes according to `event_type`.
pub(super) fn copy_event_payload(event_type: u32, data: *const u8) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    let bytes = unsafe {
        match event_type {
            EVENT_MIDI_NOTE => std::slice::from_raw_parts(data, 8).to_vec(),
            EVENT_MIDI_CHANNEL => std::slice::from_raw_parts(data, 4).to_vec(),
            EVENT_MIDI_RAW_DATA | EVENT_USER => {
                let length = (data as *const u32).read_unaligned() as usize;
                std::slice::from_raw_parts(data, 4usize.saturating_add(length)).to_vec()
            }
            EVENT_META => {
                let length = (data.add(4) as *const u32).read_unaligned() as usize;
                std::slice::from_raw_parts(data, 8usize.saturating_add(length)).to_vec()
            }
            EVENT_EXTENDED_TEMPO => std::slice::from_raw_parts(data, 8).to_vec(),
            EVENT_PARAMETER => std::slice::from_raw_parts(data, 16).to_vec(),
            EVENT_AU_PRESET => std::slice::from_raw_parts(data, 16).to_vec(),
            EVENT_EXTENDED_NOTE => {
                let argument_count = (data.add(12) as *const u32).read_unaligned() as usize;
                let extra = argument_count.saturating_sub(2).saturating_mul(8);
                std::slice::from_raw_parts(data, 24usize.saturating_add(extra)).to_vec()
            }
            _ => return None,
        }
    };
    Some(bytes)
}

fn insert_event(track_handle: usize, timestamp: f64, event_type: u32, payload: Vec<u8>) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    track.events.push(StoredEvent {
        timestamp,
        event_type,
        payload,
    });
    track.sort_events();
    0
}

extern "C" fn track_get_sequence(track_handle: usize, out_sequence: *mut usize) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    if out_sequence.is_null() {
        return PARAMETER_ERROR;
    }
    let sequence = track_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sequence;
    unsafe { *out_sequence = sequence };
    0
}

extern "C" fn track_set_dest_node(track_handle: usize, node: i32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if track.is_tempo_track {
        return ILLEGAL_TRACK_DESTINATION;
    }
    track.dest_node = node;
    0
}

extern "C" fn track_set_dest_midi_endpoint(track_handle: usize, endpoint: u32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if track.is_tempo_track {
        return ILLEGAL_TRACK_DESTINATION;
    }
    track.dest_endpoint = endpoint;
    0
}

extern "C" fn track_get_dest_node(track_handle: usize, out_node: *mut i32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    if out_node.is_null() {
        return PARAMETER_ERROR;
    }
    let node = track_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .dest_node;
    unsafe { *out_node = node };
    0
}

extern "C" fn track_get_dest_midi_endpoint(track_handle: usize, out_endpoint: *mut u32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    if out_endpoint.is_null() {
        return PARAMETER_ERROR;
    }
    let endpoint = track_ref
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .dest_endpoint;
    unsafe { *out_endpoint = endpoint };
    0
}

extern "C" fn track_set_property(track_handle: usize, property_id: u32, data: *const u8, length: u32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    if data.is_null() {
        return PARAMETER_ERROR;
    }
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe {
        match property_id {
            PROPERTY_LOOP_INFO if length >= 12 => {
                track.loop_duration = (data as *const f64).read_unaligned();
                track.loop_count = (data.add(8) as *const i32).read_unaligned();
            }
            PROPERTY_OFFSET_TIME if length >= 8 => {
                track.offset_time = (data as *const f64).read_unaligned();
            }
            PROPERTY_MUTE_STATUS if length >= 1 => {
                track.muted = *data != 0;
            }
            PROPERTY_SOLO_STATUS if length >= 1 => {
                track.soloed = *data != 0;
            }
            PROPERTY_AUTOMATED_PARAMETERS if length >= 4 => {
                track.automated_parameters = (data as *const u32).read_unaligned();
            }
            PROPERTY_TRACK_LENGTH if length >= 8 => {
                track.custom_length = Some((data as *const f64).read_unaligned());
            }
            PROPERTY_TIME_RESOLUTION if length >= 2 => {
                track.time_resolution = (data as *const i16).read_unaligned().max(1);
            }
            _ => return PARAMETER_ERROR,
        }
    }
    0
}

extern "C" fn track_get_property(track_handle: usize, property_id: u32, out_data: *mut u8, io_length: *mut u32) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    if io_length.is_null() {
        return PARAMETER_ERROR;
    }
    let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let bytes: Vec<u8> = match property_id {
        PROPERTY_LOOP_INFO => {
            let mut raw = Vec::with_capacity(16);
            raw.extend_from_slice(&track.loop_duration.to_ne_bytes());
            raw.extend_from_slice(&track.loop_count.to_ne_bytes());
            raw.extend_from_slice(&0u32.to_ne_bytes());
            raw
        }
        PROPERTY_OFFSET_TIME => track.offset_time.to_ne_bytes().to_vec(),
        PROPERTY_MUTE_STATUS => vec![u8::from(track.muted)],
        PROPERTY_SOLO_STATUS => vec![u8::from(track.soloed)],
        PROPERTY_AUTOMATED_PARAMETERS => track.automated_parameters.to_ne_bytes().to_vec(),
        PROPERTY_TRACK_LENGTH => track.computed_length().to_ne_bytes().to_vec(),
        PROPERTY_TIME_RESOLUTION if track.is_tempo_track => track.time_resolution.to_ne_bytes().to_vec(),
        PROPERTY_TIME_RESOLUTION => return PARAMETER_ERROR,
        _ => return PARAMETER_ERROR,
    };
    if out_data.is_null() {
        unsafe { *io_length = bytes.len() as u32 };
        return 0;
    }
    let copied = (unsafe { *io_length } as usize).min(bytes.len());
    unsafe {
        if copied > 0 {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, copied);
        }
        *io_length = copied as u32;
    }
    0
}

extern "C" fn track_move_events(track_handle: usize, start_time: f64, end_time: f64, move_time: f64) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for event in &mut track.events {
        if event.timestamp >= start_time && event.timestamp < end_time {
            event.timestamp += move_time;
        }
    }
    track.sort_events();
    0
}

extern "C" fn track_clear(track_handle: usize, start_time: f64, end_time: f64) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    track
        .events
        .retain(|event| !(event.timestamp >= start_time && event.timestamp < end_time));
    0
}

extern "C" fn track_cut(track_handle: usize, start_time: f64, end_time: f64) -> i32 {
    let Some(track_ref) = find_track(track_handle) else {
        return PARAMETER_ERROR;
    };
    let span = (end_time - start_time).max(0.0);
    let mut track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    track
        .events
        .retain(|event| !(event.timestamp >= start_time && event.timestamp < end_time));
    for event in &mut track.events {
        if event.timestamp >= end_time {
            event.timestamp -= span;
        }
    }
    track.sort_events();
    0
}

fn copy_events_into(
    source_handle: usize,
    source_start: f64,
    source_end: f64,
    dest_handle: usize,
    dest_time: f64,
    shift_existing: bool,
) -> i32 {
    let Some(source_ref) = find_track(source_handle) else {
        return PARAMETER_ERROR;
    };
    let Some(dest_ref) = find_track(dest_handle) else {
        return PARAMETER_ERROR;
    };
    let copied: Vec<StoredEvent> = {
        let source = source_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        source
            .events
            .iter()
            .filter(|event| event.timestamp >= source_start && event.timestamp < source_end)
            .cloned()
            .map(|mut event| {
                event.timestamp = dest_time + (event.timestamp - source_start);
                event
            })
            .collect()
    };
    let span = (source_end - source_start).max(0.0);
    let mut dest = dest_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if shift_existing {
        for event in &mut dest.events {
            if event.timestamp >= dest_time {
                event.timestamp += span;
            }
        }
    }
    dest.events.extend(copied);
    dest.sort_events();
    0
}

extern "C" fn track_copy_insert(
    source_track: usize,
    source_start: f64,
    source_end: f64,
    dest_track: usize,
    dest_insert_time: f64,
) -> i32 {
    copy_events_into(
        source_track,
        source_start,
        source_end,
        dest_track,
        dest_insert_time,
        true,
    )
}

extern "C" fn track_merge(
    source_track: usize,
    source_start: f64,
    source_end: f64,
    dest_track: usize,
    dest_insert_time: f64,
) -> i32 {
    copy_events_into(
        source_track,
        source_start,
        source_end,
        dest_track,
        dest_insert_time,
        false,
    )
}

extern "C" fn new_music_track_from(
    source_track: usize,
    source_start: f64,
    source_end: f64,
    out_new_track: *mut usize,
) -> i32 {
    if out_new_track.is_null() {
        return PARAMETER_ERROR;
    }
    let Some(source_ref) = find_track(source_track) else {
        return PARAMETER_ERROR;
    };
    let (sequence, events) = {
        let source = source_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let selected: Vec<StoredEvent> = source
            .events
            .iter()
            .filter(|event| event.timestamp >= source_start && event.timestamp < source_end)
            .cloned()
            .map(|mut event| {
                event.timestamp -= source_start;
                event
            })
            .collect();
        (source.sequence, selected)
    };
    let mut cloned = TrackState::new(sequence, false);
    cloned.events = events;
    cloned.sort_events();
    let new_handle = create_track_handle(cloned);
    if let Some(sequence_ref) = find_sequence(sequence) {
        sequence_ref
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tracks
            .push(new_handle);
    }
    unsafe { *out_new_track = new_handle };
    0
}

extern "C" fn track_new_midi_note(track_handle: usize, timestamp: f64, message: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_MIDI_NOTE, message) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_MIDI_NOTE, payload)
}

extern "C" fn track_new_midi_channel(track_handle: usize, timestamp: f64, message: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_MIDI_CHANNEL, message) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_MIDI_CHANNEL, payload)
}

extern "C" fn track_new_midi_raw_data(track_handle: usize, timestamp: f64, raw_data: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_MIDI_RAW_DATA, raw_data) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_MIDI_RAW_DATA, payload)
}

extern "C" fn track_new_extended_note(track_handle: usize, timestamp: f64, info: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_EXTENDED_NOTE, info) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_EXTENDED_NOTE, payload)
}

extern "C" fn track_new_parameter(track_handle: usize, timestamp: f64, info: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_PARAMETER, info) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_PARAMETER, payload)
}

extern "C" fn track_new_extended_tempo(track_handle: usize, timestamp: f64, bpm: f64) -> i32 {
    if !(bpm > 0.0 && bpm.is_finite()) {
        return PARAMETER_ERROR;
    }
    insert_event(
        track_handle,
        timestamp,
        EVENT_EXTENDED_TEMPO,
        bpm.to_ne_bytes().to_vec(),
    )
}

extern "C" fn track_new_meta(track_handle: usize, timestamp: f64, meta_event: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_META, meta_event) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_META, payload)
}

extern "C" fn track_new_user(track_handle: usize, timestamp: f64, user_data: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_USER, user_data) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_USER, payload)
}

extern "C" fn track_new_au_preset(track_handle: usize, timestamp: f64, preset_event: *const u8) -> i32 {
    let Some(payload) = copy_event_payload(EVENT_AU_PRESET, preset_event) else {
        return PARAMETER_ERROR;
    };
    insert_event(track_handle, timestamp, EVENT_AU_PRESET, payload)
}
