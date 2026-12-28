//! Standard MIDI File (SMF) parser and Format 1 writer for `AVAudioSequencer`.
//!
//! Used by `super::mod` to implement `loadFromData:options:error:`, `loadFromURL:options:error:`,
//! `dataWithSMPTEResolution:error:`, and `writeToURL:SMPTEResolution:replaceExisting:error:`; by
//! `super::midi_player`; and `walk_tracks` also by `music_sequence`, so all readers find tracks alike.
//!
//! Uses `super::music_events::EventPayload` and `super::music_track::DEFAULT_TIME_RESOLUTION`.
//!
//! Main parts, in order: SMF constants, `ParsedMidiFile`, `walk_tracks`, `parse_midi_bytes`,
//! `encode_midi_bytes`, and private VLQ and track parsing/encoding helpers.

use std::collections::HashMap;

use super::music_events::EventPayload;
use super::music_track::DEFAULT_TIME_RESOLUTION;

const LOAD_CHANNELS_TO_TRACKS: usize = 1;
/// AudioToolbox SMF error codes: truncated/EOF (`-10871`) and bad format/magic (`-10870`).
const EOF_ERROR: i32 = -10871;
const BAD_FILE_ERROR: i32 = -10870;
const MICROSECONDS_PER_MINUTE: f64 = 60_000_000.0;
const STATUS_NOTE_OFF: u8 = 0x80;
const STATUS_NOTE_ON: u8 = 0x90;
const STATUS_POLY_PRESSURE: u8 = 0xA0;
const STATUS_CONTROL_CHANGE: u8 = 0xB0;
const STATUS_PROGRAM_CHANGE: u8 = 0xC0;
const STATUS_CHANNEL_PRESSURE: u8 = 0xD0;
const STATUS_PITCH_BEND: u8 = 0xE0;
const STATUS_SYSEX: u8 = 0xF0;
const STATUS_SYSEX_END: u8 = 0xF7;
const STATUS_META: u8 = 0xFF;

pub(super) struct ParsedMidiFile {
    pub(super) resolution: usize,
    pub(super) tempo_events: Vec<(f64, EventPayload)>,
    pub(super) tracks: Vec<Vec<(f64, EventPayload)>>,
    pub(super) info: HashMap<String, String>,
    /// The error of a song that ends early. What was read before the end is still here.
    pub(super) error: Option<i32>,
}

struct EncodedRawEvent {
    tick: u64,
    bytes: Vec<u8>,
}

/// Gives `read` the bytes of each of the `count` tracks, the first chunk head being at `cursor`.
///
/// A track ends at its own end mark, whatever length it says, so `read` gets all the bytes after the head and
/// answers how many it used up to and with the mark, or `None` when they ran out first. A said length must
/// still fit in the song.
pub(in crate::apple::audio) fn walk_tracks(
    bytes: &[u8],
    mut cursor: usize,
    count: usize,
    mut read: impl FnMut(&[u8]) -> Option<usize>,
) -> Result<(), i32> {
    let is_head = |at: usize| {
        bytes
            .get(at..at + 8)
            .is_some_and(|head| head[..4].iter().all(u8::is_ascii_alphanumeric))
    };
    let mut found = 0;
    while found < count {
        let head = bytes.get(cursor..cursor + 8).ok_or(EOF_ERROR)?;
        let said = u32::from_be_bytes(head[4..8].try_into().unwrap()) as usize;
        cursor += 8;
        if said > bytes.len() - cursor {
            return Err(EOF_ERROR);
        }
        let said_end = cursor + said;
        // Chunks of other kinds are passed over.
        if head[..4] != *b"MTrk" {
            cursor = said_end;
            continue;
        }
        found += 1;
        let end = cursor + read(&bytes[cursor..]).ok_or(EOF_ERROR)?;
        // A track may be padded up to the length it says.
        let padded = said_end > end && !is_head(end) && is_head(said_end);
        cursor = if padded { said_end } else { end };
    }
    Ok(())
}

/// Parses Standard MIDI File `bytes` into tempo events, note/channel tracks, and metadata.
pub(super) fn parse_midi_bytes(bytes: &[u8], options: usize) -> Result<ParsedMidiFile, i32> {
    if bytes.len() >= 4 && &bytes[..4] != b"MThd" {
        return Err(BAD_FILE_ERROR);
    }
    if bytes.len() < 14 {
        return Err(EOF_ERROR);
    }
    let header_length = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if header_length < 6 || bytes.len() < 8 + header_length {
        return Err(EOF_ERROR);
    }
    let format = u16::from_be_bytes(bytes[8..10].try_into().unwrap());
    let track_count = u16::from_be_bytes(bytes[10..12].try_into().unwrap()) as usize;
    if format > 1 || track_count == 0 {
        return Err(BAD_FILE_ERROR);
    }
    let division = u16::from_be_bytes(bytes[12..14].try_into().unwrap());
    let resolution = if division & 0x8000 == 0 && division > 0 {
        usize::from(division)
    } else {
        DEFAULT_TIME_RESOLUTION
    };
    let ticks_per_beat = resolution as f64;

    let mut tempo_events = Vec::new();
    let mut tracks = Vec::new();
    let mut info = HashMap::new();

    let walked = walk_tracks(bytes, 8 + header_length, track_count, |track| {
        let (events, used) = parse_track_chunk(track, ticks_per_beat, &mut tempo_events, &mut info);
        // A track that was cut short is kept even when nothing in it could be read.
        if !events.is_empty() || used.is_none() {
            tracks.push(events);
        }
        used
    });

    if options & LOAD_CHANNELS_TO_TRACKS != 0 {
        let mut by_channel: Vec<Vec<(f64, EventPayload)>> = vec![Vec::new(); 16];
        let mut ungrouped = Vec::new();
        for track in tracks {
            for item in track {
                if let Some(channel) = payload_channel(&item.1) {
                    by_channel[(channel & 0x0F) as usize].push(item);
                } else {
                    ungrouped.push(item);
                }
            }
        }
        tracks = by_channel.into_iter().filter(|list| !list.is_empty()).collect();
        if !ungrouped.is_empty() {
            tracks.push(ungrouped);
        }
    }

    Ok(ParsedMidiFile {
        resolution,
        tempo_events,
        tracks,
        info,
        error: walked.err(),
    })
}

/// Serializes `tempo_events` and `tracks` into a Standard MIDI File (Format 1).
pub(super) fn encode_midi_bytes(
    tempo_events: &[(f64, EventPayload)],
    tracks: &[Vec<(f64, EventPayload)>],
    smpte_resolution: isize,
) -> Vec<u8> {
    let resolution: u16 = if smpte_resolution > 0 && smpte_resolution <= 0x7FFF {
        smpte_resolution as u16
    } else {
        DEFAULT_TIME_RESOLUTION as u16
    };
    let ticks_per_beat = f64::from(resolution);
    let total_tracks = (1 + tracks.len()) as u16;

    let mut output = Vec::new();
    output.extend_from_slice(b"MThd");
    output.extend_from_slice(&6u32.to_be_bytes());
    output.extend_from_slice(&1u16.to_be_bytes());
    output.extend_from_slice(&total_tracks.to_be_bytes());
    output.extend_from_slice(&resolution.to_be_bytes());

    append_track_chunk(&mut output, tempo_events, ticks_per_beat);
    for track in tracks {
        append_track_chunk(&mut output, track, ticks_per_beat);
    }
    output
}

fn payload_channel(payload: &EventPayload) -> Option<u32> {
    match *payload {
        EventPayload::MidiNote { channel, .. }
        | EventPayload::ControlChange { channel, .. }
        | EventPayload::PolyPressure { channel, .. }
        | EventPayload::ProgramChange { channel, .. }
        | EventPayload::ChannelPressure { channel, .. }
        | EventPayload::PitchBend { channel, .. } => Some(channel),
        _ => None,
    }
}

fn read_variable_length(slice: &[u8], position: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    for _ in 0..4 {
        let byte = *slice.get(*position)?;
        *position += 1;
        value = (value << 7) | u32::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn write_variable_length(output: &mut Vec<u8>, mut value: u64) {
    let mut encoded = [0u8; 10];
    let mut count = 0usize;
    encoded[count] = (value & 0x7F) as u8;
    count += 1;
    value >>= 7;
    while value > 0 && count < encoded.len() {
        encoded[count] = ((value & 0x7F) as u8) | 0x80;
        count += 1;
        value >>= 7;
    }
    for index in (0..count).rev() {
        output.push(encoded[index]);
    }
}

/// The notes that are down, by channel and key: where each began and how hard.
type HeldNotes = HashMap<(u8, u8), Vec<(f64, u8)>>;

/// Reads one track: its events, and how many bytes it takes up to and with its end mark, if it has one.
fn parse_track_chunk(
    slice: &[u8],
    ticks_per_beat: f64,
    tempo_events: &mut Vec<(f64, EventPayload)>,
    info: &mut HashMap<String, String>,
) -> (Vec<(f64, EventPayload)>, Option<usize>) {
    let mut events = Vec::new();
    let mut held = HeldNotes::new();
    let end = read_events(slice, ticks_per_beat, &mut events, &mut held, tempo_events, info);
    for ((channel, key), remaining) in held {
        for (start_beat, velocity) in remaining {
            // A note still down at the end mark lasts until it; in a track cut short it has no length.
            let duration = end.map_or(0.0, |(_, final_beat)| (final_beat - start_beat).max(0.0));
            events.push((
                start_beat,
                EventPayload::MidiNote {
                    channel: u32::from(channel),
                    key: u32::from(key),
                    velocity: u32::from(velocity),
                    duration,
                },
            ));
        }
    }
    events.sort_by(|left, right| left.0.total_cmp(&right.0));
    (events, end.map(|(used, _)| used))
}

/// Reads events up to the end mark: the bytes used and the mark's beat, or `None` when no more can be read.
fn read_events(
    slice: &[u8],
    ticks_per_beat: f64,
    events: &mut Vec<(f64, EventPayload)>,
    active_notes: &mut HeldNotes,
    tempo_events: &mut Vec<(f64, EventPayload)>,
    info: &mut HashMap<String, String>,
) -> Option<(usize, f64)> {
    let mut cursor = 0usize;
    let mut tick = 0u64;
    let mut running_status = 0u8;

    while cursor < slice.len() {
        let delta = read_variable_length(slice, &mut cursor)?;
        tick += u64::from(delta);
        let beat = tick as f64 / ticks_per_beat;
        // Bare data bytes with no running status are skipped to the next status byte, which has the same time.
        if running_status == 0 {
            while slice.get(cursor).is_some_and(|&byte| byte < 0x80) {
                cursor += 1;
            }
        }
        let &first = slice.get(cursor)?;
        let status = if first & 0x80 != 0 {
            cursor += 1;
            if first < STATUS_SYSEX {
                running_status = first;
            }
            first
        } else {
            running_status
        };

        if status == STATUS_META {
            let &meta_type = slice.get(cursor)?;
            cursor += 1;
            let length = read_variable_length(slice, &mut cursor)?;
            let end = cursor.checked_add(length as usize)?;
            let meta_bytes = slice.get(cursor..end)?.to_vec();
            cursor = end;
            if meta_type == 0x2F {
                return Some((cursor, beat));
            }
            if meta_type == 0x51 && meta_bytes.len() == 3 {
                let microseconds =
                    (u32::from(meta_bytes[0]) << 16) | (u32::from(meta_bytes[1]) << 8) | u32::from(meta_bytes[2]);
                if microseconds > 0 {
                    let bpm = MICROSECONDS_PER_MINUTE / f64::from(microseconds);
                    tempo_events.push((beat, EventPayload::Tempo { tempo: bpm }));
                }
            } else if meta_type == 0x58 || meta_type == 0x59 {
                tempo_events.push((
                    beat,
                    EventPayload::Meta {
                        meta_type: isize::from(meta_type),
                        bytes: meta_bytes,
                    },
                ));
            } else {
                if let Ok(text) = std::str::from_utf8(&meta_bytes) {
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
                events.push((
                    beat,
                    EventPayload::Meta {
                        meta_type: isize::from(meta_type),
                        bytes: meta_bytes,
                    },
                ));
            }
            continue;
        }

        if status == STATUS_SYSEX || status == STATUS_SYSEX_END {
            let length = read_variable_length(slice, &mut cursor)?;
            let end = cursor.checked_add(length as usize)?;
            let sysex_bytes = slice.get(cursor..end)?.to_vec();
            cursor = end;
            events.push((beat, EventPayload::Sysex { bytes: sysex_bytes }));
            continue;
        }

        let command = status & 0xF0;
        let channel = status & 0x0F;
        match command {
            STATUS_NOTE_OFF | STATUS_NOTE_ON => {
                if cursor + 2 > slice.len() {
                    return None;
                }
                let key = slice[cursor];
                let velocity = slice[cursor + 1];
                cursor += 2;
                if command == STATUS_NOTE_ON && velocity > 0 {
                    active_notes.entry((channel, key)).or_default().push((beat, velocity));
                } else if let Some(queue) = active_notes.get_mut(&(channel, key)) {
                    if !queue.is_empty() {
                        let (start_beat, start_velocity) = queue.remove(0);
                        events.push((
                            start_beat,
                            EventPayload::MidiNote {
                                channel: u32::from(channel),
                                key: u32::from(key),
                                velocity: u32::from(start_velocity),
                                duration: (beat - start_beat).max(0.0),
                            },
                        ));
                    }
                }
            }
            STATUS_POLY_PRESSURE => {
                if cursor + 2 > slice.len() {
                    return None;
                }
                let key = slice[cursor];
                let pressure = slice[cursor + 1];
                cursor += 2;
                events.push((
                    beat,
                    EventPayload::PolyPressure {
                        channel: u32::from(channel),
                        key: u32::from(key),
                        pressure: u32::from(pressure),
                    },
                ));
            }
            STATUS_CONTROL_CHANGE => {
                if cursor + 2 > slice.len() {
                    return None;
                }
                let controller = slice[cursor];
                let value = slice[cursor + 1];
                cursor += 2;
                events.push((
                    beat,
                    EventPayload::ControlChange {
                        channel: u32::from(channel),
                        message_type: isize::from(controller),
                        value: u32::from(value),
                    },
                ));
            }
            STATUS_PROGRAM_CHANGE => {
                if cursor >= slice.len() {
                    return None;
                }
                let program = slice[cursor];
                cursor += 1;
                events.push((
                    beat,
                    EventPayload::ProgramChange {
                        channel: u32::from(channel),
                        program_number: u32::from(program),
                    },
                ));
            }
            STATUS_CHANNEL_PRESSURE => {
                if cursor >= slice.len() {
                    return None;
                }
                let pressure = slice[cursor];
                cursor += 1;
                events.push((
                    beat,
                    EventPayload::ChannelPressure {
                        channel: u32::from(channel),
                        pressure: u32::from(pressure),
                    },
                ));
            }
            STATUS_PITCH_BEND => {
                if cursor + 2 > slice.len() {
                    return None;
                }
                let low = u32::from(slice[cursor] & 0x7F);
                let high = u32::from(slice[cursor + 1] & 0x7F);
                cursor += 2;
                events.push((
                    beat,
                    EventPayload::PitchBend {
                        channel: u32::from(channel),
                        value: (high << 7) | low,
                    },
                ));
            }
            _ => return None,
        }
    }

    None
}

fn append_track_chunk(output: &mut Vec<u8>, events: &[(f64, EventPayload)], ticks_per_beat: f64) {
    let mut raw: Vec<EncodedRawEvent> = Vec::new();
    for (beat, payload) in events {
        let tick = (beat.max(0.0) * ticks_per_beat).round() as u64;
        match payload {
            EventPayload::MidiNote {
                channel,
                key,
                velocity,
                duration,
            } => {
                let channel_byte = (*channel & 0x0F) as u8;
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_NOTE_ON | channel_byte,
                        (*key & 0x7F) as u8,
                        (*velocity & 0x7F) as u8,
                    ],
                });
                let end_tick = ((beat + duration.max(0.0)).max(0.0) * ticks_per_beat).round() as u64;
                raw.push(EncodedRawEvent {
                    tick: end_tick,
                    bytes: vec![STATUS_NOTE_OFF | channel_byte, (*key & 0x7F) as u8, 0],
                });
            }
            EventPayload::ControlChange {
                channel,
                message_type,
                value,
            } => {
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_CONTROL_CHANGE | ((*channel & 0x0F) as u8),
                        (*message_type & 0x7F) as u8,
                        (*value & 0x7F) as u8,
                    ],
                });
            }
            EventPayload::PolyPressure { channel, key, pressure } => {
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_POLY_PRESSURE | ((*channel & 0x0F) as u8),
                        (*key & 0x7F) as u8,
                        (*pressure & 0x7F) as u8,
                    ],
                });
            }
            EventPayload::ProgramChange {
                channel,
                program_number,
            } => {
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_PROGRAM_CHANGE | ((*channel & 0x0F) as u8),
                        (*program_number & 0x7F) as u8,
                    ],
                });
            }
            EventPayload::ChannelPressure { channel, pressure } => {
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_CHANNEL_PRESSURE | ((*channel & 0x0F) as u8),
                        (*pressure & 0x7F) as u8,
                    ],
                });
            }
            EventPayload::PitchBend { channel, value } => {
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_PITCH_BEND | ((*channel & 0x0F) as u8),
                        (*value & 0x7F) as u8,
                        ((*value >> 7) & 0x7F) as u8,
                    ],
                });
            }
            EventPayload::Tempo { tempo } if *tempo > 0.0 => {
                let microseconds = (MICROSECONDS_PER_MINUTE / *tempo)
                    .round()
                    .clamp(1.0, 0x00FF_FFFF as f64) as u32;
                raw.push(EncodedRawEvent {
                    tick,
                    bytes: vec![
                        STATUS_META,
                        0x51,
                        3,
                        ((microseconds >> 16) & 0xFF) as u8,
                        ((microseconds >> 8) & 0xFF) as u8,
                        (microseconds & 0xFF) as u8,
                    ],
                });
            }
            EventPayload::Meta { meta_type, bytes } => {
                let mut encoded = vec![STATUS_META, (*meta_type & 0x7F) as u8];
                write_variable_length(&mut encoded, bytes.len() as u64);
                encoded.extend_from_slice(bytes);
                raw.push(EncodedRawEvent { tick, bytes: encoded });
            }
            EventPayload::Sysex { bytes } => {
                let mut encoded = vec![STATUS_SYSEX];
                write_variable_length(&mut encoded, bytes.len() as u64);
                encoded.extend_from_slice(bytes);
                raw.push(EncodedRawEvent { tick, bytes: encoded });
            }
            _ => {}
        }
    }

    raw.sort_by_key(|entry| entry.tick);
    let mut track_bytes = Vec::new();
    let mut previous_tick = 0u64;
    for entry in raw {
        let delta = entry.tick.saturating_sub(previous_tick);
        previous_tick = entry.tick;
        write_variable_length(&mut track_bytes, delta);
        track_bytes.extend_from_slice(&entry.bytes);
    }
    track_bytes.extend_from_slice(&[0x00, STATUS_META, 0x2F, 0x00]);

    output.extend_from_slice(b"MTrk");
    output.extend_from_slice(&(track_bytes.len() as u32).to_be_bytes());
    output.extend_from_slice(&track_bytes);
}
