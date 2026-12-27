//! `AVMusicTrack`: ordered sequence of `AVMusicEvent` entries with looping, routing, and editing.
//!
//! Used by `super::{midi_file, mod}` to store and edit sequencer tracks, enumerate events in beat
//! ranges, and compute track durations and tempo conversions.
//!
//! Uses `super::music_events`, `crate::apple::shared::{counted, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `BeatRange` and `TrackData` types, track store, `register`, public track
//! helpers, and Objective-C `AVMusicTrack` methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::music_events::{create_event_object, payload_of, EventPayload};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_INSTANCE_SIZE: usize = 8;
pub(super) const DEFAULT_TIME_RESOLUTION: usize = 480;
pub(super) const DEFAULT_TEMPO_BPM: f64 = 120.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BeatRange {
    pub(super) start: f64,
    pub(super) length: f64,
}

#[derive(Clone, Debug)]
pub(super) struct TrackEvent {
    pub(super) beat: f64,
    pub(super) object: Id,
    pub(super) payload: EventPayload,
}

#[derive(Clone, Debug)]
pub(super) struct TrackData {
    pub(super) sequencer: Id,
    pub(super) is_tempo_track: bool,
    pub(super) time_resolution: usize,
    pub(super) loop_range: BeatRange,
    pub(super) looping_enabled: bool,
    pub(super) number_of_loops: isize,
    pub(super) offset_time: f64,
    pub(super) muted: bool,
    pub(super) soloed: bool,
    pub(super) uses_automated_parameters: bool,
    pub(super) custom_length: Option<f64>,
    pub(super) destination_midi_endpoint: u32,
    pub(super) events: Vec<TrackEvent>,
}

impl TrackData {
    pub(super) fn new(sequencer: Id) -> Self {
        Self {
            sequencer,
            is_tempo_track: false,
            time_resolution: DEFAULT_TIME_RESOLUTION,
            loop_range: BeatRange::default(),
            looping_enabled: false,
            number_of_loops: -1,
            offset_time: 0.0,
            muted: false,
            soloed: false,
            uses_automated_parameters: false,
            custom_length: None,
            destination_midi_endpoint: 0,
            events: Vec::new(),
        }
    }

    pub(super) fn sort_events(&mut self) {
        self.events.sort_by(|left, right| left.beat.total_cmp(&right.beat));
    }

    pub(super) fn computed_length_in_beats(&self) -> f64 {
        if let Some(length) = self.custom_length {
            return length;
        }
        self.events
            .iter()
            .map(|entry| {
                let extra = match entry.payload {
                    EventPayload::MidiNote { duration, .. } | EventPayload::ExtendedNote { duration, .. } => {
                        duration.max(0.0)
                    }
                    _ => 0.0,
                };
                entry.beat + extra
            })
            .fold(0.0f64, f64::max)
    }

    pub(super) fn push_payload(&mut self, beat: f64, payload: EventPayload) {
        let object = create_event_object(payload.clone());
        self.events.push(TrackEvent { beat, object, payload });
    }
}

static TRACKS: Mutex<Option<HashMap<Id, TrackData>>> = Mutex::new(None);

pub(super) fn tracks_lock() -> MutexGuard<'static, Option<HashMap<Id, TrackData>>> {
    TRACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers the `AVMusicTrack` class and all editing, routing, and inspection methods.
pub(super) fn register() {
    let track = define_class("AVMusicTrack", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        track,
        &[
            ("destinationAudioUnit", track_destination_audio_unit as usize),
            ("setDestinationAudioUnit:", track_set_destination_audio_unit as usize),
            ("destinationMIDIEndpoint", track_destination_midi_endpoint as usize),
            (
                "setDestinationMIDIEndpoint:",
                track_set_destination_midi_endpoint as usize,
            ),
            ("loopRange", track_loop_range as usize),
            ("setLoopRange:", track_set_loop_range as usize),
            ("isLoopingEnabled", track_is_looping_enabled as usize),
            ("setLoopingEnabled:", track_set_looping_enabled as usize),
            ("numberOfLoops", track_number_of_loops as usize),
            ("setNumberOfLoops:", track_set_number_of_loops as usize),
            ("offsetTime", track_offset_time as usize),
            ("setOffsetTime:", track_set_offset_time as usize),
            ("isMuted", track_is_muted as usize),
            ("setMuted:", track_set_muted as usize),
            ("isSoloed", track_is_soloed as usize),
            ("setSoloed:", track_set_soloed as usize),
            ("lengthInBeats", track_length_in_beats as usize),
            ("setLengthInBeats:", track_set_length_in_beats as usize),
            ("lengthInSeconds", track_length_in_seconds as usize),
            ("setLengthInSeconds:", track_set_length_in_seconds as usize),
            ("timeResolution", track_time_resolution as usize),
            ("usesAutomatedParameters", track_uses_automated_parameters as usize),
            (
                "setUsesAutomatedParameters:",
                track_set_uses_automated_parameters as usize,
            ),
            ("addEvent:atBeat:", track_add_event as usize),
            ("moveEventsInRange:byAmount:", track_move_events as usize),
            ("clearEventsInRange:", track_clear_events as usize),
            ("cutEventsInRange:", track_cut_events as usize),
            (
                "copyEventsInRange:fromTrack:insertAtBeat:",
                track_copy_events_from_track as usize,
            ),
            (
                "copyAndMergeEventsInRange:fromTrack:mergeAtBeat:",
                track_copy_and_merge_events as usize,
            ),
            ("enumerateEventsInRange:usingBlock:", track_enumerate_events as usize),
        ],
    );
}

/// Allocates a retained `AVMusicTrack` owned by `sequencer`.
pub(super) fn create_track(sequencer: Id, resolution: usize) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("AVMusicTrack"));
    let mut data = TrackData::new(sequencer);
    data.time_resolution = resolution;
    tracks_lock().get_or_insert_with(HashMap::new).insert(instance, data);
    if !counted::is_tracked(instance) {
        counted::track(instance, |gone| {
            let removed = tracks_lock().as_mut().and_then(|table| table.remove(&gone));
            if let Some(track) = removed {
                for entry in track.events {
                    counted::release(entry.object);
                }
            }
        });
    }
    instance
}

/// Returns the tempo map `(beat, bpm)` sorted by beat from a tempo track.
pub(super) fn tempo_points(tempo_track: Id) -> Vec<(f64, f64)> {
    let guard = tracks_lock();
    let Some(track) = guard.as_ref().and_then(|table| table.get(&tempo_track)) else {
        return Vec::new();
    };
    track
        .events
        .iter()
        .filter_map(|entry| match entry.payload {
            EventPayload::Tempo { tempo } if tempo > 0.0 => Some((entry.beat, tempo)),
            _ => None,
        })
        .collect()
}

/// Converts a beat position to seconds using `points`.
pub(super) fn seconds_for_beats(points: &[(f64, f64)], target_beats: f64) -> f64 {
    if target_beats <= 0.0 {
        return 0.0;
    }
    let mut current_beat = 0.0;
    let mut current_bpm = DEFAULT_TEMPO_BPM;
    let mut seconds = 0.0;
    for &(beat, bpm) in points {
        if beat >= target_beats {
            break;
        }
        if beat > current_beat {
            seconds += (beat - current_beat) * (60.0 / current_bpm);
            current_beat = beat;
        }
        current_bpm = bpm;
    }
    seconds + (target_beats - current_beat) * (60.0 / current_bpm)
}

/// Converts seconds to a beat position using `points`.
pub(super) fn beats_for_seconds(points: &[(f64, f64)], target_seconds: f64) -> f64 {
    if target_seconds <= 0.0 {
        return 0.0;
    }
    let mut current_beat = 0.0;
    let mut current_bpm = DEFAULT_TEMPO_BPM;
    let mut elapsed_seconds = 0.0;
    for &(beat, bpm) in points {
        if beat > current_beat {
            let segment_seconds = (beat - current_beat) * (60.0 / current_bpm);
            if elapsed_seconds + segment_seconds >= target_seconds {
                return current_beat + (target_seconds - elapsed_seconds) * (current_bpm / 60.0);
            }
            elapsed_seconds += segment_seconds;
            current_beat = beat;
        }
        current_bpm = bpm;
    }
    current_beat + (target_seconds - elapsed_seconds) * (current_bpm / 60.0)
}

fn in_range(beat: f64, range: BeatRange) -> bool {
    let end = if range.length.is_infinite() || range.length < 0.0 {
        f64::INFINITY
    } else {
        range.start + range.length
    };
    beat >= range.start && beat < end
}

fn is_tempo(track: Id) -> bool {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&track))
        .is_some_and(|data| data.is_tempo_track)
}

extern "C" fn track_destination_audio_unit(this: Id, _: Sel) -> Id {
    if is_tempo(this) {
        collections::raise_named("com.apple.coreaudio.avfaudio", "error -10855".to_string());
        return 0;
    }
    property_get(this, "destinationAudioUnit").unwrap_or(0) as Id
}

extern "C" fn track_set_destination_audio_unit(this: Id, _: Sel, unit: Id) {
    if is_tempo(this) {
        collections::raise_named("com.apple.coreaudio.avfaudio", "error -10855".to_string());
        return;
    }
    property_set_object(this, "destinationAudioUnit", unit);
}

extern "C" fn track_destination_midi_endpoint(this: Id, _: Sel) -> u32 {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.destination_midi_endpoint)
        .unwrap_or(0)
}

extern "C" fn track_set_destination_midi_endpoint(this: Id, _: Sel, endpoint: u32) {
    property_set(this, "destinationMIDIEndpoint", u64::from(endpoint));
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.destination_midi_endpoint = endpoint;
    }
}

extern "C" fn track_loop_range(this: Id, _: Sel) -> BeatRange {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.loop_range)
        .unwrap_or_default()
}

extern "C" fn track_set_loop_range(this: Id, _: Sel, range: BeatRange) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.loop_range = range;
    }
}

extern "C" fn track_is_looping_enabled(this: Id, _: Sel) -> bool {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.looping_enabled)
        .unwrap_or(false)
}

extern "C" fn track_set_looping_enabled(this: Id, _: Sel, enabled: bool) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.looping_enabled = enabled;
    }
}

extern "C" fn track_number_of_loops(this: Id, _: Sel) -> isize {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.number_of_loops)
        .unwrap_or(0)
}

extern "C" fn track_set_number_of_loops(this: Id, _: Sel, loops: isize) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.number_of_loops = loops;
    }
}

extern "C" fn track_offset_time(this: Id, _: Sel) -> f64 {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.offset_time)
        .unwrap_or(0.0)
}

extern "C" fn track_set_offset_time(this: Id, _: Sel, offset: f64) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.offset_time = offset;
    }
}

extern "C" fn track_is_muted(this: Id, _: Sel) -> bool {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.muted)
        .unwrap_or(false)
}

extern "C" fn track_set_muted(this: Id, _: Sel, muted: bool) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.muted = muted;
    }
}

extern "C" fn track_is_soloed(this: Id, _: Sel) -> bool {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.soloed)
        .unwrap_or(false)
}

extern "C" fn track_set_soloed(this: Id, _: Sel, soloed: bool) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.soloed = soloed;
    }
}

extern "C" fn track_length_in_beats(this: Id, _: Sel) -> f64 {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(TrackData::computed_length_in_beats)
        .unwrap_or(0.0)
}

extern "C" fn track_set_length_in_beats(this: Id, _: Sel, length: f64) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.custom_length = Some(length.max(0.0));
    }
}

extern "C" fn track_length_in_seconds(this: Id, _: Sel) -> f64 {
    let (sequencer, beats) = {
        let guard = tracks_lock();
        let Some(track) = guard.as_ref().and_then(|table| table.get(&this)) else {
            return 0.0;
        };
        (track.sequencer, track.computed_length_in_beats())
    };
    super::sequencer_seconds_for_beats(sequencer, beats)
}

extern "C" fn track_set_length_in_seconds(this: Id, _: Sel, seconds: f64) {
    let sequencer = tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.sequencer)
        .unwrap_or(0);
    let beats = super::sequencer_beats_for_seconds(sequencer, seconds);
    track_set_length_in_beats(this, 0, beats);
}

extern "C" fn track_time_resolution(this: Id, _: Sel) -> usize {
    if !is_tempo(this) {
        collections::raise_named("com.apple.coreaudio.avfaudio", "error -50".to_string());
        return 0;
    }
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.time_resolution)
        .unwrap_or(DEFAULT_TIME_RESOLUTION)
}

extern "C" fn track_uses_automated_parameters(this: Id, _: Sel) -> bool {
    tracks_lock()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|track| track.uses_automated_parameters)
        .unwrap_or(false)
}

extern "C" fn track_set_uses_automated_parameters(this: Id, _: Sel, automated: bool) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.uses_automated_parameters = automated;
    }
}

extern "C" fn track_add_event(this: Id, _: Sel, event_object: Id, beat: f64) {
    let Some(payload) = payload_of(event_object) else {
        return;
    };
    counted::keep(event_object);
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.events.push(TrackEvent {
            beat,
            object: event_object,
            payload,
        });
        track.sort_events();
    } else {
        counted::release(event_object);
    }
}

extern "C" fn track_move_events(this: Id, _: Sel, range: BeatRange, beat_amount: f64) {
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        for entry in &mut track.events {
            if in_range(entry.beat, range) {
                entry.beat = (entry.beat + beat_amount).max(0.0);
            }
        }
        track.sort_events();
    }
}

extern "C" fn track_clear_events(this: Id, _: Sel, range: BeatRange) {
    let mut removed = Vec::new();
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        track.events.retain(|entry| {
            if in_range(entry.beat, range) {
                removed.push(entry.object);
                false
            } else {
                true
            }
        });
    }
    for object in removed {
        counted::release(object);
    }
}

extern "C" fn track_cut_events(this: Id, _: Sel, range: BeatRange) {
    let mut removed = Vec::new();
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        let shift = range.length.max(0.0);
        let range_end = range.start + shift;
        track.events.retain(|entry| {
            if in_range(entry.beat, range) {
                removed.push(entry.object);
                false
            } else {
                true
            }
        });
        for entry in &mut track.events {
            if entry.beat >= range_end {
                entry.beat = (entry.beat - shift).max(0.0);
            }
        }
        track.sort_events();
    }
    for object in removed {
        counted::release(object);
    }
}

extern "C" fn track_copy_events_from_track(this: Id, _: Sel, range: BeatRange, source_track: Id, insert_beat: f64) {
    let copied: Vec<(f64, EventPayload)> = {
        let guard = tracks_lock();
        guard
            .as_ref()
            .and_then(|table| table.get(&source_track))
            .map(|track| {
                track
                    .events
                    .iter()
                    .filter(|entry| in_range(entry.beat, range))
                    .map(|entry| (insert_beat + (entry.beat - range.start), entry.payload.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        let shift = range.length.max(0.0);
        for entry in &mut track.events {
            if entry.beat >= insert_beat {
                entry.beat += shift;
            }
        }
        for (beat, payload) in copied {
            track.push_payload(beat, payload);
        }
        track.sort_events();
    }
}

extern "C" fn track_copy_and_merge_events(this: Id, _: Sel, range: BeatRange, source_track: Id, merge_beat: f64) {
    let copied: Vec<(f64, EventPayload)> = {
        let guard = tracks_lock();
        guard
            .as_ref()
            .and_then(|table| table.get(&source_track))
            .map(|track| {
                track
                    .events
                    .iter()
                    .filter(|entry| in_range(entry.beat, range))
                    .map(|entry| (merge_beat + (entry.beat - range.start), entry.payload.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        for (beat, payload) in copied {
            track.push_payload(beat, payload);
        }
        track.sort_events();
    }
}

extern "C" fn track_enumerate_events(this: Id, _: Sel, range: BeatRange, block: usize) {
    if block == 0 {
        return;
    }
    let snapshot: Vec<(usize, f64, Id)> = {
        let guard = tracks_lock();
        guard
            .as_ref()
            .and_then(|table| table.get(&this))
            .map(|track| {
                track
                    .events
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| in_range(entry.beat, range))
                    .map(|(index, entry)| {
                        counted::keep(entry.object);
                        (index, entry.beat, entry.object)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, *mut f64, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut updates: Vec<(usize, f64, bool)> = Vec::new();
    for (index, mut beat, object) in snapshot {
        let mut remove_event: u8 = 0;
        call(block, object, &mut beat, &mut remove_event);
        updates.push((index, beat, remove_event != 0));
        counted::release(object);
    }
    let mut removed_objects = Vec::new();
    if let Some(track) = tracks_lock().as_mut().and_then(|table| table.get_mut(&this)) {
        for (index, beat, remove) in updates.into_iter().rev() {
            if let Some(entry) = track.events.get_mut(index) {
                if remove {
                    removed_objects.push(entry.object);
                    track.events.remove(index);
                } else {
                    entry.beat = beat;
                }
            }
        }
        track.sort_events();
    }
    for object in removed_objects {
        counted::release(object);
    }
}
