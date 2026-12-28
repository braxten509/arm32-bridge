//! Standard MIDI File (SMF) parser and serializer for `MusicSequence`.
//!
//! Used by `music_sequence` to implement `MusicSequenceFileLoad*` and `MusicSequenceFileCreate*`
//! (plus legacy `MusicSequenceLoadSMFData*` and `MusicSequenceSaveSMFData`). Uses `music_sequence`
//! event and track tables, and `sequencer::midi_file::walk_tracks` to find the tracks.
//!
//! Main parts, in order: MIDI header/status constants, `load_smf_bytes()`, `encode_smf_bytes()`,
//! and private VLQ/track parsing and serialization helpers.

use std::collections::{HashMap, HashSet};

use super::super::sequencer::midi_file::walk_tracks;
use super::{
    create_track_handle, find_sequence, find_track, StoredEvent, TrackState, DEFAULT_TIME_RESOLUTION,
    EVENT_EXTENDED_TEMPO, EVENT_META, EVENT_MIDI_CHANNEL, EVENT_MIDI_NOTE, EVENT_MIDI_RAW_DATA, PARAMETER_ERROR,
};

const CHANNELS_TO_TRACKS_FLAG: u32 = 1;
const EOF_ERROR: i32 = -10871;
const BAD_FILE_ERROR: i32 = -10870;
const MICROSECONDS_PER_MINUTE: f64 = 60_000_000.0;

struct RawMidiEvent {
    tick: u64,
    bytes: Vec<u8>,
}

/// Parses Standard MIDI File `bytes` (`MThd` + `MTrk` chunks) into `sequence_handle`.
pub(super) fn load_smf_bytes(sequence_handle: usize, bytes: &[u8], flags: u32) -> i32 {
    let Some(sequence_ref) = find_sequence(sequence_handle) else {
        return PARAMETER_ERROR;
    };
    if bytes.len() >= 4 && &bytes[..4] != b"MThd" {
        return BAD_FILE_ERROR;
    }
    if bytes.len() < 14 {
        return EOF_ERROR;
    }
    let header_len = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if header_len < 6 || bytes.len() < 8 + header_len {
        return EOF_ERROR;
    }
    let format = u16::from_be_bytes(bytes[8..10].try_into().unwrap());
    let track_count = u16::from_be_bytes(bytes[10..12].try_into().unwrap()) as usize;
    if format > 1 || track_count == 0 {
        return BAD_FILE_ERROR;
    }
    let division = u16::from_be_bytes(bytes[12..14].try_into().unwrap());
    let ticks_per_quarter = if division & 0x8000 == 0 && division > 0 {
        division as f64
    } else {
        DEFAULT_TIME_RESOLUTION as f64
    };

    let mut tempo_events = Vec::new();
    let mut parsed_tracks: Vec<(Vec<StoredEvent>, f64)> = Vec::new();
    let mut info = HashMap::new();
    let status = walk_tracks(bytes, 8 + header_len, track_count, |track| {
        let (track_events, final_beat, used) = parse_midi_track(track, ticks_per_quarter, &mut tempo_events, &mut info);
        if !track_events.is_empty() || used.is_none() {
            parsed_tracks.push((track_events, final_beat));
        }
        used
    })
    .err()
    .unwrap_or(0);

    let split_length = parsed_tracks.iter().map(|(_, end)| *end).fold(0.0f64, f64::max);

    if flags & CHANNELS_TO_TRACKS_FLAG != 0 {
        let mut by_channel: Vec<Vec<StoredEvent>> = vec![Vec::new(); 16];
        let mut other = Vec::new();
        for (track, _) in parsed_tracks {
            for event in track {
                if let Some(channel) = event_channel(&event) {
                    by_channel[channel as usize].push(event);
                } else {
                    other.push(event);
                }
            }
        }
        parsed_tracks = by_channel
            .into_iter()
            .filter(|list| !list.is_empty())
            .map(|list| (list, split_length))
            .collect();
        if !other.is_empty() {
            parsed_tracks.push((other, split_length));
        }
    }

    let tempo_track_handle = {
        let mut sequence = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let old_tracks = std::mem::take(&mut sequence.tracks);
        if let Some(table) = super::TRACKS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            for old_id in old_tracks {
                table.remove(&old_id);
            }
        }
        sequence.info = info;
        for (events, end_beat) in parsed_tracks {
            let mut state = TrackState::new(sequence_handle, false);
            state.time_resolution = ticks_per_quarter.round() as i16;
            state.events = events;
            state.sort_events();
            if flags & CHANNELS_TO_TRACKS_FLAG != 0 && end_beat > state.computed_length() {
                state.custom_length = Some(end_beat);
            }
            sequence.tracks.push(create_track_handle(state));
        }
        sequence.tempo_track
    };

    if let Some(tempo_ref) = find_track(tempo_track_handle) {
        let mut tempo = tempo_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        tempo.time_resolution = ticks_per_quarter.round() as i16;
        tempo.events = tempo_events;
        tempo.sort_events();
    }
    status
}

/// Encodes `sequence_handle` into Standard MIDI File (Format 1) bytes.
pub(super) fn encode_smf_bytes(sequence_handle: usize, resolution: i16) -> Result<Vec<u8>, i32> {
    let Some(sequence_ref) = find_sequence(sequence_handle) else {
        return Err(PARAMETER_ERROR);
    };
    let (tempo_track, tracks) = {
        let sequence = sequence_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (sequence.tempo_track, sequence.tracks.clone())
    };
    let ticks_per_quarter = if resolution > 0 {
        resolution as u16
    } else {
        DEFAULT_TIME_RESOLUTION as u16
    };

    let mut track_chunks = Vec::new();
    track_chunks.push(encode_track_chunk(tempo_track, ticks_per_quarter));
    for track_handle in tracks {
        track_chunks.push(encode_track_chunk(track_handle, ticks_per_quarter));
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(track_chunks.len() as u16).to_be_bytes());
    out.extend_from_slice(&ticks_per_quarter.to_be_bytes());
    for chunk in track_chunks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(chunk.len() as u32).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn parse_midi_track(
    data: &[u8],
    ticks_per_quarter: f64,
    tempo_events: &mut Vec<StoredEvent>,
    info: &mut HashMap<String, String>,
) -> (Vec<StoredEvent>, f64, Option<usize>) {
    let mut events: Vec<StoredEvent> = Vec::new();
    // Where in `events` the notes are whose release has not come.
    let mut unreleased = HashSet::new();
    let mut open_notes: HashMap<(u8, u8), (usize, f64)> = HashMap::new();
    let mut cursor = 0usize;
    let mut tick = 0u64;
    let mut running_status = 0u8;
    let mut used = None;

    while cursor < data.len() {
        let Some((delta, next)) = read_vlq(data, cursor) else {
            break;
        };
        cursor = next;
        tick = tick.saturating_add(delta as u64);
        let beat = tick as f64 / ticks_per_quarter;
        // Bare data bytes with no running status are skipped to the next status byte, which has the same time.
        if running_status == 0 {
            while data.get(cursor).is_some_and(|&byte| byte < 0x80) {
                cursor += 1;
            }
        }
        let Some(&peek) = data.get(cursor) else {
            break;
        };

        if peek == 0xFF {
            cursor += 1;
            let Some(&meta_type) = data.get(cursor) else {
                break;
            };
            cursor += 1;
            let Some((length, payload_start)) = read_vlq(data, cursor) else {
                break;
            };
            let payload_end = payload_start.saturating_add(length as usize);
            let Some(payload) = data.get(payload_start..payload_end) else {
                break;
            };
            cursor = payload_end;
            if meta_type == 0x2F {
                used = Some(cursor);
                break;
            }
            if meta_type == 0x51 && payload.len() >= 3 {
                let micros = ((payload[0] as u32) << 16) | ((payload[1] as u32) << 8) | (payload[2] as u32);
                if micros > 0 {
                    let bpm = MICROSECONDS_PER_MINUTE / micros as f64;
                    tempo_events.push(StoredEvent {
                        timestamp: beat,
                        event_type: EVENT_EXTENDED_TEMPO,
                        payload: bpm.to_ne_bytes().to_vec(),
                    });
                }
            } else {
                let mut raw = Vec::with_capacity(8 + payload.len());
                raw.extend_from_slice(&[meta_type, 0, 0, 0]);
                raw.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
                raw.extend_from_slice(payload);
                let stored = StoredEvent {
                    timestamp: beat,
                    event_type: EVENT_META,
                    payload: raw,
                };
                if meta_type == 0x58 {
                    tempo_events.push(stored);
                } else {
                    if let Ok(text) = std::str::from_utf8(payload) {
                        match meta_type {
                            0x02 => {
                                info.insert("copyright".to_string(), text.to_string());
                            }
                            0x03 => {
                                info.entry("title".to_string()).or_insert_with(|| text.to_string());
                            }
                            _ => {}
                        }
                    }
                    events.push(stored);
                }
            }
            continue;
        }

        if peek == 0xF0 || peek == 0xF7 {
            cursor += 1;
            let Some((length, payload_start)) = read_vlq(data, cursor) else {
                break;
            };
            let payload_end = payload_start.saturating_add(length as usize);
            let Some(payload) = data.get(payload_start..payload_end) else {
                break;
            };
            cursor = payload_end;
            let total = payload.len() + usize::from(peek == 0xF0);
            let mut raw = Vec::with_capacity(4 + total);
            raw.extend_from_slice(&(total as u32).to_ne_bytes());
            if peek == 0xF0 {
                raw.push(0xF0);
            }
            raw.extend_from_slice(payload);
            events.push(StoredEvent {
                timestamp: beat,
                event_type: EVENT_MIDI_RAW_DATA,
                payload: raw,
            });
            continue;
        }

        let status = if peek & 0x80 != 0 {
            running_status = peek;
            cursor += 1;
            peek
        } else {
            running_status
        };
        let kind = status & 0xF0;
        let channel = status & 0x0F;
        let data_bytes = if matches!(kind, 0xC0 | 0xD0) { 1 } else { 2 };
        if cursor + data_bytes > data.len() {
            break;
        }
        let data1 = data[cursor];
        let data2 = if data_bytes == 2 { data[cursor + 1] } else { 0 };
        cursor += data_bytes;

        match kind {
            0x90 if data2 > 0 => {
                let mut note_payload = Vec::with_capacity(8);
                note_payload.extend_from_slice(&[channel, data1, data2, 0]);
                note_payload.extend_from_slice(&0.25f32.to_ne_bytes());
                let event_index = events.len();
                events.push(StoredEvent {
                    timestamp: beat,
                    event_type: EVENT_MIDI_NOTE,
                    payload: note_payload,
                });
                open_notes.insert((channel, data1), (event_index, beat));
                unreleased.insert(event_index);
            }
            0x80 | 0x90 => {
                if let Some((event_index, start_beat)) = open_notes.remove(&(channel, data1)) {
                    let duration = (beat - start_beat).max(0.0) as f32;
                    unreleased.remove(&event_index);
                    if let Some(event) = events.get_mut(event_index) {
                        if event.payload.len() >= 8 {
                            event.payload[3] = data2;
                            event.payload[4..8].copy_from_slice(&duration.to_ne_bytes());
                        }
                    }
                }
            }
            _ => {
                events.push(StoredEvent {
                    timestamp: beat,
                    event_type: EVENT_MIDI_CHANNEL,
                    payload: vec![status, data1, data2, 0],
                });
            }
        }
    }
    if used.is_some() {
        return (events, tick as f64 / ticks_per_quarter, used);
    }
    // In a track cut short, a note with no release has no length, and nothing lasts past what was read.
    for index in unreleased {
        events[index].payload[4..8].copy_from_slice(&0.0f32.to_ne_bytes());
    }
    (events, 0.0, used)
}

fn encode_track_chunk(track_handle: usize, ticks_per_quarter: u16) -> Vec<u8> {
    let mut raw_events: Vec<RawMidiEvent> = Vec::new();
    let scale = ticks_per_quarter as f64;
    if let Some(track_ref) = find_track(track_handle) {
        let track = track_ref.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for event in &track.events {
            let start_tick = (event.timestamp.max(0.0) * scale).round() as u64;
            match event.event_type {
                EVENT_EXTENDED_TEMPO if event.payload.len() >= 8 => {
                    let bpm = f64::from_ne_bytes(event.payload[..8].try_into().unwrap());
                    if bpm > 0.0 {
                        let micros = (MICROSECONDS_PER_MINUTE / bpm).round() as u32;
                        raw_events.push(RawMidiEvent {
                            tick: start_tick,
                            bytes: vec![
                                0xFF,
                                0x51,
                                0x03,
                                ((micros >> 16) & 0xFF) as u8,
                                ((micros >> 8) & 0xFF) as u8,
                                (micros & 0xFF) as u8,
                            ],
                        });
                    }
                }
                EVENT_MIDI_NOTE if event.payload.len() >= 8 => {
                    let channel = event.payload[0] & 0x0F;
                    let note = event.payload[1] & 0x7F;
                    let velocity = event.payload[2] & 0x7F;
                    let release = event.payload[3] & 0x7F;
                    let duration = f32::from_ne_bytes(event.payload[4..8].try_into().unwrap()).max(0.0) as f64;
                    let end_tick = ((event.timestamp.max(0.0) + duration) * scale).round() as u64;
                    raw_events.push(RawMidiEvent {
                        tick: start_tick,
                        bytes: vec![0x90 | channel, note, velocity],
                    });
                    raw_events.push(RawMidiEvent {
                        tick: end_tick.max(start_tick),
                        bytes: vec![0x80 | channel, note, release],
                    });
                }
                EVENT_MIDI_CHANNEL if event.payload.len() >= 3 => {
                    let status = event.payload[0];
                    let bytes = if matches!(status & 0xF0, 0xC0 | 0xD0) {
                        vec![status, event.payload[1]]
                    } else {
                        vec![status, event.payload[1], event.payload[2]]
                    };
                    raw_events.push(RawMidiEvent {
                        tick: start_tick,
                        bytes,
                    });
                }
                EVENT_META if event.payload.len() >= 8 => {
                    let meta_type = event.payload[0];
                    let data = &event.payload[8..];
                    let mut bytes = vec![0xFF, meta_type];
                    write_vlq(data.len() as u32, &mut bytes);
                    bytes.extend_from_slice(data);
                    raw_events.push(RawMidiEvent {
                        tick: start_tick,
                        bytes,
                    });
                }
                EVENT_MIDI_RAW_DATA if event.payload.len() >= 4 => {
                    let data = &event.payload[4..];
                    let body = data.strip_prefix(&[0xF0]).unwrap_or(data);
                    let mut bytes = vec![0xF0];
                    write_vlq(body.len() as u32, &mut bytes);
                    bytes.extend_from_slice(body);
                    raw_events.push(RawMidiEvent {
                        tick: start_tick,
                        bytes,
                    });
                }
                _ => {}
            }
        }
    }
    raw_events.sort_by_key(|entry| entry.tick);
    let mut out = Vec::new();
    let mut previous_tick = 0u64;
    for entry in raw_events {
        let delta = entry.tick.saturating_sub(previous_tick) as u32;
        write_vlq(delta, &mut out);
        out.extend_from_slice(&entry.bytes);
        previous_tick = entry.tick;
    }
    // End-of-track meta event.
    out.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    out
}

fn event_channel(event: &StoredEvent) -> Option<u8> {
    match event.event_type {
        EVENT_MIDI_NOTE if !event.payload.is_empty() => Some(event.payload[0] & 0x0F),
        EVENT_MIDI_CHANNEL if !event.payload.is_empty() => Some(event.payload[0] & 0x0F),
        _ => None,
    }
}

fn read_vlq(data: &[u8], mut cursor: usize) -> Option<(u32, usize)> {
    let mut value = 0u32;
    for _ in 0..4 {
        let byte = *data.get(cursor)?;
        cursor += 1;
        value = (value << 7) | (byte & 0x7F) as u32;
        if byte & 0x80 == 0 {
            return Some((value, cursor));
        }
    }
    Some((value, cursor))
}

fn write_vlq(mut value: u32, out: &mut Vec<u8>) {
    let mut buffer = [0u8; 4];
    let mut count = 1usize;
    buffer[0] = (value & 0x7F) as u8;
    value >>= 7;
    while value > 0 && count < 4 {
        buffer[count] = ((value & 0x7F) as u8) | 0x80;
        value >>= 7;
        count += 1;
    }
    for index in (0..count).rev() {
        out.push(buffer[index]);
    }
}
